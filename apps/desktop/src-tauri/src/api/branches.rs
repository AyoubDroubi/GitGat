//! The Branches view: list, create, switch, delete, and network sync.
//!
//! `fetch`, `pull` and `push` share the network slot of their repository: a
//! second one while one runs fails with kind `busy`. `cancel_network` stops the running
//! one and leaves every other operation alone.

use std::collections::{BTreeMap, HashMap};

use barrage_core::RepoPath;
use barrage_git::{
    GitError, KeptCommit, OpenWork,
    OperationSlot::{Network, Worktree},
    Progress, Side, Step, Versions,
};
use serde::{Deserialize, Serialize};

use crate::{
    api::{
        changes::{journal, parse_paths},
        repo::join_error,
    },
    error::ApiError,
    state::{AppState, OpenRepo},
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
pub async fn list(state: &AppState, repo: u64) -> Result<Vec<BranchView>, ApiError> {
    let repo = state.repo(repo).await?;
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
pub async fn list_remote(state: &AppState, repo: u64) -> Result<Vec<RemoteBranchView>, ApiError> {
    let repo = state.repo(repo).await?;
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
pub async fn create(state: &AppState, repo: u64, name: &str, start: &str) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "branch").await?;
    let result = repo.git.create_branch(name, start, &repo.cancel).await;
    record(state, &repo, "create_branch", name, &result).await;
    Ok(result?)
}

/// Switches branches; refuses while tracked files have changes
/// (`dirty_worktree`).
pub async fn switch(state: &AppState, repo: u64, name: &str) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "switch").await?;
    let result = repo.git.switch(name, &repo.cancel).await;
    record(state, &repo, "switch", name, &result).await;
    Ok(result?)
}

/// The branches that were checked out last, also ones that are gone.
pub async fn recent(state: &AppState, repo: u64) -> Result<Vec<String>, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.recent_branches(&repo.cancel).await?)
}

/// What a switch does with open changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OpenWorkChoice {
    Bring,
    Aside,
}

/// [`switch`] with open changes, which come along or wait on their branch.
pub async fn switch_with(
    state: &AppState,
    repo: u64,
    name: &str,
    open: OpenWorkChoice,
) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "switch").await?;
    let open = match open {
        OpenWorkChoice::Bring => OpenWork::Bring,
        OpenWorkChoice::Aside => OpenWork::Aside,
    };
    let result = repo.git.switch_with(name, open, &repo.cancel).await;
    record(state, &repo, "switch", name, &result).await;
    Ok(result?)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AsideView {
    pub id: String,
    pub branch: Option<String>,
    pub message: String,
    /// Unix seconds.
    pub time: i64,
    pub files: Vec<String>,
}

/// Work that waits in the stash, also from other Git programs.
pub async fn asides(state: &AppState, repo: u64) -> Result<Vec<AsideView>, ApiError> {
    let repo = state.repo(repo).await?;
    let asides = repo.git.asides(&repo.cancel).await?;
    Ok(asides
        .into_iter()
        .map(|a| AsideView {
            id: a.id,
            branch: a.branch,
            message: a.message,
            time: a.time,
            files: a.files,
        })
        .collect())
}

/// Puts it back into the folder. Returns the files whose staged version did not
/// fit: that one still waits.
pub async fn bring_aside(state: &AppState, repo: u64, id: &str) -> Result<Vec<String>, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "index").await?;
    let result = repo.git.bring_aside(id, &repo.cancel).await;
    record(state, &repo, "bring_aside", id, &result).await;
    Ok(result?)
}

/// Deletes a fully merged branch (`git branch -d`; never forced).
pub async fn delete(state: &AppState, repo: u64, name: &str) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "branch").await?;
    let result = repo.git.delete_branch(name, &repo.cancel).await;
    record(state, &repo, "delete_branch", name, &result).await;
    Ok(result?)
}

/// Renames a local branch. The server keeps the old name.
pub async fn rename(state: &AppState, repo: u64, old: &str, new: &str) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "branch").await?;
    let result = repo.git.rename_branch(old, new, &repo.cancel).await;
    record(state, &repo, "rename_branch", new, &result).await;
    Ok(result?)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergedBranchView {
    pub name: String,
    /// Committer time of the last commit, unix seconds.
    pub time: i64,
}

/// Local branches whose commits are all in the default branch of the server.
pub async fn merged(state: &AppState, repo: u64) -> Result<Vec<MergedBranchView>, ApiError> {
    let repo = state.repo(repo).await?;
    let merged = repo.git.merged_branches(&repo.cancel).await?;
    Ok(merged
        .into_iter()
        .map(|b| MergedBranchView {
            name: b.name,
            time: b.time,
        })
        .collect())
}

