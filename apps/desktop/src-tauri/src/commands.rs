//! Tauri commands: thin async wrappers over `api::*`.
//!
//! Argument names are camelCase on the JS side (`maxLines`); Tauri maps them
//! to the snake_case parameters here.

use barrage_git::FileDiff;
use tauri::{AppHandle, Emitter, State};

use crate::{
    api::{
        changes::{self, StatusView},
        repo::{self, RecentEntry, RepoSummary},
    },
    error::ApiError,
    state::AppState,
    watch::watch,
};

/// Event emitted (payload `null`) when the open repository changed on disk.
pub const REPO_CHANGED: &str = "repo-changed";

#[tauri::command]
pub async fn open_repo(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<RepoSummary, ApiError> {
    let summary = repo::open(&state, &path).await?;
    let handle = watch(std::path::Path::new(&summary.root), move || {
        let _ = app.emit(REPO_CHANGED, ());
    })?;
    state.set_watcher(handle);
    Ok(summary)
}

#[tauri::command]
pub async fn recent_repos(state: State<'_, AppState>) -> Result<Vec<RecentEntry>, ApiError> {
    repo::recents(&state).await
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
pub async fn unstage_paths(state: State<'_, AppState>, paths: Vec<String>) -> Result<(), ApiError> {
    changes::unstage(&state, paths).await
}

#[tauri::command]
pub async fn discard_paths(state: State<'_, AppState>, paths: Vec<String>) -> Result<(), ApiError> {
    changes::discard(&state, paths).await
}

#[tauri::command]
pub async fn commit(state: State<'_, AppState>, message: String) -> Result<String, ApiError> {
    changes::commit(&state, &message).await
}

#[tauri::command]
pub async fn file_diff(
    state: State<'_, AppState>,
    path: String,
    staged: bool,
    max_lines: Option<usize>,
) -> Result<FileDiff, ApiError> {
    changes::diff(&state, &path, staged, max_lines).await
}
