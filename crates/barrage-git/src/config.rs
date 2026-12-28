//! Repository defaults: default-branch lookup and large-repo settings.

use std::{path::PathBuf, time::Duration};

use barrage_process::run;
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError, cli::QUIET_FETCH};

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
    /// `core.longpaths=true`: more than 260 characters on Windows.
    LongPaths,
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
            LocalSetting::LongPaths => ("core.longpaths", "true"),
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

const CHECK_REMOTE_TIMEOUT: Duration = Duration::from_secs(30);

/// Ends a connection after a minute without an answer. ssh asks for one itself,
/// so a server that works in silence is not cut off.
const SSH_QUIET: &str = " -oConnectTimeout=30 -oServerAliveInterval=15 -oServerAliveCountMax=4";

/// `command` with `BatchMode` as ssh's first option and our limits as the last
/// ones: the first one wins, so those in `command` stay;
/// `None` if its program is not `ssh`.
fn ssh_command(command: &str) -> Option<String> {
    let command = command.trim();
    let end = match command.chars().next()? {
        quote @ ('"' | '\'') => command[1..].find(quote)? + 2,
        _ => command.find(char::is_whitespace).unwrap_or(command.len()),
    };
    let (program, rest) = command.split_at(end);
    let name = program
        .trim_matches(['"', '\''])
        .rsplit(['/', '\\'])
        .next()?
        .to_ascii_lowercase();
    matches!(name.as_str(), "ssh" | "ssh.exe")
        .then(|| format!("{program} -oBatchMode=yes{rest}{SSH_QUIET}"))
}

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
        barrage_process::mask_address(&url);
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

    /// Every `.gitignore` file (root and nested) that git reads: tracked ones
    /// plus untracked ones that are not themselves ignored. `/`-separated,
    /// relative to the root, sorted. Read-only.
    pub async fn gitignore_files(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        let out = self
            .run_ok(
                self.command().args([
                    "--no-optional-locks",
                    "ls-files",
                    "--cached",
                    "--others",
                    "--exclude-standard",
                    "-z",
                    "--",
                    ":(glob,top)**/.gitignore",
                ]),
                "git ls-files",
                cancel,
            )
            .await?;
        let mut files: Vec<String> = out
            .stdout
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect();
        files.sort();
        files.dedup();
        Ok(files)
    }

    /// The configured `core.excludesFile` (`~` expanded by git), or `None`
    /// when it is unset (git then reads `$XDG_CONFIG_HOME/git/ignore`).
    pub async fn configured_excludes_file(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Option<PathBuf>, GitError> {
        let out = run(
            self.command()
                .args(["config", "--path", "--get", "core.excludesFile"]),
            cancel,
        )
        .await?;
        // Exit 1: the key is not set.
        if out.code != 0 {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if text.is_empty() {
            return Ok(None);
        }
        let path = PathBuf::from(&text);
        Ok(Some(if path.is_absolute() {
            path
        } else {
            self.root().join(path)
        }))
    }

    /// `git remote set-head origin --auto`: asks `origin` for its default
    /// branch and records it as `refs/remotes/origin/HEAD`. Talks to the
    /// remote. Returns the default branch afterwards (`origin/main`).
    pub async fn detect_default_branch(
        &self,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        self.run_ok(
            self.network_command(QUIET_FETCH, cancel)
                .await?
                .args(["remote", "set-head", "origin", "--auto"])
                .timeout(self.read_limit),
            "git remote set-head",
            cancel,
        )
        .await?;
        self.default_branch(cancel).await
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

    /// `true` if this repository's local config already holds `setting`.
    pub async fn has_local_config(
        &self,
        setting: LocalSetting,
        cancel: &CancellationToken,
    ) -> Result<bool, GitError> {
        let (key, value) = setting.key_value();
        let out = run(
            self.command().args(["config", "--local", "--get", key]),
            cancel,
        )
        .await?;
        Ok(out.code == 0 && String::from_utf8_lossy(&out.stdout).trim() == value)
    }

    /// Asks `origin` for its `HEAD` (`git ls-remote`): proves that the remote
    /// answers and accepts the configured credentials. Changes nothing.
    pub async fn check_remote(&self, cancel: &CancellationToken) -> Result<(), GitError> {
        self.run_ok(
            self.network_command(QUIET_FETCH, cancel)
                .await?
                .args(["ls-remote", "origin", "HEAD"])
                .timeout(CHECK_REMOTE_TIMEOUT),
            "git ls-remote",
            cancel,
        )
        .await?;
        Ok(())
    }

    /// Makes `ssh` fail instead of asking for a password, a passphrase or a
    /// host key. git's own prompts are off already, but ssh asks the console
    /// directly and would wait there unseen. Only a plain `ssh` command is
    /// changed; another program (plink, a script) is the person's own setup
    /// and keeps its options.
    pub async fn without_ssh_prompts(self, cancel: &CancellationToken) -> Result<Self, GitError> {
        if self.has_env("GIT_SSH_COMMAND") {
            return Ok(self);
        }
        let configured = match std::env::var("GIT_SSH_COMMAND") {
            Ok(command) => Some(command),
            Err(_) => {
                let out = run(
                    self.command().args(["config", "--get", "core.sshCommand"]),
                    cancel,
                )
                .await?;
                let command = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                (out.code == 0 && !command.is_empty()).then_some(command)
            }
        };
        let command = match configured {
            Some(command) => command,
            None if std::env::var_os("GIT_SSH").is_some() => return Ok(self),
            None => "ssh".to_owned(),
        };
        Ok(match ssh_command(&command) {
            Some(command) => self.with_env("GIT_SSH_COMMAND", command),
            None => self,
        })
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

    /// Whether all of [`Self::apply_large_repo_settings`] is in the local config.
    pub async fn has_large_repo_settings(
        &self,
        cancel: &CancellationToken,
    ) -> Result<bool, GitError> {
        for setting in LARGE_REPO_SETTINGS {
            if !self.has_local_config(setting, cancel).await? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Takes [`Self::apply_large_repo_settings`] back, and ends the watching
    /// program of git. A value that somebody else set differently stays.
    pub async fn remove_large_repo_settings(
        &self,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        for setting in LARGE_REPO_SETTINGS {
            if self.has_local_config(setting, cancel).await? {
                let (key, _) = setting.key_value();
                self.run_ok(
                    self.command()
                        .args(["config", "--local", "--unset-all", key]),
                    "git config",
                    cancel,
                )
                .await?;
            }
        }
        // It fails when none is running, and one that stays does no harm.
        let _ = run(self.command().args(["fsmonitor--daemon", "stop"]), cancel).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ssh_itself_gets_options() {
        let ours = "-oConnectTimeout=30 -oServerAliveInterval=15 -oServerAliveCountMax=4";
        assert_eq!(
            ssh_command("ssh"),
            Some(format!("ssh -oBatchMode=yes {ours}"))
        );
        assert_eq!(
            ssh_command("\"C:/Program Files/OpenSSH/ssh.exe\" -i 'my key'"),
            Some(format!(
                "\"C:/Program Files/OpenSSH/ssh.exe\" -oBatchMode=yes -i 'my key' {ours}"
            ))
        );
        assert_eq!(ssh_command("plink -batch"), None);
        assert_eq!(ssh_command("/opt/my-ssh"), None);
        assert_eq!(ssh_command(""), None);
        assert_eq!(ssh_command("\"unterminated"), None);
    }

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
