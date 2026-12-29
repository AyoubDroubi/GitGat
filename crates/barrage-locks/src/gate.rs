//! Which changes need a lock that is not held here.

use std::collections::HashSet;

use barrage_core::{ChangeKind, FileChange, RepoPath};
use barrage_git::{BranchVersions, GitCli, GitError};
use barrage_lfs::lockable_paths;
use tokio_util::sync::CancellationToken;

use crate::{Grants, Holder, Holders, Snapshot};

/// Which content of the changes is meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
    /// What a commit would record.
    Staged,
    /// What staging would record.
    OnDisk,
}

/// A protected file that is changed without its lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    pub path: RepoPath,
    /// Never [`Holder::Here`].
    pub held_by: Holder,
}

/// The protected files among `changes`. Those whose content is the one of the
/// default branch are not: they change nothing for anybody, as when a merge
/// from it is concluded.
pub async fn protected_changes(
    git: &GitCli,
    changes: &[FileChange],
    content: Content,
    cancel: &CancellationToken,
) -> Result<Vec<RepoPath>, GitError> {
    // The path, and the blob a commit would give it. `None`: gone.
    let mut found: Vec<(RepoPath, Option<String>)> = Vec::new();
    let mut to_read = Vec::new();
    for change in changes {
        let kind = match content {
            Content::Staged => &change.staged,
            Content::OnDisk => &change.unstaged,
        };
        if kind.is_none() && !change.conflicted {
            continue;
        }
        if let Some(ChangeKind::Renamed { from }) = kind {
            found.push((from.clone(), None));
        }
        match content {
            Content::Staged if matches!(kind, Some(ChangeKind::Deleted)) => {
                found.push((change.path.clone(), None));
            }
            // Unmerged, it has no id, which no file of a branch equals.
            Content::Staged => {
                let blob = change.index_oid.clone().unwrap_or_default();
                found.push((change.path.clone(), Some(blob)));
            }
            Content::OnDisk => to_read.push(change.path.clone()),
        }
    }
    if found.is_empty() && to_read.is_empty() {
        return Ok(Vec::new());
    }
    let tree = git.default_branch_tree(cancel).await?;
    let all: Vec<RepoPath> = found
        .iter()
        .map(|(path, _)| path)
        .chain(&to_read)
        .cloned()
        .collect();
    let lockable: HashSet<RepoPath> = lockable_paths(git, &tree, &all, cancel)
        .await?
        .into_iter()
        .collect();
    if lockable.is_empty() {
        return Ok(Vec::new());
    }
    // Reads the files, so only the protected ones.
    to_read.retain(|path| lockable.contains(path));
    let on_disk = git.disk_blobs(&to_read, cancel).await?;
    found.extend(to_read.into_iter().zip(on_disk));

    let on_default = git.tree_blobs(&tree, cancel).await?;
    let mut seen = HashSet::new();
    Ok(found
        .into_iter()
        .filter(|(path, blob)| lockable.contains(path) && on_default.get(path) != blob.as_ref())
        .map(|(path, _)| path)
        .filter(|path| seen.insert(path.clone()))
        .collect())
}

/// Those of `protected` that are not locked here.
pub fn missing_locks(protected: Vec<RepoPath>, locks: &Snapshot, grants: &Grants) -> Vec<Missing> {
    let holders = Holders::new(locks, grants);
    protected
        .into_iter()
        .filter_map(|path| match holders.of(&path) {
            Holder::Here(_) => None,
            held_by => Some(Missing { path, held_by }),
        })
        .collect()
}

/// Whether the copy here is behind the default branch: that changed the file
/// after the current branch left it, and the current branch has not got it.
/// Work on an old copy cannot be merged later.
pub fn is_old_copy(versions: &BranchVersions) -> bool {
    versions.at_default.is_some()
        && versions.at_default != versions.at_merge_base
        && versions.at_default != versions.at_head
}
