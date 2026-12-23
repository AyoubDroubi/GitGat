//! LFS lockability and read-only management.
//!
//! Lockability is resolved from the default branch's tree, never from the
//! working tree, so a local `.gitattributes` edit cannot remove protection.
//! GitGat applies read-only flags itself (`lfs.setlockablereadonly=false`
//! stops git-lfs from doing it based on the working tree).

use std::{
    collections::{HashMap, HashSet},
    io,
    path::Path,
};

use gitgat_core::RepoPath;
use gitgat_git::{GitCli, GitError};
use tokio_util::sync::CancellationToken;

/// Which of `paths` are lockable in the tree `tree_oid` (see
/// `GitCli::default_branch_tree`). Only the attribute value `set` counts
/// (`lockable` with no value); `unset`, `unspecified` or a string do not.
///
/// Matching is case-insensitive on every OS, like the lock key. git looks up
/// per-directory `.gitattributes` case-sensitively, so each path's directories
/// are first rewritten to the tree's spelling; the caller's spelling is what
/// is returned. The result keeps input order and drops duplicates (by
/// `RepoPath` equality, first spelling wins). One `check-attr` process serves
/// all paths. Fails with `GitError::AttributesOverridden` if
/// `$GIT_DIR/info/attributes` could override the result.
pub async fn lockable_paths(
    git: &GitCli,
    tree_oid: &str,
    paths: &[RepoPath],
    cancel: &CancellationToken,
) -> Result<Vec<RepoPath>, GitError> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let dirs: HashMap<String, String> = git
        .list_tree_dirs(tree_oid, cancel)
        .await?
        .into_iter()
        .map(|d| (d.to_lowercase(), d))
        .collect();
    let query: Vec<String> = paths.iter().map(|p| canonical(&dirs, p)).collect();
    let values = git
        .check_attr_in_tree(tree_oid, "lockable", &query, cancel)
        .await?;

    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for (path, value) in paths.iter().zip(values) {
        if value == "set" && seen.insert(path.clone()) {
            found.push(path.clone());
        }
    }
    Ok(found)
}

/// Rewrites the longest directory prefix that exists in the tree to the
/// tree's spelling; directories not in the tree stay as given.
fn canonical(dirs: &HashMap<String, String>, path: &RepoPath) -> String {
    let full = path.as_str();
    let mut end = full.len();
    while let Some(slash) = full[..end].rfind('/') {
        if let Some(dir) = dirs.get(&full[..slash].to_lowercase()) {
            return format!("{dir}{}", &full[slash..]);
        }
        end = slash;
    }
    full.to_owned()
}

/// Sets `lfs.setlockablereadonly=false` in the repository's local config.
pub async fn configure_repository(
    git: &GitCli,
    cancel: &CancellationToken,
) -> Result<(), GitError> {
    git.set_local_config("lfs.setlockablereadonly", "false", cancel)
        .await
}

/// Sets or clears the read-only flag on `paths` under `root`. Missing files
/// are skipped silently. Symlinks and directories are reported as
/// `io::ErrorKind::Unsupported`, as is every other failure with its own
/// error. `RepoPath` rejects `..` and absolute paths, so nothing outside
/// `root` is addressed. The caller re-applies flags after any checkout or
/// discard.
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
    // Not following symlinks: a link must not redirect the flag elsewhere.
    let meta = std::fs::symlink_metadata(full)?;
    if !meta.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "not a regular file (symlink or directory)",
        ));
    }
    let mut perms = meta.permissions();
    if perms.readonly() == read_only {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Only the owner write bit; group/other bits are left alone.
        let mode = perms.mode();
        perms.set_mode(if read_only {
            mode & !0o222
        } else {
            mode | 0o200
        });
    }
    #[cfg(not(unix))]
    perms.set_readonly(read_only);
    std::fs::set_permissions(full, perms)
}
