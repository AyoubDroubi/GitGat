//! Two versions of an asset in Unreal Editor.
//!
//! In two steps, so that a download can be stopped and nothing opens for
//! somebody who has gone on to another file: [`prepare`] writes both versions,
//! [`open`] starts the editor with them. Takes no operation slot: nothing in
//! the folder, in the index or in a branch changes.

use std::path::{Path, PathBuf};

use barrage_core::RepoPath;
use barrage_git::{CompareTarget, Compared};
use barrage_unreal::{
    CompareError, Engine, EngineSources, Prepared, Project, check_asset, check_engine_folder,
    check_paths, find_project,
};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    api::repo::{join_error, same_path},
    error::ApiError,
    state::{AppState, OpenRepo},
};

/// A JSON list. Not a setting of the window: a folder in it may be started.
const FOLDERS: &str = "unreal_engine_folders";

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TargetView {
    Unstaged { path: String },
    Staged { path: String },
    Commit { id: String, path: String },
}

impl TargetView {
    fn parse(self) -> Result<CompareTarget, ApiError> {
        let target = match self {
            Self::Unstaged { path } => CompareTarget::Unstaged(RepoPath::parse(&path)?),
            Self::Staged { path } => CompareTarget::Staged(RepoPath::parse(&path)?),
            Self::Commit { id, path } => CompareTarget::Commit {
                id,
                path: RepoPath::parse(&path)?,
            },
        };
        check_asset(target.path())?;
        Ok(target)
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct CheckView {
    pub engine: String,
    /// Bytes that Git LFS has to get first.
    pub download: Option<u64>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct PreparedView {
    pub id: String,
    pub engine: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct EngineView {
    pub version: String,
    pub folder: String,
    /// The person added it, and can take it out again.
    pub added: bool,
}

/// One comparison is prepared at a time, and one editor open for a project.
#[derive(Debug, Default)]
pub(crate) struct Comparisons {
    pub sources: Option<EngineSources>,
    given_out: u64,
    preparing: CancellationToken,
    ready: Option<Ready>,
    open: Vec<PathBuf>,
}

#[derive(Debug)]
struct Ready {
    id: String,
    project: Project,
    engine: Engine,
    prepared: Prepared,
}

impl Comparisons {
    /// Stops what is being prepared and removes what is ready. An editor that
    /// is open stays.
    pub fn forget(&mut self) {
        self.preparing.cancel();
        self.ready = None;
    }

    fn is_open(&self, project: &Path) -> bool {
        self.open.iter().any(|open| same_path(open, project))
    }

    fn close(&mut self, project: &Path) {
        self.open.retain(|open| !same_path(open, project));
    }
}

fn already_open() -> ApiError {
    ApiError::new(
        "compare_running",
        "A comparison is already open for this project.",
    )
}

fn added_folders(state: &AppState) -> Result<Vec<PathBuf>, ApiError> {
    let store = state.store();
    let store = store.lock().unwrap_or_else(|p| p.into_inner());
    let kept = store.get_setting(FOLDERS)?;
    Ok(kept
        .and_then(|list| serde_json::from_str(&list).ok())
        .unwrap_or_default())
}

/// Reads files and the registry: not for an async thread.
fn sources(state: &AppState) -> Result<EngineSources, ApiError> {
    let added = added_folders(state)?;
    Ok(match state.with_comparisons(|c| c.sources.clone()) {
        Some(sources) => EngineSources { added, ..sources },
        None => EngineSources::of_this_computer(added),
    })
}

struct Checked {
    versions: (Compared, Compared),
    project: Project,
    engine: Engine,
}

/// Everything that can be known before a download.
async fn look(
    state: &AppState,
    repo: &OpenRepo,
    target: &CompareTarget,
) -> Result<Checked, ApiError> {
    let versions = repo.git.compare_versions(target, &repo.cancel).await?;
    let versions = versions.ok_or(CompareError::OneVersion)?;
    let file = repo.root.join(target.path().as_str());
    let own = state.clone();
    let (project, engine) = tokio::task::spawn_blocking(move || {
        let project = find_project(&file)?;
        let engine = sources(&own)?.engine_for(&project)?;
        check_paths(&project, &engine)?;
        Ok::<_, ApiError>((project, engine))
    })
    .await
    .map_err(join_error)??;
    if state.with_comparisons(|c| c.is_open(&project.file)) {
        return Err(already_open());
    }
    Ok(Checked {
        versions,
        project,
        engine,
    })
}

/// Whether `target` can be compared, with which engine, and what has to be
/// downloaded for it.
pub async fn check(state: &AppState, repo: u64, target: TargetView) -> Result<CheckView, ApiError> {
    let target = target.parse()?;
    let repo = state.repo(repo).await?;
    let checked = look(state, &repo, &target).await?;
    let (before, after) = &checked.versions;
    let missing = [
        repo.git.missing_bytes(before, &repo.cancel).await?,
        repo.git.missing_bytes(after, &repo.cancel).await?,
    ];
    Ok(CheckView {
        engine: checked.engine.version,
        download: missing.into_iter().flatten().reduce(|a, b| a + b),
    })
}

/// Writes both versions. The answer's id is good for one [`open`]; a newer
/// one, [`cancel`] and another repository make it worthless.
pub async fn prepare(
    state: &AppState,
    repo: u64,
    target: TargetView,
) -> Result<PreparedView, ApiError> {
    let target = target.parse()?;
    let repo = state.repo(repo).await?;
    let stop = repo.cancel.child_token();
    state.with_comparisons(|c| {
        c.forget();
        c.preparing = stop.clone();
    });
    let repo = OpenRepo {
        cancel: stop.clone(),
        ..repo
    };
    let checked = look(state, &repo, &target).await?;
    let prepared = barrage_unreal::prepare(&repo.git, &target, &stop).await?;
    state.with_comparisons(|c| {
        // Asked under the lock under which it is stopped.
        if stop.is_cancelled() {
            return Err(ApiError::new("cancelled", "the comparison was cancelled"));
        }
        c.given_out += 1;
        let id = c.given_out.to_string();
        let engine = checked.engine.version.clone();
        c.ready = Some(Ready {
            id: id.clone(),
            project: checked.project,
            engine: checked.engine,
            prepared,
        });
        Ok(PreparedView { id, engine })
    })
}

/// Starts the editor with what [`prepare`] wrote. `closed` is called when it
/// has ended.
pub async fn open(
    state: &AppState,
    repo: u64,
    id: &str,
    closed: impl FnOnce() + Send + 'static,
) -> Result<(), ApiError> {
    state.repo(repo).await?;
    let ready = state.with_comparisons(|c| {
        let ready = c.ready.take_if(|ready| ready.id == id).ok_or_else(|| {
            ApiError::new("compare_expired", "This comparison is not ready any more.")
        })?;
        if c.is_open(&ready.project.file) {
            return Err(already_open());
        }
        c.open.push(ready.project.file.clone());
        Ok(ready)
    })?;
    let own = state.clone();
    tokio::task::spawn_blocking(move || {
        let project = ready.project.file.clone();
        let started =
            barrage_unreal::start_and_follow(&ready.project, &ready.engine, ready.prepared);
        let running = started.inspect_err(|_| own.with_comparisons(|c| c.close(&project)))?;
        // It may be open for hours, and must not keep the state alive.
        let state = own.downgrade();
        std::thread::spawn(move || {
            running.wait();
            if let Some(state) = state.upgrade() {
                state.with_comparisons(|c| c.close(&project));
            }
            closed();
        });
        Ok(())
    })
    .await
    .map_err(join_error)?
}

/// Stops the preparing. Also right when nothing is prepared.
pub async fn cancel(state: &AppState, repo: u64) -> Result<(), ApiError> {
    state.repo(repo).await?;
    state.with_comparisons(Comparisons::forget);
    Ok(())
}

fn view(sources: &EngineSources) -> Vec<EngineView> {
    let found = sources.installed().into_iter();
    found
        .map(|engine| EngineView {
            added: sources.added.iter().any(|a| same_path(a, &engine.folder)),
            version: engine.version,
            folder: engine.folder.display().to_string(),
        })
        .collect()
}

/// The engines of this computer, the newest first.
pub async fn engines(state: &AppState) -> Result<Vec<EngineView>, ApiError> {
    let state = state.clone();
    tokio::task::spawn_blocking(move || Ok(view(&sources(&state)?)))
        .await
        .map_err(join_error)?
}

/// Takes a folder that the person chose, and answers with the new list.
pub async fn add_folder(state: &AppState, folder: &str) -> Result<Vec<EngineView>, ApiError> {
    let (state, folder) = (state.clone(), PathBuf::from(folder));
    tokio::task::spawn_blocking(move || {
        let folder = check_engine_folder(&folder)?.folder;
        let mut added = added_folders(&state)?;
        if !added.iter().any(|known| same_path(known, &folder)) {
            added.push(folder);
            keep_folders(&state, &added)?;
        }
        Ok(view(&sources(&state)?))
    })
    .await
    .map_err(join_error)?
}

fn keep_folders(state: &AppState, added: &[PathBuf]) -> Result<(), ApiError> {
    let list =
        serde_json::to_string(added).map_err(|e| ApiError::new("non_utf8_path", e.to_string()))?;
    let store = state.store();
    let store = store.lock().unwrap_or_else(|p| p.into_inner());
    Ok(store.set_setting(FOLDERS, &list)?)
}

/// Takes back [`add_folder`]: a project cannot start what lies there any more,
/// unless the launcher or the registry names it too. Deletes nothing there.
pub async fn remove_folder(state: &AppState, folder: &str) -> Result<Vec<EngineView>, ApiError> {
    let (state, folder) = (state.clone(), PathBuf::from(folder));
    tokio::task::spawn_blocking(move || {
        let mut added = added_folders(&state)?;
        added.retain(|known| !same_path(known, &folder));
        keep_folders(&state, &added)?;
        Ok(view(&sources(&state)?))
    })
    .await
    .map_err(join_error)?
}