/// Deletes branches of [`merged`]; none when one of them is not merged by now.
pub async fn delete_merged(state: &AppState, repo: u64, names: &[String]) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "branch").await?;
    let result = repo.git.delete_merged(names, &repo.cancel).await;
    let detail = format!("{} branch(es)", names.len());
    record(state, &repo, "delete_merged", &detail, &result).await;
    Ok(result?)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TagView {
    pub name: String,
    /// The commit it stands at, whole.
    pub commit: String,
    /// When it was made, or when its commit was. Unix seconds.
    pub time: i64,
    /// First line of its message, or of the commit's.
    pub summary: String,
}

/// The newest first.
pub async fn tags(state: &AppState, repo: u64) -> Result<Vec<TagView>, ApiError> {
    let repo = state.repo(repo).await?;
    let tags = repo.git.tags(&repo.cancel).await?;
    Ok(tags
        .into_iter()
        .map(|t| TagView {
            name: t.name,
            commit: t.commit,
            time: t.time,
            summary: t.summary,
        })
        .collect())
}

/// On this computer only.
pub async fn create_tag(
    state: &AppState,
    repo: u64,
    name: &str,
    commit: &str,
    message: &str,
) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "branch").await?;
    let result = repo
        .git
        .create_tag(name, commit, Some(message), &repo.cancel)
        .await;
    record(state, &repo, "create_tag", name, &result).await;
    Ok(result?)
}

pub async fn push_tag(state: &AppState, repo: u64, name: &str) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Network, "network").await?;
    let result = repo.git.push_tag(name, &repo.cancel).await;
    record(state, &repo, "push_tag", name, &result).await;
    Ok(result?)
}

/// Only one that the server does not have, which it is asked for.
pub async fn delete_tag(state: &AppState, repo: u64, name: &str) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Network, "network").await?;
    let result = repo.git.delete_tag(name, &repo.cancel).await;
    record(state, &repo, "delete_tag", name, &result).await;
    Ok(result?)
}

/// Deleted branches and tags, and commits that were taken back, the latest first.
pub async fn kept_commits(state: &AppState, repo: u64) -> Result<Vec<KeptCommit>, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.kept_commits(&repo.cancel).await?)
}

/// Brings one of them back, a commit as a branch, and returns the name of it.
pub async fn get_commit_back(state: &AppState, repo: u64, id: &str) -> Result<String, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "branch").await?;
    let result = repo.git.get_commit_back(id, &repo.cancel).await;
    record(state, &repo, "get_back", id, &result).await;
    Ok(result?)
}

/// `git fetch --prune origin`.
pub async fn fetch(state: &AppState, repo: u64) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Network, "network").await?;
    let result = repo.git.fetch(&repo.cancel).await;
    record(state, &repo, "fetch", "", &result).await;
    Ok(result?)
}

/// A fetch that nobody clicked. It is not recorded: one every few minutes
/// would push the person's own operations out of the journal. Whatever else
/// needs the network ends it (`cancelled`).
pub async fn check_server(state: &AppState, repo: u64) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Network, crate::state::CHECK).await?;
    Ok(repo.git.fetch(&repo.cancel).await?)
}

/// Assets that never arrived. Read-only.
pub async fn missing_assets(state: &AppState, repo: u64) -> Result<Vec<String>, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.missing_assets(&repo.cancel).await?)
}

/// Downloads them, and returns those that the server lacks too.
pub async fn download_missing(state: &AppState, repo: u64) -> Result<Vec<String>, ApiError> {
    let (repo, _busy) = state.operate(repo, Network, "network").await?;
    let _worktree = state.begin_as(Worktree, "download", &repo).await?;
    let result = repo.git.download_missing(&repo.cancel).await;
    record(state, &repo, "download_missing", "", &result).await;
    Ok(result?)
}

/// Fast-forward-only pull of the current branch. Writes the working tree, so a
/// cancel is reported as `interrupted` (it may leave `index.lock` behind).
pub async fn pull(state: &AppState, repo: u64) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Network, "network").await?;
    let _worktree = state.begin_as(Worktree, "pull", &repo).await?;
    let result = repo.git.pull(&repo.cancel).await;
    record(state, &repo, "pull", "", &result).await;
    Ok(result?)
}

/// How a pull past open changes ended.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullView {
    /// Files whose version of the person is not back in the folder, but kept.
    pub not_back: Vec<String>,
    /// Set when the pull itself failed.
    pub failed: Option<ApiError>,
}

