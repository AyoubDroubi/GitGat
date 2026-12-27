//! What a switch or a pull that stopped half way left in the folder.
//!
//! Such files look like a person's changes, and committing them would undo
//! somebody's work. A record in the git directory says which contents the
//! operation brought: a file counts as left over only while it holds exactly
//! one of them, on the disk or staged. Once edited it is the person's own.
//! When the operation was killed nobody saw what it left. Then any other
//! content may be half of a file, and is reported as unknown.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

use barrage_core::{ChangeKind, FileChange, RepoPath};
use barrage_process::{ProcessError, run};
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError, OperationSlot, cli::LONG_OPERATION_TIMEOUT};

const HEADER: &str = "barrage unfinished 1";
/// Stands for "no such file" where a blob id is expected.
pub(crate) const ABSENT: &str = "-";
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// Files hashed one by one after git failed on the whole list.
const HASHED_ALONE: usize = 100;

/// What is known about the content of a file an error is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FileState {
    /// Exactly the version from before the switch or pull.
    Previous,
    /// Exactly the version the switch or pull brings.
    Incoming,
    /// Removed from the folder; the new version was not written.
    Missing,
    /// Neither version: half written, or a person's own work.
    Unknown,
    /// Unchanged, but another program holds it open.
    InUse,
    /// The error is about this file; nothing is said about its content.
    Named,
}

/// A file an error is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AffectedFile {
    pub path: String,
    pub state: FileState,
    /// The checked-out commit does not hold this file: it is put right by
    /// deleting it, not by restoring it.
    pub is_new: bool,
    /// The index holds a change of it, which a commit would take: it has to be
    /// unstaged before it can be put right.
    pub staged: bool,
}

impl AffectedFile {
    pub(crate) fn named(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            state: FileState::Named,
            is_new: false,
            staged: false,
        }
    }

    /// The operation left this file, as opposed to "it may have".
    pub(crate) fn is_left_over(&self) -> bool {
        matches!(
            self.state,
            FileState::Previous | FileState::Incoming | FileState::Missing
        )
    }
}

/// A switch or pull that did not put every file in place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unfinished {
    /// `switch` or `pull`.
    pub operation: String,
    /// Can be empty while `index_lock_left` is set.
    pub files: Vec<AffectedFile>,
    /// It was killed and its `index.lock` is still in the git directory. Until
    /// somebody removes that, git refuses every change.
    pub index_lock_left: bool,
}

/// Contents of one file: blob ids or [`ABSENT`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Versions {
    pub(crate) previous: String,
    pub(crate) incoming: String,
    /// What was on the disk when it was first looked at after the operation
    /// stopped; `None` if that is not known.
    pub(crate) seen: Option<String>,
}

impl Versions {
    /// `None`: this content is none of theirs, so it is somebody's work.
    pub(crate) fn state_of(&self, content: &str) -> Option<FileState> {
        let known = [
            Some(&*self.previous),
            Some(&*self.incoming),
            self.seen.as_deref(),
        ];
        if content == ABSENT {
            // Without `seen` it may have been killed between the two steps.
            let by_it = self.seen.is_none() || known.contains(&Some(ABSENT));
            by_it.then_some(FileState::Missing)
        } else if content == self.previous {
            Some(FileState::Previous)
        } else if content == self.incoming {
            Some(FileState::Incoming)
        } else {
            let may_be_half = self.seen.as_deref().is_none_or(|seen| seen == content);
            may_be_half.then_some(FileState::Unknown)
        }
    }
}

/// One path of a change. A rename has two.
struct Side<'a> {
    path: &'a RepoPath,
    is_new: bool,
    /// The staged content, if there is a staged change.
    index: Option<Option<String>>,
    /// The disk differs from the index.
    is_edited: bool,
}

fn sides(change: &FileChange) -> impl Iterator<Item = Side<'_>> {
    let absent = || Some(ABSENT.to_owned());
    let is_staged = matches!(change.staged, Some(ChangeKind::Renamed { .. }));
    let itself = Side {
        path: &change.path,
        is_new: change.head_oid.is_none() || is_staged,
        index: change.staged.as_ref().map(|kind| match kind {
            ChangeKind::Deleted => absent(),
            _ => change.index_oid.clone(),
        }),
        is_edited: change.unstaged.is_some(),
    };
    let from = match (&change.staged, &change.unstaged) {
        (Some(ChangeKind::Renamed { from }), _) | (_, Some(ChangeKind::Renamed { from })) => {
            Some(Side {
                path: from,
                is_new: false,
                index: is_staged.then(absent),
                is_edited: !is_staged,
            })
        }
        _ => None,
    };
    [Some(itself), from].into_iter().flatten()
}

