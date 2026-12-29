//! Tauri commands: thin async wrappers over `api::*`.
//!
//! Argument names are camelCase on the JS side (`maxLines`); Tauri maps them
//! to the snake_case parameters here.

use std::collections::BTreeMap;

use barrage_git::{
    CommitFiles, DiffLine, FileDiff, FreshCopy, Ignored, Kept, KeptCommit, Replaced, RuleCheck,
    Side, Startable, Unprotected, Versions,
};
use tauri::{AppHandle, Emitter, State};

use crate::{
    api::{
        assets::{self, AssetQuery, AssetsPage, AssetsSummary},
        branches::{
            self, AsideView, BranchView, CombineView, MergedBranchView, OpenWorkChoice,
            ProgressView, PullView, PushSize, RemoteBranchView, RevertView, TagView,
        },
        changes::{self, CommitHelp, DiscardView, LeftOut, LinesTo, StatusView},
        compare::{self, CheckView, EngineView, PreparedView, TargetView},
        elsewhere::{self, ElsewhereView},
        files::{
            self, IgnoreTarget, IgnoredView, PreviewView, ReasonView, RepoFilesView,
            SuggestOptions, SuspectView,
        },
        history::{self, FoundCommit, HistoryPage, SearchPage},
        outside,
        pictures::{self, PictureView},
        repo::{self, HeadView, RecentEntry, RemovedRecent, RepoSummary},
        settings::{self, LockRules, ToolVersions, TypedMessage},
    },
    error::ApiError,
    state::AppState,
};

/// Event emitted when a repository changed on disk. The payload
/// is its `RepoSummary::generation`: another one may be open by then.
pub const REPO_CHANGED: &str = "repo-changed";

/// Event emitted when an editor that Gate started for a comparison has ended,
/// with the same payload.
const COMPARE_CLOSED: &str = "compare-closed";

#[tauri::command]
pub async fn startable(path: String) -> Result<Option<Startable>, ApiError> {
    repo::startable(&path).await
}

#[tauri::command]
pub async fn start_repo(
    path: String,
    leave_out: bool,
    protect: bool,
) -> Result<Vec<&'static str>, ApiError> {
    repo::start(&path, leave_out, protect).await
}

#[tauri::command]
pub async fn clone_repo(
    state: State<'_, AppState>,
    address: String,
    path: String,
) -> Result<repo::Cloned, ApiError> {
    repo::clone(&state, &address, &path).await
}

#[tauri::command]
pub async fn clone_progress(state: State<'_, AppState>) -> Result<Option<ProgressView>, ApiError> {
    Ok(state.clone_progress().map(ProgressView::from))
}

#[tauri::command]
pub async fn cancel_clone(state: State<'_, AppState>) -> Result<(), ApiError> {
    state.cancel_clone();
    Ok(())
}

