//! `GitCli`: a validated handle on one repository's top-level directory.

use std::path::{Path, PathBuf};

use gitgat_core::{ChangeKind, FileChange, RepoPath};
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
            // stderr is already redacted; surfacing it keeps e.g. "dubious
            // ownership" from being reported as a plain not-a-repository.
            return Err(GitError::NotARepository {
                path: path.to_path_buf(),
                detail: top.stderr.trim().to_owned(),
            });
        }
        let text = String::from_utf8_lossy(&top.stdout);
        let line = text.trim_end_matches(['\n', '\r']);
        if line.is_empty() {
            return Err(GitError::NotARepository {
                path: path.to_path_buf(),
                detail: "git returned an empty top-level directory".to_owned(),
            });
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

    /// Runs a path-taking git subcommand with the paths passed NUL-separated
    /// on stdin (avoids the ~32k Windows command-line limit). Paths are
    /// matched literally, never as globs or pathspec magic.
    async fn run_with_paths(
        &self,
        subcommand: &[&str],
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut stdin = Vec::new();
        for path in paths {
            stdin.extend_from_slice(path.as_str().as_bytes());
            stdin.push(0);
        }
        // No `--` on argv: the paths are not on argv at all. They arrive on
        // stdin, where a leading dash cannot be mistaken for an option.
        // `--literal-pathspecs` stops names like `[a].txt` from acting as globs.
        let spec = self
            .command()
            .arg("--literal-pathspecs")
            .args(subcommand)
            .args(["--pathspec-from-file=-", "--pathspec-file-nul"])
            .stdin(stdin);
        let what = format!("git {}", subcommand[0]);
        self.run_ok(spec, &what, cancel).await?;
        Ok(())
    }

    /// Stages the given paths (including deletions).
    pub async fn stage(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.run_with_paths(&["add"], paths, cancel).await
    }

    /// `true` only if HEAD is a symbolic ref to a branch that does not exist yet.
    async fn head_is_unborn(&self, cancel: &CancellationToken) -> Result<bool, GitError> {
        let sym = run(self.command().args(["symbolic-ref", "-q", "HEAD"]), cancel).await?;
        if sym.code != 0 {
            return Ok(false);
        }
        let target = String::from_utf8_lossy(&sym.stdout).trim().to_owned();
        let exists = run(
            self.command().args(["show-ref", "--verify", "-q", &target]),
            cancel,
        )
        .await?;
        Ok(exists.code == 1)
    }

    /// Removes the given paths from the index, leaving the working tree alone.
    pub async fn unstage(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        // On an unborn HEAD (first commit) `restore --staged` cannot resolve
        // HEAD; dropping the index entries is the equivalent.
        let head = run(
            self.command().args(["rev-parse", "--verify", "-q", "HEAD"]),
            cancel,
        )
        .await?;
        match head.code {
            0 => {
                self.run_with_paths(&["restore", "--staged"], paths, cancel)
                    .await
            }
            1 if self.head_is_unborn(cancel).await? => {
                self.run_with_paths(&["rm", "--cached", "-q"], paths, cancel)
                    .await
            }
            // Exit 1 with an existing branch ref (broken ref) or any other
            // code: never guess, an `rm --cached` would corrupt the index.
            _ => {
                head.ensure_success("git rev-parse HEAD")?;
                Err(GitError::Parse(
                    "HEAD does not resolve to a commit".to_owned(),
                ))
            }
        }
    }

    /// Commits the index. The message goes in on stdin; returns the full sha.
    pub async fn commit(
        &self,
        message: &str,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        if message.trim().is_empty() {
            return Err(GitError::Parse("commit message is empty".to_owned()));
        }
        let spec = self
            .command()
            .args(["commit", "-F", "-"])
            .stdin(message.as_bytes().to_vec());
        // git reports "nothing to commit" on stdout with exit 1; keep that text.
        let mut out = run(spec, cancel).await?;
        if out.code != 0 && out.stderr.trim().is_empty() {
            out.stderr = String::from_utf8_lossy(&out.stdout).into_owned();
        }
        if out.code != 0 && out.stderr.trim().is_empty() {
            out.stderr = format!("git commit exited with code {}", out.code);
        }
        out.ensure_success("git commit")?;

        let head = self
            .run_ok(
                self.command().args(["rev-parse", "HEAD"]),
                "git rev-parse HEAD",
                cancel,
            )
            .await?;
        let sha = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(GitError::Parse(format!("unexpected HEAD sha `{sha}`")));
        }
        Ok(sha)
    }

    /// Reverts working-tree changes of tracked files. Refuses (before touching
    /// anything) if any requested path is untracked: discard never deletes.
    pub async fn discard(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if paths.is_empty() {
            return Ok(());
        }
        let status = self.status(cancel).await?;
        let untracked: Vec<RepoPath> = paths
            .iter()
            .filter(|p| {
                status
                    .iter()
                    .any(|c| c.path == **p && c.unstaged == Some(ChangeKind::Untracked))
            })
            .cloned()
            .collect();
        if !untracked.is_empty() {
            return Err(GitError::UntrackedDiscard(untracked));
        }
        self.run_with_paths(&["restore", "--worktree"], paths, cancel)
            .await
    }

    /// Working-tree status, including renames and every untracked file.
    pub async fn status(&self, cancel: &CancellationToken) -> Result<Vec<FileChange>, GitError> {
        let spec = self.command().args([
            // Avoids index.lock contention with our own writes and external
            // tools while polling in the background. Not a speed-up: the poll
            // does not refresh stat info; write operations refresh the index.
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
