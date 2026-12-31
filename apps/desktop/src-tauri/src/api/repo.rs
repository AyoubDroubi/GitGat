//! Opening repositories and the recent-repositories list.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use barrage_git::{GitCli, Startable};
use barrage_store::{RecentRepo, Store, StoreError, TypedMessage};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    error::ApiError,
    state::{AppState, OpenRepo},
    watch::{IgnoreRules, WatchSpec, status_gap, watch_repo},
};

/// Journal entries older than this are deleted whenever a repository opens.
const JOURNAL_RETENTION_DAYS: u32 = 90;
/// Recents shown in the UI.
const RECENTS_SHOWN: usize = 20;
/// Recents scanned when looking for an equivalent spelling of a path.
pub(crate) const RECENTS_SCANNED: usize = 500;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoSummary {
    /// Which open this is: every command for this repository carries it, and
    /// it is never given out twice, not even for the same folder.
    pub generation: u64,
    pub root: String,
    pub name: String,
    /// The checked-out branch, also one without a commit yet.
    pub branch: Option<String>,
    /// Commit id when HEAD is detached: `branch` is `None` then.
    pub detached_at: Option<String>,
    pub remote: Option<String>,
    pub default_branch: Option<String>,
    /// `true` once a file watcher is running for this repository.
    pub watching: bool,
    /// Problems that did not stop the repository from opening (kinds such as
    /// `lfs_config`, `recents`, `watch`, `ignore_scan`).
    pub warnings: Vec<ApiError>,
}

/// What is checked out: a branch, or a commit without one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeadView {
    /// The checked-out branch, also one without a commit yet.
    pub branch: Option<String>,
    /// Commit id when HEAD is detached.
    pub detached_at: Option<String>,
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
pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        display(a).to_lowercase() == display(b).to_lowercase()
    } else {
        a == b
    }
}

/// What HEAD names. Only `detached_at` says that no branch is checked out: a
/// new repository has a branch, too, that git does not list yet.
async fn read_head(git: &GitCli, cancel: &CancellationToken) -> Result<HeadView, ApiError> {
    if git.is_detached(cancel).await? {
        let root = git.root().to_path_buf();
        let detached_at = tokio::task::spawn_blocking(move || barrage_git::head_oid(&root))
            .await
            .map_err(join_error)??;
        return Ok(HeadView {
            branch: None,
            detached_at,
        });
    }
    let text = tokio::fs::read_to_string(git.git_dir().join("HEAD")).await;
    let named = text.ok().and_then(|text| {
        let name = text.trim().strip_prefix("ref: refs/heads/")?;
        // What a repository with the newer ref storage has there.
        (name != ".invalid").then(|| name.to_owned())
    });
    let branch = match named {
        Some(name) => Some(name),
        None => {
            let listed = git.branches(cancel).await?;
            listed.into_iter().find(|b| b.is_head).map(|b| b.name)
        }
    };
    Ok(HeadView {
        branch,
        detached_at: None,
    })
}

/// What the open repository has checked out.
pub async fn head(state: &AppState, repo: u64) -> Result<HeadView, ApiError> {
    let repo = state.repo(repo).await?;
    read_head(&repo.git, &repo.cancel).await
}

/// Whether `path` is an Unreal project in which a repository can start. Read-only.
pub async fn startable(path: &str) -> Result<Option<Startable>, ApiError> {
    let cancel = CancellationToken::new();
    Ok(barrage_git::startable(&PathBuf::from(path), &cancel).await?)
}

/// Starts a repository there. Commits nothing. Returns the files it wrote.
pub async fn start(
    path: &str,
    leave_out: bool,
    protect: bool,
) -> Result<Vec<&'static str>, ApiError> {
    let cancel = CancellationToken::new();
    Ok(barrage_git::start(&PathBuf::from(path), leave_out, protect, &cancel).await?)
}

/// What a clone that is there lacks.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cloned {
    /// Files of LFS that the server does not have either.
    pub lacking: Vec<String>,
    /// Why the files of LFS did not all arrive.
    pub failed: Option<ApiError>,
}

