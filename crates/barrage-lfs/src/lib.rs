//! LFS lockability and read-only management.
//!
//! Lockability is resolved from the default branch's tree, never from the
//! working tree, so a local `.gitattributes` edit cannot remove protection.
//! Barrage Gate applies read-only flags itself (`lfs.setlockablereadonly=false`
//! stops git-lfs from doing it based on the working tree).

mod assets;
mod pointer;
mod rules;

use std::{
    collections::{HashMap, HashSet},
    io,
    path::Path,
};

use barrage_core::RepoPath;
use barrage_git::{GitCli, GitError, LocalSetting};
use tokio_util::sync::CancellationToken;

pub use assets::{Asset, AssetList, UnlistedFile, list_assets, new_asset};
pub use pointer::{MAX_POINTER_BYTES, pointer_size};
pub use rules::{LockRules, lock_rules};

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
    let mut dirs: HashMap<String, Vec<String>> = HashMap::new();
    for d in git.list_tree_dirs(tree_oid, cancel).await? {
        dirs.entry(d.to_lowercase()).or_default().push(d);
    }
    // Every candidate spelling of every path goes into one query.
    let mut query = Vec::new();
    let mut ranges = Vec::with_capacity(paths.len());
    for path in paths {
        let start = query.len();
        query.extend(candidates(&dirs, path));
        ranges.push(start..query.len());
    }
    let values = git
        .check_attr_in_tree(tree_oid, "lockable", &query, cancel)
        .await?;

    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for (path, range) in paths.iter().zip(ranges) {
        // Lockable if ANY spelling is `set`: ties fail closed.
        if values[range].iter().any(|v| v == "set") && seen.insert(path.clone()) {
            found.push(path.clone());
        }
    }
    Ok(found)
}

/// The path as given, then, for every directory prefix that exists in the
/// tree in any case, each tree spelling of that prefix followed by the rest
/// of the path as given (linear in the number of spellings, not a product).
/// Directories not in the tree add nothing.
fn candidates(dirs: &HashMap<String, Vec<String>>, path: &RepoPath) -> Vec<String> {
    let full = path.as_str();
    let mut out = vec![full.to_owned()];
    let mut end = full.len();
    while let Some(slash) = full[..end].rfind('/') {
        if let Some(spellings) = dirs.get(&full[..slash].to_lowercase()) {
            for dir in spellings {
                let candidate = format!("{dir}{}", &full[slash..]);
                if !out.contains(&candidate) {
                    out.push(candidate);
                }
            }
        }
        end = slash;
    }
    out
}

/// Sets `lfs.setlockablereadonly=false` in the repository's local config.
pub async fn configure_repository(
    git: &GitCli,
    cancel: &CancellationToken,
) -> Result<(), GitError> {
    git.set_local_config(LocalSetting::LfsLockableReadOnly(false), cancel)
        .await
}

/// [`configure_repository`], unless it is already set: safe to call before
/// every operation without rewriting the config file each time.
pub async fn ensure_configured(git: &GitCli, cancel: &CancellationToken) -> Result<(), GitError> {
    if git
        .has_local_config(LocalSetting::LfsLockableReadOnly(false), cancel)
        .await?
    {
        return Ok(());
    }
    configure_repository(git, cancel).await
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
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Only the owner write bit when clearing the flag; group/other bits
        // are left alone. Idempotence is judged on the owner bit.
        let mode = perms.mode();
        if read_only == (mode & 0o222 == 0) && (read_only || mode & 0o200 != 0) {
            return Ok(());
        }
        perms.set_mode(if read_only {
            mode & !0o222
        } else {
            mode | 0o200
        });
    }
    #[cfg(not(unix))]
    {
        if perms.readonly() == read_only {
            return Ok(());
        }
        perms.set_readonly(read_only);
    }
    std::fs::set_permissions(full, perms)
}