#[tauri::command]
pub async fn open_repo(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<RepoSummary, ApiError> {
    let mut summary = repo::open(&state, &path).await?;
    repo::start_watching(&state, &mut summary, move |id| {
        let _ = app.emit(REPO_CHANGED, id);
    })
    .await;
    Ok(summary)
}

#[tauri::command]
pub async fn head(state: State<'_, AppState>, repo: u64) -> Result<HeadView, ApiError> {
    repo::head(&state, repo).await
}

#[tauri::command]
pub async fn recent_repos(state: State<'_, AppState>) -> Result<Vec<RecentEntry>, ApiError> {
    repo::recents(&state).await
}

#[tauri::command]
pub async fn start_warning(state: State<'_, AppState>) -> Result<Option<ApiError>, ApiError> {
    settings::start_warning(&state).await
}

#[tauri::command]
pub async fn remove_recent(
    state: State<'_, AppState>,
    path: String,
) -> Result<Vec<RemovedRecent>, ApiError> {
    repo::remove_recent(&state, &path).await
}

#[tauri::command]
pub async fn put_back_recent(
    state: State<'_, AppState>,
    removed: Vec<RemovedRecent>,
) -> Result<(), ApiError> {
    repo::put_back_recent(&state, removed).await
}

#[tauri::command]
pub async fn get_status(state: State<'_, AppState>, repo: u64) -> Result<StatusView, ApiError> {
    changes::status(&state, repo).await
}

#[tauri::command]
pub async fn stage_paths(
    state: State<'_, AppState>,
    repo: u64,
    paths: Vec<String>,
) -> Result<Vec<Replaced>, ApiError> {
    changes::stage(&state, repo, paths).await
}

#[tauri::command]
pub async fn undo_stage(
    state: State<'_, AppState>,
    repo: u64,
    files: Vec<Replaced>,
) -> Result<Vec<String>, ApiError> {
    changes::undo_stage(&state, repo, files).await
}

#[tauri::command]
pub async fn stage_all(
    state: State<'_, AppState>,
    repo: u64,
    paths: Vec<String>,
) -> Result<LeftOut, ApiError> {
    changes::stage_all(&state, repo, paths).await
}

#[tauri::command]
pub async fn unstage_paths(
    state: State<'_, AppState>,
    repo: u64,
    paths: Vec<String>,
) -> Result<Vec<Replaced>, ApiError> {
    changes::unstage(&state, repo, paths).await
}

#[tauri::command]
pub async fn discard_paths(
    state: State<'_, AppState>,
    repo: u64,
    paths: Vec<String>,
) -> Result<DiscardView, ApiError> {
    changes::discard(&state, repo, paths).await
}

#[tauri::command]
pub async fn undo_discard(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
) -> Result<Vec<String>, ApiError> {
    changes::undo_discard(&state, repo, id).await
}

#[tauri::command]
pub async fn put_away(
    state: State<'_, AppState>,
    repo: u64,
    paths: Vec<String>,
) -> Result<DiscardView, ApiError> {
    changes::put_away(&state, repo, paths).await
}

#[tauri::command]
pub async fn commit_help(state: State<'_, AppState>, repo: u64) -> Result<CommitHelp, ApiError> {
    changes::commit_help(&state, repo).await
}

#[tauri::command]
pub async fn set_identity(
    state: State<'_, AppState>,
    repo: u64,
    name: String,
    email: String,
) -> Result<(), ApiError> {
    changes::set_identity(&state, repo, &name, &email).await
}

#[tauri::command]
pub async fn change_lines(
    state: State<'_, AppState>,
    repo: u64,
    path: String,
    to: LinesTo,
    lines: Vec<DiffLine>,
) -> Result<DiscardView, ApiError> {
    changes::change_lines(&state, repo, &path, to, lines).await
}

#[tauri::command]
pub async fn search_history(
    state: State<'_, AppState>,
    repo: u64,
    text: String,
    skip: usize,
) -> Result<SearchPage, ApiError> {
    history::search(&state, repo, text, skip).await
}

#[tauri::command]
pub async fn file_history(
    state: State<'_, AppState>,
    repo: u64,
    path: String,
    skip: usize,
    limit: usize,
) -> Result<Vec<FoundCommit>, ApiError> {
    history::of_file(&state, repo, &path, skip, limit).await
}

#[tauri::command]
pub async fn kept(state: State<'_, AppState>, repo: u64) -> Result<Vec<Kept>, ApiError> {
    changes::kept(&state, repo).await
}

#[tauri::command]
pub async fn undo_discard_over(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
) -> Result<DiscardView, ApiError> {
    changes::undo_discard_over(&state, repo, id).await
}

#[tauri::command]
pub async fn merge_versions(
    state: State<'_, AppState>,
    repo: u64,
    path: String,
) -> Result<Versions, ApiError> {
    changes::merge_versions(&state, repo, &path).await
}

#[tauri::command]
pub async fn take_version(
    state: State<'_, AppState>,
    repo: u64,
    path: String,
    side: Side,
) -> Result<DiscardView, ApiError> {
    changes::take_version(&state, repo, &path, side).await
}

#[tauri::command]
pub async fn put_old_version(
    state: State<'_, AppState>,
    repo: u64,
    path: String,
    id: String,
    then: String,
) -> Result<DiscardView, ApiError> {
    changes::put_old_version(&state, repo, &path, &id, &then).await
}

#[tauri::command]
pub async fn unresolve(
    state: State<'_, AppState>,
    repo: u64,
    path: String,
) -> Result<(), ApiError> {
    changes::unresolve(&state, repo, &path).await
}

#[tauri::command]
pub async fn keep_merge_message(
    state: State<'_, AppState>,
    repo: u64,
    message: String,
) -> Result<(), ApiError> {
    changes::keep_merge_message(&state, repo, message).await
}

#[tauri::command]
pub async fn abort_merge(state: State<'_, AppState>, repo: u64) -> Result<DiscardView, ApiError> {
    changes::abort_merge(&state, repo).await
}

#[tauri::command]
pub async fn revert_preview(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
) -> Result<RevertView, ApiError> {
    branches::revert_preview(&state, repo, &id).await
}

#[tauri::command]
pub async fn revert(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
    head: String,
) -> Result<String, ApiError> {
    branches::revert(&state, repo, &id, &head).await
}

#[tauri::command]
pub async fn undo_commit(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
) -> Result<String, ApiError> {
    branches::undo_commit(&state, repo, &id).await
}

#[tauri::command]
pub async fn can_undo_commit(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
) -> Result<bool, ApiError> {
    branches::can_undo_commit(&state, repo, &id).await
}

#[tauri::command]
pub async fn restore_left_over(
    state: State<'_, AppState>,
    repo: u64,
    paths: Vec<String>,
) -> Result<Vec<String>, ApiError> {
    changes::restore_left_over(&state, repo, paths).await
}

#[tauri::command]
pub async fn commit(
    state: State<'_, AppState>,
    repo: u64,
    message: String,
    with_left_over: Option<bool>,
) -> Result<String, ApiError> {
    if with_left_over.unwrap_or(false) {
        changes::commit_with_left_over(&state, repo, &message).await
    } else {
        changes::commit(&state, repo, &message).await
    }
}

#[tauri::command]
pub async fn file_diff(
    state: State<'_, AppState>,
    repo: u64,
    path: String,
    staged: bool,
    full: Option<bool>,
    ignore_spaces: Option<bool>,
) -> Result<FileDiff, ApiError> {
    let (full, ignore_spaces) = (full.unwrap_or(false), ignore_spaces.unwrap_or(false));
    changes::diff(&state, repo, &path, staged, full, ignore_spaces).await
}

#[tauri::command]
pub async fn list_branches(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<Vec<BranchView>, ApiError> {
    branches::list(&state, repo).await
}

#[tauri::command]
pub async fn list_remote_branches(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<Vec<RemoteBranchView>, ApiError> {
    branches::list_remote(&state, repo).await
}

#[tauri::command]
pub async fn create_branch(
    state: State<'_, AppState>,
    repo: u64,
    name: String,
    start: Option<String>,
) -> Result<(), ApiError> {
    branches::create(&state, repo, &name, start.as_deref().unwrap_or("HEAD")).await
}

#[tauri::command]
pub async fn switch_branch(
    state: State<'_, AppState>,
    repo: u64,
    name: String,
) -> Result<(), ApiError> {
    branches::switch(&state, repo, &name).await
}

#[tauri::command]
pub async fn delete_branch(
    state: State<'_, AppState>,
    repo: u64,
    name: String,
) -> Result<(), ApiError> {
    branches::delete(&state, repo, &name).await
}

#[tauri::command]
pub async fn fetch(state: State<'_, AppState>, repo: u64) -> Result<(), ApiError> {
    branches::fetch(&state, repo).await
}

#[tauri::command]
pub async fn pull(state: State<'_, AppState>, repo: u64) -> Result<(), ApiError> {
    branches::pull(&state, repo).await
}

#[tauri::command]
pub async fn recent_branches(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<Vec<String>, ApiError> {
    branches::recent(&state, repo).await
}

#[tauri::command]
pub async fn switch_with(
    state: State<'_, AppState>,
    repo: u64,
    name: String,
    open: OpenWorkChoice,
) -> Result<(), ApiError> {
    branches::switch_with(&state, repo, &name, open).await
}

#[tauri::command]
pub async fn asides(state: State<'_, AppState>, repo: u64) -> Result<Vec<AsideView>, ApiError> {
    branches::asides(&state, repo).await
}

#[tauri::command]
pub async fn bring_aside(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
) -> Result<Vec<String>, ApiError> {
    branches::bring_aside(&state, repo, &id).await
}

#[tauri::command]
pub async fn rename_branch(
    state: State<'_, AppState>,
    repo: u64,
    old: String,
    new: String,
) -> Result<(), ApiError> {
    branches::rename(&state, repo, &old, &new).await
}

#[tauri::command]
pub async fn merged_branches(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<Vec<MergedBranchView>, ApiError> {
    branches::merged(&state, repo).await
}

#[tauri::command]
pub async fn list_tags(state: State<'_, AppState>, repo: u64) -> Result<Vec<TagView>, ApiError> {
    branches::tags(&state, repo).await
}

#[tauri::command]
pub async fn create_tag(
    state: State<'_, AppState>,
    repo: u64,
    name: String,
    commit: String,
    message: String,
) -> Result<(), ApiError> {
    branches::create_tag(&state, repo, &name, &commit, &message).await
}

#[tauri::command]
pub async fn push_tag(state: State<'_, AppState>, repo: u64, name: String) -> Result<(), ApiError> {
    branches::push_tag(&state, repo, &name).await
}

#[tauri::command]
pub async fn delete_tag(
    state: State<'_, AppState>,
    repo: u64,
    name: String,
) -> Result<(), ApiError> {
    branches::delete_tag(&state, repo, &name).await
}

#[tauri::command]
pub async fn delete_merged(
    state: State<'_, AppState>,
    repo: u64,
    names: Vec<String>,
) -> Result<(), ApiError> {
    branches::delete_merged(&state, repo, &names).await
}

#[tauri::command]
pub async fn kept_commits(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<Vec<KeptCommit>, ApiError> {
    branches::kept_commits(&state, repo).await
}

#[tauri::command]
pub async fn get_commit_back(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
) -> Result<String, ApiError> {
    branches::get_commit_back(&state, repo, &id).await
}

#[tauri::command]
pub async fn pull_choosing(
    state: State<'_, AppState>,
    repo: u64,
    paths: Vec<String>,
    side: Side,
) -> Result<PullView, ApiError> {
    branches::pull_choosing(&state, repo, &paths, side).await
}

#[tauri::command]
pub async fn combine_preview(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<CombineView, ApiError> {
    branches::combine_preview(&state, repo).await
}

#[tauri::command]
pub async fn update_preview(
    state: State<'_, AppState>,
    repo: u64,
    from: String,
) -> Result<CombineView, ApiError> {
    branches::update_preview(&state, repo, &from).await
}

#[tauri::command]
pub async fn update_from(
    state: State<'_, AppState>,
    repo: u64,
    from: String,
    ours: String,
    theirs: String,
    choices: Option<BTreeMap<String, Side>>,
) -> Result<(), ApiError> {
    let choices = choices.unwrap_or_default();
    branches::update_from(&state, repo, &from, &ours, &theirs, &choices).await
}

#[tauri::command]
pub async fn combine_versions(
    state: State<'_, AppState>,
    repo: u64,
    ours: String,
    theirs: String,
    path: String,
) -> Result<Versions, ApiError> {
    branches::combine_versions(&state, repo, &ours, &theirs, &path).await
}

#[tauri::command]
pub async fn combine(
    state: State<'_, AppState>,
    repo: u64,
    ours: String,
    theirs: String,
    choices: Option<BTreeMap<String, Side>>,
) -> Result<(), ApiError> {
    branches::combine(&state, repo, &ours, &theirs, &choices.unwrap_or_default()).await
}

#[tauri::command]
pub async fn push(
    state: State<'_, AppState>,
    repo: u64,
    branch: String,
    set_upstream: Option<bool>,
) -> Result<(), ApiError> {
    branches::push(&state, repo, &branch, set_upstream.unwrap_or(false)).await
}

#[tauri::command]
pub async fn push_size(
    state: State<'_, AppState>,
    repo: u64,
    branch: String,
) -> Result<PushSize, ApiError> {
    branches::push_size(&state, repo, &branch).await
}

#[tauri::command]
pub async fn detect_default_branch(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<String, ApiError> {
    branches::detect_default_branch(&state, repo).await
}

#[tauri::command]
pub async fn network_progress(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<Option<ProgressView>, ApiError> {
    branches::progress(&state, repo).await
}

#[tauri::command]
pub async fn cancel_network(state: State<'_, AppState>, repo: u64) -> Result<(), ApiError> {
    branches::cancel_network(&state, repo).await
}

#[tauri::command]
pub async fn history_page(
    state: State<'_, AppState>,
    repo: u64,
    skip: usize,
    limit: usize,
) -> Result<HistoryPage, ApiError> {
    history::page(&state, repo, skip, limit).await
}

#[tauri::command]
pub async fn commit_files(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
) -> Result<CommitFiles, ApiError> {
    history::files(&state, repo, &id).await
}

#[tauri::command]
pub async fn commit_description(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
) -> Result<String, ApiError> {
    history::description(&state, repo, &id).await
}

#[tauri::command]
pub async fn changed_elsewhere(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<Vec<ElsewhereView>, ApiError> {
    elsewhere::load(&state, repo).await
}

#[tauri::command]
pub async fn check_server(state: State<'_, AppState>, repo: u64) -> Result<(), ApiError> {
    branches::check_server(&state, repo).await
}

#[tauri::command]
pub async fn read_picture(
    state: State<'_, AppState>,
    repo: u64,
    path: String,
    at: String,
) -> Result<PictureView, ApiError> {
    pictures::read(&state, repo, &path, &at).await
}

#[tauri::command]
pub async fn fetch_picture(
    state: State<'_, AppState>,
    repo: u64,
    path: String,
    at: String,
) -> Result<(), ApiError> {
    pictures::fetch(&state, repo, &path, &at).await
}

#[tauri::command]
pub async fn commit_file_diff(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
    path: String,
    full: Option<bool>,
    ignore_spaces: Option<bool>,
) -> Result<FileDiff, ApiError> {
    let (full, ignore_spaces) = (full.unwrap_or(false), ignore_spaces.unwrap_or(false));
    history::file_diff(&state, repo, &id, &path, full, ignore_spaces).await
}

#[tauri::command]
pub async fn load_assets(state: State<'_, AppState>, repo: u64) -> Result<AssetsSummary, ApiError> {
    assets::load(&state, repo).await
}

#[tauri::command]
pub async fn assets_page(
    state: State<'_, AppState>,
    repo: u64,
    query: AssetQuery,
    offset: usize,
    limit: usize,
    facets: bool,
) -> Result<AssetsPage, ApiError> {
    assets::page(&state, repo, query, offset, limit, facets).await
}

#[tauri::command]
pub async fn lock_rules(state: State<'_, AppState>, repo: u64) -> Result<LockRules, ApiError> {
    settings::lock_rules(&state, repo).await
}

#[tauri::command]
pub async fn tool_versions(state: State<'_, AppState>) -> Result<ToolVersions, ApiError> {
    settings::tool_versions(&state).await
}

#[tauri::command]
pub async fn lfs_ready(state: State<'_, AppState>, repo: u64) -> Result<bool, ApiError> {
    settings::lfs_ready(&state, repo).await
}

#[tauri::command]
pub async fn allow_long_paths(state: State<'_, AppState>, repo: u64) -> Result<(), ApiError> {
    settings::allow_long_paths(&state, repo).await
}

#[tauri::command]
pub async fn missing_assets(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<Vec<String>, ApiError> {
    branches::missing_assets(&state, repo).await
}

#[tauri::command]
pub async fn download_missing(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<Vec<String>, ApiError> {
    branches::download_missing(&state, repo).await
}

#[tauri::command]
pub async fn set_up_lfs(state: State<'_, AppState>, repo: u64) -> Result<(), ApiError> {
    settings::set_up_lfs(&state, repo).await
}

#[tauri::command]
pub async fn apply_large_repo_settings(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<(), ApiError> {
    settings::apply_large_repo_settings(&state, repo).await
}

#[tauri::command]
pub async fn large_repo_settings(state: State<'_, AppState>, repo: u64) -> Result<bool, ApiError> {
    settings::large_repo_settings(&state, repo).await
}

#[tauri::command]
pub async fn remove_large_repo_settings(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<(), ApiError> {
    settings::remove_large_repo_settings(&state, repo).await
}

#[tauri::command]
pub async fn get_setting(
    state: State<'_, AppState>,
    key: String,
) -> Result<Option<String>, ApiError> {
    settings::get_setting(&state, &key).await
}

#[tauri::command]
pub async fn set_setting(
    state: State<'_, AppState>,
    key: String,
    value: String,
) -> Result<(), ApiError> {
    settings::set_setting(&state, &key, &value).await
}

#[tauri::command]
pub async fn repo_files(state: State<'_, AppState>, repo: u64) -> Result<RepoFilesView, ApiError> {
    files::list(&state, repo).await
}

#[tauri::command]
pub async fn suggest_repo_file(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
    options: SuggestOptions,
) -> Result<String, ApiError> {
    files::suggest(&state, repo, &id, options).await
}

#[tauri::command]
pub async fn create_repo_file(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
    text: String,
) -> Result<(), ApiError> {
    files::create(&state, repo, &id, text).await
}

#[tauri::command]
pub async fn repair_repo_file(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
) -> Result<barrage_git::standard::Repair, ApiError> {
    files::repair(&state, repo, &id).await
}

#[tauri::command]
pub async fn undo_repair_repo_file(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
    done: barrage_git::standard::Repair,
) -> Result<(), ApiError> {
    files::undo_repair(&state, repo, &id, done).await
}

#[tauri::command]
pub async fn missing_ignore(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<Option<usize>, ApiError> {
    files::missing_ignore(&state, repo).await
}

#[tauri::command]
pub async fn empty_folders(state: State<'_, AppState>, repo: u64) -> Result<Vec<String>, ApiError> {
    files::empty_folders(&state, repo).await
}

#[tauri::command]
pub async fn keep_folders(
    state: State<'_, AppState>,
    repo: u64,
    folders: Vec<String>,
) -> Result<Vec<String>, ApiError> {
    files::keep_folders(&state, repo, &folders).await
}

#[tauri::command]
pub async fn undo_keep_folders(
    state: State<'_, AppState>,
    repo: u64,
    folders: Vec<String>,
) -> Result<(), ApiError> {
    files::undo_keep_folders(&state, repo, &folders).await
}

#[tauri::command]
pub async fn undo_repo_file(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
    text: String,
) -> Result<(), ApiError> {
    files::undo(&state, repo, &id, text).await
}

#[tauri::command]
pub async fn can_undo_repo_file(
    state: State<'_, AppState>,
    repo: u64,
    id: String,
    text: String,
    added: bool,
) -> Result<bool, ApiError> {
    files::can_undo(&state, repo, &id, &text, added).await
}

#[tauri::command]
pub async fn preview_rules(
    state: State<'_, AppState>,
    repo: u64,
    text: String,
) -> Result<PreviewView, ApiError> {
    files::preview(&state, repo, &text).await
}

#[tauri::command]
pub async fn why_ignored(
    state: State<'_, AppState>,
    repo: u64,
    path: String,
) -> Result<ReasonView, ApiError> {
    files::why(&state, repo, &path).await
}

#[tauri::command]
pub async fn open_file(
    state: State<'_, AppState>,
    repo: u64,
    path: String,
) -> Result<(), ApiError> {
    outside::open_file(&state, repo, path).await
}

#[tauri::command]
pub async fn show_in_explorer(
    state: State<'_, AppState>,
    repo: u64,
    path: Option<String>,
) -> Result<(), ApiError> {
    outside::show_in_explorer(&state, repo, path).await
}

#[tauri::command]
pub async fn open_terminal(state: State<'_, AppState>, repo: u64) -> Result<(), ApiError> {
    outside::open_terminal(&state, repo).await
}

#[tauri::command]
pub async fn licence_text(id: String, year: u16, holder: String) -> Result<String, ApiError> {
    files::licence(&id, year, &holder)
}

#[tauri::command]
pub async fn add_rules(
    state: State<'_, AppState>,
    repo: u64,
    rules: Vec<String>,
) -> Result<String, ApiError> {
    files::add_rules(&state, repo, rules).await
}

#[tauri::command]
pub async fn ignored_files(state: State<'_, AppState>, repo: u64) -> Result<Ignored, ApiError> {
    files::ignored(&state, repo).await
}

#[tauri::command]
pub async fn paths_like(
    state: State<'_, AppState>,
    repo: u64,
    typed: String,
) -> Result<Vec<String>, ApiError> {
    files::paths_like(&state, repo, typed).await
}

#[tauri::command]
pub async fn fresh_copy(state: State<'_, AppState>, repo: u64) -> Result<FreshCopy, ApiError> {
    files::fresh_copy(&state, repo).await
}

#[tauri::command]
pub async fn rules_to_copy(
    state: State<'_, AppState>,
    repo: u64,
    other: String,
) -> Result<barrage_git::standard::RuleLines, ApiError> {
    files::rules_to_copy(&state, repo, other).await
}

#[tauri::command]
pub async fn copy_rules(
    state: State<'_, AppState>,
    repo: u64,
    ignore: Vec<String>,
    attributes: Vec<String>,
) -> Result<files::CopiedRules, ApiError> {
    files::copy_rules(&state, repo, ignore, attributes).await
}

#[tauri::command]
pub async fn undo_copy_rules(
    state: State<'_, AppState>,
    repo: u64,
    copied: files::CopiedRules,
) -> Result<(), ApiError> {
    files::undo_copy_rules(&state, repo, copied).await
}

#[tauri::command]
pub async fn check_rules(state: State<'_, AppState>, repo: u64) -> Result<RuleCheck, ApiError> {
    files::check_rules(&state, repo).await
}

#[tauri::command]
pub async fn remove_rule(
    state: State<'_, AppState>,
    repo: u64,
    line: usize,
    rule: String,
) -> Result<files::RemovedRuleView, ApiError> {
    files::remove_rule(&state, repo, line, rule).await
}

#[tauri::command]
pub async fn undo_remove_rule(
    state: State<'_, AppState>,
    repo: u64,
    before: String,
    after: String,
) -> Result<(), ApiError> {
    files::undo_remove_rule(&state, repo, before, after).await
}

#[tauri::command]
pub async fn unprotected(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<Vec<Unprotected>, ApiError> {
    files::unprotected(&state, repo).await
}

#[tauri::command]
pub async fn protect(
    state: State<'_, AppState>,
    repo: u64,
    endings: Vec<String>,
) -> Result<files::ProtectedView, ApiError> {
    files::protect(&state, repo, endings).await
}

#[tauri::command]
pub async fn undo_protect(
    state: State<'_, AppState>,
    repo: u64,
    added: String,
    created: bool,
) -> Result<(), ApiError> {
    files::undo_protect(&state, repo, added, created).await
}

#[tauri::command]
pub async fn undo_add_rules(
    state: State<'_, AppState>,
    repo: u64,
    added: String,
) -> Result<(), ApiError> {
    files::undo_add_rules(&state, repo, added).await
}

#[tauri::command]
pub async fn ignore(
    state: State<'_, AppState>,
    repo: u64,
    paths: Vec<String>,
    target: IgnoreTarget,
    only_here: bool,
) -> Result<IgnoredView, ApiError> {
    files::ignore(&state, repo, &paths, target, only_here).await
}

#[tauri::command]
pub async fn ignore_folders(
    state: State<'_, AppState>,
    repo: u64,
    folders: Vec<String>,
) -> Result<IgnoredView, ApiError> {
    files::ignore_folders(&state, repo, &folders).await
}

#[tauri::command]
pub async fn undo_ignore(
    state: State<'_, AppState>,
    repo: u64,
    added: String,
    created: bool,
    only_here: bool,
) -> Result<(), ApiError> {
    files::undo_ignore(&state, repo, added, created, only_here).await
}

#[tauri::command]
pub async fn staged_secrets(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<Vec<SuspectView>, ApiError> {
    files::staged_secrets(&state, repo).await
}

#[tauri::command]
pub async fn staged_warnings(
    state: State<'_, AppState>,
    repo: u64,
) -> Result<Vec<barrage_git::Warning>, ApiError> {
    files::staged_warnings(&state, repo).await
}

#[tauri::command]
pub async fn stop_tracking(
    state: State<'_, AppState>,
    repo: u64,
    paths: Vec<String>,
) -> Result<(), ApiError> {
    files::stop_tracking(&state, repo, paths).await
}

#[tauri::command]
pub async fn typed_message(
    state: State<'_, AppState>,
    root: String,
) -> Result<TypedMessage, ApiError> {
    settings::typed_message(&state, &root).await
}

#[tauri::command]
pub async fn keep_message(
    state: State<'_, AppState>,
    root: String,
    message: TypedMessage,
) -> Result<(), ApiError> {
    settings::keep_message(&state, &root, message).await
}

#[tauri::command]
pub async fn compare_check(
    state: State<'_, AppState>,
    repo: u64,
    target: TargetView,
) -> Result<CheckView, ApiError> {
    compare::check(&state, repo, target).await
}

#[tauri::command]
pub async fn compare_prepare(
    state: State<'_, AppState>,
    repo: u64,
    target: TargetView,
) -> Result<PreparedView, ApiError> {
    compare::prepare(&state, repo, target).await
}

#[tauri::command]
pub async fn compare_open(
    app: AppHandle,
    state: State<'_, AppState>,
    repo: u64,
    id: String,
) -> Result<(), ApiError> {
    compare::open(&state, repo, &id, move || {
        let _ = app.emit(COMPARE_CLOSED, repo);
    })
    .await
}

#[tauri::command]
pub async fn cancel_compare(state: State<'_, AppState>, repo: u64) -> Result<(), ApiError> {
    compare::cancel(&state, repo).await
}

#[tauri::command]
pub async fn unreal_engines(state: State<'_, AppState>) -> Result<Vec<EngineView>, ApiError> {
    compare::engines(&state).await
}

#[tauri::command]
pub async fn add_engine_folder(
    state: State<'_, AppState>,
    folder: String,
) -> Result<Vec<EngineView>, ApiError> {
    compare::add_folder(&state, &folder).await
}

#[tauri::command]
pub async fn remove_engine_folder(
    state: State<'_, AppState>,
    folder: String,
) -> Result<Vec<EngineView>, ApiError> {
    compare::remove_folder(&state, &folder).await
}

#[cfg(test)]
mod tests {
    /// Every command says which repository it is meant for, except those that
    /// have nothing to do with the open one.
    #[test]
    fn commands_name_their_repository() {
        const NONE: [&str; 19] = [
            "startable",
            "start_repo",
            "clone_repo",
            "clone_progress",
            "cancel_clone",
            "open_repo",
            "start_warning",
            "recent_repos",
            "remove_recent",
            "put_back_recent",
            "tool_versions",
            "get_setting",
            "set_setting",
            "typed_message",
            "keep_message",
            "licence_text",
            "unreal_engines",
            "add_engine_folder",
            "remove_engine_folder",
        ];
        let source = include_str!("commands.rs").replace("\r\n", "\n");
        let mut seen = 0;
        for command in source.split("\n#[tauri::command]\npub async fn ").skip(1) {
            let (head, _) = command.split_once(" {\n").unwrap();
            let name = head.split('(').next().unwrap();
            assert_eq!(head.contains("repo: u64"), !NONE.contains(&name), "{name}");
            seen += 1;
        }
        assert_eq!(seen, 138);
    }
}
