//! Repository defaults: default-branch lookup and large-repo settings.

use barrage_process::run;
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError};

const NO_DEFAULT_HINT: &str = "git remote set-head origin --auto";

/// The only local-config settings Barrage Gate ever writes. A closed set, so
/// no caller can write an arbitrary key (e.g. `core.hooksPath` or
/// `core.sshCommand`) through this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalSetting {
    /// `lfs.setlockablereadonly`. Barrage Gate sets it to `false` and applies
    /// read-only flags itself from the default-branch tree.
    LfsLockableReadOnly(bool),
    /// `feature.manyFiles=true`.
    ManyFiles,
    /// `core.fsmonitor=true` (starts a daemon on the next status).
    Fsmonitor,
    /// `core.untrackedCache=true`.
    UntrackedCache,
    /// `index.version=4`.
    IndexVersion4,
}

impl LocalSetting {
    fn key_value(self) -> (&'static str, &'static str) {
        match self {
            LocalSetting::LfsLockableReadOnly(on) => {
                ("lfs.setlockablereadonly", if on { "true" } else { "false" })
            }
            LocalSetting::ManyFiles => ("feature.manyFiles", "true"),
            LocalSetting::Fsmonitor => ("core.fsmonitor", "true"),
            LocalSetting::UntrackedCache => ("core.untrackedCache", "true"),
            LocalSetting::IndexVersion4 => ("index.version", "4"),
        }
    }
}

/// Local-config only; never touches global or system config.
const LARGE_REPO_SETTINGS: [LocalSetting; 4] = [
    LocalSetting::ManyFiles,
    LocalSetting::Fsmonitor,
    LocalSetting::UntrackedCache,
    LocalSetting::IndexVersion4,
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

    /// URL of the `origin` remote, `None` when the repository has no `origin`.
    /// May contain userinfo; callers display it through a redacting formatter.
    pub async fn origin_url(&self, cancel: &CancellationToken) -> Result<Option<String>, GitError> {
        let out = run(self.command().args(["remote", "get-url", "origin"]), cancel).await?;
        if out.code != 0 {
            return Ok(None);
        }
        let url = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        Ok((!url.is_empty()).then_some(url))
    }

    /// Which of the top-level directories `names` are ignored by `.gitignore`
    /// (`git check-ignore`; tracked paths never count). Returns the ignored
    /// names without a trailing slash. Read-only.
    pub async fn ignored_dirs(
        &self,
        names: &[String],
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let mut stdin = Vec::new();
        for name in names {
            // `check-ignore` cannot take `--literal-pathspecs`; a leading `:`
            // would start pathspec magic, so such names are anchored with `./`.
            if name.starts_with(':') {
                stdin.extend_from_slice(b"./");
            }
            stdin.extend_from_slice(name.as_bytes());
            stdin.push(b'/');
            stdin.push(0);
        }
        let out = run(
            self.command()
                .args(["--no-optional-locks", "check-ignore", "--stdin", "-z"])
                .stdin(stdin),
            cancel,
        )
        .await?;
        // Exit 1 means "none of them is ignored".
        if out.code != 0 && out.code != 1 {
            return Err(out.ensure_success("git check-ignore").unwrap_err().into());
        }
        Ok(out
            .stdout
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| {
                let s = String::from_utf8_lossy(s);
                let s = s.trim_end_matches('/');
                s.strip_prefix("./").unwrap_or(s).to_owned()
            })
            .collect())
    }

    /// Writes one of the known settings to this repository's local config
    /// only (`git config --local`).
    pub async fn set_local_config(
        &self,
        setting: LocalSetting,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let (key, value) = setting.key_value();
        self.run_ok(
            self.command().args(["config", "--local", "--", key, value]),
            "git config",
            cancel,
        )
        .await?;
        Ok(())
    }

    /// Enables the settings that keep status/checkout fast in very large
    /// repositories, in this repository's local config only. Note
    /// `core.fsmonitor=true` starts a daemon on the next status.
    pub async fn apply_large_repo_settings(
        &self,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        for setting in LARGE_REPO_SETTINGS {
            self.set_local_config(setting, cancel).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_map_to_fixed_keys() {
        assert_eq!(
            LocalSetting::LfsLockableReadOnly(false).key_value(),
            ("lfs.setlockablereadonly", "false")
        );
        assert_eq!(
            LocalSetting::LfsLockableReadOnly(true).key_value(),
            ("lfs.setlockablereadonly", "true")
        );
        assert_eq!(
            LocalSetting::IndexVersion4.key_value(),
            ("index.version", "4")
        );
    }
}
