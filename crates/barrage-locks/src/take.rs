//! Taking and giving back locks, the same way in Gate and in `barrage`.

use std::collections::HashSet;
use std::time::Duration;

use barrage_core::RepoPath;
use barrage_git::{GitCli, GitError};
use barrage_lfs::lockable_paths;
use tokio::time::{Instant, sleep};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{HeldLock, KeeperClient, LockError, is_old_copy};

/// For how long a request without an answer is repeated.
const SETTLE_LIMIT: Duration = Duration::from_secs(30);
const LONGEST_PAUSE: Duration = Duration::from_secs(8);

#[derive(Debug, thiserror::Error)]
pub enum Refusal {
    #[error(transparent)]
    Lock(#[from] LockError),
    #[error("some files are not protected, so they need no lock")]
    NotProtected(Vec<RepoPath>),
    /// Somebody changed them on the default branch: pull first.
    #[error("a newer version of some files is on the default branch")]
    OldCopy(Vec<RepoPath>),
    /// Nobody could say whether the copies here are current.
    #[error("the default branch could not be compared: {0}")]
    NotCompared(GitError),
}

/// Why the locks were not taken.
#[derive(Debug)]
pub struct NotTaken {
    pub why: Refusal,
    /// Locks that are held all the same: those from before, under their new
    /// ids, and those that could not be given back.
    pub still_held: Vec<HeldLock>,
}

impl From<Refusal> for NotTaken {
    fn from(why: Refusal) -> Self {
        Self {
            why,
            still_held: Vec::new(),
        }
    }
}

/// Locks all of `paths` or none, and only copies that are not old. `held`
/// names those that this person holds already, here or on another computer:
/// they stay locked whatever happens, because work may depend on them.
///
/// Locking moves a lock of the same person here, so files that are `held` are
/// compared before that too. Refused then, nothing has moved.
///
/// The lock comes first and the comparison second. The other way round,
/// somebody could merge a new version between the two.
pub async fn take(
    client: &KeeperClient,
    repo: Uuid,
    git: &GitCli,
    paths: &[RepoPath],
    note: Option<&str>,
    held: &HashSet<RepoPath>,
    cancel: &CancellationToken,
) -> Result<Vec<HeldLock>, NotTaken> {
    let open = not_protected(git, paths, cancel).await;
    let open = open.map_err(Refusal::NotCompared)?;
    if !open.is_empty() {
        return Err(Refusal::NotProtected(open).into());
    }
    let before: Vec<RepoPath> = paths
        .iter()
        .filter(|path| held.contains(path))
        .cloned()
        .collect();
    if !before.is_empty() {
        let old = old_copies(git, &before, cancel).await;
        let old = old.map_err(Refusal::NotCompared)?;
        if !old.is_empty() {
            return Err(Refusal::OldCopy(old).into());
        }
    }
    let taken = settled(|| client.lock(repo, paths, note)).await;
    let taken = taken.map_err(Refusal::from)?;
    let why = match old_copies(git, paths, cancel).await {
        Ok(old) if old.is_empty() => return Ok(taken),
        Ok(old) => Refusal::OldCopy(old),
        Err(error) => Refusal::NotCompared(error),
    };
    let (mut still_held, new): (Vec<_>, Vec<_>) = taken
        .into_iter()
        .partition(|lock| held.contains(&lock.path));
    if !new.is_empty() && give_back(client, repo, &new).await.is_err() {
        still_held.extend(new);
    }
    Err(NotTaken { why, still_held })
}

/// Releases these grants. One that is gone already counts as released.
pub async fn give_back(
    client: &KeeperClient,
    repo: Uuid,
    held: &[HeldLock],
) -> Result<(), LockError> {
    let ids: HashSet<Uuid> = held.iter().map(|lock| lock.id).collect();
    let mut rest = held.to_vec();
    loop {
        match settled(|| client.unlock(repo, &rest)).await {
            Ok(_) => return Ok(()),
            // All or nothing: without those that changed it goes through.
            Err(LockError::Changed(_)) => {
                let there = client.list(repo).await?;
                let before = rest.len();
                rest = there
                    .into_iter()
                    .filter(|lock| ids.contains(&lock.id))
                    .collect();
                if rest.is_empty() {
                    return Ok(());
                }
                if rest.len() >= before {
                    return Err(LockError::Changed(rest));
                }
            }
            Err(error) => return Err(error),
        }
    }
}

async fn not_protected(
    git: &GitCli,
    paths: &[RepoPath],
    cancel: &CancellationToken,
) -> Result<Vec<RepoPath>, GitError> {
    let tree = git.default_branch_tree(cancel).await?;
    let protected = lockable_paths(git, &tree, paths, cancel).await?;
    let protected: HashSet<&RepoPath> = protected.iter().collect();
    Ok(paths
        .iter()
        .filter(|path| !protected.contains(path))
        .cloned()
        .collect())
}

async fn old_copies(
    git: &GitCli,
    paths: &[RepoPath],
    cancel: &CancellationToken,
) -> Result<Vec<RepoPath>, GitError> {
    git.fetch(cancel).await?;
    let versions = git.branch_versions(paths, cancel).await?;
    Ok(paths
        .iter()
        .zip(&versions)
        .filter(|(_, versions)| is_old_copy(versions))
        .map(|(path, _)| path.clone())
        .collect())
}

/// Repeats a request until it is answered: Keeper may finish it after a list
/// was read, so no list tells. Both kinds are safe to repeat.
async fn settled<F>(mut ask: impl FnMut() -> F) -> Result<Vec<HeldLock>, LockError>
where
    F: Future<Output = Result<Vec<HeldLock>, LockError>>,
{
    let end = Instant::now() + SETTLE_LIMIT;
    let mut pause = Duration::from_secs(1);
    let mut is_open = false;
    loop {
        let answer = ask().await;
        is_open |= matches!(answer, Err(LockError::OutcomeUnknown));
        // These say nothing about the request that had no answer.
        let says_nothing = matches!(
            answer,
            Err(LockError::OutcomeUnknown
                | LockError::Offline
                | LockError::TooMany
                | LockError::SignInNeeded)
        );
        if !(is_open && says_nothing) {
            return answer;
        }
        if Instant::now() + pause >= end {
            return Err(LockError::OutcomeUnknown);
        }
        sleep(pause).await;
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}
