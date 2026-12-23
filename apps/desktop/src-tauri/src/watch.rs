//! Debounced file watcher for the open repository.
//!
//! Unreal and other tools write files behind our back; the Changes list must
//! refresh without a manual click. Raw `notify` events are filtered, then
//! coalesced: one `on_change` call follows a burst once it has been quiet for
//! 300 ms, and no later than one second after the burst began. After each
//! call the watcher pauses for [`WatchSpec::min_gap`], so a slow `git status`
//! is never asked for again before the previous one could finish.
//!
//! Filtering:
//! - Inside the git directory only an allowlist counts (`HEAD`, `index`,
//!   `packed-refs`, `refs/**`, merge/rebase/cherry-pick state, `FETCH_HEAD`,
//!   `config`, `info/attributes`, `info/exclude`). Everything else there is
//!   noise, notably the cookie files the fsmonitor daemon writes on every
//!   `git status` (`.git/.fsmonitor-daemon-*`, `fsmonitor--daemon/**`),
//!   which would otherwise refresh the UI forever.
//! - A linked worktree also watches the common dir, for its `refs/**` and
//!   `packed-refs` only (commits, branches and fetches made elsewhere).
//! - In the working tree, paths ignored by the repository's ignore rules
//!   ([`IgnoreRules`]: root and nested `.gitignore`, `info/exclude`,
//!   `core.excludesFile`) are dropped at any depth.
//!
//! Known gap: a *tracked* file inside an ignored directory (`git add -f`) is
//! filtered too, so an outside edit of it shows up on the next refresh for
//! another reason rather than at once. That is accepted: it only ever costs
//! freshness, never correctness (status always asks git).

use std::{
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        mpsc::{self, RecvTimeoutError},
    },
    time::{Duration, Instant},
};

use ignore::{
    Match,
    gitignore::{Gitignore, GitignoreBuilder},
};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::error::ApiError;

/// A burst must be quiet this long before `on_change` fires.
const QUIET: Duration = Duration::from_millis(300);
/// Continuous churn still emits at least this often.
const MAX_HOLD: Duration = Duration::from_secs(1);
/// Shortest pause after an emission (see [`status_gap`]).
pub const MIN_GAP_FLOOR: Duration = Duration::from_millis(250);
/// Longest pause after an emission.
pub const MIN_GAP_CEILING: Duration = Duration::from_secs(3);

/// Pause after a watcher emission: the duration of the last `git status`,
/// clamped to [250 ms, 3 s]. Explicit refreshes (after a mutation, a click)
/// are not affected; they call status directly.
pub fn status_gap(last_run: Duration) -> Duration {
    last_run.clamp(MIN_GAP_FLOOR, MIN_GAP_CEILING)
}

/// Ignore matching follows the file system's case rules.
const CASE_INSENSITIVE: bool = cfg!(any(windows, target_os = "macos"));

/// The ignore rules of a working tree, evaluated like git does: deeper
/// `.gitignore` files take precedence over shallower ones, then
/// `info/exclude`, then `core.excludesFile`; nothing below an ignored
/// directory is ever re-included.
#[derive(Default)]
pub struct IgnoreRules {
    /// `(directory relative to the root, '/'-separated, "" for the root,
    /// its .gitignore)`, deepest first.
    nested: Vec<(String, Gitignore)>,
    /// `info/exclude`, then `core.excludesFile` (relative to the root).
    global: Vec<Gitignore>,
}