/// Clones `address` into the new folder `path`. An error means that the folder
/// is not there. Opens nothing.
pub async fn clone(state: &AppState, address: &str, path: &str) -> Result<Cloned, ApiError> {
    let cancel = CancellationToken::new();
    let (_busy, on_progress) = state.begin_clone(cancel.clone())?;
    let lacks = barrage_git::NewClone {
        address: address.to_owned(),
        folder: PathBuf::from(path),
        env: state.git_env().to_vec(),
        on_progress,
    }
    .run(&cancel)
    .await?;
    Ok(Cloned {
        lacking: lacks.files,
        failed: lacks.failed.map(ApiError::from),
    })
}

/// Opens the repository containing `path` and makes it the open one.
///
/// Everything slow, and everything that can fail, comes before that moment:
/// until then the repository before stays open and usable. After it, commands
/// for that one are refused, also while the answer is still on its way to the
/// window. An operation that runs there goes on, with its lock, to its end.
///
/// `repository_changed` when an open that started later was faster.
pub async fn open(state: &AppState, path: &str) -> Result<RepoSummary, ApiError> {
    let dir = PathBuf::from(path);
    let generation = state.next_generation();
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

    let head = read_head(&git, &cancel).await.unwrap_or_default();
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
        cancel,
        info_attributes,
        generation,
        ended: Arc::default(),
    };
    let rules = match scan_ignored(state, &repo).await {
        Ok(rules) => Some(rules),
        Err(e) => {
            warnings.push(ApiError::new(
                "ignore_scan",
                format!("could not scan ignored folders: {}", e.message),
            ));
            None
        }
    };
    repo.git.clean_kept().await;
    state.publish(repo, rules).await?;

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
        generation,
        root: display(&root),
        name: folder_name(&root),
        branch: head.branch,
        detached_at: head.detached_at,
        remote,
        default_branch,
        watching: false,
        warnings,
    })
}

/// `core.excludesFile` when unset: `$XDG_CONFIG_HOME/git/ignore`, else
/// `$HOME/.config/git/ignore` (the state's git environment wins over the
/// process environment, as it does for git itself).
fn default_excludes_file(env: &[(OsString, OsString)]) -> Option<PathBuf> {
    let var = |key: &str| {
        env.iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .or_else(|| std::env::var_os(key))
            .filter(|v| !v.is_empty())
    };
    if let Some(xdg) = var("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(xdg).join("git").join("ignore"));
    }
    var("HOME").or_else(|| var("USERPROFILE")).map(|home| {
        PathBuf::from(home)
            .join(".config")
            .join("git")
            .join("ignore")
    })
}

/// Builds the ignore rules from every `.gitignore` (paths relative to
/// `root`), `info/exclude` and the excludes file. Blocking (reads files).
fn build_rules(
    root: &Path,
    gitignores: &[String],
    exclude: Option<&Path>,
    excludes_file: Option<&Path>,
) -> IgnoreRules {
    let mut b = IgnoreRules::builder(root);
    for rel in gitignores {
        let dir = rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        b.gitignore_file(dir, &root.join(rel));
    }
    for file in [exclude, excludes_file].into_iter().flatten() {
        if file.is_file() {
            b.exclude_file(file);
        }
    }
    b.build()
}

/// Reads the ignore rules the watcher applies: every `.gitignore`
/// (tracked, or untracked and not itself ignored), `info/exclude` and
/// `core.excludesFile`, matched at any depth.
///
/// This only reduces event churn, never correctness (status always asks git).
/// The rules are rebuilt when a `.gitignore` or `info/exclude` changes; an
/// edit of the global excludes file (outside the repository, not watched)
/// takes effect on the next open.
async fn scan_ignored(state: &AppState, repo: &OpenRepo) -> Result<IgnoreRules, ApiError> {
    let gitignores = repo.git.gitignore_files(&repo.cancel).await?;
    let exclude = repo.git.git_path("info/exclude", &repo.cancel).await.ok();
    let excludes_file = match repo.git.configured_excludes_file(&repo.cancel).await? {
        Some(file) => Some(file),
        None => default_excludes_file(state.git_env()),
    };
    let root = repo.root.clone();
    tokio::task::spawn_blocking(move || {
        build_rules(
            &root,
            &gitignores,
            exclude.as_deref(),
            excludes_file.as_deref(),
        )
    })
    .await
    .map_err(join_error)
}

