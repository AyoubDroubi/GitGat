//! The Assets rules header and the Settings screen: lockable patterns of the
//! default branch, tool versions, large-repository settings and the small set
//! of application settings the UI may persist.

use std::path::{Path, PathBuf};

use barrage_git::OperationSlot::Worktree;
pub use barrage_lfs::LockRules;
use barrage_process::{CommandSpec, run};
use barrage_store::{Store, StoreError};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    api::{
        changes::journal,
        repo::{RECENTS_SCANNED, join_error, same_path},
    },
    error::ApiError,
    state::AppState,
};

/// Installed tool versions; `None` when the tool is missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolVersions {
    /// `2.47.1.windows.1` from `git --version`.
    pub git: Option<String>,
    /// `3.5.1` from `git lfs version`.
    pub git_lfs: Option<String>,
}

/// Application settings the UI may read and write, with their allowed values.
/// Anything else is refused, so the settings table can never become a place
/// for tokens or arbitrary data.
const ALLOWED_SETTINGS: [(&str, &[&str]); 1] = [("theme", &["dark", "light"])];

fn allowed_values(key: &str) -> Result<&'static [&'static str], ApiError> {
    ALLOWED_SETTINGS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, values)| *values)
        .ok_or_else(|| ApiError::invalid_input(format!("unknown setting `{key}`")))
}

/// Value of an allowlisted setting, `None` when it was never set.
pub async fn get_setting(state: &AppState, key: &str) -> Result<Option<String>, ApiError> {
    let allowed = allowed_values(key)?;
    let store = state.store();
    let key = key.to_owned();
    let value = tokio::task::spawn_blocking(move || {
        store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_setting(&key)
    })
    .await
    .map_err(join_error)??;
    // A value written by an older or newer build that is no longer allowed
    // reads as unset rather than reaching the UI.
    Ok(value.filter(|v| allowed.contains(&v.as_str())))
}

/// Stores an allowlisted setting; other keys or values are `invalid_input`.
pub async fn set_setting(state: &AppState, key: &str, value: &str) -> Result<(), ApiError> {
    if !allowed_values(key)?.contains(&value) {
        return Err(ApiError::invalid_input(format!(
            "`{value}` is not a valid value for `{key}`"
        )));
    }
    let store = state.store();
    let (key, value) = (key.to_owned(), value.to_owned());
    tokio::task::spawn_blocking(move || {
        store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .set_setting(&key, &value)
    })
    .await
    .map_err(join_error)??;
    Ok(())
}

/// The commit message that is being written, kept over a restart.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypedMessage {
    pub summary: String,
    pub description: String,
}

/// More than anybody types; what is longer stays in the window only.
pub(super) const LONGEST_MESSAGE: usize = 1024 * 1024;

/// The spelling under which the recent repository `root` is stored.
fn recent_path(store: &Store, root: &Path) -> Result<Option<PathBuf>, StoreError> {
    let recents = store.recents(RECENTS_SCANNED)?;
    Ok(recents
        .into_iter()
        .map(|r| r.path)
        .find(|path| same_path(path, root)))
}

/// The message kept for `root`; empty when there is none.
pub async fn typed_message(state: &AppState, root: &str) -> Result<TypedMessage, ApiError> {
    let store = state.store();
    let root = PathBuf::from(root);
    let kept = tokio::task::spawn_blocking(move || {
        let store = store.lock().unwrap_or_else(|p| p.into_inner());
        match recent_path(&store, &root)? {
            Some(path) => store.typed_message(&path),
            None => Ok(None),
        }
    })
    .await
    .map_err(join_error)??;
    let kept = kept.unwrap_or_default();
    Ok(TypedMessage {
        summary: kept.summary,
        description: kept.description,
    })
}

/// Keeps the message for `root`, in the local database only: it never goes
/// to the journal or a log. `root` need not be open any more, but must be a
/// recent repository; for others nothing is kept.
pub async fn keep_message(
    state: &AppState,
    root: &str,
    message: TypedMessage,
) -> Result<(), ApiError> {
    if message.summary.len() + message.description.len() > LONGEST_MESSAGE {
        return Err(ApiError::invalid_input("the message is too long to keep"));
    }
    let store = state.store();
    let root = PathBuf::from(root);
    tokio::task::spawn_blocking(move || {
        let store = store.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(path) = recent_path(&store, &root)? {
            let message = barrage_store::TypedMessage {
                summary: message.summary,
                description: message.description,
            };
            store.keep_message(&path, &message)?;
        }
        Ok::<(), StoreError>(())
    })
    .await
    .map_err(join_error)??;
    Ok(())
}

/// Lockable patterns of the default branch, never the working tree. Fails
/// when they do not hold (`attributes_overridden`) or cannot be read
/// (`no_default_branch` when `origin/HEAD` is unknown).
pub async fn lock_rules(state: &AppState, repo: u64) -> Result<LockRules, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(barrage_lfs::lock_rules(&repo.git, &repo.cancel).await?)
}

