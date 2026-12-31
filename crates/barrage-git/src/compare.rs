//! The two versions of one file that a comparison shows, and what is really in
//! them: for an asset in Git LFS that is the asset, never its pointer.

use std::path::Path;

use barrage_core::{ChangeKind, RepoPath};
use barrage_process::{CommandSpec, ProcessError, run};
use tokio_util::sync::CancellationToken;

use crate::{
    GitCli, GitError, GitErrorKind,
    cli::{QUIET_FETCH, refuse_conflicts, size_in_pointer},
    lfs::is_not_on_the_server,
    picture::id_in_pointer,
};

/// Where the file was chosen, which decides what it is compared with.
#[derive(Debug, Clone)]
pub enum CompareTarget {
    /// The staged version, or the last commit, with the file in the folder.
    Unstaged(RepoPath),
    /// The last commit with the staged version.
    Staged(RepoPath),
    /// The commit before with this one.
    Commit { id: String, path: RepoPath },
}

impl CompareTarget {
    /// Its name now, also when it had another one before.
    pub fn path(&self) -> &RepoPath {
        let (Self::Unstaged(path) | Self::Staged(path) | Self::Commit { path, .. }) = self;
        path
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// Id of the object in git.
    Blob(String),
    /// The file in the folder.
    Disk,
}

/// One side of a comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compared {
    pub content: Content,
    /// The old name on the side before a rename.
    pub path: RepoPath,
    /// `staged` or the short id of the commit; none for the file in the folder.
    pub label: Option<String>,
}

/// An object without a byte in it.
const EMPTY: &str = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";
const STAGED: &str = "staged";
/// As the window and `barrage log` shorten a commit id.
const SHORT_ID: usize = 7;
/// git-lfs itself reads no larger pointer.
const LARGEST_POINTER: u64 = 1024;

/// `<mode> [<type>] <id>…<tab><path>`: the id, if it is a file with something in it.
fn file_in(entry: &str, path: &RepoPath) -> Option<String> {
    let (about, name) = entry.split_once('\t')?;
    let mut parts = about.split(' ');
    let mode = parts.next()?;
    let id = parts.find(|part| *part != "blob")?;
    let is_file = matches!(mode, "100644" | "100755");
    (is_file && name == path.as_str() && id != EMPTY).then(|| id.to_owned())
}

fn short(id: &str) -> String {
    id.chars().take(SHORT_ID).collect()
}

fn not_written(why: impl std::fmt::Display) -> GitError {
    GitError::specific(
        GitErrorKind::TempWrite,
        format!("the copy for the comparison could not be written: {why}"),
    )
}

fn says_disk_is_full(stderr: &str) -> bool {
    let text = stderr.to_ascii_lowercase();
    ["not enough space", "no space left"]
        .iter()
        .any(|words| text.contains(words))
}

/// The file could not be made; everything else keeps its reason.
fn of_the_file(e: ProcessError) -> GitError {
    match e {
        ProcessError::Io { .. } => not_written(e),
        e => e.into(),
    }
}

impl GitCli {
    /// The versions before and after. `None` if there is only one, one of them
    /// is empty, or it is no file. Reads only this computer.
    pub async fn compare_versions(
        &self,
        target: &CompareTarget,
        cancel: &CancellationToken,
    ) -> Result<Option<(Compared, Compared)>, GitError> {
        match target {
            CompareTarget::Unstaged(path) => self.folder_versions(path, cancel).await,
            CompareTarget::Staged(path) => self.staged_versions(path, cancel).await,
            CompareTarget::Commit { id, path } => self.commit_versions(id, path, cancel).await,
        }
    }

