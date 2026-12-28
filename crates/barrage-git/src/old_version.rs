//! One file as an earlier commit had it, put in the folder.

use std::path::{Path, PathBuf};

use barrage_core::RepoPath;
use tokio_util::sync::CancellationToken;

use crate::{Discarded, GitCli, GitError, GitErrorKind, discarded::move_back};

/// The version is made here first, whole. The index of the repository has no
/// part in it.
const FOLDER: &str = "barrage-old-version";

fn failed(why: impl std::fmt::Display) -> GitError {
    GitError::specific(
        GitErrorKind::FilesInUse,
        format!("the file could not be replaced, probably open in another program ({why})"),
    )
}

/// A pointer is what stays of an asset when Git LFS does not do its part.
fn is_pointer(file: &Path) -> bool {
    std::fs::metadata(file).is_ok_and(|m| m.len() < 1024)
        && std::fs::read(file).is_ok_and(|b| b.starts_with(b"version https://git-lfs"))
}

impl GitCli {
    /// Puts `path` in the folder as commit `id` had it, there under the name
    /// `then`. What is staged stays; what the file held is kept. While the old
    /// version is on its way, also from the server of LFS, the file is whole.
    pub async fn put_old_version(
        &self,
        path: &RepoPath,
        id: &str,
        then: &RepoPath,
        cancel: &CancellationToken,
    ) -> (Result<(), GitError>, Option<Discarded>) {
        let folder = self.git_dir().join(FOLDER);
        let _ = tokio::fs::remove_dir_all(&folder).await;
        let made = self.make_old_version(&folder, path, id, then, cancel).await;
        let result = match made {
            Ok(from) => {
                let to = self.root().join(path.as_str());
                let put = async move {
                    tokio::task::spawn_blocking(move || move_back(&from, &to))
                        .await
                        .map_err(failed)?
                        .map_err(failed)
                };
                self.keeping(std::slice::from_ref(path), put).await
            }
            Err(e) => (Err(e), None),
        };
        let _ = tokio::fs::remove_dir_all(&folder).await;
        result
    }

    async fn make_old_version(
        &self,
        folder: &Path,
        path: &RepoPath,
        id: &str,
        then: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<PathBuf, GitError> {
        let changes = self.status(cancel).await?;
        crate::cli::refuse_conflicts(
            changes.iter().filter(|c| c.path == *path),
            "a file with a conflict is solved first",
        )?;
        if self.place_is_taken(path) {
            return Err(GitError::InvalidInput(format!(
                "something else stands where `{path}` was"
            )));
        }
        let commit = self
            .commit_of(id, cancel)
            .await?
            .ok_or_else(|| GitError::InvalidInput("there is no such commit".to_owned()))?;
        let spec = self
            .command()
            .args(["--literal-pathspecs", "ls-tree", "-z", "--full-tree"])
            .args([&commit, "--", then.as_str()]);
        let listed = self.run_ok(spec, "git ls-tree", cancel).await?;
        let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
        let blob = listed.split_once('\t').and_then(|(entry, _)| {
            let mut parts = entry.split(' ');
            let mode = parts.next()?;
            (parts.next()? == "blob").then_some((mode, parts.next()?))
        });
        let Some((mode, blob)) = blob else {
            return Err(GitError::InvalidInput(format!(
                "that commit has no file `{then}`"
            )));
        };

        tokio::fs::create_dir_all(folder)
            .await
            .map_err(|e| GitError::Parse(format!("no place for the old version: {e}")))?;
        let command = || {
            self.writing_command()
                .env("GIT_INDEX_FILE", folder.join("index"))
        };
        let add = command()
            .args(["update-index", "-z", "--index-info"])
            .stdin(format!("{mode} {blob}\t{path}\0").into_bytes());
        self.run_ok(add, "git update-index", cancel).await?;
        let out = folder.join("file");
        // With the name of today, so that the rules of today hold for it.
        let write = command()
            .args(["checkout-index", "-f"])
            .arg(format!("--prefix={}/", out.display()).replace('\\', "/"))
            .args(["--", path.as_str()]);
        self.run_ok(write, "git checkout-index", cancel).await?;
        let file = out.join(path.as_str());
        if is_pointer(&file) {
            return Err(GitError::specific(
                GitErrorKind::LfsNotSetUp,
                "Git LFS did not bring the asset, only its pointer",
            ));
        }
        Ok(file)
    }
}
