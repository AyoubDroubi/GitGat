//! The Changes view: status with lockability, staging, commit, diffs.

use std::collections::{HashMap, HashSet};

use barrage_core::{ChangeKind, FileChange, RepoPath};
use barrage_git::{
    AffectedFile, DEFAULT_MAX_LINES, DiffLine, Discarded, FileDiff, FileState, GitError, Kept,
    LineAction, Merging, OperationSlot::Worktree, Replaced, Side, Unfinished, Versions,
};
use serde::{Deserialize, Serialize};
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
    /// The level that the file is a part of.
    pub level: Option<String>,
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
    /// Files should go to Git LFS, but git has no filter for it.
    pub lfs_missing: bool,
    /// What a switch or pull that did not finish left among `entries`.
    pub unfinished: Option<Unfinished>,
    /// Why that could not be told. The list is complete all the same.
    pub unfinished_error: Option<String>,
    /// A merge with conflicts, or what another program began.
    pub merging: Option<Merging>,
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
/// Single-flight per open repository: while one `git status` runs, further callers
/// wait. The caller that started a run always returns with that run's result;
/// callers that joined meanwhile are served by one follow-up run (on a detached
/// task) that starts after they arrived, so a change that landed meanwhile is
/// never missed and two status processes never overlap.
pub async fn status(state: &AppState, repo: u64) -> Result<StatusView, ApiError> {
    let repo = state.repo(repo).await?;
    match state.status_join(repo.generation) {
        Join::Wait(rx) => rx
            .await
            .unwrap_or_else(|_| Err(ApiError::new("internal", "status run was abandoned"))),
        Join::Lead(mut guard) => {
            let result = run_status(state, &repo).await;
            let waiters = guard.take_waiters();
            if !waiters.is_empty() {
                // Callers joined during this run: serve them from a detached task
                // so this caller is never held back by continuous churn.
                let state = state.clone();
                tokio::spawn(async move { serve(state, repo, guard, waiters).await });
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
    repo: OpenRepo,
    mut guard: LeaderGuard,
    mut waiters: Vec<oneshot::Sender<Result<StatusView, ApiError>>>,
) {
    while !waiters.is_empty() {
        let result = run_status(&state, &repo).await;
        for w in waiters {
            let _ = w.send(result.clone());
        }
        waiters = guard.take_waiters();
    }
}

async fn run_status(state: &AppState, repo: &OpenRepo) -> Result<StatusView, ApiError> {
    state.count_status_run();
    let started = std::time::Instant::now();
    let changes = repo.git.status(&repo.cancel).await;
    state.record_status_duration(started.elapsed());
    let changes = changes?;
    let local = std::sync::Arc::new(LocalChanges::of(&changes));
    state.with_assets(repo.generation, |cache| cache.local = local);
    let paths: Vec<RepoPath> = changes.iter().map(|c| c.path.clone()).collect();
    let (lockable, lockability) = resolve_lockable(state, repo, &paths).await;
    let (unfinished, lfs_missing, merging) = tokio::join!(
        repo.git.unfinished(&changes, &repo.cancel),
        repo.git.lfs_missing(&repo.cancel),
        repo.git.merging(&repo.cancel)
    );
    // Staging asks again, and refuses when it can't be told.
    let lfs_missing = lfs_missing.unwrap_or(false);
    let (unfinished, unfinished_error) = match unfinished {
        Ok(found) => (found, None),
        Err(e) => (None, Some(e.user_message())),
    };
    let (merging, unfinished_error) = match merging {
        Ok(merging) => (merging, unfinished_error),
        // Not told as "no merge": the files would look like plain changes.
        Err(e) => (None, unfinished_error.or_else(|| Some(e.user_message()))),
    };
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
            level: barrage_core::level_of(&c.path),
            path: c.path.as_str().to_owned(),
        })
        .collect();
    Ok(StatusView {
        root: repo.root.to_string_lossy().into_owned(),
        generation: repo.generation,
        entries,
        lockability,
        lfs_missing,
        unfinished,
        unfinished_error,
        merging,
    })
}

pub(crate) fn parse_paths(paths: &[String]) -> Result<Vec<RepoPath>, ApiError> {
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
/// Returns the staged versions that this replaced, for [`undo_stage`].
pub async fn stage(
    state: &AppState,
    repo: u64,
    paths: Vec<String>,
) -> Result<Vec<Replaced>, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "index").await?;
    let paths = parse_paths(&paths)?;
    Ok(repo.git.stage_again(&paths, &repo.cancel).await?.1)
}