    async fn folder_versions(
        &self,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<Option<(Compared, Compared)>, GitError> {
        self.refuse_conflict_in(path, cancel).await?;
        let Some(staged) = self.file_in_index(path, cancel).await? else {
            return Ok(None);
        };
        let has_file = tokio::fs::symlink_metadata(self.root().join(path.as_str()))
            .await
            .is_ok_and(|m| m.is_file() && m.len() > 0);
        if !has_file {
            return Ok(None);
        }
        let mut label = STAGED.to_owned();
        if let Some(head) = crate::head_oid(self.root())?
            && self.file_in_commit(&head, path, cancel).await?.as_ref() == Some(&staged)
        {
            label = short(&head);
        }
        let before = Compared {
            content: Content::Blob(staged),
            path: path.clone(),
            label: Some(label),
        };
        let after = Compared {
            content: Content::Disk,
            path: path.clone(),
            label: None,
        };
        Ok(Some((before, after)))
    }

    async fn staged_versions(
        &self,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<Option<(Compared, Compared)>, GitError> {
        self.refuse_conflict_in(path, cancel).await?;
        let Some(head) = crate::head_oid(self.root())? else {
            return Ok(None);
        };
        let changes = self.status(cancel).await?;
        let from = changes
            .into_iter()
            .find(|c| c.path.as_str() == path.as_str())
            .and_then(|c| match c.staged {
                Some(ChangeKind::Renamed { from } | ChangeKind::Copied { from }) => Some(from),
                _ => None,
            });
        let old = from.unwrap_or_else(|| path.clone());
        let before = self.file_in_commit(&head, &old, cancel).await?;
        let after = self.file_in_index(path, cancel).await?;
        // Nothing staged: the two would be one version, shown twice.
        if old.as_str() == path.as_str() && before == after {
            return Ok(None);
        }
        Ok(before.zip(after).map(|(before, after)| {
            (
                Compared {
                    content: Content::Blob(before),
                    path: old,
                    label: Some(short(&head)),
                },
                Compared {
                    content: Content::Blob(after),
                    path: path.clone(),
                    label: Some(STAGED.to_owned()),
                },
            )
        }))
    }

    async fn commit_versions(
        &self,
        id: &str,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<Option<(Compared, Compared)>, GitError> {
        // It also refuses what is no whole id.
        let changed = self.commit_files(id, cancel).await?;
        let Some(parent) = self.first_parent(id, cancel).await? else {
            return Ok(None);
        };
        let from = changed
            .files
            .into_iter()
            .find(|f| f.path == path.as_str())
            .and_then(|f| f.renamed_from);
        let old = match from {
            Some(from) => RepoPath::parse(&from)
                .map_err(|e| GitError::Parse(format!("unexpected path `{from}`: {e}")))?,
            None => path.clone(),
        };
        let before = self.file_in_commit(&parent, &old, cancel).await?;
        let after = self.file_in_commit(id, path, cancel).await?;
        Ok(before.zip(after).map(|(before, after)| {
            (
                Compared {
                    content: Content::Blob(before),
                    path: old,
                    label: Some(short(&parent)),
                },
                Compared {
                    content: Content::Blob(after),
                    path: path.clone(),
                    label: Some(short(id)),
                },
            )
        }))
    }

    async fn refuse_conflict_in(
        &self,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let changes = self.status(cancel).await?;
        refuse_conflicts(
            changes.iter().filter(|c| c.path == *path),
            "a file with a conflict is solved first",
        )
    }

    async fn file_in_index(
        &self,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitError> {
        let spec = self
            .command()
            .args(["--no-optional-locks", "--literal-pathspecs"])
            .args(["ls-files", "--stage", "-z", "--", path.as_str()]);
        self.one_file(spec, "git ls-files", path, cancel).await
    }

    async fn file_in_commit(
        &self,
        commit: &str,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitError> {
        let spec = self
            .command()
            .args(["--no-optional-locks", "--literal-pathspecs"])
            .args(["ls-tree", "-z", "--full-tree", commit, "--", path.as_str()]);
        self.one_file(spec, "git ls-tree", path, cancel).await
    }

    async fn one_file(
        &self,
        spec: CommandSpec,
        what: &str,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitError> {
        let out = self.run_ok(spec, what, cancel).await?;
        let listed = String::from_utf8_lossy(&out.stdout);
        Ok(listed.split('\0').find_map(|entry| file_in(entry, path)))
    }

    /// The pointer, if that is all git or the folder has of this version.
    async fn pointer_of(
        &self,
        version: &Compared,
        cancel: &CancellationToken,
    ) -> Result<Option<Vec<u8>>, GitError> {
        let text = match &version.content {
            Content::Blob(id) => {
                let size = self.object_size(id, cancel).await?;
                if size.is_none_or(|size| size > LARGEST_POINTER) {
                    return Ok(None);
                }
                let spec = self.command().args(["cat-file", "blob", id]);
                self.run_ok(spec, "git cat-file", cancel).await?.stdout
            }
            Content::Disk => {
                let file = self.root().join(version.path.as_str());
                match tokio::fs::metadata(&file).await {
                    Ok(meta) if meta.len() <= LARGEST_POINTER => {
                        tokio::fs::read(&file).await.map_err(not_written)?
                    }
                    _ => return Ok(None),
                }
            }
        };
        let is_pointer = size_in_pointer(&text).is_some() && id_in_pointer(&text).is_some();
        Ok(is_pointer.then_some(text))
    }

    /// How much [`Self::write_contents`] has to download for this version;
    /// `None` if everything is here.
    pub async fn missing_bytes(
        &self,
        version: &Compared,
        cancel: &CancellationToken,
    ) -> Result<Option<u64>, GitError> {
        let Some(pointer) = self.pointer_of(version, cancel).await? else {
            return Ok(None);
        };
        let (Some(size), Some(id)) = (size_in_pointer(&pointer), id_in_pointer(&pointer)) else {
            return Ok(None);
        };
        let objects = self.lfs_folder(cancel).await?.join("objects");
        let file = objects.join(&id[..2]).join(&id[2..4]).join(id);
        let is_here = tokio::fs::try_exists(&file).await.unwrap_or(false);
        Ok((!is_here).then_some(size))
    }

    /// Writes what this version really holds to the new file `to`. An asset
    /// that is not here is downloaded; nothing in the folder changes. After a
    /// failure `to` is not there.
    pub async fn write_contents(
        &self,
        version: &Compared,
        to: &Path,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        // One that is there already is not ours, and stays.
        if tokio::fs::symlink_metadata(to).await.is_ok() {
            return Err(not_written("there is a file of this name already"));
        }
        let written = self.write_new(version, to, cancel).await;
        if written.is_err() {
            let _ = tokio::fs::remove_file(to).await;
        }
        written
    }

    async fn write_new(
        &self,
        version: &Compared,
        to: &Path,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if let Some(pointer) = self.pointer_of(version, cancel).await? {
            return self
                .write_from_lfs(pointer, version.path.as_str(), to, cancel)
                .await;
        }
        let Content::Blob(id) = &version.content else {
            let (from, to) = (self.root().join(version.path.as_str()), to.to_owned());
            // Not `fs::copy`: it takes read-only along, and Windows does not
            // delete such a copy.
            return tokio::task::spawn_blocking(move || {
                let mut from = std::fs::File::open(from)?;
                let mut to = std::fs::File::create_new(to)?;
                std::io::copy(&mut from, &mut to).map(drop)
            })
            .await
            .map_err(not_written)?
            .map_err(not_written);
        };
        let spec = self
            .command()
            .args(["cat-file", "blob", id])
            .stdout_file(to)
            .timeout(self.work_limit);
        let out = run(spec, cancel).await.map_err(of_the_file)?;
        if out.code != 0 && says_disk_is_full(&out.stderr) {
            return Err(not_written(out.stderr.trim()));
        }
        out.ensure_success("git cat-file")?;
        Ok(())
    }

    /// Turns a pointer into what it stands for, and downloads that if need be.
    pub(crate) async fn smudge(
        &self,
        pointer: Vec<u8>,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<CommandSpec, GitError> {
        // With one of these settings git-lfs answers with the pointer, and says
        // that all went well.
        Ok(self
            .network_command(QUIET_FETCH, cancel)
            .await?
            .args(["-c", "lfs.fetchinclude=", "-c", "lfs.fetchexclude="])
            .args(["-c", "lfs.skipdownloaderrors=false"])
            .args(["lfs", "smudge", "--", path])
            .env("GIT_LFS_SKIP_SMUDGE", "0")
            .stdin(pointer)
            .timeout(self.work_limit))
    }

    async fn write_from_lfs(
        &self,
        pointer: Vec<u8>,
        path: &str,
        to: &Path,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let size = size_in_pointer(&pointer);
        let mut spec = self
            .smudge(pointer.clone(), path, cancel)
            .await?
            .stdout_file(to);
        // It changes nothing in the repository, and the one who watches over a
        // command needs its output.
        spec.stop_with_parent = false;
        let out = run(spec, cancel).await.map_err(of_the_file)?;
        if is_not_on_the_server(&out.stderr) {
            return Err(GitError::specific(
                GitErrorKind::LfsNotOnServer,
                "this version of the asset is not on the server of Git LFS",
            ));
        }
        if says_disk_is_full(&out.stderr) {
            return Err(not_written(out.stderr.trim()));
        }
        let said = out.stderr.trim().to_owned();
        if let Err(e) = out.ensure_success("git lfs fetch") {
            let e = GitError::from(e);
            return Err(match e.kind() {
                GitErrorKind::Process => GitError::specific(
                    GitErrorKind::LfsDownload,
                    format!("this version of the asset could not be downloaded: {said}"),
                ),
                _ => e,
            });
        }
        let written = tokio::fs::metadata(to).await.map_err(not_written)?.len();
        let is_whole = size == Some(written)
            && (written != pointer.len() as u64
                || tokio::fs::read(to).await.map_err(not_written)? != pointer);
        if is_whole {
            return Ok(());
        }
        Err(GitError::specific(
            GitErrorKind::LfsDownload,
            "Git LFS did not bring this version of the asset, only its pointer",
        ))
    }
}