/// Writes nothing for a repository that is not the open one any more.
async fn rescan_ignored(state: &AppState, repo: &OpenRepo) -> Result<(), ApiError> {
    let rules = scan_ignored(state, repo).await?;
    state.replace_ignores(repo.generation, rules).await;
    Ok(())
}

/// Recomputes the ignore rules of the open repository (call after an ignore
/// file changed).
pub async fn refresh_ignored(state: &AppState, repo: u64) -> Result<(), ApiError> {
    let repo = state.repo(repo).await?;
    rescan_ignored(state, &repo).await
}

/// Delay before a rescan, so a burst of `.gitignore` writes (a checkout)
/// costs one rescan.
const RESCAN_DELAY: Duration = Duration::from_millis(200);

/// How long opening waits for the watcher. A network drive that is gone can
/// keep the system busy for minutes, and until then the window has no answer.
const WATCH_LIMIT: Duration = Duration::from_secs(10);

/// Runs `start` on a thread of its own. `None` if it takes longer than
/// `limit`: `late` gets what it returns then, if it ever does.
async fn within<T: Send + 'static>(
    limit: Duration,
    start: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
    late: impl FnOnce(T) + Send + 'static,
) -> Result<Option<T>, ApiError> {
    let mut started = tokio::task::spawn_blocking(start);
    match tokio::time::timeout(limit, &mut started).await {
        Ok(started) => started
            .map_err(|e| ApiError::new("watch", format!("watcher task failed: {e}")))?
            .map(Some),
        Err(_) => {
            tokio::spawn(async move {
                if let Ok(Ok(started)) = started.await {
                    late(started);
                }
            });
            Ok(None)
        }
    }
}