/// [`pull`] past open changes in `paths`: `side` says which version stays. An
/// error means that everything is as it was.
pub async fn pull_choosing(
    state: &AppState,
    repo: u64,
    paths: &[String],
    side: Side,
) -> Result<PullView, ApiError> {
    let paths = parse_paths(paths)?;
    let (repo, _busy) = state.operate(repo, Network, "network").await?;
    let _worktree = state.begin_as(Worktree, "pull", &repo).await?;
    let (result, not_back) = repo.git.pull_choosing(&paths, side, &repo.cancel).await;
    record(state, &repo, "pull", "chosen", &result).await;
    if not_back.is_empty() {
        result?;
        return Ok(PullView {
            not_back,
            failed: None,
        });
    }
    Ok(PullView {
        not_back,
        failed: result.err().map(ApiError::from),
    })
}

/// What a combine will do, for the person to look at first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CombineView {
    pub branch: String,
    pub upstream: String,
    /// The two commits this is about; `combine` wants them back.
    pub ours: String,
    pub theirs: String,
    pub ours_count: usize,
    pub theirs_count: usize,
    pub commits: Vec<IncomingCommit>,
    pub files: Vec<String>,
    pub both: Vec<ChangedOnBothView>,
    /// `combine` can do it with a chosen version for each of `both`.
    pub choosable: bool,
    pub in_the_way: Vec<ChangedOnBothView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingCommit {
    pub id: String,
    pub summary: String,
    pub author_name: String,
    pub time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedOnBothView {
    pub path: String,
    /// The same file only for Windows: how it is written here.
    pub yours: Option<String>,
    pub author_name: String,
    pub time: i64,
}

impl From<barrage_git::ChangedOnBoth> for ChangedOnBothView {
    fn from(f: barrage_git::ChangedOnBoth) -> Self {
        Self {
            path: f.path,
            yours: f.yours,
            author_name: f.author_name,
            time: f.time,
        }
    }
}

/// Changes nothing.
pub async fn combine_preview(state: &AppState, repo: u64) -> Result<CombineView, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.combine_preview(&repo.cancel).await?.into())
}

/// What [`update_from`] will do. Asks nothing of the server.
pub async fn update_preview(
    state: &AppState,
    repo: u64,
    from: &str,
) -> Result<CombineView, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.update_preview(from, &repo.cancel).await?.into())
}

/// Brings the new commits of the branch `from` into the current one.
pub async fn update_from(
    state: &AppState,
    repo: u64,
    from: &str,
    ours: &str,
    theirs: &str,
    choices: &BTreeMap<String, Side>,
) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Network, "network").await?;
    let _worktree = state.begin_as(Worktree, "combine", &repo).await?;
    let result = repo
        .git
        .update_from(from, ours, theirs, choices, &repo.cancel)
        .await;
    record(state, &repo, "update_from", from, &result).await;
    result?;
    Ok(())
}

impl From<barrage_git::Combine> for CombineView {
    fn from(c: barrage_git::Combine) -> Self {
        CombineView {
            branch: c.branch,
            upstream: c.upstream,
            ours: c.ours,
            theirs: c.theirs,
            ours_count: c.ours_count,
            theirs_count: c.theirs_count,
            commits: c
                .commits
                .into_iter()
                .map(|c| IncomingCommit {
                    id: c.id,
                    summary: c.summary,
                    author_name: c.author_name,
                    time: c.time,
                })
                .collect(),
            files: c.files,
            both: c.both.into_iter().map(Into::into).collect(),
            choosable: c.choosable,
            in_the_way: c.in_the_way.into_iter().map(Into::into).collect(),
        }
    }
}

/// The two versions of a file that was changed on both sides.
pub async fn combine_versions(
    state: &AppState,
    repo: u64,
    ours: &str,
    theirs: &str,
    path: &str,
) -> Result<Versions, ApiError> {
    let repo = state.repo(repo).await?;
    let path = RepoPath::parse(path)?;
    Ok(repo
        .git
        .versions_in(ours, theirs, &path, &repo.cancel)
        .await?)
}

/// Joins the branch with its upstream in one commit, if both are still at the
/// commits that were shown. `choices` say which version of a file stays. Pushes nothing. Takes the network as well: the
/// files that come can be with LFS on the server.
pub async fn combine(
    state: &AppState,
    repo: u64,
    ours: &str,
    theirs: &str,
    choices: &BTreeMap<String, Side>,
) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Network, "network").await?;
    let _worktree = state.begin_as(Worktree, "combine", &repo).await?;
    let result = repo
        .git
        .combine_choosing(ours, theirs, choices, &repo.cancel)
        .await;
    record(state, &repo, "combine", "", &result).await;
    result?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevertView {
    pub summary: String,
    /// The commit the branch is at: [`revert`] wants it back.
    pub head: String,
    pub files: Vec<String>,
    /// Changed again after the commit: there is no revert then.
    pub since: Vec<ChangedOnBothView>,
    /// With open changes: there is no revert then either.
    pub in_the_way: Vec<String>,
}

