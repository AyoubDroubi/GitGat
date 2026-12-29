//! A new folder with what a server has.

use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

use barrage_process::{CommandSpec, OnProgress, run};
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError, cli::QUIET_FETCH, secrets::begins_like_a_token};

/// What to clone, and where to.
#[derive(Debug, Clone)]
pub struct NewClone {
    pub address: String,
    /// Must not be there yet, and its parent must.
    pub folder: PathBuf,
    /// Extra environment, as for [`GitCli::with_env`].
    pub env: Vec<(OsString, OsString)>,
    pub on_progress: OnProgress,
}

/// What a clone that is there lacks.
#[derive(Debug, Default)]
pub struct Lacks {
    /// Files of LFS that the server does not have either.
    pub files: Vec<String>,
    /// Why the files of LFS did not all arrive. They can be asked for again.
    pub failed: Option<GitError>,
}

/// The folder that this clone made. It goes again unless the clone is whole.
struct Made(Option<PathBuf>);

impl Made {
    /// Deletes the folder. Its own files are all from the server.
    fn take_away(&mut self) -> io::Result<()> {
        let Some(folder) = self.0.take() else {
            return Ok(());
        };
        // A program that git started may close its files a moment later.
        for _ in 0..20 {
            match fs::remove_dir_all(&folder) {
                Ok(()) => return Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
            }
        }
        fs::remove_dir_all(&folder)
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        let _ = self.take_away();
    }
}

fn refused(why: impl Into<String>) -> GitError {
    GitError::InvalidInput(why.into())
}

/// Whether `address` holds a password or a token. git would write it into the
/// folder as plain text. A token in place of the name is known by its first
/// letters only: without them it looks like any name, which has to stay allowed.
fn holds_secret(address: &str) -> bool {
    address
        .split_once("://")
        .and_then(|(_, rest)| rest.split('/').next())
        .and_then(|host| host.rsplit_once('@'))
        .is_some_and(|(user, _)| user.contains(':') || begins_like_a_token(user))
}

impl NewClone {
    /// Clones. When it fails or is cancelled the folder is gone again, and
    /// nothing else was touched. Only files of LFS that did not arrive do not
    /// undo it: a large project is not thrown away for one of them.
    pub async fn run(self, cancel: &CancellationToken) -> Result<Lacks, GitError> {
        let address = self.address.trim();
        if address.is_empty() || address.contains(char::is_control) {
            return Err(refused("the address is empty or not one line"));
        }
        barrage_process::mask_address(address);
        if holds_secret(address) {
            return Err(refused(
                "the address holds a password or a token, and git would keep it in the folder as plain text. Leave it out: git asks for it",
            ));
        }
        let parent = match (self.folder.is_absolute(), self.folder.parent()) {
            (true, Some(parent)) if parent.is_dir() => parent.to_owned(),
            (true, Some(parent)) => {
                return Err(refused(format!(
                    "there is no folder `{}`",
                    parent.display()
                )));
            }
            _ => return Err(refused("the folder needs its whole path")),
        };
        match fs::create_dir(&self.folder) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return Err(refused(format!(
                    "`{}` is there already. A clone needs a folder that is not",
                    self.folder.display()
                )));
            }
            Err(e) => {
                return Err(refused(format!("the folder cannot be made: {e}")));
            }
        }
        let mut made = Made(Some(self.folder.clone()));
        let result = self.fill(address, &parent, cancel).await;
        if result.is_ok() {
            made.0 = None;
            return result;
        }
        let gone = tokio::task::spawn_blocking(move || made.take_away()).await;
        match gone {
            Ok(Err(e)) => Err(refused(format!(
                "{} What arrived could not be deleted, {e}: `{}`",
                result.unwrap_err(),
                self.folder.display()
            ))),
            _ => result,
        }
    }

    async fn fill(
        &self,
        address: &str,
        parent: &Path,
        cancel: &CancellationToken,
    ) -> Result<Lacks, GitError> {
        let mut outside = GitCli::outside(parent, cancel).await?;
        for (key, value) in &self.env {
            outside = outside.with_env(key, value);
        }
        let outside = outside
            .with_progress(self.on_progress.clone())
            .without_ssh_prompts(cancel)
            .await?;
        // The files of LFS come afterwards: one that the server lacks would
        // end the whole clone here.
        let spec: CommandSpec = outside
            .network_command(QUIET_FETCH, cancel)
            .await?
            .args(["clone", "--progress", "--origin", "origin"])
            // Which files are read-only is up to Barrage.
            .args(["--config", "lfs.setlockablereadonly=false", "--"])
            .arg(address)
            .arg(&self.folder)
            .env("GIT_LFS_SKIP_SMUDGE", "1")
            .may_sign_in()
            .timeout(outside.work_limit);
        run(spec, cancel).await?.ensure_success("git clone")?;

        let mut git = GitCli::open(&self.folder, cancel).await?;
        for (key, value) in &self.env {
            git = git.with_env(key, value);
        }
        let git = git
            .with_progress(self.on_progress.clone())
            .without_ssh_prompts(cancel)
            .await?;
        match git.download_missing(cancel).await {
            Ok(files) => Ok(Lacks {
                files,
                failed: None,
            }),
            Err(e) if cancel.is_cancelled() => Err(e),
            Err(e) => Ok(Lacks {
                files: Vec::new(),
                failed: Some(e),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_in_an_address_is_no_password() {
        for fine in [
            "https://team@dev.azure.com/team/Game/_git/Game",
            "https://example.invalid:8443/game.git",
            "ssh://git@example.invalid:22/game.git",
            "git@example.invalid:team/game.git",
            "https://example.invalid/a:b@c/game.git",
            "D:\\Servers\\game.git",
        ] {
            assert!(!has_password(fine), "{fine}");
        }
        assert!(has_password("https://me:word@example.invalid/game.git"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_or_a_token_in_the_address_is_seen() {
        for bad in [
            "https://me:word@example.invalid/a.git",
            "https://ghp_abc123@github.com/team/game.git",
            "https://github_pat_abc@github.com/team/game.git",
            "https://glpat-abc@gitlab.com/team/game.git",
        ] {
            assert!(holds_secret(bad), "{bad}");
        }
        for fine in [
            "https://github.com/team/ghp_tools.git",
            "https://team@dev.azure.com/team/Game/_git/Game",
            "ssh://git@github.com/team/game.git",
            "git@github.com:team/game.git",
        ] {
            assert!(!holds_secret(fine), "{fine}");
        }
    }
}