impl IgnoreRules {
    pub fn builder(root: &Path) -> IgnoreRulesBuilder {
        IgnoreRulesBuilder {
            root: root.to_path_buf(),
            rules: IgnoreRules::default(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nested.is_empty() && self.global.is_empty()
    }

    /// Git's verdict for one path (all components known, `is_dir` for the
    /// last one): `Some(true)` ignored, `Some(false)` re-included, `None` no
    /// rule applies.
    fn decide(&self, rel: &str, is_dir: bool) -> Option<bool> {
        let verdict = |m: Match<&ignore::gitignore::Glob>| match m {
            Match::Ignore(_) => Some(true),
            Match::Whitelist(_) => Some(false),
            Match::None => None,
        };
        for (dir, rules) in &self.nested {
            let sub = if dir.is_empty() {
                rel
            } else if rel.len() > dir.len()
                && rel.as_bytes()[dir.len()] == b'/'
                && prefix_eq(&rel.as_bytes()[..dir.len()], dir.as_bytes())
            {
                &rel[dir.len() + 1..]
            } else {
                continue;
            };
            if let Some(v) = verdict(rules.matched(Path::new(sub), is_dir)) {
                return Some(v);
            }
        }
        self.global
            .iter()
            .find_map(|rules| verdict(rules.matched(Path::new(rel), is_dir)))
    }

    /// Whether the path with components `parts` (relative to the root) is
    /// ignored, itself or through an ignored parent directory.
    pub fn is_ignored(&self, parts: &[String], leaf_is_dir: bool) -> bool {
        if self.is_empty() {
            return false;
        }
        let mut rel = String::new();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                rel.push('/');
            }
            rel.push_str(part);
            let leaf = i + 1 == parts.len();
            match self.decide(&rel, !leaf || leaf_is_dir) {
                Some(true) => return true,
                Some(false) | None if leaf => return false,
                _ => {}
            }
        }
        false
    }
}