/// Writes the large-repository settings (`feature.manyFiles`,
/// `core.fsmonitor`, `core.untrackedCache`, `index.version=4`) to the open
/// repository's local config only.
pub async fn apply_large_repo_settings(state: &AppState, repo: u64) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "large_repo_settings").await?;
    let result = repo.git.apply_large_repo_settings(&repo.cancel).await;
    let outcome = match &result {
        Ok(()) => "ok".to_owned(),
        Err(e) => e.kind().as_str().to_owned(),
    };
    journal(state, &repo, "large_repo_settings", String::new(), outcome).await;
    Ok(result?)
}

/// Whether [`apply_large_repo_settings`] holds for the open repository.
pub async fn large_repo_settings(state: &AppState, repo: u64) -> Result<bool, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.has_large_repo_settings(&repo.cancel).await?)
}

/// Takes [`apply_large_repo_settings`] back.
pub async fn remove_large_repo_settings(state: &AppState, repo: u64) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "large_repo_settings").await?;
    let result = repo.git.remove_large_repo_settings(&repo.cancel).await;
    let outcome = match &result {
        Ok(()) => "ok".to_owned(),
        Err(e) => e.kind().as_str().to_owned(),
    };
    journal(state, &repo, "large_repo_settings", "off".into(), outcome).await;
    Ok(result?)
}

/// Whether git has the filter that hands files to Git LFS.
pub async fn lfs_ready(state: &AppState, repo: u64) -> Result<bool, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.lfs_ready(&repo.cancel).await?)
}

/// `git lfs install --local`: for the open repository only.
pub async fn set_up_lfs(state: &AppState, repo: u64) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "set_up_lfs").await?;
    let result = repo.git.set_up_lfs(&repo.cancel).await;
    let outcome = match &result {
        Ok(()) => "ok".to_owned(),
        Err(e) => e.kind().as_str().to_owned(),
    };
    journal(state, &repo, "set_up_lfs", String::new(), outcome).await;
    Ok(result?)
}

/// Paths over 260 characters, for the open repository only.
pub async fn allow_long_paths(state: &AppState, repo: u64) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "long_paths").await?;
    let result = repo
        .git
        .set_local_config(barrage_git::LocalSetting::LongPaths, &repo.cancel)
        .await;
    let outcome = match &result {
        Ok(()) => "ok".to_owned(),
        Err(e) => e.kind().as_str().to_owned(),
    };
    journal(state, &repo, "long_paths", "on".into(), outcome).await;
    Ok(result?)
}

/// `git --version` and `git lfs version`. A missing tool is `None`, never an
/// error: the Settings screen explains what it means.
pub async fn tool_versions(state: &AppState) -> Result<ToolVersions, ApiError> {
    let cancel = CancellationToken::new();
    let git = probe(state, &["--version"], &cancel)
        .await
        .as_deref()
        .and_then(parse_git_version);
    let git_lfs = match git {
        Some(_) => probe(state, &["lfs", "version"], &cancel)
            .await
            .as_deref()
            .and_then(parse_lfs_version),
        None => None,
    };
    Ok(ToolVersions { git, git_lfs })
}

/// Stdout of `git <args>` run outside any repository, or `None` if git could
/// not be started or failed.
async fn probe(state: &AppState, args: &[&str], cancel: &CancellationToken) -> Option<String> {
    let mut spec = CommandSpec::new(PathBuf::from("git"), std::env::temp_dir()).args(args);
    for (key, value) in state.git_env() {
        spec = spec.env(key, value);
    }
    let out = run(spec, cancel).await.ok()?;
    (out.code == 0).then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `git version 2.47.1.windows.1` → `2.47.1.windows.1`.
fn parse_git_version(text: &str) -> Option<String> {
    let version = text.trim().strip_prefix("git version ")?.trim();
    (!version.is_empty()).then(|| version.to_owned())
}

/// `git-lfs/3.5.1 (GitHub; windows amd64; go 1.22.2)` → `3.5.1`.
fn parse_lfs_version(text: &str) -> Option<String> {
    let rest = text.trim().strip_prefix("git-lfs/")?;
    let version = rest.split_whitespace().next()?;
    (!version.is_empty()).then(|| version.to_owned())
}

/// What the person has to know about the start of the app, if anything.
pub async fn start_warning(state: &AppState) -> Result<Option<ApiError>, ApiError> {
    let store = state.store();
    tokio::task::spawn_blocking(move || {
        let store = store.lock().unwrap_or_else(|p| p.into_inner());
        store.backup_error().map(|e| {
            ApiError::new(
                "no_backup",
                format!(
                    "Barrage Gate brought its recent repositories and settings up to date, but \
                     could not keep a copy of the old ones: {e}. Nothing is lost. Only an older \
                     version of Barrage Gate cannot read them any more."
                ),
            )
        })
    })
    .await
    .map_err(join_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_parsed_from_tool_output() {
        assert_eq!(
            parse_git_version("git version 2.47.1.windows.1\n").as_deref(),
            Some("2.47.1.windows.1")
        );
        assert_eq!(parse_git_version("usage: git").as_deref(), None);
        assert_eq!(
            parse_lfs_version("git-lfs/3.5.1 (GitHub; windows amd64; go 1.22.2)\n").as_deref(),
            Some("3.5.1")
        );
        assert_eq!(
            parse_lfs_version("git: 'lfs' is not a git command").as_deref(),
            None
        );
    }
}
