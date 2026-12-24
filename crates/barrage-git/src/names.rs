//! Branch names that differ only in case.
//!
//! git keeps a loose ref in a file of its name. Where file names ignore case,
//! `MAIN` therefore opens `main`, but HEAD, `branch -d` and `push` go on with
//! the spelling they were given: they no longer see that the branch is checked
//! out, or create a second one. Every name is compared with the exact list
//! from `for-each-ref` first.

use std::{path::PathBuf, time::Duration};

use barrage_process::run;
use tokio_util::sync::CancellationToken;

use crate::{
    GitCli, GitError, GitErrorKind,
    cli::{LONG_OPERATION_TIMEOUT, QUIET_FETCH},
};

/// How long opening a branch waits for the server to name its branches.
const ASK_SERVER: Duration = Duration::from_secs(15);

/// Every branch, remote-tracking branch and tag, by full name.
#[derive(Debug)]
pub(crate) struct RefNames(Vec<String>);

fn same_but_case(a: &str, b: &str) -> bool {
    a != b && a.to_lowercase() == b.to_lowercase()
}

/// The first `depth` parts of `name`.
fn head_of(name: &str, depth: usize) -> &str {
    name.match_indices('/')
        .nth(depth - 1)
        .map_or(name, |(at, _)| &name[..at])
}

/// Whether `list` has exactly this name. An error if it only has another
/// spelling.
fn known<'a>(list: impl Iterator<Item = &'a str> + Clone, name: &str) -> Result<bool, GitError> {
    if list.clone().any(|n| n == name) {
        return Ok(true);
    }
    match list.clone().find(|n| same_but_case(n, name)) {
        Some(other) => Err(mismatch(name, other)),
        None => Ok(false),
    }
}

/// The existing folder or branch in which `name` would land on a disk that
/// ignores case: `Folder` for `folder/b`. `None` if its own spelling exists.
fn other_folder<'a>(existing: &[&'a str], name: &str) -> Option<&'a str> {
    (1..=name.split('/').count()).find_map(|depth| {
        let part = head_of(name, depth);
        let there = || existing.iter().map(|n| head_of(n, depth));
        if there().any(|n| n == part) {
            return None;
        }
        there().find(|n| same_but_case(n, part))
    })
}

fn mismatch(asked: &str, existing: &str) -> GitError {
    GitError::specific(
        GitErrorKind::BranchCaseMismatch,
        format!("`{asked}` differs from the existing `{existing}` only in upper and lower case"),
    )
}

fn shared_folder(asked: &str, existing: &str) -> GitError {
    GitError::specific(
        GitErrorKind::BranchCaseMismatch,
        format!(
            "`{asked}` would share the folder of the local `{existing}` on this disk, which ignores upper and lower case, and take its spelling"
        ),
    )
}

impl RefNames {
    fn under(&self, prefix: &str) -> impl Iterator<Item = &str> + Clone {
        self.0.iter().filter_map(move |n| n.strip_prefix(prefix))
    }

    pub(crate) fn heads(&self) -> impl Iterator<Item = &str> + Clone {
        self.under("refs/heads/")
    }

    /// Whether a local branch has exactly this name. An error if only another
    /// spelling exists.
    pub(crate) fn local(&self, name: &str) -> Result<bool, GitError> {
        known(self.heads(), name)
    }

    /// The same for the branches of origin, as far as they were fetched. A
    /// disk that ignores case can show them in a wrong spelling.
    pub(crate) fn on_origin(&self, name: &str) -> Result<bool, GitError> {
        known(self.under("refs/remotes/origin/"), name)
    }

    /// The remote-tracking branch git would open for `name`: origin's, or
    /// another remote's if origin has none.
    pub(crate) fn tracking(&self, name: &str) -> Option<String> {
        self.under("refs/remotes/")
            .filter(|n| n.split_once('/').is_some_and(|(_, n)| n == name))
            .min_by_key(|n| !n.starts_with("origin/"))
            .map(|n| format!("refs/remotes/{n}"))
    }

    /// What a start point means: the revision to resolve and, if it is exactly
    /// a remote-tracking branch, that ref. Local branches win over
    /// remote-tracking ones, and both over anything else (tag, sha, `HEAD`).
    pub(crate) fn start_point(&self, start: &str) -> Result<(String, Option<String>), GitError> {
        let end = [start.find(['~', '^', ':']), start.find("@{")]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(start.len());
        let (base, suffix) = start.split_at(end);
        if self.heads().any(|n| n == base) {
            return Ok((format!("refs/heads/{start}"), None));
        }
        if self.under("refs/remotes/").any(|n| n == base) {
            let full = format!("refs/remotes/{start}");
            return Ok((full.clone(), suffix.is_empty().then_some(full)));
        }
        // git also accepts the longer forms, such as `heads/main`.
        let spellings = || {
            ["", "refs/", "refs/heads/", "refs/remotes/", "refs/tags/"]
                .into_iter()
                .flat_map(|prefix| self.under(prefix))
        };
        if base != "HEAD"
            && !spellings().any(|n| n == base)
            && let Some(other) = spellings().find(|n| same_but_case(n, base))
        {
            return Err(mismatch(base, other));
        }
        Ok((start.to_owned(), None))
    }
}