/// What [`revert`] will do; changes nothing.
pub async fn revert_preview(state: &AppState, repo: u64, id: &str) -> Result<RevertView, ApiError> {
    let repo = state.repo(repo).await?;
    let plan = repo.git.revert_plan(id, &repo.cancel).await?;
    Ok(RevertView {
        summary: plan.commit.summary,
        head: plan.head,
        files: plan.files,
        since: plan.since.into_iter().map(Into::into).collect(),
        in_the_way: plan.in_the_way,
    })
}

/// Makes a new commit that undoes commit `id`. Pushes nothing. Takes the
/// network as well: an older version of a file can be with LFS on the server.
pub async fn revert(state: &AppState, repo: u64, id: &str, head: &str) -> Result<String, ApiError> {
    let (repo, _busy) = state.operate(repo, Network, "network").await?;
    let _worktree = state.begin_as(Worktree, "revert", &repo).await?;
    let result = repo.git.revert(id, head, &repo.cancel).await;
    record(state, &repo, "revert", id, &result).await;
    Ok(result?)
}

/// Takes the last commit, `id`, back while no server has it, and returns its
/// message. Its changes are staged again.
pub async fn undo_commit(state: &AppState, repo: u64, id: &str) -> Result<String, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "commit").await?;
    let result = repo.git.undo_commit(id, &repo.cancel).await;
    record(state, &repo, "undo_commit", id, &result).await;
    Ok(result?.message)
}

/// Whether [`undo_commit`] would take commit `id` back.
pub async fn can_undo_commit(state: &AppState, repo: u64, id: &str) -> Result<bool, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.can_undo_commit(id, &repo.cancel).await.is_ok())
}

/// Pushes `branch` to `origin` (never forced); `set_upstream` adds `-u`. A
/// cancel is reported as `cancelled`.
pub async fn push(
    state: &AppState,
    repo: u64,
    branch: &str,
    set_upstream: bool,
) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Network, "push").await?;
    let result = repo.git.push(branch, set_upstream, &repo.cancel).await;
    record(state, &repo, "push", branch, &result).await;
    Ok(result?)
}

/// How much a push would send at most, as of the last fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PushSize {
    pub commits: usize,
    pub files: usize,
    pub bytes: u64,
    /// Files whose size is not known here: `bytes` lacks them.
    pub unmeasured: usize,
}

/// Measures a push of `branch`. Reads this computer only and waits for nothing.
pub async fn push_size(state: &AppState, repo: u64, branch: &str) -> Result<PushSize, ApiError> {
    let repo = state.repo(repo).await?;
    let new = repo.git.outgoing(branch, &repo.cancel).await?;
    Ok(PushSize {
        commits: new.commits,
        files: new.files,
        bytes: new.bytes,
        unmeasured: new.unmeasured,
    })
}

/// How far the running pull, push or switch is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressView {
    pub step: &'static str,
    pub percent: Option<u8>,
    pub done: u64,
    pub total: Option<u64>,
    pub bytes: Option<u64>,
}

impl From<Progress> for ProgressView {
    fn from(p: Progress) -> Self {
        ProgressView {
            step: match p.step {
                Step::Preparing => "preparing",
                Step::Receiving => "receiving",
                Step::ReceivingAssets => "receivingAssets",
                Step::Sending => "sending",
                Step::SendingAssets => "sendingAssets",
                Step::Unpacking => "unpacking",
                Step::Files => "files",
            },
            percent: p.percent,
            done: p.done,
            total: p.total,
            bytes: p.bytes,
        }
    }
}

pub async fn progress(state: &AppState, repo: u64) -> Result<Option<ProgressView>, ApiError> {
    Ok(state.progress(repo).await?.map(ProgressView::from))
}

/// Cancels the running fetch/pull/push, if any. Harmless when none runs.
pub async fn cancel_network(state: &AppState, repo: u64) -> Result<(), ApiError> {
    state.cancel_network(repo).await
}

/// "Detect default branch": `git remote set-head origin --auto`, which asks
/// `origin` for its default branch and records `refs/remotes/origin/HEAD`
/// (lockability is resolved from that branch). Uses the network slot.
/// `no_remote` when the repository has no `origin`. Returns e.g. `origin/main`.
pub async fn detect_default_branch(state: &AppState, repo: u64) -> Result<String, ApiError> {
    let (repo, _busy) = state.operate(repo, Network, "network").await?;
    if repo.git.origin_url(&repo.cancel).await?.is_none() {
        return Err(ApiError::new(
            "no_remote",
            "This repository has no remote named origin.",
        ));
    }
    let result = repo.git.detect_default_branch(&repo.cancel).await;
    record(state, &repo, "detect_default_branch", "", &result).await;
    Ok(result?)
}
