//! What a switch or a pull that stopped half way left in the folder.
//!
//! Such files look like a person's changes, and committing them would undo
//! somebody's work. A record in the git directory says which contents the
//! operation brought: a file counts as left over only while it holds exactly
//! one of them. Once edited it is the person's own.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

use barrage_core::FileChange;
use barrage_process::run;
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError, cli::LONG_OPERATION_TIMEOUT};

const HEADER: &str = "barrage unfinished 1";
/// Stands for "no such file" where a blob id is expected.
const ABSENT: &str = "-";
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
}

impl AffectedFile {
    pub(crate) fn named(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            state: FileState::Named,
            is_new: false,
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
pub struct Unfinished {
    /// `switch` or `pull`.
    pub operation: String,
    pub files: Vec<AffectedFile>,
}

/// Contents of one file: blob ids or [`ABSENT`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Versions {
    pub(crate) previous: String,
    pub(crate) incoming: String,
    /// What was there right after the operation stopped; empty if not known.
    pub(crate) seen: String,
}

impl Versions {
    /// `None`: this content is none of theirs, so it is somebody's work.
    pub(crate) fn state_of(&self, content: &str) -> Option<FileState> {
        if ![&self.previous, &self.incoming, &self.seen]
            .iter()
            .any(|v| *v == content)
        {
            return None;
        }
        Some(if content == ABSENT {
            FileState::Missing
        } else if content == self.previous {
            FileState::Previous
        } else if content == self.incoming {
            FileState::Incoming
        } else {
            FileState::Unknown
        })
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) operation: String,
    /// The commits (or trees) an operation goes between while it runs. Still
    /// there afterwards only if this process was killed.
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
            fields.extend([path.as_str(), &v.previous, &v.incoming, &v.seen]);
        }
        fields.join("\0").into_bytes()
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let fields: Vec<&str> = text.split('\0').collect();
        let [HEADER, operation, from, to, files @ ..] = fields.as_slice() else {
            return None;
        };
        let (files, rest) = files.as_chunks::<4>();
        rest.is_empty().then(|| Self {
            operation: (*operation).to_owned(),
            running: (!from.is_empty()).then(|| ((*from).to_owned(), (*to).to_owned())),
            files: files
                .iter()
                .map(|[path, previous, incoming, seen]| {
                    let versions = Versions {
                        previous: (*previous).to_owned(),
                        incoming: (*incoming).to_owned(),
                        seen: (*seen).to_owned(),
                    };
                    ((*path).to_owned(), versions)
                })
                .collect(),
        })
    }
}

fn record_file(git_dir: &Path) -> PathBuf {
    git_dir.join("barrage-unfinished")
}

