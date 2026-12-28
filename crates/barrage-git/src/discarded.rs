//! What a discard threw away, kept in the git directory so that it can come
//! back.
//!
//! Before git replaces a file, its content gets a second name (a hard link):
//! that takes no time and no space, whatever the size, and is the exact
//! content, past every filter. git writes the replacement as a new file, so the
//! content stays under the second name. A drive without hard links gets a copy.

use std::{
    ffi::OsStr,
    fs::{self, Metadata},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use barrage_core::{ChangeKind, RepoPath};
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError, GitErrorKind, update::name_files};

const FOLDER: &str = "barrage-discarded";
const LIST: &str = "list";
const HEADER: &str = "barrage discarded 1";
pub(crate) const KEPT_FOR: Duration = Duration::from_secs(14 * 24 * 60 * 60);
/// For everything but the latest discard, which is kept whatever its size.
const KEPT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// One action can make several discards: none of them pushes another out.
const KEPT_AT_LEAST: Duration = Duration::from_secs(60 * 60);

/// A discard that [`GitCli::undo_discard`] can take back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Discarded {
    pub id: String,
    /// How many files were really discarded.
    pub files: usize,
}

/// A discard that is still kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    pub id: String,
    /// When it was discarded, in milliseconds since 1970.
    pub time: u64,
    pub files: Vec<String>,
}

/// Tells a file from the same file written again: length and time of the last
/// change. `None` stands for "no such file".
type Stamp = Option<(u64, u128)>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    path: RepoPath,
    /// The name of the kept content; `None` when the file had been deleted.
    kept: Option<String>,
    /// What the discard put in its place.
    left: Stamp,
}

fn stamp(file: &Path) -> io::Result<Stamp> {
    let of = |m: &Metadata| {
        let time = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some((m.len(), time.as_nanos()))
    };
    match fs::symlink_metadata(file) {
        // A time before 1970: what git writes gets the time of today.
        Ok(m) => Ok(Some(of(&m).unwrap_or((m.len(), 0)))),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(e),
    }
}

fn write_list(folder: &Path, entries: &[Entry]) -> io::Result<()> {
    let mut text = format!("{HEADER}\0");
    for e in entries {
        let kept = e.kept.as_deref().unwrap_or("-");
        let left = e
            .left
            .map_or("-".to_owned(), |(len, time)| format!("{len}:{time}"));
        text.push_str(&format!("{kept} {left} {}\0", e.path.as_str()));
    }
    let new = folder.join("list.new");
    fs::write(&new, text)?;
    fs::rename(new, folder.join(LIST))
}

fn read_list(folder: &Path) -> Option<Vec<Entry>> {
    let text = fs::read_to_string(folder.join(LIST)).ok()?;
    let mut lines = text.strip_suffix('\0')?.split('\0');
    if lines.next() != Some(HEADER) {
        return None;
    }
    lines
        .map(|line| {
            let mut parts = line.splitn(3, ' ');
            let (kept, left, path) = (parts.next()?, parts.next()?, parts.next()?);
            // It names a file in this folder, never one elsewhere.
            let kept = match kept {
                "-" => None,
                name if name.bytes().all(|b| b.is_ascii_digit()) => Some(name.to_owned()),
                _ => return None,
            };
            let left = match left {
                "-" => None,
                both => {
                    let (len, time) = both.split_once(':')?;
                    Some((len.parse().ok()?, time.parse().ok()?))
                }
            };
            let path = RepoPath::parse(path).ok()?;
            Some(Entry { path, kept, left })
        })
        .collect()
}