/// Starts the file watcher for the repository `summary` describes, unless
/// another open has replaced it in the meantime. Failure becomes a warning
/// (`watch`); the repository stays open either way. `on_change` runs from a
/// background thread after each debounced burst and is told which open it is
/// about.
pub async fn start_watching(
    state: &AppState,
    summary: &mut RepoSummary,
    on_change: impl Fn(u64) + Send + Sync + 'static,
) {
    let Ok(repo) = state.repo(summary.generation).await else {
        return; // superseded by a newer open
    };
    let id = repo.generation;
    let ignores = state.ignores();
    let handle = tokio::runtime::Handle::current();
    // The watcher is stored inside the state, so its callbacks must not own it.
    let rescan_state = state.downgrade();
    let gap_state = state.downgrade();
    let rescan_repo = repo.clone();
    let rescan_pending = Arc::new(AtomicBool::new(false));
    let root = repo.root.clone();
    let git_dir = repo.git.git_dir().to_path_buf();
    let common_dir = repo.git.common_dir().to_path_buf();
    let on_change = Arc::new(on_change);
    let changed = Arc::clone(&on_change);
    let start = move || {
        // Same spelling as the root (no `\\?\`, same drive-letter case), so
        // event paths can be matched against both.
        let git_dir = dunce::canonicalize(&git_dir).unwrap_or(git_dir);
        let common_dir = dunce::canonicalize(&common_dir).unwrap_or(common_dir);
        let spec = WatchSpec {
            root,
            // Differs from the gitdir only in a linked worktree (shared refs).
            common_dir: (common_dir != git_dir).then_some(common_dir),
            git_dir: Some(git_dir),
            ignores,
            min_gap: Box::new(move || {
                gap_state
                    .upgrade()
                    .map(|s| status_gap(s.last_status_duration()))
                    .unwrap_or_default()
            }),
        };
        watch_repo(
            spec,
            move || changed(id),
            move || {
                // One rescan per burst of ignore-file writes.
                if rescan_pending.swap(true, Ordering::SeqCst) {
                    return;
                }
                let Some(state) = rescan_state.upgrade() else {
                    return; // the application state is gone
                };
                let (repo, pending) = (rescan_repo.clone(), Arc::clone(&rescan_pending));
                handle.spawn(async move {
                    tokio::time::sleep(RESCAN_DELAY).await;
                    pending.store(false, Ordering::SeqCst);
                    let _ = rescan_ignored(&state, &repo).await;
                });
            },
        )
    };
    let late_state = state.downgrade();
    let late = move |watcher| {
        // What happened until now was seen by nobody.
        if late_state
            .upgrade()
            .is_some_and(|state| state.set_watcher(id, watcher))
        {
            on_change(id);
        }
    };
    match within(WATCH_LIMIT, start, late).await {
        // Refused (not installed) when a newer open happened meanwhile.
        Ok(Some(watcher)) => summary.watching = state.set_watcher(repo.generation, watcher),
        Ok(None) => summary.warnings.push(ApiError::new(
            "watch",
            "the folder answers slowly, so changes made outside may show up late",
        )),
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

/// What [`remove_recent`] forgot, for [`put_back_recent`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovedRecent {
    pub path: String,
    pub last_opened: i64,
    /// The message that was being written.
    pub summary: String,
    pub description: String,
}

/// Removes `path` (and any other spelling of the same folder) from the
/// recents list. Never touches the folder itself; unknown paths are fine.
pub async fn remove_recent(state: &AppState, path: &str) -> Result<Vec<RemovedRecent>, ApiError> {
    let store = state.store();
    let target = PathBuf::from(path);
    tokio::task::spawn_blocking(move || {
        let store = store.lock().unwrap_or_else(|p| p.into_inner());
        let mut removed = Vec::new();
        for recent in store.recents(RECENTS_SCANNED)? {
            if same_path(&recent.path, &target) {
                let message = store.typed_message(&recent.path)?.unwrap_or_default();
                store.remove_recent(&recent.path)?;
                removed.push(RemovedRecent {
                    path: recent.path.to_string_lossy().into_owned(),
                    last_opened: recent.last_opened,
                    summary: message.summary,
                    description: message.description,
                });
            }
        }
        Ok(removed)
    })
    .await
    .map_err(join_error)?
}

/// Takes [`remove_recent`] back.
pub async fn put_back_recent(
    state: &AppState,
    removed: Vec<RemovedRecent>,
) -> Result<(), ApiError> {
    let store = state.store();
    tokio::task::spawn_blocking(move || {
        let store = store.lock().unwrap_or_else(|p| p.into_inner());
        for r in removed {
            let recent = RecentRepo {
                path: r.path.into(),
                last_opened: r.last_opened,
            };
            let message = TypedMessage {
                summary: r.summary,
                description: r.description,
            };
            store.put_back_recent(&recent, Some(&message))?;
        }
        Ok(())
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

#[cfg(test)]
mod watch_limit_tests {
    use super::*;

    #[tokio::test]
    async fn opening_does_not_wait_for_a_watcher_that_hangs() {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (late, mut came) = tokio::sync::mpsc::unbounded_channel();
        let start = move || {
            wait.recv().unwrap();
            Ok(7)
        };
        let limit = Duration::from_millis(50);
        let started = within(limit, start, move |watcher| late.send(watcher).unwrap());
        assert_eq!(started.await.unwrap(), None);
        // It is used all the same once it is there.
        go.send(()).unwrap();
        assert_eq!(came.recv().await, Some(7));
    }

    #[tokio::test]
    async fn a_watcher_in_time_or_its_error_is_the_answer() {
        let limit = Duration::from_secs(30);
        let started = within(limit, || Ok(7), |_| panic!("not late")).await;
        assert_eq!(started.unwrap(), Some(7));
        let failed = within::<()>(limit, || Err(ApiError::new("watch", "no")), |()| {});
        assert_eq!(failed.await.unwrap_err().message, "no");
    }
}
