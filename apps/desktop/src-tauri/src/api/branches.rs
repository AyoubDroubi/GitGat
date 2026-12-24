//! The Branches view: list, create, switch, delete, and network sync.
//!
//! `fetch`, `pull` and `push` share the network slot: a second one
//! while one runs fails with kind `busy`. `cancel_network` stops the running
//! one and leaves every other operation alone.

use std::collections::HashMap;

use barrage_git::{
    GitError,
    OperationSlot::{Network, Worktree},
};
use serde::Serialize;

use crate::{
    api::{changes::journal, repo::join_error},
    error::ApiError,
    state::{AppState, BusyGuard, OpenRepo},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchView {
    pub name: String,
    /// Remote-tracking branch, e.g. `origin/main`.
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// The checked-out branch.
    pub is_head: bool,
    /// The upstream was deleted on the remote (`upstream` keeps its name,
    /// ahead/behind are 0).
    pub gone: bool,
    /// First line of the tip commit's message.
    pub tip_summary: Option<String>,
}

/// Local branches, sorted by name, with the tip commit's subject.
pub async fn list(state: &AppState) -> Result<Vec<BranchView>, ApiError> {
    let repo = state.current().await?;
    let local = repo.git.branches(&repo.cancel).await?;
    let refs = repo.git.refs(&repo.cancel).await?;
    let tips: HashMap<String, String> = refs
        .into_iter()
        .filter_map(|r| {
            r.name
                .strip_prefix("refs/heads/")
                .map(|n| (n.to_owned(), r.target))
        })
        .collect();
    let ids: Vec<String> = local
        .iter()
        .filter_map(|b| tips.get(&b.name).cloned())
        .collect();
    let summaries = tip_summaries(&repo, ids).await;
    let mut branches: Vec<BranchView> = local
        .into_iter()
        .map(|b| BranchView {
            tip_summary: tips.get(&b.name).and_then(|id| summaries.get(id).cloned()),
            name: b.name,
            upstream: b.upstream,
            ahead: b.ahead,
            behind: b.behind,
            is_head: b.is_head,
            gone: b.gone,
        })
        .collect();
    branches.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(branches)
}

/// Subjects of several commits by id, read with gix opened once. A tip that
/// cannot be read (not a commit, missing object) only loses its subject: the
/// batch is retried one id at a time and the failures are left out, so the
/// branch list itself never fails over decoration.
async fn tip_summaries(repo: &OpenRepo, ids: Vec<String>) -> HashMap<String, String> {
    let root = repo.root.clone();
    let read =
        tokio::task::spawn_blocking(move || match barrage_git::commit_summaries(&root, &ids) {
            Ok(list) => list,
            Err(_) => ids
                .iter()
                .filter_map(|id| barrage_git::commit_summary(&root, id).ok())
                .collect(),
        })
        .await;
    match read {
        Ok(list) => list.into_iter().map(|c| (c.id, c.summary)).collect(),
        Err(_) => HashMap::new(),
    }
}

/// A remote-tracking branch and the commit it points at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteBranchView {
    /// `origin/feature/x`.
    pub name: String,
    /// Commit id of the tip.
    pub target: String,
    /// First line of the tip's message.
    pub summary: String,
    pub author_name: String,
    /// Committer time of the tip, unix seconds.
    pub time: i64,
}

/// Remote-tracking branches (`refs/remotes/*`, without the `*/HEAD`
/// pointers), sorted by name, each with its tip commit read directly.
pub async fn list_remote(state: &AppState) -> Result<Vec<RemoteBranchView>, ApiError> {
    let repo = state.current().await?;
    let refs = repo.git.refs(&repo.cancel).await?;
    let mut remote: Vec<(String, String)> = refs
        .into_iter()
        .filter_map(|r| {
            r.name
                .strip_prefix("refs/remotes/")
                .map(|n| (n.to_owned(), r.target))
        })
        .collect();
    remote.sort();
    let root = repo.root.clone();
    let ids: Vec<String> = remote.iter().map(|(_, t)| t.clone()).collect();
    let tips = tokio::task::spawn_blocking(move || barrage_git::commit_summaries(&root, &ids))
        .await
        .map_err(join_error)??;
    Ok(remote
        .into_iter()
        .zip(tips)
        .map(|((name, target), tip)| RemoteBranchView {
            name,
            target,
            summary: tip.summary,
            author_name: tip.author_name,
            time: tip.time,
        })
        .collect())
}