/// Keeps the content of `paths` in `folder`. All of them, or an error.
fn keep(root: &Path, folder: &Path, paths: &[RepoPath]) -> io::Result<Vec<Entry>> {
    fs::create_dir_all(folder)?;
    let mut entries: Vec<Entry> = Vec::with_capacity(paths.len());
    for (i, path) in paths.iter().enumerate() {
        let file = root.join(path.as_str());
        let before = stamp(&file)?;
        let kept = match before {
            None => None,
            // A folder that is a repository of its own: git leaves it alone.
            Some(_) if fs::symlink_metadata(&file)?.is_dir() => continue,
            Some(_) => {
                let name = i.to_string();
                let to = folder.join(&name);
                if fs::hard_link(&file, &to).is_err() {
                    fs::copy(&file, &to)?;
                }
                Some(name)
            }
        };
        entries.push(Entry {
            path: path.clone(),
            kept,
            left: before,
        });
    }
    write_list(folder, &entries)?;
    Ok(entries)
}

/// Lets go of what git did not replace, and notes what it put in place of the
/// rest. `entries` still say in `left` what was there before. A file that
/// cannot be looked at stays kept: git may have replaced it.
fn after(root: &Path, folder: &Path, entries: Vec<Entry>) -> usize {
    let mut gone = Vec::with_capacity(entries.len());
    for mut entry in entries {
        if let Ok(now) = stamp(&root.join(entry.path.as_str())) {
            if now == entry.left {
                if let Some(name) = &entry.kept {
                    let _ = fs::remove_file(folder.join(name));
                }
                continue;
            }
            entry.left = now;
        }
        gone.push(entry);
    }
    if gone.is_empty() {
        let _ = fs::remove_dir_all(folder);
    } else {
        // Without it the list from before still names every file.
        let _ = write_list(folder, &gone);
    }
    gone.len()
}

/// Windows replaces no file that is read-only, and git-lfs makes lockable
/// assets read-only.
#[cfg(windows)]
fn allow_replacing(file: &Path) -> io::Result<()> {
    let mut permissions = match fs::symlink_metadata(file) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        other => other?.permissions(),
    };
    if permissions.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(file, permissions)?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn allow_replacing(_: &Path) -> io::Result<()> {
    Ok(())
}

/// In place of what is there, also when that is read-only.
pub(crate) fn move_back(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    allow_replacing(to)?;
    match fs::rename(from, to) {
        // First whole beside it: a copy that stops half way breaks no file.
        Err(e) if e.kind() == ErrorKind::CrossesDevices => {
            let mut name = to.file_name().unwrap_or_default().to_owned();
            name.push(".barrage-new");
            let beside = to.with_file_name(name);
            let copied = fs::copy(from, &beside).and_then(|_| fs::rename(&beside, to));
            if copied.is_err() {
                let _ = fs::remove_file(&beside);
            }
            copied?;
            fs::remove_file(from)
        }
        other => other,
    }
}

/// Files of an undo that did not come back.
#[derive(Default)]
struct NotBack {
    /// Somebody changed them after the discard.
    changed: Vec<RepoPath>,
    failed: Vec<(RepoPath, io::Error)>,
}

/// With `over`, also in place of what somebody changed since.
fn bring_back(root: &Path, folder: &Path, entries: Vec<Entry>, over: bool) -> io::Result<NotBack> {
    let mut not_back = NotBack::default();
    let mut rest = Vec::new();
    for entry in entries {
        let file = root.join(entry.path.as_str());
        let result = match stamp(&file) {
            Ok(now) if now != entry.left && !over => {
                not_back.changed.push(entry.path.clone());
                rest.push(entry);
                continue;
            }
            Ok(_) => match &entry.kept {
                Some(name) => move_back(&folder.join(name), &file),
                None => match allow_replacing(&file).and_then(|()| fs::remove_file(&file)) {
                    Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                    other => other,
                },
            },
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            not_back.failed.push((entry.path.clone(), e));
            rest.push(entry);
        }
    }
    if rest.is_empty() {
        fs::remove_dir_all(folder)?;
    } else {
        write_list(folder, &rest)?;
    }
    Ok(not_back)
}