/// Stages the versions again that a `stage` replaced; the folder is left
/// alone. Returns the files that have another staged version by now.
pub async fn undo_stage(
    state: &AppState,
    repo: u64,
    files: Vec<Replaced>,
) -> Result<Vec<String>, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "index").await?;
    let left = repo.git.undo_stage(&files, &repo.cancel).await?;
    Ok(left.iter().map(|p| p.as_str().to_owned()).collect())
}

/// The files a switch or pull that did not finish left, by path. None if that
/// cannot be told: the status then says so ([`StatusView::unfinished_error`]).
/// `changes` is the whole status.
async fn left_over(repo: &OpenRepo, changes: &[FileChange]) -> Vec<(RepoPath, AffectedFile)> {
    let found = repo.git.unfinished(changes, &repo.cancel).await;
    let files = found.ok().flatten().map(|u| u.files).unwrap_or_default();
    files
        .into_iter()
        .filter_map(|f| Some((RepoPath::parse(&f.path).ok()?, f)))
        .collect()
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
    /// Files a switch or pull that did not finish left: committing them would
    /// undo or repeat somebody's work.
    pub left_over: Vec<String>,
    /// Staged versions that this replaced, for [`undo_stage`].
    pub replaced: Vec<Replaced>,
}

/// Stages `paths` ("Stage all") except files with conflicts, nested
/// repositories and files left over by a switch or pull, and returns those. The status is read again here: a merge
/// started in a terminal can have made a conflict that the caller's list does
/// not know of.
pub async fn stage_all(
    state: &AppState,
    repo: u64,
    paths: Vec<String>,
) -> Result<LeftOut, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "index").await?;
    let mut paths = parse_paths(&paths)?;
    let (mut conflicts, mut untracked) = (HashSet::new(), HashSet::new());
    let changes = repo.git.status(&repo.cancel).await?;
    let left_by_it = left_over(&repo, &changes).await;
    for change in changes {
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
        } else if left_by_it.iter().any(|(p, _)| p == path) {
            &mut left_out.left_over
        } else {
            return true;
        };
        list.push(path.as_str().to_owned());
        false
    });
    left_out.replaced = repo.git.stage_again(&paths, &repo.cancel).await?.1;
    Ok(left_out)
}

pub async fn unstage(
    state: &AppState,
    repo: u64,
    paths: Vec<String>,
) -> Result<Vec<Replaced>, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "index").await?;
    let paths = parse_paths(&paths)?;
    Ok(repo.git.unstage_again(&paths, &repo.cancel).await?.1)
}

/// What a discard did. With `failed`, some files are as they were.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscardView {
    /// What [`undo_discard`] can bring back.
    pub discarded: Option<Discarded>,
    pub failed: Option<ApiError>,
}

/// Reverts working-tree changes of tracked files; never deletes untracked
/// files (`untracked_discard`). An error means that nothing was discarded.
pub async fn discard(
    state: &AppState,
    repo: u64,
    paths: Vec<String>,
) -> Result<DiscardView, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "discard").await?;
    let parsed = parse_paths(&paths)?;
    let done = repo.git.discard_kept(&parsed, &repo.cancel).await;
    discarded(state, &repo, "discard", count(&parsed), done).await
}

/// Takes new files out of the folder. They are kept, as in [`discard`].
pub async fn put_away(
    state: &AppState,
    repo: u64,
    paths: Vec<String>,
) -> Result<DiscardView, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "discard").await?;
    let parsed = parse_paths(&paths)?;
    let done = repo.git.put_away(&parsed, &repo.cancel).await;
    discarded(state, &repo, "put_away", count(&parsed), done).await
}

/// Last messages offered for a new commit.
const LAST_MESSAGES: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitHelp {
    /// `None`: git does not know it yet, and refuses to commit.
    pub name: Option<String>,
    pub email: Option<String>,
    /// The person's own last messages, whole.
    pub messages: Vec<String>,
    pub template: Option<String>,
}

pub async fn commit_help(state: &AppState, repo: u64) -> Result<CommitHelp, ApiError> {
    let repo = state.repo(repo).await?;
    let who = repo.git.identity(&repo.cancel).await?;
    Ok(CommitHelp {
        name: who.name,
        email: who.email,
        messages: repo.git.last_messages(LAST_MESSAGES, &repo.cancel).await?,
        template: repo.git.commit_template(&repo.cancel).await?,
    })
}

