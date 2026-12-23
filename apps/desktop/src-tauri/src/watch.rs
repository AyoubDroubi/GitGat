//! Debounced file watcher for the open repository.
//!
//! Unreal and other tools write files behind our back; the Changes list must
//! refresh without a manual click. Raw `notify` events are filtered (object
//! and LFS stores, `index.lock` churn and top-level gitignored directories
//! such as `Saved/` or `Intermediate/` are noise), then coalesced: one
//! `on_change` call follows a burst once it has been quiet for 300 ms, and no
//! later than one second after the burst began.

use std::{
    collections::HashSet,
    path::{Component, Path},
    sync::{
        Arc, Mutex,
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::error::ApiError;

/// A burst must be quiet this long before `on_change` fires.
const QUIET: Duration = Duration::from_millis(300);
/// Continuous churn still emits at least this often.
const MAX_HOLD: Duration = Duration::from_secs(1);

/// Names (lower-cased, `/`-separated: `Saved` or `Game/Saved`) of directories
/// whose events are dropped.
/// Shared between the open repository state and the running watcher, so it
/// can be recomputed without restarting the watch.
#[derive(Clone, Default)]
pub struct IgnoreSet(Arc<Mutex<HashSet<String>>>);

impl IgnoreSet {
    pub fn set(&self, names: impl IntoIterator<Item = String>) {
        let names = names.into_iter().map(|n| n.to_lowercase()).collect();
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = names;
    }

    /// `name` is matched case-insensitively.
    pub fn contains(&self, name: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&name.to_lowercase())
    }
}

/// Keeps the watch alive; dropping it stops the watcher and its thread.
pub struct WatchHandle {
    _watcher: RecommendedWatcher,
}

fn components(root: &Path, path: &Path) -> Option<Vec<String>> {
    let rel = path.strip_prefix(root).ok()?;
    Some(
        rel.components()
            .filter_map(|c| match c {
                Component::Normal(s) => s.to_str().map(str::to_owned),
                _ => None,
            })
            .collect(),
    )
}

/// `true` for paths whose changes never affect the Changes list:
/// `.git` itself, `.git/objects/**`, `.git/lfs/**`, `.git/index.lock` and
/// anything under a top-level gitignored directory.
fn ignored(root: &Path, path: &Path, ignores: &IgnoreSet) -> bool {
    let Some(parts) = components(root, path) else {
        return false;
    };
    let Some(first) = parts.first() else {
        return false;
    };
    if !first.eq_ignore_ascii_case(".git") {
        // A top-level directory, or `<dir>/<sub>` for nested UE layouts.
        return ignores.contains(first)
            || parts
                .get(1)
                .is_some_and(|second| ignores.contains(&format!("{first}/{second}")));
    }
    match parts.get(1) {
        // The `.git` directory entry itself (its mtime moves with every
        // lock file created inside it).
        None => true,
        Some(second) => {
            second.eq_ignore_ascii_case("objects")
                || second.eq_ignore_ascii_case("lfs")
                || (second.eq_ignore_ascii_case("index.lock") && parts.len() == 2)
        }
    }
}

/// `true` when the root `.gitignore` itself was touched.
fn is_root_gitignore(root: &Path, path: &Path) -> bool {
    components(root, path).is_some_and(|p| p.len() == 1 && p[0].eq_ignore_ascii_case(".gitignore"))
}

/// Whether a raw event should wake the debouncer. Errors (including the
/// platform's event-queue overflow) always count: something may have changed.
fn relevant(root: &Path, ignores: &IgnoreSet, event: &notify::Result<Event>) -> bool {
    match event {
        Err(_) => true,
        Ok(ev) => {
            // Reads do not change the repository (and our own `git status`
            // would otherwise retrigger the watcher on inotify platforms).
            if matches!(ev.kind, EventKind::Access(_)) {
                return false;
            }
            // A directory whose mtime merely moved (Windows reports it for the
            // parent of every file written) is not a content change; the file
            // event itself arrives separately.
            let modify = matches!(ev.kind, EventKind::Modify(_));
            ev.paths.is_empty()
                || ev
                    .paths
                    .iter()
                    .any(|p| !ignored(root, p, ignores) && !(modify && p.is_dir()))
        }
    }
}

/// Watches `root` recursively and calls `on_change` (from a background
/// thread) after each debounced burst of relevant changes.
pub fn watch(root: &Path, on_change: impl Fn() + Send + 'static) -> Result<WatchHandle, ApiError> {
    watch_with(root, IgnoreSet::default(), on_change, || {})
}

/// Like [`watch`], dropping events under the directories in `ignores` and
/// calling `on_gitignore_change` (immediately, from the notify thread: keep it
/// cheap) whenever the root `.gitignore` is touched.
pub fn watch_with(
    root: &Path,
    ignores: IgnoreSet,
    on_change: impl Fn() + Send + 'static,
    on_gitignore_change: impl Fn() + Send + 'static,
) -> Result<WatchHandle, ApiError> {
    let (tx, rx) = mpsc::channel::<()>();
    let watched = root.to_path_buf();
    let on_gitignore_change = Mutex::new(on_gitignore_change);
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
        if let Ok(ev) = &event
            && !matches!(ev.kind, EventKind::Access(_))
            && ev.paths.iter().any(|p| is_root_gitignore(&watched, p))
        {
            (on_gitignore_change
                .lock()
                .unwrap_or_else(|p| p.into_inner()))();
        }
        if relevant(&watched, &ignores, &event) {
            let _ = tx.send(());
        }
    })
    .map_err(|e| ApiError::new("watch", format!("cannot watch the repository: {e}")))?;
    watcher
        .watch(root, RecursiveMode::Recursive)
        .map_err(|e| ApiError::new("watch", format!("cannot watch the repository: {e}")))?;

    std::thread::Builder::new()
        .name("repo-watch-debounce".into())
        .spawn(move || {
            // The sender lives in the watcher's callback; when the handle is
            // dropped the channel disconnects and this thread ends.
            while rx.recv().is_ok() {
                let began = Instant::now();
                loop {
                    let wait = QUIET.min(MAX_HOLD.saturating_sub(began.elapsed()));
                    if wait.is_zero() {
                        break;
                    }
                    match rx.recv_timeout(wait) {
                        Ok(()) => {}
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                on_change();
            }
        })
        .map_err(|e| ApiError::new("watch", format!("cannot start the watcher thread: {e}")))?;
    Ok(WatchHandle { _watcher: watcher })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ig(rel: &str) -> bool {
        let root = Path::new("/repo");
        ignored(root, &root.join(rel), &IgnoreSet::default())
    }

    #[test]
    fn git_noise_is_ignored_and_worktree_files_are_not() {
        assert!(ig(".git"));
        assert!(ig(".git/objects/ab/cdef"));
        assert!(ig(".git/objects"));
        assert!(ig(".git/lfs/tmp/x"));
        assert!(ig(".git/index.lock"));
        assert!(ig(".GIT/OBJECTS/x"));
        assert!(!ig(".git/index"));
        assert!(!ig(".git/HEAD"));
        assert!(!ig(".git/refs/heads/main"));
        assert!(!ig("Content/Hero.uasset"));
        assert!(!ig(".gitattributes"));
        assert!(!ig("sub/.git/index.lock/x"));
    }

    #[test]
    fn ignored_directories_drop_everything_beneath_them() {
        let root = Path::new("/repo");
        let set = IgnoreSet::default();
        set.set(["Saved".to_owned()]);
        assert!(ignored(root, &root.join("saved/Logs/a.log"), &set));
        assert!(ignored(root, &root.join("Saved"), &set));
        assert!(!ignored(root, &root.join("Content/Saved/a"), &set));
        assert!(!ignored(root, &root.join("Savedgames/a"), &set));
    }
}
