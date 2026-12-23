//! Debounced file watcher for the open repository.
//!
//! Unreal and other tools write files behind our back; the Changes list must
//! refresh without a manual click. Raw `notify` events are filtered (object
//! and LFS stores and `index.lock` churn are noise), then coalesced: one
//! `on_change` call follows a burst once it has been quiet for 300 ms, and no
//! later than one second after the burst began.

use std::{
    path::{Component, Path},
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::error::ApiError;

/// A burst must be quiet this long before `on_change` fires.
const QUIET: Duration = Duration::from_millis(300);
/// Continuous churn still emits at least this often.
const MAX_HOLD: Duration = Duration::from_secs(1);

/// Keeps the watch alive; dropping it stops the watcher and its thread.
pub struct WatchHandle {
    _watcher: RecommendedWatcher,
}

/// `true` for paths whose changes never affect the Changes list:
/// `.git` itself, `.git/objects/**`, `.git/lfs/**` and `.git/index.lock`.
fn ignored(root: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(root) else {
        return false;
    };
    let mut parts = rel.components().filter_map(|c| match c {
        Component::Normal(s) => s.to_str(),
        _ => None,
    });
    let Some(first) = parts.next() else {
        return false;
    };
    if !first.eq_ignore_ascii_case(".git") {
        return false;
    }
    match parts.next() {
        // The `.git` directory entry itself (its mtime moves with every
        // lock file created inside it).
        None => true,
        Some(second) => {
            second.eq_ignore_ascii_case("objects")
                || second.eq_ignore_ascii_case("lfs")
                || (second.eq_ignore_ascii_case("index.lock") && parts.next().is_none())
        }
    }
}

/// Whether a raw event should wake the debouncer. Errors (including the
/// platform's event-queue overflow) always count: something may have changed.
fn relevant(root: &Path, event: &notify::Result<Event>) -> bool {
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
                    .any(|p| !ignored(root, p) && !(modify && p.is_dir()))
        }
    }
}

/// Watches `root` recursively and calls `on_change` (from a background
/// thread) after each debounced burst of relevant changes.
pub fn watch(root: &Path, on_change: impl Fn() + Send + 'static) -> Result<WatchHandle, ApiError> {
    let (tx, rx) = mpsc::channel::<()>();
    let watched = root.to_path_buf();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
        if relevant(&watched, &event) {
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
        ignored(root, &root.join(rel))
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
}