/// What is left of an operation in a file whose staged content and content on
/// the disk are these.
fn together(index: Option<FileState>, disk: Option<FileState>) -> Option<FileState> {
    match (index, disk) {
        (None, None) => None,
        (Some(FileState::Unknown) | None, _) | (_, None) => Some(FileState::Unknown),
        (Some(_), disk) => disk,
    }
}

/// A full object id.
fn is_id(text: &str) -> bool {
    [40, 64].contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) operation: String,
    /// The commits (or trees) an operation goes between while it runs. Still
    /// there afterwards only if git was stopped or this process was killed.
    pub(crate) running: Option<(String, String)>,
    pub(crate) files: BTreeMap<String, Versions>,
}

impl Record {
    pub(crate) fn is_empty(&self) -> bool {
        self.running.is_none() && self.files.is_empty()
    }

    fn to_bytes(&self) -> Vec<u8> {
        let (from, to) = self.running.clone().unwrap_or_default();
        let mut fields = vec![HEADER, &self.operation, &from, &to];
        for (path, v) in &self.files {
            fields.extend([path.as_str(), &v.previous, &v.incoming]);
            fields.push(v.seen.as_deref().unwrap_or_default());
        }
        fields.join("\0").into_bytes()
    }

    /// `None` unless every part is what [`Self::to_bytes`] writes: some of them
    /// become arguments of git.
    fn parse(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let fields: Vec<&str> = text.split('\0').collect();
        let [
            HEADER,
            operation @ ("switch" | "pull" | "combine"),
            from,
            to,
            files @ ..,
        ] = fields.as_slice()
        else {
            return None;
        };
        let running = match (*from, *to) {
            ("", "") => None,
            (from, to) if is_id(from) && is_id(to) => Some((from.to_owned(), to.to_owned())),
            _ => return None,
        };
        let content = |text: &str| (text == ABSENT || is_id(text)).then(|| text.to_owned());
        let (files, rest) = files.as_chunks::<4>();
        if !rest.is_empty() {
            return None;
        }
        let files = files.iter().map(|[path, previous, incoming, seen]| {
            let versions = Versions {
                previous: content(previous)?,
                incoming: content(incoming)?,
                seen: match *seen {
                    "" => None,
                    seen => Some(content(seen)?),
                },
            };
            Some(((*path).to_owned(), versions))
        });
        Some(Self {
            operation: (*operation).to_owned(),
            running,
            files: files.collect::<Option<_>>()?,
        })
    }
}

fn record_file(git_dir: &Path) -> PathBuf {
    git_dir.join("barrage-unfinished")
}

impl GitCli {
    /// A record that cannot be read counts as none: it only improves messages.
    pub(crate) fn load_record(&self) -> Record {
        std::fs::read(record_file(self.git_dir()))
            .ok()
            .and_then(|bytes| Record::parse(&bytes))
            .unwrap_or_default()
    }

    /// Writes the record, or removes it when it says nothing. Failing to does
    /// not stop the operation it is about.
    pub(crate) fn save_record(&self, record: &Record) {
        let file = record_file(self.git_dir());
        if record.is_empty() {
            let _ = std::fs::remove_file(file);
            return;
        }
        let new = file.with_extension("new");
        let _ = std::fs::write(&new, record.to_bytes()).and_then(|()| std::fs::rename(new, file));
    }

    /// Whether a switch or pull may have left something: cheap to ask before
    /// [`Self::unfinished`], which needs a status.
    pub fn may_be_unfinished(&self) -> bool {
        !self.load_record().is_empty()
    }