/// Who commits in this repository. Neither goes into the journal.
pub async fn set_identity(
    state: &AppState,
    repo: u64,
    name: &str,
    email: &str,
) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "index").await?;
    Ok(repo.git.set_identity(name, email, &repo.cancel).await?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinesTo {
    Stage,
    Unstage,
    Discard,
}

/// Stages, unstages or discards single lines, as the diff showed them.
pub async fn change_lines(
    state: &AppState,
    repo: u64,
    path: &str,
    to: LinesTo,
    lines: Vec<DiffLine>,
) -> Result<DiscardView, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "index").await?;
    let parsed = parse_paths(&[path.to_owned()])?;
    let (action, what) = match to {
        LinesTo::Stage => (LineAction::Stage, "stage_lines"),
        LinesTo::Unstage => (LineAction::Unstage, "unstage_lines"),
        LinesTo::Discard => (LineAction::Discard, "discard_lines"),
    };
    let done = repo
        .git
        .change_lines(&parsed[0], action, &lines, &repo.cancel)
        .await;
    discarded(state, &repo, what, count(&parsed), done).await
}

/// Every discard that can still be taken back, the latest first.
pub async fn kept(state: &AppState, repo: u64) -> Result<Vec<Kept>, ApiError> {
    Ok(state.repo(repo).await?.git.kept().await?)
}

/// [`undo_discard`] also in place of newer versions, which are kept in turn:
/// `discarded` says where.
pub async fn undo_discard_over(
    state: &AppState,
    repo: u64,
    id: String,
) -> Result<DiscardView, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "discard").await?;
    let done = repo.git.undo_discard_over(&id).await;
    discarded(state, &repo, "undo_discard_over", id, done).await
}

fn count(paths: &[RepoPath]) -> String {
    format!("{} file(s)", paths.len())
}

async fn discarded(
    state: &AppState,
    repo: &OpenRepo,
    what: &'static str,
    detail: String,
    (result, discarded): (Result<(), GitError>, Option<Discarded>),
) -> Result<DiscardView, ApiError> {
    let outcome = match &result {
        Ok(()) => "ok",
        Err(e) => e.kind().as_str(),
    };
    journal(state, repo, what, detail, outcome.to_owned()).await;
    match result {
        Err(e) if discarded.is_none() => Err(e.into()),
        result => Ok(DiscardView {
            discarded,
            failed: result.err().map(ApiError::from),
        }),
    }
}

/// Brings back what [`discard`] threw away. Returns the files that somebody
/// changed since, which are left as they are.
pub async fn undo_discard(
    state: &AppState,
    repo: u64,
    id: String,
) -> Result<Vec<String>, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "discard").await?;
    let result = repo.git.undo_discard(&id).await;
    let outcome = match &result {
        Ok(_) => "ok",
        Err(e) => e.kind().as_str(),
    };
    journal(state, &repo, "undo_discard", id, outcome.to_owned()).await;
    Ok(result?.iter().map(|p| p.as_str().to_owned()).collect())
}

/// The two versions of a file with a conflict.
pub async fn merge_versions(state: &AppState, repo: u64, path: &str) -> Result<Versions, ApiError> {
    let repo = state.repo(repo).await?;
    let path = RepoPath::parse(path)?;
    Ok(repo.git.versions(&path, &repo.cancel).await?)
}

/// Solves a conflict with one version, whole. What the file held is kept like
/// the content of a discard.
pub async fn take_version(
    state: &AppState,
    repo: u64,
    path: &str,
    side: Side,
) -> Result<DiscardView, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "merge").await?;
    let path = RepoPath::parse(path)?;
    let done = repo.git.take_version(&path, side, &repo.cancel).await;
    discarded(state, &repo, "take_version", format!("{side:?}"), done).await
}

/// Puts `path` in the folder as commit `id` had it, there under the name
/// `then`. What the file held is kept like the content of a discard.
pub async fn put_old_version(
    state: &AppState,
    repo: u64,
    path: &str,
    id: &str,
    then: &str,
) -> Result<DiscardView, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "discard").await?;
    let (path, then) = (RepoPath::parse(path)?, RepoPath::parse(then)?);
    let done = repo
        .git
        .put_old_version(&path, id, &then, &repo.cancel)
        .await;
    discarded(state, &repo, "put_old_version", id.to_owned(), done).await
}

