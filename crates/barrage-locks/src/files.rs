//! Which files are read-only: the protected ones that are not locked here.

use std::collections::HashSet;

use barrage_core::{ChangeKind, FileChange, RepoPath};
use barrage_git::{GitCli, GitError};
use barrage_lfs::{lockable_paths, set_read_only};
use barrage_process::ProcessError;
use tokio_util::sync::CancellationToken;

use crate::{Grants, Holder, Holders, LinkState, Snapshot};

/// What [`apply`] or [`release_all`] left behind.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// Protected files that are read-only now.
    pub read_only: usize,
    /// Protected files that can be written now.
    pub writable: usize,
    /// Changed without a lock: left as they are, so that no work is stuck.
    pub kept_changed: Vec<RepoPath>,
    /// Files whose flag could not be set, and why.
    pub failed: Vec<(RepoPath, String)>,
}

/// Every path of a change. A rename has two.
pub(crate) fn paths_of(change: &FileChange) -> impl Iterator<Item = &RepoPath> {
    let renamed = [&change.staged, &change.unstaged]
        .into_iter()
        .filter_map(|kind| match kind {
            Some(ChangeKind::Renamed { from }) => Some(from),
            _ => None,
        });
    std::iter::once(&change.path).chain(renamed)
}

/// Makes protected files read-only unless they are locked here. Changes no
/// content and never touches a file that has changes. While it is not known who
/// holds a file, its flag stays as it is; with the service away, the locks last
/// heard of count.
pub async fn apply(
    git: &GitCli,
    locks: &Snapshot,
    grants: &Grants,
    cancel: &CancellationToken,
) -> Result<Applied, GitError> {
    if locks.fetched_at.is_none()
        || matches!(locks.state, LinkState::NotLinked | LinkState::NoAccess)
    {
        return Ok(Applied::default());
    }
    let protected = protected_files(git, cancel).await?;
    // Last, so that it is as new as can be.
    let changes = git.status(cancel).await?;
    let changed: HashSet<&RepoPath> = changes.iter().flat_map(paths_of).collect();

    let holders = Holders::new(locks, grants);
    let (mut closed, mut open, mut kept_changed) = (Vec::new(), Vec::new(), Vec::new());
    for path in protected {
        match holders.of(&path) {
            Holder::Here(_) => open.push(path),
            Holder::NotKnown => {}
            _ if changed.contains(&path) => kept_changed.push(path),
            _ => closed.push(path),
        }
    }
    let mut applied = set(git, closed, open).await?;
    applied.kept_changed = kept_changed;
    Ok(applied)
}

/// Makes every protected file writable again, for a repository that no longer
/// uses locks.
pub async fn release_all(git: &GitCli, cancel: &CancellationToken) -> Result<Applied, GitError> {
    let protected = protected_files(git, cancel).await?;
    set(git, Vec::new(), protected).await
}

async fn protected_files(
    git: &GitCli,
    cancel: &CancellationToken,
) -> Result<Vec<RepoPath>, GitError> {
    let tree = git.default_branch_tree(cancel).await?;
    let files = git.worktree_files(cancel).await?.files;
    lockable_paths(git, &tree, &files, cancel).await
}

async fn set(
    git: &GitCli,
    closed: Vec<RepoPath>,
    open: Vec<RepoPath>,
) -> Result<Applied, GitError> {
    let root = git.root().to_path_buf();
    let work = move || {
        let count = closed.len();
        let mut failed = set_read_only(&root, &closed, true);
        let read_only = count - failed.len();
        let not_opened = set_read_only(&root, &open, false);
        let writable = open.len() - not_opened.len();
        failed.extend(not_opened);
        Applied {
            read_only,
            writable,
            kept_changed: Vec::new(),
            failed: failed
                .into_iter()
                .map(|(path, error)| (path, error.to_string()))
                .collect(),
        }
    };
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| match e.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            Err(_) => ProcessError::Cancelled.into(),
        })
}