    /// What a stopped switch or pull left among `changes`, which have to be all
    /// of a current [`GitCli::status`]. `None` when everything is in order, and
    /// while the operation is still at work. Writes nothing but its own record.
    pub async fn unfinished(
        &self,
        changes: &[FileChange],
        cancel: &CancellationToken,
    ) -> Result<Option<Unfinished>, GitError> {
        let loaded = self.load_record();
        if loaded.is_empty() {
            return Ok(None);
        }
        let index_lock_left = self.is_lock_left(&loaded);
        // Only the lock of the operation tells a killed one from one at work.
        if index_lock_left && self.begin_operation(OperationSlot::Worktree).is_err() {
            return Ok(None);
        }
        let mut record = loaded.clone();
        let files = self.left_over(&mut record, changes, cancel).await?;
        // With the lock there, git may be about to die and still be writing.
        if !index_lock_left && record != loaded {
            self.replace_record(&loaded, &record);
        }
        Ok(
            (index_lock_left || !files.is_empty()).then_some(Unfinished {
                operation: record.operation,
                files,
                index_lock_left,
            }),
        )
    }

    /// Whether `index.lock` is there and an operation of `record` made it: one
    /// that was killed, if the caller holds the slot for operations.
    pub(crate) fn is_lock_left(&self, record: &Record) -> bool {
        record.running.is_some() && self.git_dir().join("index.lock").exists()
    }

    /// Saves `new`, unless an operation is at work or changed the record.
    fn replace_record(&self, old: &Record, new: &Record) {
        if let Ok(_slot) = self.begin_operation(OperationSlot::Worktree)
            && self.load_record() == *old
        {
            self.save_record(new);
        }
    }

    /// Like [`Self::unfinished`], for an operation that is about to change
    /// files or has done so: also forgets what somebody edited since. Keeps the
    /// record as it is while the lock of a killed git is there. `None` instead
    /// of the files if there is a record but nobody can tell what is left.
    pub(crate) async fn settle(
        &self,
        changes: &[FileChange],
        cancel: &CancellationToken,
    ) -> Result<(Record, Option<Vec<AffectedFile>>), GitError> {
        let mut record = self.load_record();
        if record.is_empty() {
            return Ok((record, Some(Vec::new())));
        }
        let is_lock_left = self.is_lock_left(&record);
        match self.left_over(&mut record, changes, cancel).await {
            Ok(files) => {
                record
                    .files
                    .retain(|path, _| files.iter().any(|f| f.path == *path));
                if !is_lock_left {
                    self.save_record(&record);
                }
                Ok((record, Some(files)))
            }
            Err(e @ GitError::Process(ProcessError::Cancelled)) => Err(e),
            // The record stays, for a time when it can be told.
            Err(_) => Ok((self.load_record(), None)),
        }
    }

    /// The files of `record` that still are what the operation left. Those
    /// without a change are in order and dropped from it.
    async fn left_over(
        &self,
        record: &mut Record,
        changes: &[FileChange],
        cancel: &CancellationToken,
    ) -> Result<Vec<AffectedFile>, GitError> {
        let sides: Vec<Side> = changes
            .iter()
            .filter(|c| !c.conflicted)
            .flat_map(sides)
            .collect();
        let mut just_stopped = HashSet::new();
        if let Some((from, to)) = record.running.take() {
            // Stopped in the middle: everything between the two is a candidate.
            let mut between = self.versions_if_known(&from, &to, cancel).await?;
            for side in &sides {
                let path = side.path.as_str();
                if let Some(versions) = between.remove(path) {
                    record.files.insert(path.to_owned(), versions);
                    just_stopped.insert(path);
                }
            }
        }
        let changed: HashSet<&str> = changes
            .iter()
            .map(|c| c.path.as_str())
            .chain(sides.iter().map(|s| s.path.as_str()))
            .collect();
        record
            .files
            .retain(|path, _| changed.contains(path.as_str()));

        let candidates: Vec<&Side> = sides
            .iter()
            .filter(|s| record.files.contains_key(s.path.as_str()))
            .collect();
        let on_disk: Vec<&str> = candidates
            .iter()
            .filter(|s| s.is_edited)
            .map(|s| s.path.as_str())
            .collect();
        let mut on_disk = self.contents(&on_disk, cancel).await?.into_iter();
        let mut files = Vec::new();
        for side in candidates {
            let path = side.path.as_str();
            let Some(versions) = record.files.get_mut(path) else {
                continue;
            };
            let disk = if side.is_edited {
                on_disk.next().flatten()
            } else {
                side.index.clone().flatten()
            };
            let state_of = |content: &Option<String>| match content {
                Some(content) => versions.state_of(content),
                None => Some(FileState::Unknown),
            };
            let state = match &side.index {
                Some(index) => together(state_of(index), state_of(&disk)),
                None => state_of(&disk),
            };
            // A different staged content has not been judged by this.
            if just_stopped.contains(path) && side.index.as_ref().is_none_or(|i| *i == disk) {
                versions.seen = disk;
            }
            files.extend(state.map(|state| AffectedFile {
                path: path.to_owned(),
                state,
                is_new: side.is_new,
                staged: side.index.is_some(),
            }));
        }
        Ok(files)
    }

