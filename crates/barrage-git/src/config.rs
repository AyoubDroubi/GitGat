//! Repository defaults: default-branch lookup and large-repo settings.

use barrage_process::run;
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError};

const NO_DEFAULT_HINT: &str = "git remote set-head origin --auto";

/// Local-config only; never touches global or system config.
const LARGE_REPO_SETTINGS: [(&str, &str); 4] = [
    ("feature.manyFiles", "true"),
    ("core.fsmonitor", "true"),
    ("core.untrackedCache", "true"),
    ("index.version", "4"),
];

impl GitCli {
    /// The remote default branch as a remote-tracking name, e.g. `origin/main`.
    pub async fn default_branch(&self, cancel: &CancellationToken) -> Result<String, GitError> {
        let out = run(
            self.command()
                .args(["symbolic-ref", "refs/remotes/origin/HEAD"]),
            cancel,
        )
        .await?;
        // Not `--short`: with a local branch named `origin/main` it prints
        // the ambiguous `remotes/origin/main`.
        let full = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        match full.strip_prefix("refs/remotes/") {
            Some(name) if out.code == 0 && !name.is_empty() => Ok(name.to_owned()),
            _ => Err(GitError::NoDefaultBranch {
                hint: NO_DEFAULT_HINT,
            }),
        }
    }

    /// Enables the settings that keep status/checkout fast in very large
    /// repositories, in this repository's local config only. Note
    /// `core.fsmonitor=true` starts a daemon on the next status.
    pub async fn apply_large_repo_settings(
        &self,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        for (key, value) in LARGE_REPO_SETTINGS {
            self.run_ok(
                self.command().args(["config", "--local", key, value]),
                "git config",
                cancel,
            )
            .await?;
        }
        Ok(())
    }
}
