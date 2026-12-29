//! The files one commit changed, and the diff of one of them (History details).
//!
//! A merge is compared with its first parent (what the merge brought into the
//! branch); a root commit with the empty tree.

use barrage_core::RepoPath;
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{
    GitCli, GitError,
    diff::{DIFF_CONFIG, DIFF_PREFIXES, DiffKind, FileDiff, parse_unified},
};

/// Most files [`GitCli::commit_files`] returns; more set `truncated`.
pub const MAX_COMMIT_FILES: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitFile {
    /// '/'-separated path after the commit.
    pub path: String,
    /// One letter: `A`, `M`, `D`, `R`, `C` or `T`.
    pub status: String,
    /// Path before a rename or copy.
    pub renamed_from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitFiles {
    pub files: Vec<CommitFile>,
    /// More than [`MAX_COMMIT_FILES`] files changed; the rest were dropped.
    pub truncated: bool,
}

/// A full commit id (SHA-1 or SHA-256 hex). Anything else, including option
/// look-alikes and revision expressions, is [`GitError::InvalidInput`].
fn check_oid(oid: &str) -> Result<(), GitError> {
    if (oid.len() == 40 || oid.len() == 64) && oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(GitError::InvalidInput(format!(
            "`{oid}` is not a commit id"
        )))
    }
}

/// Parses `diff-tree --name-status -z` records: `X\0path\0` or, for renames
/// and copies, `R100\0old\0new\0`. A cut-off last record is dropped.
fn parse_name_status(bytes: &[u8], limit: usize) -> (Vec<CommitFile>, bool) {
    let mut tokens = bytes
        .split(|b| *b == 0)
        .map(|t| String::from_utf8_lossy(t).into_owned());
    let mut files = Vec::new();
    while let Some(status) = tokens.next() {
        let Some(letter) = status.chars().next() else {
            break;
        };
        let two_paths = letter == 'R' || letter == 'C';
        let Some(first) = tokens.next() else { break };
        let (path, renamed_from) = if two_paths {
            let Some(second) = tokens.next() else { break };
            (second, Some(first))
        } else {
            (first, None)
        };
        if files.len() == limit {
            return (files, true);
        }
        files.push(CommitFile {
            path,
            status: letter.to_string(),
            renamed_from,
        });
    }
    (files, false)
}

impl GitCli {
    /// First parent of commit `oid`; `None` for a root commit. A missing
    /// commit is a process error from git.
    pub(crate) async fn first_parent(
        &self,
        oid: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitError> {
        let spec = self
            .command()
            .args(["--no-optional-locks", "rev-list", "--parents", "-n", "1"])
            .args([oid, "--"]);
        let out = self.run_ok(spec, "git rev-list", cancel).await?;
        Ok(String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .nth(1)
            .map(str::to_owned))
    }

    /// Files changed by commit `oid` (against its first parent; everything
    /// for a root commit), renames detected, at most [`MAX_COMMIT_FILES`].
    /// Read-only.
    pub async fn commit_files(
        &self,
        oid: &str,
        cancel: &CancellationToken,
    ) -> Result<CommitFiles, GitError> {
        check_oid(oid)?;
        let parent = self.first_parent(oid, cancel).await?;
        let spec = self.command().args([
            "--no-optional-locks",
            "diff-tree",
            "--no-commit-id",
            "-r",
            "-M",
            "--name-status",
            "-z",
        ]);
        // Two trees for a merge too: `diff-tree <merge>` alone lists nothing
        // (combined diff), and `-m` lists every parent's changes.
        let spec = match &parent {
            Some(p) => spec.args([p.as_str(), oid, "--"]),
            None => spec.args(["--root", oid, "--"]),
        };
        let out = self.run_ok(spec, "git diff-tree", cancel).await?;
        let (files, cut) = parse_name_status(&out.stdout, MAX_COMMIT_FILES);
        Ok(CommitFiles {
            files,
            truncated: cut || out.truncated,
        })
    }

    /// The diff of `path` in commit `oid` (first parent → `oid`; empty tree →
    /// `oid` for a root commit). LFS pointers and binaries report sizes like
    /// the working-tree diff; `max_lines` caps the text. Read-only.
    pub async fn commit_file_diff(
        &self,
        oid: &str,
        path: &RepoPath,
        max_lines: Option<usize>,
        cancel: &CancellationToken,
    ) -> Result<FileDiff, GitError> {
        self.commit_file_diff_with(oid, path, max_lines, false, cancel)
            .await
    }

    /// The same, where `ignore_spaces` leaves out lines that differ only in
    /// spaces.
    pub async fn commit_file_diff_with(
        &self,
        oid: &str,
        path: &RepoPath,
        max_lines: Option<usize>,
        ignore_spaces: bool,
        cancel: &CancellationToken,
    ) -> Result<FileDiff, GitError> {
        check_oid(oid)?;
        let rel = path.as_str();
        let parent = self.first_parent(oid, cancel).await?;
        let mut common = vec!["--no-color", "--no-ext-diff", "--no-textconv", "-U3"];
        if ignore_spaces {
            common.push("--ignore-all-space");
        }
        let spec = match &parent {
            Some(p) => self
                .command()
                .args(DIFF_CONFIG)
                .args(["--no-optional-locks", "--literal-pathspecs", "diff"])
                .args(common)
                .args(DIFF_PREFIXES)
                .args([p.as_str(), oid, "--", rel]),
            None => self
                .command()
                .args(DIFF_CONFIG)
                .args(["--no-optional-locks", "--literal-pathspecs", "diff-tree"])
                .args(["-p", "-r", "--root", "--no-commit-id"])
                .args(common)
                .args(DIFF_PREFIXES)
                .args([oid, "--", rel]),
        };
        let out = self.run_ok(spec, "git diff", cancel).await?;
        let mut diff = parse_unified(path, &out.stdout, max_lines.unwrap_or(usize::MAX))?;
        if let DiffKind::Binary { is_lfs: false, .. } = diff.kind {
            let old_size = match &parent {
                Some(p) => self.object_size(&format!("{p}:{rel}"), cancel).await?,
                None => None,
            };
            let new_size = self.object_size(&format!("{oid}:{rel}"), cancel).await?;
            diff.kind = DiffKind::Binary {
                old_size,
                new_size,
                is_lfs: false,
            };
        }
        Ok(diff)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_status_records_and_cut_off_tails() {
        let raw = b"M\0a.txt\0R087\0old.txt\0new.txt\0A\0b\0";
        let (files, cut) = parse_name_status(raw, 10);
        assert!(!cut);
        assert_eq!(files.len(), 3);
        assert_eq!(files[1].renamed_from.as_deref(), Some("old.txt"));
        assert_eq!(files[1].path, "new.txt");
        assert_eq!(files[1].status, "R");
        // A rename whose second path is missing is dropped, not misread.
        let (files, _) = parse_name_status(b"M\0a\0R100\0old", 10);
        assert_eq!(files.len(), 1);
        let (files, cut) = parse_name_status(raw, 2);
        assert_eq!(files.len(), 2);
        assert!(cut);
    }

    #[test]
    fn oids_must_be_full_hex() {
        assert!(check_oid(&"a".repeat(40)).is_ok());
        assert!(check_oid(&"A1".repeat(32)).is_ok());
        assert!(check_oid("a1b2c3").is_err());
        assert!(check_oid("-p").is_err());
    }
}