/// Appends a journal entry for a finished operation (best effort).
async fn record<T>(
    state: &AppState,
    repo: &OpenRepo,
    operation: &str,
    detail: &str,
    result: &Result<T, GitError>,
) {
    let outcome = match result {
        Ok(_) => "ok".to_owned(),
        Err(e) => e.kind().as_str().to_owned(),
    };
    journal(state, repo, operation, detail.to_owned(), outcome).await;
}

/// Creates `name` at `start` (a branch, remote branch, tag, sha or `HEAD`)
/// without switching to it.
pub async fn create(state: &AppState, name: &str, start: &str) -> Result<(), ApiError> {
    let repo = state.current().await?;
    let _busy = state.begin_as(Worktree, "branch", &repo.git)?;
    let result = repo.git.create_branch(name, start, &repo.cancel).await;
    record(state, &repo, "create_branch", name, &result).await;
    Ok(result?)
}

/// Switches branches; refuses while tracked files have changes
/// (`dirty_worktree`).
pub async fn switch(state: &AppState, name: &str) -> Result<(), ApiError> {
    let repo = state.current().await?;
    let _busy = state.begin_as(Worktree, "switch", &repo.git)?;
    let result = repo.git.switch(name, &repo.cancel).await;
    record(state, &repo, "switch", name, &result).await;
    Ok(result?)
}

/// Deletes a fully merged branch (`git branch -d`; never forced).
pub async fn delete(state: &AppState, name: &str) -> Result<(), ApiError> {
    let repo = state.current().await?;
    let _busy = state.begin_as(Worktree, "branch", &repo.git)?;
    let result = repo.git.delete_branch(name, &repo.cancel).await;
    record(state, &repo, "delete_branch", name, &result).await;
    Ok(result?)
}

/// The network slot plus the open repository, whose network token is read right
/// after the slot is taken, so a later `cancel_network` cancels this operation.
async fn begin_network(state: &AppState) -> Result<(OpenRepo, BusyGuard<'_>), ApiError> {
    // The slot comes first: nothing else about this operation (repository,
    // token) is read until it is ours.
    let busy = state.begin(Network, "network")?;
    let repo = state.current().await?;
    let busy = busy.across_processes(&repo.git)?;
    Ok((repo, busy))
}

/// `git fetch --prune origin`.
pub async fn fetch(state: &AppState) -> Result<(), ApiError> {
    let (repo, _busy) = begin_network(state).await?;
    let result = repo.git.fetch(&repo.network_cancel).await;
    record(state, &repo, "fetch", "", &result).await;
    Ok(result?)
}

/// Fast-forward-only pull of the current branch. Writes the working tree, so a
/// cancel is reported as `interrupted` (it may leave `index.lock` behind).
pub async fn pull(state: &AppState) -> Result<(), ApiError> {
    let (repo, _busy) = begin_network(state).await?;
    let _worktree = state.begin_as(Worktree, "pull", &repo.git)?;
    let result = repo.git.pull(&repo.network_cancel).await;
    record(state, &repo, "pull", "", &result).await;
    Ok(result?)
}

/// Pushes `branch` to `origin` (never forced); `set_upstream` adds `-u`. A
/// cancel is reported as `cancelled`.
pub async fn push(state: &AppState, branch: &str, set_upstream: bool) -> Result<(), ApiError> {
    let (repo, _busy) = begin_network(state).await?;
    let result = repo
        .git
        .push(branch, set_upstream, &repo.network_cancel)
        .await;
    record(state, &repo, "push", branch, &result).await;
    Ok(result?)
}

/// Cancels the running fetch/pull/push, if any. Harmless when none runs.
pub async fn cancel_network(state: &AppState) -> Result<(), ApiError> {
    state.cancel_network().await
}

/// "Detect default branch": `git remote set-head origin --auto`, which asks
/// `origin` for its default branch and records `refs/remotes/origin/HEAD`
/// (lockability is resolved from that branch). Uses the network slot.
/// `no_remote` when the repository has no `origin`. Returns e.g. `origin/main`.
pub async fn detect_default_branch(state: &AppState) -> Result<String, ApiError> {
    let (repo, _busy) = begin_network(state).await?;
    if repo.git.origin_url(&repo.cancel).await?.is_none() {
        return Err(ApiError::new(
            "no_remote",
            "This repository has no remote named origin.",
        ));
    }
    let result = repo.git.detect_default_branch(&repo.network_cancel).await;
    record(state, &repo, "detect_default_branch", "", &result).await;
    Ok(result?)
}