fn prefix_eq(a: &[u8], b: &[u8]) -> bool {
    if CASE_INSENSITIVE {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Collects ignore files into [`IgnoreRules`]. Unreadable files and bad
/// patterns are skipped: the rules only reduce event churn.
pub struct IgnoreRulesBuilder {
    root: PathBuf,
    rules: IgnoreRules,
}

impl IgnoreRulesBuilder {
    fn nested_builder(&self, dir: &str) -> GitignoreBuilder {
        let mut b = GitignoreBuilder::new(self.root.join(dir));
        b.case_insensitive(CASE_INSENSITIVE).ok();
        b
    }

    fn push_nested(&mut self, dir: &str, b: &GitignoreBuilder) {
        if let Ok(gi) = b.build()
            && !gi.is_empty()
        {
            self.rules
                .nested
                .push((dir.trim_matches('/').to_owned(), gi));
        }
    }

    /// The `.gitignore` at `dir` (relative, '/'-separated; "" = root).
    pub fn gitignore_file(&mut self, dir: &str, file: &Path) -> &mut Self {
        let mut b = self.nested_builder(dir);
        let _partial_errors = b.add(file);
        self.push_nested(dir, &b);
        self
    }

    /// Like [`Self::gitignore_file`] from text (tests).
    pub fn gitignore_text(&mut self, dir: &str, text: &str) -> &mut Self {
        let mut b = self.nested_builder(dir);
        for line in text.lines() {
            let _ = b.add_line(None, line);
        }
        self.push_nested(dir, &b);
        self
    }

    /// `info/exclude` or `core.excludesFile`, in that order (lower priority
    /// than every `.gitignore`).
    pub fn exclude_file(&mut self, file: &Path) -> &mut Self {
        let mut b = self.nested_builder("");
        let _partial_errors = b.add(file);
        if let Ok(gi) = b.build()
            && !gi.is_empty()
        {
            self.rules.global.push(gi);
        }
        self
    }

    pub fn build(mut self) -> IgnoreRules {
        // Deepest first; ties keep a stable order.
        self.rules
            .nested
            .sort_by_key(|(dir, _)| std::cmp::Reverse(depth(dir)));
        self.rules
    }
}

fn depth(dir: &str) -> usize {
    if dir.is_empty() {
        0
    } else {
        dir.split('/').count()
    }
}

/// The ignore rules of the open repository, shared between the repository
/// state and the running watcher so they can be rebuilt without restarting
/// the watch.
#[derive(Clone, Default)]
pub struct IgnoreSet(Arc<RwLock<Arc<IgnoreRules>>>);

impl IgnoreSet {
    pub fn replace(&self, rules: IgnoreRules) {
        *self.0.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(rules);
    }

    pub fn clear(&self) {
        self.replace(IgnoreRules::default());
    }

    fn rules(&self) -> Arc<IgnoreRules> {
        Arc::clone(&self.0.read().unwrap_or_else(|p| p.into_inner()))
    }

    /// Whether the directory `rel` ('/'-separated, relative to the root) is
    /// ignored.
    pub fn contains(&self, rel: &str) -> bool {
        let parts: Vec<String> = rel
            .split('/')
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect();
        self.rules().is_ignored(&parts, true)
    }

    fn is_ignored(&self, parts: &[String], path: &Path) -> bool {
        let rules = self.rules();
        !rules.is_empty() && rules.is_ignored(parts, path.is_dir())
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

/// ASCII-case-insensitive `prefix` test on bytes (never splits a character).
fn starts_ci(name: &str, prefix: &str) -> bool {
    name.len() > prefix.len()
        && name.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// `REBASE_HEAD` and the like, or the `rebase-merge`/`rebase-apply` folders.
fn is_rebase_state(name: &str) -> bool {
    starts_ci(name, "rebase-") || starts_ci(name, "REBASE_")
}

/// The files of a git directory whose changes matter to the UI. `parts` is
/// the path relative to the git directory.
fn git_dir_allows(parts: &[String]) -> bool {
    const FILES: [&str; 8] = [
        "HEAD",
        "index",
        "packed-refs",
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "FETCH_HEAD",
        "config",
    ];
    match parts {
        [] => false,
        [one] => FILES.iter().any(|f| one.eq_ignore_ascii_case(f)) || is_rebase_state(one),
        [first, ..] if first.eq_ignore_ascii_case("refs") => true,
        [first, ..] if starts_ci(first, "rebase-") => true,
        [info, file] if info.eq_ignore_ascii_case("info") => {
            file.eq_ignore_ascii_case("attributes") || file.eq_ignore_ascii_case("exclude")
        }
        _ => false,
    }
}

/// The shared part of a linked worktree's common dir: `refs/**` and
/// `packed-refs` (a commit, branch or fetch made in another worktree). The
/// rest (the main worktree's HEAD and index, objects, other worktrees) is
/// not ours.
fn common_dir_allows(parts: &[String]) -> bool {
    match parts {
        [one] => one.eq_ignore_ascii_case("packed-refs"),
        [first, _, ..] => first.eq_ignore_ascii_case("refs"),
        _ => false,
    }
}

#[cfg(test)]
fn ignored(root: &Path, git_dir: Option<&Path>, path: &Path, ignores: &IgnoreSet) -> bool {
    ignored_in(root, git_dir, None, path, ignores)
}

/// `true` for paths whose changes never affect the UI: everything in the git
/// directory outside the allowlist (also in `git_dir`, a linked worktree's
/// gitdir outside the root), everything in `common_dir` but its refs, and
/// ignored working-tree paths.
fn ignored_in(
    root: &Path,
    git_dir: Option<&Path>,
    common_dir: Option<&Path>,
    path: &Path,
    ignores: &IgnoreSet,
) -> bool {
    if let Some(parts) = components(root, path) {
        let Some(first) = parts.first() else {
            return false;
        };
        if first.eq_ignore_ascii_case(".git") {
            return !git_dir_allows(&parts[1..]);
        }
        return ignores.is_ignored(&parts, path);
    }
    // The gitdir first: a linked worktree's gitdir lies inside the common dir.
    if let Some(parts) = git_dir.and_then(|g| components(g, path)) {
        return !git_dir_allows(&parts);
    }
    if let Some(parts) = common_dir.and_then(|c| components(c, path)) {
        return !common_dir_allows(&parts);
    }
    false
}

/// `true` when an ignore source changed: a `.gitignore` anywhere in the
/// working tree (unless it is itself ignored) or `info/exclude`.
fn is_ignore_source(root: &Path, git_dir: Option<&Path>, path: &Path, ignores: &IgnoreSet) -> bool {
    let exclude = |p: &[String]| matches!(p, [info, file] if info.eq_ignore_ascii_case("info") && file.eq_ignore_ascii_case("exclude"));
    if let Some(parts) = components(root, path) {
        return match parts.first() {
            None => false,
            Some(first) if first.eq_ignore_ascii_case(".git") => exclude(&parts[1..]),
            Some(_) => {
                parts
                    .last()
                    .is_some_and(|l| l.eq_ignore_ascii_case(".gitignore"))
                    && !ignores.rules().is_ignored(&parts[..parts.len() - 1], true)
            }
        };
    }
    git_dir
        .and_then(|g| components(g, path))
        .is_some_and(|p| exclude(&p))
}

/// Whether a raw event should wake the debouncer. Errors (including the
/// platform's event-queue overflow) always count: something may have changed.
fn relevant(
    root: &Path,
    git_dir: Option<&Path>,
    common_dir: Option<&Path>,
    ignores: &IgnoreSet,
    event: &notify::Result<Event>,
) -> bool {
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
                || ev.paths.iter().any(|p| {
                    !ignored_in(root, git_dir, common_dir, p, ignores) && !(modify && p.is_dir())
                })
        }
    }
}

/// What to watch and how to filter it.
pub struct WatchSpec {
    /// Working-tree root (watched recursively).
    pub root: PathBuf,
    /// The repository's git directory. Only used (and watched as well) when
    /// it lies outside `root`, as for a linked worktree; `<root>/.git` is
    /// covered by the root watch.
    pub git_dir: Option<PathBuf>,
    /// The common dir (`git rev-parse --git-common-dir`). Watched for its
    /// `refs/**` and `packed-refs` only when it differs from `git_dir` and
    /// lies outside `root`, as for a linked worktree.
    pub common_dir: Option<PathBuf>,
    pub ignores: IgnoreSet,
    /// Pause after every emission (see [`status_gap`]).
    pub min_gap: Box<dyn Fn() -> Duration + Send>,
}

/// Watches `root` recursively and calls `on_change` (from a background
/// thread) after each debounced burst of relevant changes.
pub fn watch(root: &Path, on_change: impl Fn() + Send + 'static) -> Result<WatchHandle, ApiError> {
    watch_with(root, IgnoreSet::default(), on_change, || {})
}

/// Like [`watch`], dropping events of paths ignored by `ignores` and calling
/// `on_ignore_source_change` (immediately, from the notify thread: keep it
/// cheap) whenever a `.gitignore` or `info/exclude` is touched.
pub fn watch_with(
    root: &Path,
    ignores: IgnoreSet,
    on_change: impl Fn() + Send + 'static,
    on_ignore_source_change: impl Fn() + Send + 'static,
) -> Result<WatchHandle, ApiError> {
    watch_repo(
        WatchSpec {
            root: root.to_path_buf(),
            git_dir: None,
            common_dir: None,
            ignores,
            min_gap: Box::new(|| Duration::ZERO),
        },
        on_change,
        on_ignore_source_change,
    )
}

/// The full watcher: see [`WatchSpec`].
pub fn watch_repo(
    spec: WatchSpec,
    on_change: impl Fn() + Send + 'static,
    on_ignore_source_change: impl Fn() + Send + 'static,
) -> Result<WatchHandle, ApiError> {
    let WatchSpec {
        root,
        git_dir,
        common_dir,
        ignores,
        min_gap,
    } = spec;
    let outside = git_dir.filter(|g| !g.starts_with(&root));
    let common = common_dir.filter(|c| !c.starts_with(&root) && Some(c) != outside.as_ref());
    let (tx, rx) = mpsc::channel::<()>();
    let (watched, extra, shared) = (root.clone(), outside.clone(), common.clone());
    let on_ignore_source_change = Mutex::new(on_ignore_source_change);
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
        if let Ok(ev) = &event
            && !matches!(ev.kind, EventKind::Access(_))
            && ev
                .paths
                .iter()
                .any(|p| is_ignore_source(&watched, extra.as_deref(), p, &ignores))
        {
            (on_ignore_source_change
                .lock()
                .unwrap_or_else(|p| p.into_inner()))();
        }
        if relevant(
            &watched,
            extra.as_deref(),
            shared.as_deref(),
            &ignores,
            &event,
        ) {
            let _ = tx.send(());
        }
    })
    .map_err(|e| ApiError::new("watch", format!("cannot watch the repository: {e}")))?;
    watcher
        .watch(&root, RecursiveMode::Recursive)
        .map_err(|e| ApiError::new("watch", format!("cannot watch the repository: {e}")))?;
    if let Some(dir) = &outside {
        watcher
            .watch(dir, RecursiveMode::Recursive)
            .map_err(|e| ApiError::new("watch", format!("cannot watch the git directory: {e}")))?;
    }
    // A linked worktree's gitdir sits inside the common dir, so this watch
    // also covers it; `ignored_in` checks the gitdir allowlist first.
    if let Some(dir) = &common {
        watcher.watch(dir, RecursiveMode::Recursive).map_err(|e| {
            ApiError::new(
                "watch",
                format!("cannot watch the shared git directory: {e}"),
            )
        })?;
    }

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
                // Events arriving meanwhile stay queued and start the next
                // burst right after the pause.
                let gap = min_gap();
                if !gap.is_zero() {
                    std::thread::sleep(gap);
                }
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
        ignored(root, None, &root.join(rel), &IgnoreSet::default())
    }

    fn rules(files: &[(&str, &str)]) -> IgnoreSet {
        let mut b = IgnoreRules::builder(Path::new("/repo"));
        for (dir, text) in files {
            b.gitignore_text(dir, text);
        }
        let set = IgnoreSet::default();
        set.replace(b.build());
        set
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
    fn inside_the_git_dir_only_the_allowlist_wakes_the_watcher() {
        // fsmonitor cookies (written by every `git status` with
        // core.fsmonitor=true) must never wake the watcher.
        assert!(ig(".git/.fsmonitor-daemon-4242-17"));
        assert!(ig(".git/fsmonitor--daemon/cookies/4242-17"));
        assert!(ig(".git/fsmonitor--daemon.ipc"));
        assert!(ig(".git/logs/HEAD"));
        assert!(ig(".git/logs/refs/heads/main"));
        assert!(ig(".git/COMMIT_EDITMSG"));
        assert!(ig(".git/hooks/pre-commit"));
        assert!(ig(".git/worktrees/wt/HEAD"));
        for allowed in [
            ".git/HEAD",
            ".git/index",
            ".git/packed-refs",
            ".git/refs/heads/main",
            ".git/refs/remotes/origin/main",
            ".git/refs/tags/v1",
            ".git/MERGE_HEAD",
            ".git/REBASE_HEAD",
            ".git/rebase-merge/done",
            ".git/rebase-apply/patch",
            ".git/CHERRY_PICK_HEAD",
            ".git/info/attributes",
            ".git/info/exclude",
            ".git/config",
            ".git/FETCH_HEAD",
        ] {
            assert!(!ig(allowed), "{allowed} must wake the watcher");
        }
    }

    #[test]
    fn a_linked_worktree_gitdir_outside_the_root_uses_the_same_allowlist() {
        let root = Path::new("/wt");
        let gd = Path::new("/main/.git/worktrees/wt");
        let none = IgnoreSet::default();
        assert!(!ignored(root, Some(gd), &gd.join("HEAD"), &none));
        assert!(!ignored(root, Some(gd), &gd.join("index"), &none));
        assert!(ignored(root, Some(gd), &gd.join("index.lock"), &none));
        assert!(ignored(
            root,
            Some(gd),
            &gd.join("logs").join("HEAD"),
            &none
        ));
        // The `.git` file of a linked worktree is not a git directory.
        assert!(ignored(root, Some(gd), &root.join(".git"), &none));
    }

    #[test]
    fn the_common_dir_of_a_linked_worktree_wakes_only_for_refs() {
        let root = Path::new("/wt");
        let gd = Path::new("/main/.git/worktrees/wt");
        let common = Path::new("/main/.git");
        let none = IgnoreSet::default();
        let ig = |p: &Path| ignored_in(root, Some(gd), Some(common), p, &none);
        assert!(!ig(&common.join("refs").join("heads").join("main")));
        assert!(!ig(&common
            .join("refs")
            .join("remotes")
            .join("origin")
            .join("main")));
        assert!(!ig(&common.join("packed-refs")));
        // The main worktree's own state and the object store are not ours.
        assert!(ig(&common.join("HEAD")));
        assert!(ig(&common.join("index")));
        assert!(ig(&common.join("objects").join("ab").join("cdef")));
        assert!(ig(&common.join("worktrees").join("other").join("HEAD")));
        // Our own gitdir (inside the common dir) keeps its full allowlist.
        assert!(!ig(&gd.join("HEAD")));
        assert!(!ig(&gd.join("index")));
        assert!(ig(&gd.join("index.lock")));
    }

    #[test]
    fn ignored_directories_drop_everything_beneath_them() {
        let root = Path::new("/repo");
        let set = rules(&[("", "/Saved/\nIntermediate/\n")]);
        assert!(ignored(root, None, &root.join("Saved/Logs/a.log"), &set));
        assert!(set.contains("Saved"));
        assert!(!ignored(root, None, &root.join("Content/Saved/a"), &set));
        assert!(!ignored(root, None, &root.join("Savedgames/a"), &set));
        // Unanchored patterns match at any depth.
        assert!(ignored(
            root,
            None,
            &root.join("Plugins/X/Intermediate/Build/a.obj"),
            &set
        ));
        assert!(!ignored(
            root,
            None,
            &root.join("Plugins/X/Source/a.cpp"),
            &set
        ));
    }

    #[test]
    fn deeper_gitignore_files_win_and_ignored_parents_are_final() {
        let set = rules(&[
            ("", "*.log\nBuild/\n"),
            ("Tools", "!keep.log\n"),
            ("Tools/Build", "!wanted.txt\n"),
        ]);
        assert!(set.contains("Build"));
        let parts = |p: &str| p.split('/').map(str::to_owned).collect::<Vec<_>>();
        let r = set.rules();
        assert!(r.is_ignored(&parts("a.log"), false));
        assert!(!r.is_ignored(&parts("Tools/keep.log"), false));
        assert!(r.is_ignored(&parts("Tools/other.log"), false));
        // Git never re-includes a file below an ignored directory.
        assert!(r.is_ignored(&parts("Tools/Build/wanted.txt"), false));
    }

    #[test]
    fn exclude_files_rank_below_every_gitignore() {
        let dir = tempfile::tempdir().unwrap();
        let exclude = dir.path().join("exclude");
        std::fs::write(&exclude, "*.tmp\nlocal/\n").unwrap();
        let mut b = IgnoreRules::builder(dir.path());
        b.gitignore_text("", "!important.tmp\n");
        b.exclude_file(&exclude);
        let set = IgnoreSet::default();
        set.replace(b.build());
        assert!(set.contains("local"));
        let r = set.rules();
        assert!(r.is_ignored(&["x.tmp".to_owned()], false));
        assert!(!r.is_ignored(&["important.tmp".to_owned()], false));
    }

    #[test]
    fn ignore_sources_are_gitignores_anywhere_and_info_exclude() {
        let root = Path::new("/repo");
        let set = rules(&[("", "node_modules/\n")]);
        let src = |rel: &str| is_ignore_source(root, None, &root.join(rel), &set);
        assert!(src(".gitignore"));
        assert!(src("Plugins/X/.gitignore"));
        assert!(src(".git/info/exclude"));
        assert!(!src(".git/info/attributes"));
        assert!(!src("node_modules/pkg/.gitignore"));
        assert!(!src("Content/Hero.uasset"));
    }

    #[test]
    fn the_gap_after_an_emission_follows_the_last_status_run() {
        assert_eq!(status_gap(Duration::from_millis(10)), MIN_GAP_FLOOR);
        assert_eq!(
            status_gap(Duration::from_millis(1200)),
            Duration::from_millis(1200)
        );
        assert_eq!(status_gap(Duration::from_secs(40)), MIN_GAP_CEILING);
    }
}