/// The commit does not hold the file.
fn is_new(change: &FileChange) -> bool {
    change.head_oid.is_none()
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

    /// What a stopped switch or pull left among `changes` (a current
    /// [`GitCli::status`]). `None` when everything is in order, and while a
    /// git command is still at work. Changes nothing.
    pub async fn unfinished(
        &self,
        changes: &[FileChange],
        cancel: &CancellationToken,
    ) -> Result<Option<Unfinished>, GitError> {
        let mut record = self.load_record();
        if record.is_empty()
            || (record.running.is_some() && self.git_dir().join("index.lock").exists())
        {
            return Ok(None);
        }
        let files = self.left_over(&mut record, changes, cancel).await?;
        Ok((!files.is_empty()).then_some(Unfinished {
            operation: record.operation,
            files,
        }))
    }

    /// Like [`Self::unfinished`], and forgets the files that are in order.
    pub(crate) async fn settle(
        &self,
        changes: &[FileChange],
        cancel: &CancellationToken,
    ) -> Result<(Record, Vec<AffectedFile>), GitError> {
        let mut record = self.load_record();
        if record.is_empty() {
            return Ok((record, Vec::new()));
        }
        match self.left_over(&mut record, changes, cancel).await {
            Ok(files) => {
                self.save_record(&record);
                Ok((record, files))
            }
            Err(e @ GitError::Process(barrage_process::ProcessError::Cancelled)) => Err(e),
            // Not known: say nothing, and keep the record.
            Err(_) => Ok((record, Vec::new())),
        }
    }

    /// The files of `record` that still are what the operation left. The
    /// others are dropped from it.
    async fn left_over(
        &self,
        record: &mut Record,
        changes: &[FileChange],
        cancel: &CancellationToken,
    ) -> Result<Vec<AffectedFile>, GitError> {
        if let Some((from, to)) = record.running.clone() {
            // Killed in the middle: everything between the two is a candidate.
            let mut between = self.versions_between(&from, &to, cancel).await?;
            for change in changes {
                if let Some(versions) = between.remove(change.path.as_str()) {
                    record
                        .files
                        .insert(change.path.as_str().to_owned(), versions);
                }
            }
            record.running = None;
        }
        let candidates: Vec<&FileChange> = changes
            .iter()
            .filter(|c| !c.conflicted && record.files.contains_key(c.path.as_str()))
            .collect();
        let contents = self.contents(&candidates, cancel).await?;
        let mut kept = BTreeMap::new();
        let mut files = Vec::new();
        for (change, content) in candidates.into_iter().zip(contents) {
            let path = change.path.as_str();
            let Some(versions) = record.files.get(path) else {
                continue;
            };
            let state = match &content {
                Some(content) => versions.state_of(content),
                None => Some(FileState::Unknown),
            };
            if let Some(state) = state {
                kept.insert(path.to_owned(), versions.clone());
                files.push(AffectedFile {
                    path: path.to_owned(),
                    state,
                    is_new: is_new(change),
                });
            }
        }
        record.files = kept;
        Ok(files)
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
                    seen: String::new(),
                },
            );
        }
        Ok(found)
    }

    /// The content of each file as git would store it: a blob id, [`ABSENT`],
    /// or `None` if it cannot be told.
    pub(crate) async fn contents(
        &self,
        files: &[&FileChange],
        cancel: &CancellationToken,
    ) -> Result<Vec<Option<String>>, GitError> {
        let mut contents = vec![None; files.len()];
        let mut on_disk = Vec::new();
        for (at, file) in files.iter().enumerate() {
            let path = file.path.as_str();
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

    fn versions(previous: &str, incoming: &str, seen: &str) -> Versions {
        Versions {
            previous: previous.to_owned(),
            incoming: incoming.to_owned(),
            seen: seen.to_owned(),
        }
    }

    #[test]
    fn a_record_survives_the_file() {
        let mut record = Record {
            operation: "pull".to_owned(),
            running: Some(("aa".to_owned(), "bb".to_owned())),
            files: BTreeMap::new(),
        };
        assert_eq!(Record::parse(&record.to_bytes()).unwrap(), record);
        record.running = None;
        record
            .files
            .insert("d/مستوى\n1.umap".to_owned(), versions("aa", "-", ""));
        assert_eq!(Record::parse(&record.to_bytes()).unwrap(), record);
        for bad in [&b""[..], b"something else", b"barrage unfinished 1\0a"] {
            assert_eq!(Record::parse(bad), None);
        }
    }

    #[test]
    fn only_a_version_the_operation_knows_is_left_over() {
        let v = versions("aa", "bb", "cc");
        assert_eq!(v.state_of("aa"), Some(FileState::Previous));
        assert_eq!(v.state_of("bb"), Some(FileState::Incoming));
        assert_eq!(v.state_of("cc"), Some(FileState::Unknown));
        assert_eq!(v.state_of("dd"), None);
        // Deleted by somebody: nothing the operation did.
        assert_eq!(v.state_of(ABSENT), None);
        let removed = versions("aa", ABSENT, "");
        assert_eq!(removed.state_of(ABSENT), Some(FileState::Missing));
    }
}
