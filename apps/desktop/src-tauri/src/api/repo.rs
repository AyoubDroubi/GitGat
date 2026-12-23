//! Opening repositories and the recent-repositories list.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use barrage_git::GitCli;
use barrage_store::{Store, StoreError};
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{
    error::ApiError,
    state::{AppState, OpenRepo},
    watch::watch_with,
};

/// Journal entries older than this are deleted whenever a repository opens.
const JOURNAL_RETENTION_DAYS: u32 = 90;
/// Recents shown in the UI.
const RECENTS_SHOWN: usize = 20;
/// Recents scanned when looking for an equivalent spelling of a path.
const RECENTS_SCANNED: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoSummary {
    pub root: String,
    pub name: String,
    pub branch: Option<String>,
    pub remote: Option<String>,
    pub default_branch: Option<String>,
    /// `true` once a file watcher is running for this repository.
    pub watching: bool,
    /// Problems that did not stop the repository from opening (kinds such as
    /// `lfs_config`, `recents`, `watch`, `ignore_scan`).
    pub warnings: Vec<ApiError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentEntry {
    pub path: String,
    pub name: String,
    /// Unix seconds.
    pub last_opened: i64,
    /// `false` when the folder no longer exists on disk.
    pub exists: bool,
}

/// Removes `user[:password]@` from the authority of a URL, so a remote that
/// embeds credentials is never shown (or sent over IPC) with them.
fn redact_url(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.to_owned();
    };
    let (scheme, rest) = url.split_at(scheme_end + 3);
    let authority_end = rest.find('/').unwrap_or(rest.len());
    match rest[..authority_end].rfind('@') {
        Some(at) => format!("{scheme}{}", &rest[at + 1..]),
        None => url.to_owned(),
    }
}

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| display(path))
}

/// Same folder under another spelling: case-insensitive on Windows.
fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        display(a).to_lowercase() == display(b).to_lowercase()
    } else {
        a == b
    }
}

/// Opens the repository containing `path` and makes it the current one.
pub async fn open(state: &AppState, path: &str) -> Result<RepoSummary, ApiError> {
    let dir = PathBuf::from(path);
    let is_dir = tokio::fs::metadata(&dir)
        .await
        .map(|m| m.is_dir())
        .unwrap_or(false);
    if !is_dir {
        return Err(ApiError::new(
            "not_a_repository",
            format!("`{path}` is not an existing folder"),
        ));
    }

    let cancel = CancellationToken::new();
    let mut git = GitCli::open(&dir, &cancel).await?;
    for (key, value) in state.git_env() {
        git = git.with_env(key, value);
    }
    let mut warnings = Vec::new();

    // Barrage Gate applies read-only flags itself; git-lfs must not set them
    // from working-tree attributes. Best effort: a read-only config must not
    // keep the repository closed.
    if let Err(e) = barrage_lfs::configure_repository(&git, &cancel).await {
        warnings.push(ApiError::new(
            "lfs_config",
            format!("could not set lfs.setlockablereadonly=false: {e}"),
        ));
    }

    // The canonical form (no `\?\` prefix) is what recents are keyed on.
    let top = git.root().to_path_buf();
    let root = tokio::task::spawn_blocking(move || dunce::canonicalize(&top).unwrap_or(top))
        .await
        .map_err(join_error)?;

    let info_attributes = git
        .git_path("info/attributes", &cancel)
        .await
        .unwrap_or_else(|_| root.join(".git").join("info").join("attributes"));

    let branch = git
        .branches(&cancel)
        .await
        .ok()
        .and_then(|b| b.into_iter().find(|b| b.is_head).map(|b| b.name));
    let remote = git
        .origin_url(&cancel)
        .await
        .ok()
        .flatten()
        .map(|u| redact_url(&u));
    let default_branch = git.default_branch(&cancel).await.ok();

    let repo = OpenRepo {
        git,
        root: root.clone(),
        network_cancel: cancel.child_token(),
        cancel,
        info_attributes,
        generation: 0, // assigned by `set_repo`
    };
    let repo = state.set_repo(repo).await;
    if let Err(e) = scan_ignored(state, &repo).await {
        warnings.push(ApiError::new(
            "ignore_scan",
            format!("could not scan ignored folders: {}", e.message),
        ));
    }

    let store = state.store();
    let recent_root = root.clone();
    let recorded = tokio::task::spawn_blocking(move || record_open(&store, &recent_root))
        .await
        .map_err(join_error)
        .and_then(|r| r.map_err(ApiError::from));
    if let Err(e) = recorded {
        warnings.push(ApiError::new(
            "recents",
            format!("could not record the recent repository: {}", e.message),
        ));
    }

    Ok(RepoSummary {
        root: display(&root),
        name: folder_name(&root),
        branch,
        remote,
        default_branch,
        watching: false,
        warnings,
    })
}

/// Most directories examined per level for ignore rules.
const MAX_SCANNED_DIRS: usize = 2000;

