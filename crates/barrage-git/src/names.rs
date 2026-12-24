//! Branch names that differ only in case.
//!
//! git keeps a loose ref in a file of its name. Where file names ignore case,
//! `MAIN` therefore opens `main`, but HEAD, `branch -d` and `push` go on with
//! the spelling they were given: they no longer see that the branch is checked
//! out, or create a second one. Every name is compared with the exact list
//! from `for-each-ref` first.

use barrage_process::run;
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError, GitErrorKind};

/// Every branch, remote-tracking branch and tag, by full name.
#[derive(Debug)]
pub(crate) struct RefNames(Vec<String>);

fn same_but_case(a: &str, b: &str) -> bool {
    a != b && a.to_lowercase() == b.to_lowercase()
}

/// `true` if the names would share a file or a folder under two spellings:
/// `Main` and `main`, or `Folder/b` and `folder/a`.
fn share_a_path(a: &str, b: &str) -> bool {
    a.split('/')
        .zip(b.split('/'))
        .find(|(a, b)| a != b)
        .is_some_and(|(a, b)| same_but_case(a, b))
}

fn mismatch(asked: &str, existing: &str) -> GitError {
    GitError::Specific {
        kind: GitErrorKind::BranchCaseMismatch,
        message: format!(
            "`{asked}` differs from the existing `{existing}` only in upper and lower case"
        ),
    }
}

impl RefNames {
    fn under(&self, prefix: &str) -> impl Iterator<Item = &str> {
        self.0.iter().filter_map(move |n| n.strip_prefix(prefix))
    }

    pub(crate) fn heads(&self) -> impl Iterator<Item = &str> {
        self.under("refs/heads/")
    }

    /// Branch names on the remotes, without the remote's name.
    fn on_remotes(&self) -> impl Iterator<Item = &str> {
        self.under("refs/remotes/")
            .filter_map(|n| n.split_once('/'))
            .map(|(_, name)| name)
    }

    /// Whether a local branch has exactly this name. An error if only another
    /// spelling exists.
    pub(crate) fn local(&self, name: &str) -> Result<bool, GitError> {
        if self.heads().any(|n| n == name) {
            return Ok(true);
        }
        match self.heads().find(|n| same_but_case(n, name)) {
            Some(other) => Err(mismatch(name, other)),
            None => Ok(false),
        }
    }

    /// For a name that is not a local branch yet: fails if creating it would
    /// clash with a local branch, or if the remotes only know another spelling.
    pub(crate) fn may_create(&self, name: &str) -> Result<(), GitError> {
        if let Some(other) = self.heads().find(|n| share_a_path(n, name)) {
            return Err(mismatch(name, other));
        }
        self.on_remotes_as(name)
    }

    /// Fails if the remotes know `name` in another spelling only.
    pub(crate) fn on_remotes_as(&self, name: &str) -> Result<(), GitError> {
        if self.on_remotes().any(|n| n == name) {
            return Ok(());
        }
        match self.on_remotes().find(|n| share_a_path(n, name)) {
            Some(other) => Err(mismatch(name, other)),
            None => Ok(()),
        }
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

    /// Whether this repository is on a file system that ignores case, as git
    /// found when it created it.
    async fn ignores_case(&self, cancel: &CancellationToken) -> Result<bool, GitError> {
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
    /// itself refuses only the exact one.
    pub(crate) async fn require_not_checked_out(
        &self,
        name: &str,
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
        let text = String::from_utf8_lossy(&out.stdout);
        let other = text
            .split('\0')
            .filter_map(|l| l.strip_prefix("branch refs/heads/"))
            .find(|n| same_but_case(n, name));
        match other {
            Some(other) if self.ignores_case(cancel).await? => Err(GitError::Specific {
                kind: GitErrorKind::BranchInUse,
                message: format!("`{name}` is checked out in a working tree, there as `{other}`"),
            }),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_share_a_path_when_only_case_tells_them_apart() {
        for (a, b, expected) in [
            ("main", "MAIN", true),
            ("main", "main", false),
            ("main", "mainly", false),
            ("folder/a", "Folder/b", true),
            ("folder/a", "folder/B", false),
            ("folder/a", "Folder", true),
            ("مستوى", "مستوى", false),
            ("É", "é", true),
        ] {
            assert_eq!(share_a_path(a, b), expected, "{a} {b}");
        }
    }
}
