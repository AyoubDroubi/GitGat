//! The Changes view: status with lockability, staging, commit, diffs.

use std::collections::{HashMap, HashSet};

use barrage_core::{ChangeKind, RepoPath};
use barrage_git::{DEFAULT_MAX_LINES, FileDiff, GitError};
use serde::Serialize;

use crate::{
    api::repo::join_error,
    error::{ApiError, git_error_kind},
    state::{AppState, AttributesStamp, LockKey, OpenRepo},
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusView {
    pub entries: Vec<ChangeEntry>,
    pub lockability: LockabilityState,
}

fn letter(kind: &ChangeKind) -> &'static str {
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
        kind: git_error_kind(e).to_owned(),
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
pub async fn status(state: &AppState) -> Result<StatusView, ApiError> {
    let repo = state.current().await?;
    let changes = repo.git.status(&repo.cancel).await?;
    let paths: Vec<RepoPath> = changes.iter().map(|c| c.path.clone()).collect();
    let (lockable, lockability) = resolve_lockable(state, &repo, &paths).await;
    let entries = changes
        .into_iter()
        .map(|c| ChangeEntry {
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

pub async fn stage(state: &AppState, paths: Vec<String>) -> Result<(), ApiError> {
    let repo = state.current().await?;
    let paths = parse_paths(&paths)?;
    repo.git.stage(&paths, &repo.cancel).await?;
    Ok(())
}

pub async fn unstage(state: &AppState, paths: Vec<String>) -> Result<(), ApiError> {
    let repo = state.current().await?;
    let paths = parse_paths(&paths)?;
    repo.git.unstage(&paths, &repo.cancel).await?;
    Ok(())
}

/// Reverts working-tree changes of tracked files; never deletes untracked
/// files (`untracked_discard`).
pub async fn discard(state: &AppState, paths: Vec<String>) -> Result<(), ApiError> {
    let repo = state.current().await?;
    let parsed = parse_paths(&paths)?;
    let result = repo.git.discard(&parsed, &repo.cancel).await;
    let (detail, outcome) = match &result {
        Ok(()) => (format!("{} file(s)", parsed.len()), "ok".to_owned()),
        Err(e) => (
            format!("{} file(s)", parsed.len()),
            git_error_kind(e).to_owned(),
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
    let _busy = state.begin("commit")?;
    let result = repo.git.commit(message, &repo.cancel).await;
    let (detail, outcome) = match &result {
        Ok(sha) => (sha.clone(), "ok".to_owned()),
        Err(e) => (String::new(), git_error_kind(e).to_owned()),
    };
    journal(state, &repo, "commit", detail, outcome).await;
    Ok(result?)
}

/// Diff of one file. `max_lines` defaults to 5,000; a larger value (the
/// "show full diff" action) lifts the cap.
pub async fn diff(
    state: &AppState,
    path: &str,
    staged: bool,
    max_lines: Option<usize>,
) -> Result<FileDiff, ApiError> {
    let repo = state.current().await?;
    let path = RepoPath::parse(path)?;
    let limit = max_lines.unwrap_or(DEFAULT_MAX_LINES);
    Ok(repo
        .git
        .diff_file_with_limit(&path, staged, Some(limit), &repo.cancel)
        .await?)
}

/// Best-effort journal write: a failing journal never fails the operation.
async fn journal(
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