impl GitCli {
    pub(crate) async fn ref_names(&self, cancel: &CancellationToken) -> Result<RefNames, GitError> {
        let out = self
            .run_ok(
                self.command().args([
                    "--no-optional-locks",
                    "for-each-ref",
                    "refs/heads",
                    "refs/remotes",
                    "refs/tags",
                    "--format=%(refname)",
                ]),
                "git for-each-ref",
                cancel,
            )
            .await?;
        // A name missing here would let a guard pass.
        if out.truncated || (!out.stdout.is_empty() && !out.stdout.ends_with(b"\n")) {
            return Err(GitError::Parse("truncated for-each-ref output".to_owned()));
        }
        Ok(RefNames(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::to_owned)
                .collect(),
        ))
    }

    /// The branches origin has at this moment, in its own spelling. Never asks
    /// for a password.
    async fn server_heads(
        &self,
        limit: Duration,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        let quiet = self.clone().without_ssh_prompts(cancel).await?;
        let out = quiet
            .run_ok(
                quiet
                    .network_command(QUIET_FETCH, cancel)
                    .await?
                    .args(["ls-remote", "--heads", "origin"])
                    .timeout(limit),
                "git ls-remote",
                cancel,
            )
            .await?;
        if out.truncated {
            return Err(GitError::Parse("truncated ls-remote output".to_owned()));
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.split_once("\trefs/heads/"))
            .map(|(_, name)| name.to_owned())
            .collect())
    }

    /// Whether origin has exactly this branch. An error if it only has another
    /// spelling, or cannot be asked.
    pub(crate) async fn require_own_name_on_server(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, GitError> {
        let heads = self.server_heads(LONG_OPERATION_TIMEOUT, cancel).await?;
        known(heads.iter().map(String::as_str), name)
    }

    /// The same, but without the server the names fetched last have to do:
    /// opening a branch must work offline.
    pub(crate) async fn is_on_origin(
        &self,
        names: &RefNames,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, GitError> {
        match self.server_heads(ASK_SERVER, cancel).await {
            Ok(heads) => {
                Ok(known(heads.iter().map(String::as_str), name)? || names.on_origin(name)?)
            }
            Err(e) if e.kind() == GitErrorKind::Cancelled => Err(e),
            Err(_) => names.on_origin(name),
        }
    }

    /// Fails if a new branch `name` would land in the folder of a local branch
    /// that is spelled differently. Later, git would then read and write one
    /// under the name of the other.
    pub(crate) async fn require_own_folder(
        &self,
        names: &RefNames,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if !self.ignores_case(cancel).await? {
            return Ok(());
        }
        let heads: Vec<&str> = names.heads().collect();
        if let Some(other) = other_folder(&heads, name) {
            return Err(shared_folder(name, other));
        }
        // The folder on the disk is what counts, and it holds one spelling.
        let mut dir = self.common_dir().join("refs/heads");
        for part in name.split('/') {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                break;
            };
            let entries: Vec<String> = entries
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect();
            if !entries.iter().any(|e| e == part)
                && let Some(other) = entries.iter().find(|e| same_but_case(e, part))
            {
                return Err(shared_folder(name, other));
            }
            dir.push(part);
        }
        Ok(())
    }

    /// Whether this repository is on a file system that ignores case, as git
    /// found when it created it.
    pub(crate) async fn ignores_case(&self, cancel: &CancellationToken) -> Result<bool, GitError> {
        let out = run(
            self.command()
                .args(["config", "--type=bool", "--get", "core.ignorecase"]),
            cancel,
        )
        .await?;
        Ok(out.stdout.starts_with(b"true"))
    }

    /// Fails if another branch shares the file of the existing branch `name`:
    /// a packed `feature` beside a loose `FEATURE`. Whatever git does to one
    /// of them there happens to the other.
    pub(crate) async fn require_own_file(
        &self,
        names: &RefNames,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        match names.heads().find(|n| same_but_case(n, name)) {
            Some(other) if self.ignores_case(cancel).await? => Err(mismatch(name, other)),
            _ => Ok(()),
        }
    }

    /// Fails if a worktree has `name` checked out under another spelling. git
    /// itself refuses only the exact one. `except_here` leaves out this one.
    pub(crate) async fn require_not_checked_out(
        &self,
        name: &str,
        except_here: bool,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["worktree", "list", "--porcelain", "-z"]),
                "git worktree list",
                cancel,
            )
            .await?;
        if out.truncated {
            return Err(GitError::Parse("truncated worktree list".to_owned()));
        }
        let here = self.root().canonicalize().ok();
        let is_here = |path: &str| {
            let path = PathBuf::from(path).canonicalize().ok();
            path.is_some() && path == here
        };
        let text = String::from_utf8_lossy(&out.stdout);
        // One block per worktree: `worktree <path>`, then its properties.
        let other = text.split("\0\0").find_map(|block| {
            let mut lines = block.split('\0');
            let path = lines.next()?.strip_prefix("worktree ")?;
            let branch = lines.find_map(|l| l.strip_prefix("branch refs/heads/"))?;
            (same_but_case(branch, name) && !(except_here && is_here(path))).then_some(branch)
        });
        match other {
            Some(other) if self.ignores_case(cancel).await? => Err(GitError::specific(
                GitErrorKind::BranchInUse,
                format!("`{name}` is checked out in a working tree, there as `{other}`"),
            )),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_name_lands_in_a_folder_only_if_its_own_is_not_there() {
        let existing = ["main", "folder/a", "Folder/b", "Topic/x/y", "مستوى"];
        for (name, expected) in [
            ("MAIN", Some("main")),
            ("main/a", None),
            ("mainly", None),
            ("folder/c", None),
            ("FOLDER/c", Some("folder")),
            ("FOLDER", Some("folder")),
            ("topic", Some("Topic")),
            ("Topic/X/z", Some("Topic/x")),
            ("Main/a", Some("main")),
            ("مستوى/1", None),
        ] {
            assert_eq!(other_folder(&existing, name), expected, "{name}");
        }
    }
}
