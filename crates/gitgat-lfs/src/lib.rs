//! LFS lockability and read-only management.
//!
//! Lockability is resolved from the default branch's tree, never from the
//! working tree, so a local `.gitattributes` edit cannot remove protection.
//! GitGat applies read-only flags itself (`lfs.setlockablereadonly=false`
//! stops git-lfs from doing it based on the working tree).

use std::{collections::HashSet, io, path::Path};

use gitgat_core::RepoPath;
use gitgat_git::{GitCli, GitError};
use tokio_util::sync::CancellationToken;

/// Which of `paths` carry the `lockable` attribute in `treeish` (e.g.
/// `origin/main`). Matching is case-insensitive on every OS, like the lock
/// key. The result keeps input order and drops duplicates (by `RepoPath`
/// equality, first spelling wins). One git process serves all paths.
pub async fn lockable_paths(
    git: &GitCli,
    treeish: &str,
    paths: &[RepoPath],
    cancel: &CancellationToken,
) -> Result<Vec<RepoPath>, GitError> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    if treeish.is_empty() || treeish.starts_with('-') {
        return Err(GitError::InvalidRefName(treeish.to_owned()));
    }
    let mut stdin = Vec::new();
    for path in paths {
        stdin.extend_from_slice(path.as_str().as_bytes());
        stdin.push(0);
    }
    let out = git
        .run_git(
            &[
                "-c",
                "core.ignorecase=true",
                "check-attr",
                "--source",
                treeish,
                "-z",
                "--stdin",
                "lockable",
            ],
            Some(stdin),
            cancel,
        )
        .await?
        .ensure_success("git check-attr")
        .map_err(GitError::from)?;

    // `truncated` may accompany complete data; the record count decides.
    let fields: Vec<&[u8]> = out.stdout.split(|b| *b == 0).collect();
    // Output ends with a NUL, so the last split piece is empty.
    let (records, tail) = fields.split_at(fields.len() - 1);
    if !tail[0].is_empty() || records.len() != paths.len() * 3 {
        return Err(GitError::Parse(format!(
            "check-attr returned {} field(s) for {} path(s)",
            records.len(),
            paths.len()
        )));
    }

    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        let triple = &records[i * 3..i * 3 + 3];
        if triple[0] != path.as_str().as_bytes() || triple[1] != b"lockable" {
            return Err(GitError::Parse(format!(
                "check-attr record out of order for `{}`",
                path.as_str()
            )));
        }
        if triple[2] == b"set" && seen.insert(path.clone()) {
            found.push(path.clone());
        }
    }
    Ok(found)
}

/// Sets `lfs.setlockablereadonly=false` in the repository's local config.
pub async fn configure_repository(
    git: &GitCli,
    cancel: &CancellationToken,
) -> Result<(), GitError> {
    git.run_git(
        &["config", "--local", "lfs.setlockablereadonly", "false"],
        None,
        cancel,
    )
    .await?
    .ensure_success("git config")?;
    Ok(())
}

/// Sets or clears the read-only flag on `paths` under `root`. Missing files
/// are skipped silently; every other failure is returned. `RepoPath` rejects
/// `..` and absolute paths, so nothing outside `root` is addressed. The
/// caller re-applies flags after any checkout or discard.
pub fn set_read_only(
    root: &Path,
    paths: &[RepoPath],
    read_only: bool,
) -> Vec<(RepoPath, io::Error)> {
    let mut failures = Vec::new();
    for path in paths {
        let full = root.join(path.as_str());
        if let Err(e) = apply(&full, read_only)
            && e.kind() != io::ErrorKind::NotFound
        {
            failures.push((path.clone(), e));
        }
    }
    failures
}

fn apply(full: &Path, read_only: bool) -> io::Result<()> {
    // Not following symlinks: a link must not redirect the flag outside root.
    let meta = std::fs::symlink_metadata(full)?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    let mut perms = meta.permissions();
    if perms.readonly() == read_only {
        return Ok(());
    }
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(read_only);
    std::fs::set_permissions(full, perms)
}