fn size_of(folder: &Path) -> u64 {
    fs::read_dir(folder).map_or(0, |files| {
        files
            .flatten()
            .filter_map(|f| f.metadata().ok())
            .map(|m| m.len())
            .sum()
    })
}

fn is_id(name: &str) -> bool {
    !name.is_empty() && name.len() <= 20 && name.bytes().all(|b| b.is_ascii_digit())
}

/// Lets go of discards that are too old, and of the oldest once all but
/// `latest` take more than `bytes`. What was discarded just now stays.
fn prune(all: &Path, latest: &str, now: Duration, bytes: u64) {
    let Ok(folders) = fs::read_dir(all) else {
        return;
    };
    let mut ids: Vec<(u64, PathBuf)> = folders
        .flatten()
        .filter_map(|f| {
            let name = f.file_name().into_string().ok()?;
            let time = name.parse().ok()?;
            (is_id(&name) && name != latest).then(|| (time, f.path()))
        })
        .collect();
    ids.sort_unstable_by(|a, b| b.cmp(a));
    let mut used = 0;
    for (time, folder) in ids {
        used += size_of(&folder);
        let age = now.saturating_sub(Duration::from_millis(time));
        if age > KEPT_FOR || (used > bytes && age > KEPT_AT_LEAST) {
            let _ = fs::remove_dir_all(folder);
        }
    }
}

/// A folder of its own for this discard, named after the time.
fn new_folder(all: &Path, now: Duration) -> io::Result<PathBuf> {
    fs::create_dir_all(all)?;
    let mut time = now.as_millis();
    loop {
        let folder = all.join(time.to_string());
        match fs::create_dir(&folder) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => time += 1,
            other => return other.map(|()| folder),
        }
    }
}

fn list_kept(all: &Path) -> io::Result<Vec<Kept>> {
    let folders = match fs::read_dir(all) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let mut kept: Vec<Kept> = folders
        .flatten()
        .filter_map(|f| {
            let id = f.file_name().into_string().ok()?;
            let time = id.parse().ok()?;
            let files = read_list(&f.path())?;
            is_id(&id).then(|| Kept {
                id,
                time,
                files: files.iter().map(|e| e.path.as_str().to_owned()).collect(),
            })
        })
        .collect();
    kept.sort_unstable_by_key(|k| std::cmp::Reverse(k.time));
    Ok(kept)
}

fn since_epoch() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn failed(what: &str, error: impl std::fmt::Display) -> GitError {
    GitError::specific(GitErrorKind::Process, format!("{what}: {error}"))
}

async fn blocking<T: Send + 'static>(
    what: &'static str,
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, GitError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| failed(what, e))?
        .map_err(|e| failed(what, e))
}

