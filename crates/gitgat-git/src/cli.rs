//! `GitCli`: a validated handle on one repository's top-level directory.

use std::path::{Path, PathBuf};

use gitgat_core::FileChange;
use gitgat_process::{CommandSpec, Output, run};
use tokio_util::sync::CancellationToken;

use crate::{GitError, porcelain::parse_porcelain_v2_z};

const REQUIRED_GIT: &str = "2.45";
const MIN_VERSION: (u32, u32) = (2, 45);

#[derive(Debug, Clone)]
pub struct GitCli {
    root: PathBuf,
    git: PathBuf,
}

/// Parses `git version 2.53.0.windows.1` / `git version 2.45.0` into
/// `(major, minor)`.
fn parse_git_version(text: &str) -> Result<(u32, u32), GitError> {
    let bad = || GitError::Parse(format!("unrecognised git version output `{}`", text.trim()));
    let version = text
        .trim()
        .strip_prefix("git version ")
        .ok_or_else(bad)?
        .split_whitespace()
        .next()
        .ok_or_else(bad)?;
    let mut parts = version.split('.');
    let major = parts.next().and_then(|p| p.parse().ok()).ok_or_else(bad)?;
    let minor = parts.next().and_then(|p| p.parse().ok()).ok_or_else(bad)?;
    Ok((major, minor))
}

fn check_git_version(text: &str) -> Result<(), GitError> {
    if parse_git_version(text)? >= MIN_VERSION {
        Ok(())
    } else {
        Err(GitError::GitTooOld {
            found: text.trim().trim_start_matches("git version ").to_owned(),
            required: REQUIRED_GIT,
        })
    }
}

impl GitCli {
    /// Opens the repository containing `path`. Checks the git version, then
    /// resolves the top-level directory.
    pub async fn open(path: &Path, cancel: &CancellationToken) -> Result<GitCli, GitError> {
        let git = PathBuf::from("git");

        let version = run(CommandSpec::new(&git, path).arg("--version"), cancel)
            .await?
            .ensure_success("git --version")?;
        check_git_version(&String::from_utf8_lossy(&version.stdout))?;

        let top = run(
            CommandSpec::new(&git, path).args(["rev-parse", "--show-toplevel"]),
            cancel,
        )
        .await?;
        if top.code != 0 {
            return Err(GitError::NotARepository(path.to_path_buf()));
        }
        let text = String::from_utf8_lossy(&top.stdout);
        let line = text.trim_end_matches(['\n', '\r']);
        if line.is_empty() {
            return Err(GitError::NotARepository(path.to_path_buf()));
        }
        // git prints forward slashes on Windows; rebuild with native separators.
        let root: PathBuf = Path::new(line).components().collect();
        Ok(GitCli { root, git })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Builds a command that runs in the repository root.
    pub(crate) fn command(&self) -> CommandSpec {
        CommandSpec::new(&self.git, &self.root)
    }

    pub(crate) async fn run_ok(
        &self,
        spec: CommandSpec,
        what: &str,
        cancel: &CancellationToken,
    ) -> Result<Output, GitError> {
        Ok(run(spec, cancel).await?.ensure_success(what)?)
    }

    /// Working-tree status, including renames and every untracked file.
    pub async fn status(&self, cancel: &CancellationToken) -> Result<Vec<FileChange>, GitError> {
        let spec = self.command().args([
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--renames",
        ]);
        let out = self.run_ok(spec, "git status", cancel).await?;
        // `out.truncated` may be set merely because a daemon (fsmonitor) holds
        // the pipe open; completeness is verified by the parser instead.
        parse_porcelain_v2_z(&out.stdout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_and_plain_versions() {
        assert_eq!(
            parse_git_version("git version 2.53.0.windows.1\n").unwrap(),
            (2, 53)
        );
        assert_eq!(parse_git_version("git version 2.45.0").unwrap(), (2, 45));
        assert!(parse_git_version("hello").is_err());
    }

    #[test]
    fn accepts_minimum_and_newer() {
        check_git_version("git version 2.45.0").unwrap();
        check_git_version("git version 2.53.0.windows.1").unwrap();
        check_git_version("git version 3.0.0").unwrap();
    }

    #[test]
    fn rejects_too_old() {
        match check_git_version("git version 2.44.0") {
            Err(GitError::GitTooOld { found, required }) => {
                assert_eq!(found, "2.44.0");
                assert_eq!(required, "2.45");
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