/// Opens a conflict again that was marked as resolved; the file stays as it is.
pub async fn unresolve(state: &AppState, repo: u64, path: &str) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "merge").await?;
    let path = RepoPath::parse(path)?;
    Ok(repo.git.unresolve(&path, &repo.cancel).await?)
}

/// Keeps the message that is being written for the open merge, in the `.git`
/// folder only. It never goes to the journal or a log.
pub async fn keep_merge_message(
    state: &AppState,
    repo: u64,
    message: String,
) -> Result<(), ApiError> {
    if message.len() > super::settings::LONGEST_MESSAGE {
        return Err(ApiError::invalid_input("the message is too long to keep"));
    }
    let repo = state.repo(repo).await?;
    tokio::task::spawn_blocking(move || repo.git.keep_merge_message(&message))
        .await
        .map_err(join_error)?
        .map_err(ApiError::from)
}

/// Gives the merge up. What somebody wrote into its files is kept like the
/// content of a discard.
pub async fn abort_merge(state: &AppState, repo: u64) -> Result<DiscardView, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "merge").await?;
    let done = repo.git.abort_merge(&repo.cancel).await;
    discarded(state, &repo, "abort_merge", String::new(), done).await
}

/// Restores the named files that a switch or pull left over, and returns those
/// it did not touch. Each is looked at again first: one that somebody edited
/// in the meantime, or that is staged, new or of unknown content, is kept, and
/// so is what somebody put in its place.
pub async fn restore_left_over(
    state: &AppState,
    repo: u64,
    paths: Vec<String>,
) -> Result<Vec<String>, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "discard").await?;
    let paths = parse_paths(&paths)?;
    let changes = repo.git.status(&repo.cancel).await?;
    let left = left_over(&repo, &changes).await;
    let (safe, kept): (Vec<RepoPath>, Vec<RepoPath>) = paths.into_iter().partition(|path| {
        left.iter().any(|(p, f)| {
            p == path
                && !f.is_new
                && matches!(
                    f.state,
                    FileState::Previous | FileState::Incoming | FileState::Missing
                )
        }) && changes
            .iter()
            .any(|c| c.path == *path && c.staged.is_none())
            && !repo.git.place_is_taken(path)
    });
    let result = repo.git.discard(&safe, &repo.cancel).await;
    let outcome = match &result {
        Ok(()) => "ok",
        Err(e) => e.kind().as_str(),
    };
    let detail = format!("{} left-over file(s)", safe.len());
    journal(state, &repo, "discard", detail, outcome.to_owned()).await;
    result?;
    Ok(kept.iter().map(|p| p.as_str().to_owned()).collect())
}

/// Commits the index; returns the full commit id. The message is passed to
/// git and is never written to the journal. A commit that would contain files
/// left over by a switch or pull is refused as `left_over_staged`, naming
/// them; [`commit_with_left_over`] is the deliberate second step.
pub async fn commit(state: &AppState, repo: u64, message: &str) -> Result<String, ApiError> {
    commit_index(state, repo, message, false).await
}

pub async fn commit_with_left_over(
    state: &AppState,
    repo: u64,
    message: &str,
) -> Result<String, ApiError> {
    commit_index(state, repo, message, true).await
}

async fn refuse_left_over(repo: &OpenRepo) -> Result<(), ApiError> {
    let changes = repo.git.status(&repo.cancel).await?;
    let files: Vec<AffectedFile> = left_over(repo, &changes)
        .await
        .into_iter()
        .map(|(_, f)| f)
        .filter(|f| f.staged)
        .collect();
    if files.is_empty() {
        return Ok(());
    }
    Err(ApiError {
        files,
        ..ApiError::new(
            "left_over_staged",
            "the commit would contain files that a switch or pull left over, which would undo or repeat somebody's work",
        )
    })
}

async fn commit_index(
    state: &AppState,
    repo: u64,
    message: &str,
    with_left_over: bool,
) -> Result<String, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "commit").await?;
    if !with_left_over {
        refuse_left_over(&repo).await?;
    }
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
    repo: u64,
    path: &str,
    staged: bool,
    full: bool,
    ignore_spaces: bool,
) -> Result<FileDiff, ApiError> {
    let repo = state.repo(repo).await?;
    let path = RepoPath::parse(path)?;
    let limit = if full { None } else { Some(DEFAULT_MAX_LINES) };
    Ok(repo
        .git
        .diff_file_with(&path, staged, limit, ignore_spaces, &repo.cancel)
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