    /// Nothing if one of the commits is gone: git only removes those that
    /// nobody has needed for weeks, and nothing can be compared any more.
    async fn versions_if_known(
        &self,
        from: &str,
        to: &str,
        cancel: &CancellationToken,
    ) -> Result<HashMap<String, Versions>, GitError> {
        let found = self.versions_between(from, to, cancel).await;
        if let Err(GitError::Process(ProcessError::Failed { .. })) = &found {
            for id in [from, to] {
                let exists = run(self.command().args(["cat-file", "-e", id]), cancel).await?;
                if exists.code != 0 {
                    return Ok(HashMap::new());
                }
            }
        }
        found
    }

    /// Both versions of every file that differs between two commits.
    pub(crate) async fn versions_between(
        &self,
        from: &str,
        to: &str,
        cancel: &CancellationToken,
    ) -> Result<HashMap<String, Versions>, GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["diff-tree", "-r", "-z", "--raw", "--no-renames"])
                    .args(["--no-abbrev", from, to])
                    .timeout(LONG_OPERATION_TIMEOUT),
                "git diff-tree",
                cancel,
            )
            .await?;
        if out.truncated {
            return Err(GitError::Parse("truncated diff-tree output".to_owned()));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut fields = text.split_terminator('\0');
        let mut found = HashMap::new();
        // `:<mode> <mode> <oid> <oid> <letter>`, then the path.
        while let (Some(meta), Some(path)) = (fields.next(), fields.next()) {
            let meta: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
            let [old_mode, new_mode, previous, incoming, _] = meta[..] else {
                return Err(GitError::Parse(format!("bad diff-tree record of `{path}`")));
            };
            // A submodule or a link has no content to compare.
            if [old_mode, new_mode]
                .iter()
                .any(|m| ["160000", "120000"].contains(m))
            {
                continue;
            }
            let version =
                |mode: &str, oid: &str| if mode == "000000" { ABSENT } else { oid }.to_owned();
            found.insert(
                path.to_owned(),
                Versions {
                    previous: version(old_mode, previous),
                    incoming: version(new_mode, incoming),
                    seen: None,
                },
            );
        }
        Ok(found)
    }

    /// The content of each file as git would store it: a blob id, [`ABSENT`],
    /// or `None` if it cannot be told.
    pub(crate) async fn contents(
        &self,
        paths: &[&str],
        cancel: &CancellationToken,
    ) -> Result<Vec<Option<String>>, GitError> {
        let mut contents = vec![None; paths.len()];
        let mut on_disk = Vec::new();
        for (at, path) in paths.iter().copied().enumerate() {
            match self.root().join(path).symlink_metadata() {
                // git reads one path per line.
                Ok(m) if m.is_file() && !path.contains(['\n', '\r', '"']) => {
                    on_disk.push((at, path));
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    contents[at] = Some(ABSENT.to_owned());
                }
                Err(_) => {}
            }
        }
        if on_disk.is_empty() {
            return Ok(contents);
        }
        let paths: Vec<&str> = on_disk.iter().map(|(_, path)| *path).collect();
        if let Some(ids) = self.hash(&paths, cancel).await? {
            for ((at, _), id) in on_disk.iter().zip(ids) {
                contents[*at] = Some(id);
            }
        } else {
            // One file that cannot be read fails the whole list.
            for (at, path) in on_disk.into_iter().take(HASHED_ALONE) {
                let ids = self.hash(&[path], cancel).await?;
                contents[at] = ids.and_then(|mut ids| ids.pop());
            }
        }
        Ok(contents)
    }

    /// `None` if git could not hash every one of them.
    async fn hash(
        &self,
        paths: &[&str],
        cancel: &CancellationToken,
    ) -> Result<Option<Vec<String>>, GitError> {
        let lines: String = paths.iter().map(|p| format!("{p}\n")).collect();
        let out = run(
            self.command()
                .args(["hash-object", "--stdin-paths"])
                .stdin(lines.into_bytes())
                .timeout(LONG_OPERATION_TIMEOUT),
            cancel,
        )
        .await?;
        let ids: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::to_owned)
            .collect();
        Ok((out.code == 0 && ids.len() == paths.len()).then_some(ids))
    }

    /// The checked-out commit, or the empty tree before the first one.
    pub(crate) async fn head_or_empty(
        &self,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        Ok(self
            .commit_of("HEAD", cancel)
            .await?
            .unwrap_or_else(|| EMPTY_TREE.to_owned()))
    }

    pub(crate) async fn commit_of(
        &self,
        revision: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitError> {
        let out = run(
            self.command()
                .args(["rev-parse", "--verify", "-q"])
                .arg(format!("{revision}^{{commit}}")),
            cancel,
        )
        .await?;
        let id = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        Ok((out.code == 0 && !id.is_empty()).then_some(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(letter: &str) -> String {
        letter.repeat(40)
    }

    fn versions(previous: &str, incoming: &str, seen: Option<&str>) -> Versions {
        Versions {
            previous: previous.to_owned(),
            incoming: incoming.to_owned(),
            seen: seen.map(str::to_owned),
        }
    }

    #[test]
    fn a_record_survives_the_file() {
        let mut record = Record {
            operation: "pull".to_owned(),
            running: Some((id("a"), id("b"))),
            files: BTreeMap::new(),
        };
        assert_eq!(Record::parse(&record.to_bytes()).unwrap(), record);
        record.running = None;
        record
            .files
            .insert("d/مستوى\n1.umap".to_owned(), versions(&id("a"), "-", None));
        assert_eq!(Record::parse(&record.to_bytes()).unwrap(), record);
        for bad in [&b""[..], b"something else", b"barrage unfinished 1\0a"] {
            assert_eq!(Record::parse(bad), None);
        }
    }

    #[test]
    fn a_record_with_anything_but_ids_is_none() {
        let a = id("a");
        let parse = |fields: &[&str]| {
            let text = [&[HEADER], fields].concat().join("\0");
            Record::parse(text.as_bytes()).is_some()
        };
        assert!(parse(&["switch", &a, &a]));
        assert!(parse(&["combine", &a, &a]));
        assert!(parse(&["pull", "", "", "p", &a, "-", &a]));
        for bad in ["--output=pwned", "-x", "HEAD", "-", "abc"] {
            assert!(!parse(&["switch", bad, &a]), "{bad}");
            assert!(!parse(&["switch", &a, bad]), "{bad}");
        }
        assert!(!parse(&["push", &a, &a]));
        assert!(!parse(&["pull", "", "", "p", &a, "-x", &a]));
        assert!(!parse(&["pull", "", "", "p", &a, "-", "HEAD"]));
    }

    #[test]
    fn only_a_version_the_operation_knows_is_left_over() {
        let v = versions("aa", "bb", Some("cc"));
        assert_eq!(v.state_of("aa"), Some(FileState::Previous));
        assert_eq!(v.state_of("bb"), Some(FileState::Incoming));
        assert_eq!(v.state_of("cc"), Some(FileState::Unknown));
        assert_eq!(v.state_of("dd"), None);
        // Deleted by somebody: nothing the operation did.
        assert_eq!(v.state_of(ABSENT), None);
        let removed = versions("aa", ABSENT, Some("aa"));
        assert_eq!(removed.state_of(ABSENT), Some(FileState::Missing));
    }

    #[test]
    fn what_nobody_saw_may_be_half_a_file() {
        let v = versions("aa", "bb", None);
        assert_eq!(v.state_of("aa"), Some(FileState::Previous));
        assert_eq!(v.state_of("dd"), Some(FileState::Unknown));
        assert_eq!(v.state_of(ABSENT), Some(FileState::Missing));
    }

    #[test]
    fn only_a_leftover_on_both_sides_is_one_for_certain() {
        use FileState::{Incoming, Previous, Unknown};
        assert_eq!(together(None, None), None);
        assert_eq!(together(Some(Incoming), Some(Previous)), Some(Previous));
        for (index, disk) in [
            (Some(Incoming), None),
            (None, Some(Incoming)),
            (Some(Unknown), Some(Incoming)),
            (Some(Incoming), Some(Unknown)),
        ] {
            assert_eq!(together(index, disk), Some(Unknown));
        }
    }
}
