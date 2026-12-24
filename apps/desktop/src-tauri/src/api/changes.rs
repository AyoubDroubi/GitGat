//! The Changes view: status with lockability, staging, commit, diffs.

use std::collections::{HashMap, HashSet};

use barrage_core::{ChangeKind, RepoPath};
use barrage_git::{DEFAULT_MAX_LINES, FileDiff, GitError, OperationSlot::Worktree};
use serde::Serialize;
use tokio::sync::oneshot;

use crate::{
    api::{assets::LocalChanges, repo::join_error},
    error::ApiError,
    state::{AppState, AttributesStamp, Join, LeaderGuard, LockKey, OpenRepo},
};

/// Whether lockability could be resolved. Lockability problems never fail the
/// status call (the list must stay usable); the UI shows a banner instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LockabilityState {
    Ok,
    Unavailable { kind: String, message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeEntry {
    pub path: String,
    /// Index side: `A M D R C T`, or `None`.
    pub staged: Option<String>,
    /// Worktree side: `A M D R C T ?` (`?` = untracked), or `None`.
    pub unstaged: Option<String>,
    pub conflicted: bool,
    pub renamed_from: Option<String>,
    /// Always `false` while lockability is unavailable.
    pub lockable: bool,
    /// Blob id in HEAD (porcelain v2 `hH`); `None` for untracked, conflicted
    /// and index-new entries.
    pub head_oid: Option<String>,
    /// Blob id of the index entry (porcelain v2 `hI`); `None` for untracked
    /// and conflicted entries.
    pub index_oid: Option<String>,
    /// `<mtime ns>:<size>` of the working-tree file, `None` when it is
    /// missing. With `index_oid` it tells the UI whether a diff it holds is
    /// still current, even when the status letters did not change.
    pub worktree_stamp: Option<String>,
}

/// Cheap `stat` of each working-tree file (no content read).
fn worktree_stamps(root: &std::path::Path, paths: &[RepoPath]) -> Vec<Option<String>> {
    paths
        .iter()
        .map(|p| {
            let meta = std::fs::symlink_metadata(root.join(p.as_str())).ok()?;
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            Some(format!("{mtime}:{}", meta.len()))
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusView {
    /// Canonical root this view belongs to.
    pub root: String,
    /// Open counter; a view older than the UI's current one is stale.
    pub generation: u64,
    pub entries: Vec<ChangeEntry>,
    pub lockability: LockabilityState,
}

pub(crate) fn letter(kind: &ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "A",
        ChangeKind::Modified => "M",
        ChangeKind::Deleted => "D",
        ChangeKind::Renamed { .. } => "R",
        ChangeKind::Copied { .. } => "C",
        ChangeKind::TypeChanged => "T",
        ChangeKind::Untracked => "?",
    }
}

fn origin(kind: &Option<ChangeKind>) -> Option<&RepoPath> {
    match kind {
        Some(ChangeKind::Renamed { from } | ChangeKind::Copied { from }) => Some(from),
        _ => None,
    }
}

fn unavailable(e: &GitError) -> LockabilityState {
    LockabilityState::Unavailable {
        kind: e.kind().as_str().to_owned(),
        message: e.to_string(),
    }
}

/// Which of `paths` are lockable, from the default-branch tree. Answers are
/// cached under `(tree OID, info/attributes stamp)`; only paths not yet in
/// the cache are queried. Any failure becomes `Unavailable` (nothing is
/// cached, nothing is claimed lockable).
async fn resolve_lockable(
    state: &AppState,
    repo: &OpenRepo,
    paths: &[RepoPath],
) -> (HashMap<RepoPath, bool>, LockabilityState) {
    if paths.is_empty() {
        return (HashMap::new(), LockabilityState::Ok);
    }
    let tree = match repo.git.default_branch_tree(&repo.cancel).await {
        Ok(tree) => tree,
        Err(e) => return (HashMap::new(), unavailable(&e)),
    };
    let key = AttributesStamp::read(&repo.info_attributes).map(|attributes| LockKey {
        root: repo.root.clone(),
        tree: tree.clone(),
        attributes,
    });
    let (missing, mut known) = state.lock_cache_plan(&key, paths);
    if !missing.is_empty() {
        state.count_lockable_query();
        match barrage_lfs::lockable_paths(&repo.git, &tree, &missing, &repo.cancel).await {
            Ok(found) => {
                let found: HashSet<RepoPath> = found.into_iter().collect();
                let answers: HashMap<RepoPath, bool> = missing
                    .into_iter()
                    .map(|p| {
                        let lockable = found.contains(&p);
                        (p, lockable)
                    })
                    .collect();
                known.extend(answers.iter().map(|(p, v)| (p.clone(), *v)));
                if let Some(key) = &key {
                    state.lock_cache_fill(key, answers);
                }
            }
            Err(e) => return (HashMap::new(), unavailable(&e)),
        }
    }
    (known, LockabilityState::Ok)
}

/// Working-tree status with a lockability flag per entry.
///
/// Single-flight per repository: while one `git status` runs, further callers
/// wait. The caller that started a run always returns with that run's result;
/// callers that joined meanwhile are served by one follow-up run (on a detached
/// task) that starts after they arrived, so a change that landed meanwhile is
/// never missed and two status processes never overlap.
pub async fn status(state: &AppState) -> Result<StatusView, ApiError> {
    match state.status_join() {
        Join::Wait(rx) => rx
            .await
            .unwrap_or_else(|_| Err(ApiError::new("internal", "status run was abandoned"))),
        Join::Lead(mut guard) => {
            let result = run_status(state).await;
            let waiters = guard.take_waiters();
            if !waiters.is_empty() {
                // Callers joined during this run: serve them from a detached task
                // so this caller is never held back by continuous churn.
                let state = state.clone();
                tokio::spawn(async move { serve(state, guard, waiters).await });
            }
            result
        }
    }
}

/// One run per round: serves `waiters` with a run that started after they
/// arrived, then hands off again if more callers joined meanwhile. The flight
/// (and so the single-process guarantee) ends only when nobody is waiting.
async fn serve(
    state: AppState,
    mut guard: LeaderGuard,
    mut waiters: Vec<oneshot::Sender<Result<StatusView, ApiError>>>,
) {
    while !waiters.is_empty() {
        let result = run_status(&state).await;
        for w in waiters {
            let _ = w.send(result.clone());
        }
        waiters = guard.take_waiters();
    }
}

async fn run_status(state: &AppState) -> Result<StatusView, ApiError> {
    let repo = state.current().await?;
    state.count_status_run();
    let started = std::time::Instant::now();
    let changes = repo.git.status(&repo.cancel).await;
    state.record_status_duration(started.elapsed());
    let changes = changes?;
    let local = std::sync::Arc::new(LocalChanges::of(&changes));
    state.with_assets(repo.generation, |cache| cache.local = local);
    let paths: Vec<RepoPath> = changes.iter().map(|c| c.path.clone()).collect();
    let (lockable, lockability) = resolve_lockable(state, &repo, &paths).await;
    let root = repo.root.clone();
    let stamps = tokio::task::spawn_blocking(move || worktree_stamps(&root, &paths))
        .await
        .map_err(super::repo::join_error)?;
    let entries = changes
        .into_iter()
        .zip(stamps)
        .map(|(c, worktree_stamp)| ChangeEntry {
            worktree_stamp,
            head_oid: c.head_oid.clone(),
            index_oid: c.index_oid.clone(),
            staged: c.staged.as_ref().map(|k| letter(k).to_owned()),
            unstaged: c.unstaged.as_ref().map(|k| letter(k).to_owned()),
            renamed_from: origin(&c.staged)
                .or_else(|| origin(&c.unstaged))
                .map(|p| p.as_str().to_owned()),
            conflicted: c.conflicted,
            lockable: lockable.get(&c.path).copied().unwrap_or(false),
            path: c.path.as_str().to_owned(),
        })
        .collect();
    Ok(StatusView {
        root: repo.root.to_string_lossy().into_owned(),
        generation: repo.generation,
        entries,
        lockability,
    })
}

fn parse_paths(paths: &[String]) -> Result<Vec<RepoPath>, ApiError> {
    paths
        .iter()
        .map(|p| RepoPath::parse(p).map_err(ApiError::from))
        .collect()
}

/// git names every untracked file, so an untracked folder in the status is a
/// repository of its own.
fn is_folder(root: &std::path::Path, path: &RepoPath) -> bool {
    std::fs::symlink_metadata(root.join(path.as_str())).is_ok_and(|m| m.is_dir())
}

/// Stages the named files. Naming a conflicted file marks it as resolved.
pub async fn stage(state: &AppState, paths: Vec<String>) -> Result<(), ApiError> {
    let repo = state.current().await?;
    let paths = parse_paths(&paths)?;
    let _busy = state.begin_as(Worktree, "index", &repo.git)?;
    repo.git.stage(&paths, &repo.cancel).await?;
    Ok(())
}

/// What [`stage_all`] did not stage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LeftOut {
    /// Files with conflicts: staging them would mark them as resolved.
    pub conflicts: Vec<String>,
    /// Folders that are repositories of their own: one of them would make
    /// git refuse all the others.
    pub nested: Vec<String>,
}

/// Stages `paths` ("Stage all") except files with conflicts and nested
/// repositories, and returns those. The status is read again here: a merge
/// started in a terminal can have made a conflict that the caller's list does
/// not know of.
pub async fn stage_all(state: &AppState, paths: Vec<String>) -> Result<LeftOut, ApiError> {
    let repo = state.current().await?;
    let mut paths = parse_paths(&paths)?;
    let _busy = state.begin_as(Worktree, "index", &repo.git)?;
    let (mut conflicts, mut untracked) = (HashSet::new(), HashSet::new());
    for change in repo.git.status(&repo.cancel).await? {
        if change.conflicted {
            conflicts.insert(change.path);
        } else if change.unstaged == Some(ChangeKind::Untracked) {
            untracked.insert(change.path);
        }
    }
    let mut left_out = LeftOut::default();
    paths.retain(|path| {
        let list = if conflicts.contains(path) {
            &mut left_out.conflicts
        } else if untracked.contains(path) && is_folder(&repo.root, path) {
            &mut left_out.nested
        } else {
            return true;
        };
        list.push(path.as_str().to_owned());
        false
    });
    repo.git.stage(&paths, &repo.cancel).await?;
    Ok(left_out)
}

pub async fn unstage(state: &AppState, paths: Vec<String>) -> Result<(), ApiError> {
    let repo = state.current().await?;
    let paths = parse_paths(&paths)?;
    let _busy = state.begin_as(Worktree, "index", &repo.git)?;
    repo.git.unstage(&paths, &repo.cancel).await?;
    Ok(())
}

/// Reverts working-tree changes of tracked files; never deletes untracked
/// files (`untracked_discard`).
pub async fn discard(state: &AppState, paths: Vec<String>) -> Result<(), ApiError> {
    let repo = state.current().await?;
    let parsed = parse_paths(&paths)?;
    let _busy = state.begin_as(Worktree, "discard", &repo.git)?;
    let result = repo.git.discard(&parsed, &repo.cancel).await;
    let (detail, outcome) = match &result {
        Ok(()) => (format!("{} file(s)", parsed.len()), "ok".to_owned()),
        Err(e) => (
            format!("{} file(s)", parsed.len()),
            e.kind().as_str().to_owned(),
        ),
    };
    journal(state, &repo, "discard", detail, outcome).await;
    result?;
    Ok(())
}

/// Commits the index; returns the full commit id. The message is passed to
/// git and is never written to the journal.
pub async fn commit(state: &AppState, message: &str) -> Result<String, ApiError> {
    let repo = state.current().await?;
    let _busy = state.begin_as(Worktree, "commit", &repo.git)?;
    let result = repo.git.commit(message, &repo.cancel).await;
    let (detail, outcome) = match &result {
        Ok(sha) => (sha.clone(), "ok".to_owned()),
        Err(e) => (String::new(), e.kind().as_str().to_owned()),
    };
    journal(state, &repo, "commit", detail, outcome).await;
    Ok(result?)
}

/// Diff of one file, capped at 5,000 lines unless `full` ("show full diff").
pub async fn diff(
    state: &AppState,
    path: &str,
    staged: bool,
    full: bool,
) -> Result<FileDiff, ApiError> {
    let repo = state.current().await?;
    let path = RepoPath::parse(path)?;
    let limit = if full { None } else { Some(DEFAULT_MAX_LINES) };
    Ok(repo
        .git
        .diff_file_with_limit(&path, staged, limit, &repo.cancel)
        .await?)
}

/// Best-effort journal write: a failing journal never fails the operation.
pub(crate) async fn journal(
    state: &AppState,
    repo: &OpenRepo,
    operation: &str,
    detail: String,
    outcome: String,
) {
    let store = state.store();
    let entry = barrage_store::JournalEntry {
        repo: repo.root.clone(),
        operation: operation.to_owned(),
        detail,
        outcome,
    };
    let _ = tokio::task::spawn_blocking(move || {
        store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .journal_append(&entry)
    })
    .await
    .map_err(join_error);
}
