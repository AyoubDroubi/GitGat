//! The protected files of a repository, for the Assets screen and the CLI.

use std::{
    collections::{BTreeMap, HashSet},
    io,
    path::Path,
};

use barrage_core::{AssetKind, RepoPath, asset_kind, level_of_actor};
use barrage_git::{BlobRead, GitCli, GitError, read_blobs};
use barrage_process::ProcessError;
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{
    lockable_paths,
    pointer::{MAX_POINTER_BYTES, pointer_size},
};

/// One protected file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub path: RepoPath,
    /// Display only.
    pub kind: AssetKind,
    /// Size of the real file, read from the LFS pointer when it is one. For a
    /// file on the default branch this is its size there, whatever the local
    /// copy looks like. `None` when it cannot be known without a download
    /// (partial clone) or the local file cannot be read.
    pub size: Option<u64>,
    /// In the working tree but not on the default branch.
    pub is_new: bool,
    /// For a level actor, the level it belongs to (`Content/Maps/Town.umap`)
    /// where the path tells it.
    pub level: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetList {
    /// The remote-tracking branch the rules and files come from (`origin/main`).
    pub source: String,
    /// Tree id of that branch. The list cannot change while this, the index
    /// and the working tree stay the same.
    pub tree: String,
    /// Sorted by path, ignoring case.
    pub assets: Vec<Asset>,
    /// Files whose names cannot be used, so that nobody can tell whether they
    /// are protected. Not a part of `assets`; show them.
    pub unlisted: Vec<UnlistedFile>,
}

/// A file [`list_assets`] could not check because of its name (not UTF-8, a
/// backslash, a drive-like start).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnlistedFile {
    /// Text to show; what is not text in the name is escaped (`caf\xE9`).
    pub name: String,
    /// In the working tree but not on the default branch.
    pub is_new: bool,
}

enum Origin {
    /// Blob id on the default branch.
    Tree(String),
    Worktree,
}

/// Every lockable file of the default branch, plus every lockable file of the
/// working tree that is not on it (untracked and not ignored, staged, or
/// committed on another branch).
///
/// The rules are those of [`lockable_paths`], so this fails closed: whatever
/// cannot be read is an error and never a shorter list. Only a file name that
/// cannot be used is reported in `unlisted` instead. The number of git
/// processes does not depend on the number of files, and no blob larger than
/// an LFS pointer is read. Writes nothing.
pub async fn list_assets(git: &GitCli, cancel: &CancellationToken) -> Result<AssetList, GitError> {
    let source = git.default_branch(cancel).await?;
    let tree = git.default_branch_tree(cancel).await?;

    let mut paths = Vec::new();
    let mut origins = Vec::new();
    let on_branch = git.tree_files(&tree, cancel).await?;
    for file in on_branch.files {
        paths.push(file.path);
        origins.push(Origin::Tree(file.oid));
    }
    let mut seen: HashSet<RepoPath> = paths.iter().cloned().collect();
    let in_worktree = git.worktree_files(cancel).await?;
    for path in in_worktree.files {
        // Case-insensitive, like the lock key: a file that only changed the
        // case of its name is not a new one.
        if seen.insert(path.clone()) {
            paths.push(path);
            origins.push(Origin::Worktree);
        }
    }
    drop(seen);
    let unlisted = unlisted(on_branch.unusable, in_worktree.unusable);

    let lockable: HashSet<RepoPath> = lockable_paths(git, &tree, &paths, cancel)
        .await?
        .into_iter()
        .collect();
    let found: Vec<(RepoPath, Origin)> = paths
        .into_iter()
        .zip(origins)
        .filter(|(path, _)| lockable.contains(path))
        .collect();

    let root = git.root().to_path_buf();
    let cancel = cancel.clone();
    let assets = tokio::task::spawn_blocking(move || describe(&root, found, &cancel))
        .await
        .unwrap_or_else(|e| match e.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            Err(_) => Err(ProcessError::Cancelled.into()),
        })?;
    Ok(AssetList {
        source,
        tree,
        assets,
        unlisted,
    })
}

/// Every name once, sorted.
fn unlisted(on_branch: Vec<String>, in_worktree: Vec<String>) -> Vec<UnlistedFile> {
    let mut names: BTreeMap<String, bool> = in_worktree.into_iter().map(|n| (n, true)).collect();
    names.extend(on_branch.into_iter().map(|n| (n, false)));
    names
        .into_iter()
        .map(|(name, is_new)| UnlistedFile { name, is_new })
        .collect()
}

/// Adds sizes and kinds. Blocking (reads objects and files).
fn describe(
    root: &Path,
    found: Vec<(RepoPath, Origin)>,
    cancel: &CancellationToken,
) -> Result<Vec<Asset>, GitError> {
    let oids: Vec<String> = found
        .iter()
        .filter_map(|(_, origin)| match origin {
            Origin::Tree(oid) => Some(oid.clone()),
            Origin::Worktree => None,
        })
        .collect();
    let mut blobs = read_blobs(root, &oids, MAX_POINTER_BYTES, cancel)?.into_iter();

    let mut assets = Vec::with_capacity(found.len());
    for (path, origin) in found {
        match origin {
            Origin::Tree(_) => {
                let size = match blobs.next() {
                    Some(BlobRead::Large(size)) => Some(size),
                    Some(BlobRead::Small(bytes)) => Some(real_size(&bytes)),
                    Some(BlobRead::Missing) | None => None,
                };
                assets.push(asset(path, size, false));
            }
            Origin::Worktree => {
                if cancel.is_cancelled() {
                    return Err(ProcessError::Cancelled.into());
                }
                assets.extend(new_asset(root, path));
            }
        }
    }
    assets.sort_by(|a, b| (a.path.key(), a.path.as_str()).cmp(&(b.path.key(), b.path.as_str())));
    Ok(assets)
}

fn asset(path: RepoPath, size: Option<u64>, is_new: bool) -> Asset {
    Asset {
        kind: asset_kind(&path),
        level: level_of_actor(&path),
        path,
        size,
        is_new,
    }
}

/// The asset at `path` of the working tree at `root`, for a protected file
/// that is not on the default branch. `None` when it is deleted from disk or
/// a submodule. Reads the file system.
pub fn new_asset(root: &Path, path: RepoPath) -> Option<Asset> {
    let size = worktree_size(&root.join(path.as_str())).transpose()?.ok();
    Some(asset(path, size, true))
}

fn real_size(bytes: &[u8]) -> u64 {
    pointer_size(bytes).unwrap_or(bytes.len() as u64)
}

/// Size of a file on disk, following an LFS pointer that was not downloaded;
/// `None` if there is no file (or a directory) at `full`.
fn worktree_size(full: &Path) -> io::Result<Option<u64>> {
    let meta = match std::fs::symlink_metadata(full) {
        Ok(meta) => meta,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    if meta.is_dir() {
        return Ok(None);
    }
    if meta.is_file() && meta.len() <= MAX_POINTER_BYTES {
        return Ok(Some(real_size(&std::fs::read(full)?)));
    }
    Ok(Some(meta.len()))
}
