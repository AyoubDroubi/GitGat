//! What helps while a commit is written: who commits, the last messages and the
//! template of the repository.

use std::path::PathBuf;

use barrage_process::run;
use gix::revision::walk::Sorting;
use tokio_util::sync::CancellationToken;

use crate::{
    GitCli, GitError,
    history::{gix_err, open},
};

/// Whom git names in a commit. `None` where the person has to say it first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub name: Option<String>,
    pub email: Option<String>,
}

/// Commits looked at to find somebody's last messages.
const LOOK_BACK: usize = 500;

impl GitCli {
    async fn setting(
        &self,
        args: &[&str],
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitError> {
        let out = run(self.command().arg("config").args(args), cancel).await?;
        // The key is not set. Anything else is a config that git cannot read.
        if out.code == 1 {
            return Ok(None);
        }
        let out = out.ensure_success("git config")?;
        let value = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        Ok((!value.is_empty()).then_some(value))
    }

    pub async fn identity(&self, cancel: &CancellationToken) -> Result<Identity, GitError> {
        Ok(Identity {
            name: self.setting(&["--get", "user.name"], cancel).await?,
            email: self.setting(&["--get", "user.email"], cancel).await?,
        })
    }

    /// Writes both into the config of this repository.
    pub async fn set_identity(
        &self,
        name: &str,
        email: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let (name, email) = (name.trim(), email.trim());
        let is_plain = |text: &str| {
            !text.is_empty()
                && !text
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '<' | '>'))
        };
        if !is_plain(name) {
            return Err(GitError::InvalidInput("write a name".to_owned()));
        }
        if !is_plain(email) || !email.contains('@') || email.contains(char::is_whitespace) {
            return Err(GitError::InvalidInput("write an e-mail address".to_owned()));
        }
        for (key, value) in [("user.name", name), ("user.email", email)] {
            let spec = self
                .writing_command()
                .args(["config", "--local", key, value]);
            self.run_ok(spec, "git config", cancel).await?;
        }
        Ok(())
    }

    /// The last `count` different messages that this person wrote on the
    /// checked-out branch, the latest first.
    pub async fn last_messages(
        &self,
        count: usize,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        let Some(email) = self.identity(cancel).await?.email else {
            return Ok(Vec::new());
        };
        let Some(head) = self.commit_of("HEAD", cancel).await? else {
            return Ok(Vec::new());
        };
        let root = self.root().to_owned();
        let read = move || -> Result<Vec<String>, GitError> {
            let repo = open(&root)?;
            let tip = gix::ObjectId::from_hex(head.as_bytes()).map_err(gix_err)?;
            let walk = repo
                .rev_walk([tip])
                .sorting(Sorting::TopoOrder)
                .all()
                .map_err(gix_err)?;
            let mut messages: Vec<String> = Vec::new();
            for info in walk.take(LOOK_BACK) {
                if messages.len() == count {
                    break;
                }
                let commit = info.map_err(gix_err)?.object().map_err(gix_err)?;
                // git wrote the message of a merge.
                if commit.parent_ids().count() > 1 {
                    continue;
                }
                let author = commit.author().map_err(gix_err)?;
                if !author.email.to_string().eq_ignore_ascii_case(&email) {
                    continue;
                }
                let message = String::from_utf8_lossy(commit.message_raw_sloppy())
                    .replace("\r\n", "\n")
                    .trim()
                    .to_owned();
                if !message.is_empty() && !messages.contains(&message) {
                    messages.push(message);
                }
            }
            Ok(messages)
        };
        tokio::task::spawn_blocking(read)
            .await
            .map_err(|e| GitError::Parse(format!("reading the messages failed: {e}")))?
    }

    /// The text of `commit.template` without its comment lines.
    pub async fn commit_template(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitError> {
        let path = self
            .setting(&["--path", "--get", "commit.template"], cancel)
            .await?;
        let Some(path) = path.map(PathBuf::from) else {
            return Ok(None);
        };
        let Ok(text) = std::fs::read(self.root().join(path)) else {
            return Ok(None);
        };
        let text = String::from_utf8_lossy(&text);
        let lines: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();
        let text = lines.join("\n").trim().to_owned();
        Ok((!text.is_empty()).then_some(text))
    }
}
