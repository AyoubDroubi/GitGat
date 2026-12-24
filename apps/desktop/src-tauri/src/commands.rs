//! Tauri commands: thin async wrappers over `api::*`.
//!
//! Argument names are camelCase on the JS side (`maxLines`); Tauri maps them
//! to the snake_case parameters here.

use barrage_git::{CommitFiles, FileDiff};
use tauri::{AppHandle, Emitter, State};

use crate::{
    api::{
        assets::{self, AssetQuery, AssetsPage, AssetsSummary},
        branches::{self, BranchView, RemoteBranchView},
        changes::{self, LeftOut, StatusView},
        history::{self, HistoryPage},
        repo::{self, HeadView, RecentEntry, RepoSummary},
        settings::{self, LockRules, ToolVersions},
    },
    error::ApiError,
    state::AppState,
};

/// Event emitted (payload `null`) when the open repository changed on disk.
pub const REPO_CHANGED: &str = "repo-changed";

#[tauri::command]
pub async fn open_repo(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<RepoSummary, ApiError> {
    let mut summary = repo::open(&state, &path).await?;
    repo::start_watching(&state, &mut summary, move || {
        let _ = app.emit(REPO_CHANGED, ());
    })
    .await;
    Ok(summary)
}

#[tauri::command]
pub async fn head(state: State<'_, AppState>) -> Result<HeadView, ApiError> {
    repo::head(&state).await
}

#[tauri::command]
pub async fn recent_repos(state: State<'_, AppState>) -> Result<Vec<RecentEntry>, ApiError> {
    repo::recents(&state).await
}

#[tauri::command]
pub async fn remove_recent(state: State<'_, AppState>, path: String) -> Result<(), ApiError> {
    repo::remove_recent(&state, &path).await
}

#[tauri::command]
pub async fn get_status(state: State<'_, AppState>) -> Result<StatusView, ApiError> {
    changes::status(&state).await
}

#[tauri::command]
pub async fn stage_paths(state: State<'_, AppState>, paths: Vec<String>) -> Result<(), ApiError> {
    changes::stage(&state, paths).await
}

#[tauri::command]
pub async fn stage_all(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<LeftOut, ApiError> {
    changes::stage_all(&state, paths).await
}

#[tauri::command]
pub async fn unstage_paths(state: State<'_, AppState>, paths: Vec<String>) -> Result<(), ApiError> {
    changes::unstage(&state, paths).await
}

#[tauri::command]
pub async fn discard_paths(state: State<'_, AppState>, paths: Vec<String>) -> Result<(), ApiError> {
    changes::discard(&state, paths).await
}

#[tauri::command]
pub async fn restore_left_over(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<Vec<String>, ApiError> {
    changes::restore_left_over(&state, paths).await
}

#[tauri::command]
pub async fn commit(
    state: State<'_, AppState>,
    message: String,
    with_left_over: Option<bool>,
) -> Result<String, ApiError> {
    if with_left_over.unwrap_or(false) {
        changes::commit_with_left_over(&state, &message).await
    } else {
        changes::commit(&state, &message).await
    }
}

#[tauri::command]
pub async fn file_diff(
    state: State<'_, AppState>,
    path: String,
    staged: bool,
    full: Option<bool>,
) -> Result<FileDiff, ApiError> {
    changes::diff(&state, &path, staged, full.unwrap_or(false)).await
}

#[tauri::command]
pub async fn list_branches(state: State<'_, AppState>) -> Result<Vec<BranchView>, ApiError> {
    branches::list(&state).await
}

#[tauri::command]
pub async fn list_remote_branches(
    state: State<'_, AppState>,
) -> Result<Vec<RemoteBranchView>, ApiError> {
    branches::list_remote(&state).await
}

#[tauri::command]
pub async fn create_branch(
    state: State<'_, AppState>,
    name: String,
    start: Option<String>,
) -> Result<(), ApiError> {
    branches::create(&state, &name, start.as_deref().unwrap_or("HEAD")).await
}

#[tauri::command]
pub async fn switch_branch(state: State<'_, AppState>, name: String) -> Result<(), ApiError> {
    branches::switch(&state, &name).await
}

#[tauri::command]
pub async fn delete_branch(state: State<'_, AppState>, name: String) -> Result<(), ApiError> {
    branches::delete(&state, &name).await
}

#[tauri::command]
pub async fn fetch(state: State<'_, AppState>) -> Result<(), ApiError> {
    branches::fetch(&state).await
}

#[tauri::command]
pub async fn pull(state: State<'_, AppState>) -> Result<(), ApiError> {
    branches::pull(&state).await
}

#[tauri::command]
pub async fn push(
    state: State<'_, AppState>,
    branch: String,
    set_upstream: Option<bool>,
) -> Result<(), ApiError> {
    branches::push(&state, &branch, set_upstream.unwrap_or(false)).await
}

#[tauri::command]
pub async fn detect_default_branch(state: State<'_, AppState>) -> Result<String, ApiError> {
    branches::detect_default_branch(&state).await
}

#[tauri::command]
pub async fn cancel_network(state: State<'_, AppState>) -> Result<(), ApiError> {
    branches::cancel_network(&state).await
}

#[tauri::command]
pub async fn history_page(
    state: State<'_, AppState>,
    skip: usize,
    limit: usize,
) -> Result<HistoryPage, ApiError> {
    history::page(&state, skip, limit).await
}

#[tauri::command]
pub async fn commit_files(state: State<'_, AppState>, id: String) -> Result<CommitFiles, ApiError> {
    history::files(&state, &id).await
}

#[tauri::command]
pub async fn commit_file_diff(
    state: State<'_, AppState>,
    id: String,
    path: String,
    full: Option<bool>,
) -> Result<FileDiff, ApiError> {
    history::file_diff(&state, &id, &path, full.unwrap_or(false)).await
}

#[tauri::command]
pub async fn load_assets(state: State<'_, AppState>) -> Result<AssetsSummary, ApiError> {
    assets::load(&state).await
}

#[tauri::command]
pub async fn assets_page(
    state: State<'_, AppState>,
    query: AssetQuery,
    offset: usize,
    limit: usize,
    facets: bool,
) -> Result<AssetsPage, ApiError> {
    assets::page(&state, query, offset, limit, facets).await
}

#[tauri::command]
pub async fn lock_rules(state: State<'_, AppState>) -> Result<LockRules, ApiError> {
    settings::lock_rules(&state).await
}

#[tauri::command]
pub async fn tool_versions(state: State<'_, AppState>) -> Result<ToolVersions, ApiError> {
    settings::tool_versions(&state).await
}

#[tauri::command]
pub async fn apply_large_repo_settings(state: State<'_, AppState>) -> Result<(), ApiError> {
    settings::apply_large_repo_settings(&state).await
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
