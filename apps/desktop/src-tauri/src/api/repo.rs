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

    // The canonical form (no `\\?\` prefix) is what recents are keyed on.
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

    state
        .set_repo(OpenRepo {
            git,
            root: root.clone(),
            cancel,
            info_attributes,
        })
        .await;

    let store = state.store();
    let recent_root = root.clone();
    tokio::task::spawn_blocking(move || record_open(&store, &recent_root))
        .await
        .map_err(join_error)??;

    Ok(RepoSummary {
        root: display(&root),
        name: folder_name(&root),
        branch,
        remote,
        default_branch,
    })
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