impl GitCli {
    /// [`GitCli::discard`] that can be taken back. Nothing is discarded unless
    /// everything could be kept first. git goes on after a file that it cannot
    /// replace, so there may be an error and something to take back.
    pub async fn discard_kept(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> (Result<(), GitError>, Option<Discarded>) {
        // Before the copies are kept: it can take seconds, and what a program
        // saves in between has to be in them.
        if let Err(e) = self.check_discard(paths, cancel).await {
            return (Err(e), None);
        }
        let work = self.interruptible("discard", self.restore_files(paths, cancel));
        self.keeping(paths, work).await
    }

    /// Lets go of what was kept long enough. A discard does that too, but there
    /// may never be another one.
    pub async fn clean_kept(&self) {
        let all = self.git_dir().join(FOLDER);
        let _ = blocking("the discarded files could not be listed", move || {
            if let Some(latest) = list_kept(&all)?.first() {
                prune(&all, &latest.id, since_epoch(), KEPT_BYTES);
            }
            Ok(())
        })
        .await;
    }

    /// Runs `work`, which replaces or removes some of `paths` in the folder,
    /// and keeps what they held before.
    pub(crate) async fn keeping(
        &self,
        paths: &[RepoPath],
        work: impl Future<Output = Result<(), GitError>>,
    ) -> (Result<(), GitError>, Option<Discarded>) {
        if paths.is_empty() {
            return (Ok(()), None);
        }
        const KEEP: &str = "nothing was changed, because no copy could be kept";
        let all = self.git_dir().join(FOLDER);
        let (root, mine) = (self.root().to_owned(), paths.to_vec());
        let kept = blocking(KEEP, {
            let (root, all) = (root.clone(), all.clone());
            move || {
                let folder = new_folder(&all, since_epoch())?;
                match keep(&root, &folder, &mine) {
                    Ok(entries) => Ok((folder, entries)),
                    Err(e) => {
                        let _ = fs::remove_dir_all(&folder);
                        Err(e)
                    }
                }
            }
        })
        .await;
        let (folder, entries) = match kept {
            Ok(kept) => kept,
            Err(e) => return (Err(e), None),
        };
        let result = work.await;
        let id = folder
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or_default()
            .to_owned();
        let count = blocking("the discarded files could not be listed", {
            let id = id.clone();
            move || {
                let count = after(&root, &folder, entries);
                prune(&all, &id, since_epoch(), KEPT_BYTES);
                Ok(count)
            }
        })
        .await;
        match count {
            Ok(0) => (result, None),
            Ok(files) => (result, Some(Discarded { id, files })),
            // They are kept, but nothing is known about what is there now.
            Err(e) => {
                let files = paths.len();
                (result.and(Err(e)), Some(Discarded { id, files }))
            }
        }
    }

    /// Takes new files, which git does not know, out of the folder. They are
    /// kept like discarded ones. Never a folder.
    pub async fn put_away(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> (Result<(), GitError>, Option<Discarded>) {
        let status = match self.status(cancel).await {
            Ok(status) => status,
            Err(e) => return (Err(e), None),
        };
        let is_new = |path: &RepoPath| {
            status
                .iter()
                .any(|c| c.path == *path && c.unstaged == Some(ChangeKind::Untracked))
                && fs::symlink_metadata(self.root().join(path.as_str())).is_ok_and(|m| m.is_file())
        };
        if let Some(other) = paths.iter().find(|p| !is_new(p)) {
            let why = format!("`{}` is not a new file", other.as_str());
            return (Err(GitError::InvalidInput(why)), None);
        }
        let files: Vec<PathBuf> = paths.iter().map(|p| self.root().join(p.as_str())).collect();
        let remove = async move {
            // Goes on after one that cannot be removed, as git does.
            let failures = blocking("the new files could not be removed", move || {
                Ok(files
                    .iter()
                    .filter_map(|f| {
                        let name = f.file_name().unwrap_or_default().to_string_lossy();
                        let e = fs::remove_file(f).err()?;
                        Some((name.into_owned(), e.to_string()))
                    })
                    .collect::<Vec<_>>())
            })
            .await?;
            let Some((_, why)) = failures.first() else {
                return Ok(());
            };
            let names: Vec<&str> = failures.iter().map(|(name, _)| name.as_str()).collect();
            Err(GitError::specific(
                GitErrorKind::FilesInUse,
                format!(
                    "could not remove {}, probably open in another program ({why})",
                    name_files(&names)
                ),
            ))
        };
        self.keeping(paths, remove).await
    }

    /// Every discard that can still be taken back, the latest first.
    pub async fn kept(&self) -> Result<Vec<Kept>, GitError> {
        let all = self.git_dir().join(FOLDER);
        blocking("the discarded files could not be listed", move || {
            list_kept(&all)
        })
        .await
    }

    /// Brings back what a discard threw away. Returns the files that somebody
    /// changed since: those are left as they are, and stay kept.
    pub async fn undo_discard(&self, id: &str) -> Result<Vec<RepoPath>, GitError> {
        self.bring_back(id, false).await
    }

    /// [`GitCli::undo_discard`] also in place of newer versions. Those are kept
    /// in turn, and the second value says where, also when some files could not
    /// be brought back.
    pub async fn undo_discard_over(&self, id: &str) -> (Result<(), GitError>, Option<Discarded>) {
        let entries = match self.entries_of(id).await {
            Ok(entries) => entries,
            Err(e) => return (Err(e), None),
        };
        let paths: Vec<RepoPath> = entries.into_iter().map(|e| e.path).collect();
        let work = async { self.bring_back(id, true).await.map(|_| ()) };
        self.keeping(&paths, work).await
    }

    async fn entries_of(&self, id: &str) -> Result<Vec<Entry>, GitError> {
        const GONE: &str = "these files are not kept any more";
        if !is_id(id) {
            return Err(GitError::InvalidInput(format!("no discard `{id}`")));
        }
        let folder = self.git_dir().join(FOLDER).join(id);
        blocking("the discarded files could not be brought back", move || {
            read_list(&folder).ok_or_else(|| io::Error::new(ErrorKind::NotFound, GONE))
        })
        .await
    }

    pub(crate) async fn bring_back(&self, id: &str, over: bool) -> Result<Vec<RepoPath>, GitError> {
        let entries = self.entries_of(id).await?;
        let folder = self.git_dir().join(FOLDER).join(id);
        let root = self.root().to_owned();
        let not_back = blocking("the discarded files could not be brought back", move || {
            bring_back(&root, &folder, entries, over)
        })
        .await?;
        if let Some((_, why)) = not_back.failed.first() {
            let names: Vec<&str> = not_back.failed.iter().map(|(p, _)| p.as_str()).collect();
            return Err(GitError::specific(
                GitErrorKind::FilesInUse,
                format!(
                    "could not bring back {}, probably open in another program ({why})",
                    name_files(&names)
                ),
            ));
        }
        Ok(not_back.changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> RepoPath {
        RepoPath::parse(text).unwrap()
    }

    #[test]
    fn a_list_is_read_as_it_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let entries = vec![
            Entry {
                path: path("Content/مستوى 1/a b.uasset"),
                kept: Some("0".into()),
                left: Some((7, 1_798_000_000_123_456_789)),
            },
            Entry {
                path: path("gone"),
                kept: None,
                left: None,
            },
        ];
        write_list(dir.path(), &entries).unwrap();
        assert_eq!(read_list(dir.path()), Some(entries));
        // A name that leads elsewhere, and half a list.
        for bad in [
            format!("{HEADER}\0../x - a\0"),
            format!("{HEADER}\00 - a"),
            "another 1\0".to_owned(),
        ] {
            fs::write(dir.path().join(LIST), bad).unwrap();
            assert_eq!(read_list(dir.path()), None);
        }
    }

    #[test]
    fn old_and_large_discards_go_but_never_the_latest() {
        let dir = tempfile::tempdir().unwrap();
        let day = 24 * 60 * 60 * 1000_u64;
        let now = 100 * day;
        let make = |time: u64, bytes: usize| {
            let folder = dir.path().join(time.to_string());
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("0"), vec![0; bytes]).unwrap();
        };
        make(now, 500);
        make(now - day, 60);
        make(now - 2 * day, 30);
        make(now - 3 * day, 30);
        make(now - 15 * day, 0);
        fs::create_dir(dir.path().join("not ours")).unwrap();
        prune(
            dir.path(),
            &now.to_string(),
            Duration::from_millis(now),
            100,
        );
        // Of the same action as the latest, whatever its size.
        make(now - 1000, 500);
        prune(
            dir.path(),
            &now.to_string(),
            Duration::from_millis(now),
            100,
        );
        let mut left: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        let mut wanted = vec![
            now.to_string(),
            (now - 1000).to_string(),
            "not ours".to_owned(),
        ];
        wanted.sort();
        assert_eq!(left, wanted);
    }
}