/// Candidate directories to ask `check-ignore` about, relative to `root`: every
/// top-level directory, plus the sub-directories of any top-level directory
/// holding a `*.uproject` (the `<repo>/Game/Saved/` layout of Unreal projects).
fn candidate_dirs(root: &Path) -> Vec<String> {
    fn dirs_of(path: &Path) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(read) = std::fs::read_dir(path) {
            for entry in read.flatten().take(MAX_SCANNED_DIRS) {
                if entry.file_type().is_ok_and(|t| t.is_dir())
                    && let Some(name) = entry.file_name().to_str()
                {
                    out.push(name.to_owned());
                }
            }
        }
        out
    }
    fn has_uproject(dir: &Path) -> bool {
        std::fs::read_dir(dir).is_ok_and(|read| {
            read.flatten().take(MAX_SCANNED_DIRS).any(|e| {
                e.path()
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("uproject"))
            })
        })
    }
    let mut names = Vec::new();
    for top in dirs_of(root) {
        if top == ".git" {
            continue;
        }
        let top_path = root.join(&top);
        if has_uproject(&top_path) {
            for sub in dirs_of(&top_path) {
                names.push(format!("{top}/{sub}"));
            }
        }
        names.push(top);
    }
    names
}

/// Recomputes the gitignored directories the watcher skips: top-level ones
/// and `<dir>/<sub>` under a `*.uproject` folder.
///
/// This only reduces event churn, never correctness (status always asks git).
/// Ignore rules that apply only to deeper directories, and edits of
/// `.git/info/exclude` or nested `.gitignore` files, are not tracked; the
/// worst case is a few extra `repo-changed` events.
///
/// A scan for an open that has since been replaced writes nothing.
async fn scan_ignored(state: &AppState, repo: &OpenRepo) -> Result<(), ApiError> {
    let root = repo.root.clone();
    let names = tokio::task::spawn_blocking(move || candidate_dirs(&root))
        .await
        .map_err(join_error)?;
    let ignored = repo.git.ignored_dirs(&names, &repo.cancel).await?;
    if state.current_generation() == repo.generation {
        state.ignores().set(ignored);
    }
    Ok(())
}

/// Recomputes the ignored directories of the open repository (call after
/// `.gitignore` changed).
pub async fn refresh_ignored(state: &AppState) -> Result<(), ApiError> {
    let repo = state.current().await?;
    scan_ignored(state, &repo).await
}

/// Starts the file watcher for the repository `summary` describes, unless
/// another open has replaced it in the meantime. Failure becomes a warning
/// (`watch`); the repository stays open either way. `on_change` runs from a
/// background thread after each debounced burst.
pub async fn start_watching(
    state: &AppState,
    summary: &mut RepoSummary,
    on_change: impl Fn() + Send + 'static,
) {
    let repo = match state.current().await {
        Ok(r) if display(&r.root) == summary.root => r,
        _ => return, // superseded by a newer open
    };
    let ignores = state.ignores();
    let handle = tokio::runtime::Handle::current();
    // The watcher is stored inside the state, so its callback must not own it.
    let rescan_state = state.downgrade();
    let rescan_repo = repo.clone();
    let root = repo.root.clone();
    let started = tokio::task::spawn_blocking(move || {
        watch_with(&root, ignores, on_change, move || {
            let Some(state) = rescan_state.upgrade() else {
                return; // the application state is gone
            };
            let repo = rescan_repo.clone();
            handle.spawn(async move {
                let _ = scan_ignored(&state, &repo).await;
            });
        })
    })
    .await
    .map_err(|e| ApiError::new("watch", format!("watcher task failed: {e}")))
    .and_then(|r| r);
    match started {
        // Refused (not installed) when a newer open happened meanwhile.
        Ok(watcher) => summary.watching = state.set_watcher(repo.generation, watcher),
        Err(e) => summary.warnings.push(e),
    }
}

/// Touches the recents entry (re-using an existing spelling of the same
/// folder) and prunes the old journal.
fn record_open(store: &Mutex<Store>, root: &Path) -> Result<(), StoreError> {
    let store = store.lock().unwrap_or_else(|p| p.into_inner());
    let existing = store
        .recents(RECENTS_SCANNED)?
        .into_iter()
        .map(|r| r.path)
        .find(|p| same_path(p, root));
    store.touch_recent(existing.as_deref().unwrap_or(root))?;
    store.journal_prune_older_than_days(JOURNAL_RETENTION_DAYS)?;
    Ok(())
}

/// Most recently opened repositories, newest first. A folder that has since
/// been deleted is listed with `exists: false` instead of failing.
pub async fn recents(state: &AppState) -> Result<Vec<RecentEntry>, ApiError> {
    let store = state.store();
    tokio::task::spawn_blocking(move || {
        let rows = store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .recents(RECENTS_SHOWN)?;
        Ok(rows
            .into_iter()
            .map(|r| RecentEntry {
                name: folder_name(&r.path),
                exists: r.path.is_dir(),
                path: display(&r.path),
                last_opened: r.last_opened,
            })
            .collect())
    })
    .await
    .map_err(join_error)?
}

pub(crate) fn join_error(e: tokio::task::JoinError) -> ApiError {
    ApiError::new("internal", format!("background task failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_are_stripped_from_urls() {
        assert_eq!(
            redact_url("https://user:secret@dev.azure.com/org/p/_git/r"),
            "https://dev.azure.com/org/p/_git/r"
        );
        assert_eq!(
            redact_url("https://token@github.com/o/r.git"),
            "https://github.com/o/r.git"
        );
        assert_eq!(
            redact_url("https://github.com/o/r.git"),
            "https://github.com/o/r.git"
        );
        assert_eq!(
            redact_url("git@github.com:o/r.git"),
            "git@github.com:o/r.git"
        );
        assert_eq!(redact_url("C:/repos/remote.git"), "C:/repos/remote.git");
    }
}
