//! Application state shared by every command.

use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::SystemTime,
};

use barrage_core::RepoPath;
use barrage_git::{GitCli, OperationError, OperationGuard, OperationSlot};
use barrage_store::Store;
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;

use tokio::sync::oneshot;

use crate::{
    api::{
        assets::{Base, LocalChanges, Snapshot},
        changes::StatusView,
        history::HistoryCache,
    },
    error::ApiError,
    watch::{IgnoreSet, WatchHandle},
};

/// The repository the user has open. Cheap to clone: commands copy it out of
/// the lock so nothing is held across an `.await`.
#[derive(Clone)]
pub struct OpenRepo {
    pub git: GitCli,
    pub root: PathBuf,
    /// Cancelled when another repository replaces this one.
    pub cancel: CancellationToken,
    /// Token of fetch/pull/push: a child of `cancel` (so a repository switch
    /// still stops them) that `cancel_network` can fire alone and replace.
    pub network_cancel: CancellationToken,
    /// `$GIT_DIR/info/attributes`, part of the lockability cache key.
    pub info_attributes: PathBuf,
    /// Increases with every open; lets the UI drop results of an older open.
    /// Assigned by `set_repo` under the repository lock (the value passed in
    /// is ignored), so the current repository always has the latest one.
    pub generation: u64,
}

/// What `info/attributes` looked like when lockability was resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttributesStamp {
    Absent,
    File { modified: SystemTime, len: u64 },
}

impl AttributesStamp {
    /// `None` when the file cannot be inspected: the cache is then bypassed
    /// (the real query reports the problem).
    pub fn read(path: &Path) -> Option<Self> {
        match std::fs::metadata(path) {
            Ok(m) => Some(Self::File {
                modified: m.modified().ok()?,
                len: m.len(),
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Self::Absent),
            Err(_) => None,
        }
    }
}

/// Cache key: lockability is a function of the default-branch tree plus the
/// local `info/attributes` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockKey {
    pub root: PathBuf,
    pub tree: String,
    pub attributes: AttributesStamp,
}

#[derive(Default)]
pub(crate) struct LockCache {
    pub key: Option<LockKey>,
    pub known: HashMap<RepoPath, bool>,
}

/// Who holds each operation slot in this process.
type Holders = Vec<(OperationSlot, &'static str)>;

/// Held while an operation that excludes others runs; released on drop.
#[derive(Debug)]
pub struct BusyGuard<'a> {
    holders: &'a Mutex<Holders>,
    slot: OperationSlot,
    across: Option<OperationGuard>,
}

impl BusyGuard<'_> {
    /// Takes the engine's slot of the same repository as well, which the
    /// `barrage` command line and other windows also take: `busy_elsewhere`
    /// when one of them holds it.
    ///
    /// Where the file system has no locks the operation runs without: the
    /// command line refuses to run there, so it cannot be in the way.
    pub fn across_processes(mut self, git: &GitCli) -> Result<Self, ApiError> {
        self.across = match git.begin_operation(self.slot) {
            Ok(guard) => Some(guard),
            Err(OperationError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::Unsupported =>
            {
                None
            }
            Err(e) => return Err(e.into()),
        };
        Ok(self)
    }
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        // The engine's slot goes first, so that the next operation of this
        // app never finds it taken by one that has already ended.
        drop(self.across.take());
        lock(self.holders).retain(|(slot, _)| *slot != self.slot);
    }
}

#[doc(hidden)]
pub struct Inner {
    store: Arc<Mutex<Store>>,
    repo: RwLock<Option<OpenRepo>>,
    busy: Mutex<Holders>,
    lock_cache: Mutex<LockCache>,
    lockable_queries: AtomicUsize,
    watcher: Mutex<Option<(u64, WatchHandle)>>,
    git_env: Vec<(OsString, OsString)>,
    generation: AtomicU64,
    ignores: IgnoreSet,
    status_runs: AtomicUsize,
    /// Wall time of the last finished `git status` run, in milliseconds.
    last_status_ms: AtomicU64,
    flight: Mutex<Flight>,
    history: Mutex<Option<HistoryCache>>,
    history_walks: AtomicUsize,
    assets: Mutex<AssetCache>,
    /// Held by the one load that runs; a later one waits and then finds the
    /// list in the cache.
    assets_turn: tokio::sync::Mutex<()>,
    asset_listings: AtomicUsize,
    asset_revision: AtomicU64,
}

/// What the Assets view keeps of the open repository.
#[derive(Default)]
pub(crate) struct AssetCache {
    /// The protected files of the default branch: expensive, and valid for as
    /// long as its key.
    pub base: Option<Arc<Base>>,
    /// What pages are cut from; `None` until a load succeeds and after one
    /// failed, so that no list is shown that could not be confirmed.
    pub shown: Option<Arc<Snapshot>>,
    /// Local changes of the last status.
    pub local: Arc<LocalChanges>,
}

type StatusResult = Result<StatusView, ApiError>;

#[derive(Default)]
struct Flight {
    running: bool,
    waiters: Vec<oneshot::Sender<StatusResult>>,
}

/// What a `status` caller does: run git itself, or wait for a run in flight.
pub(crate) enum Join {
    Lead(LeaderGuard),
    Wait(oneshot::Receiver<StatusResult>),
}

/// Held by the caller that runs `git status`; if it is dropped before
/// finishing, the waiters are released with an error instead of hanging.
pub(crate) struct LeaderGuard {
    state: AppState,
    done: bool,
}

impl LeaderGuard {
    /// Callers that arrived during the last run. When there are none the
    /// flight ends atomically, so the next caller becomes the leader.
    pub(crate) fn take_waiters(&mut self) -> Vec<oneshot::Sender<StatusResult>> {
        let mut f = lock(&self.state.flight);
        let waiters = std::mem::take(&mut f.waiters);
        if waiters.is_empty() {
            f.running = false;
            self.done = true;
        }
        waiters
    }
}

impl Drop for LeaderGuard {
    fn drop(&mut self) {
        if !self.done {
            let mut f = lock(&self.state.flight);
            f.running = false;
            f.waiters.clear();
        }
    }
}

/// Locks a std mutex; a poisoned one still holds consistent data here (every
/// critical section is a plain assignment or lookup).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Inner {
    fn build(store: Store) -> Self {
        Self {
            store: Arc::new(Mutex::new(store)),
            repo: RwLock::new(None),
            busy: Mutex::default(),
            lock_cache: Mutex::new(LockCache::default()),
            lockable_queries: AtomicUsize::new(0),
            watcher: Mutex::new(None),
            git_env: Vec::new(),
            generation: AtomicU64::new(0),
            ignores: IgnoreSet::default(),
            status_runs: AtomicUsize::new(0),
            last_status_ms: AtomicU64::new(0),
            flight: Mutex::new(Flight::default()),
            history: Mutex::new(None),
            history_walks: AtomicUsize::new(0),
            assets: Mutex::default(),
            assets_turn: tokio::sync::Mutex::default(),
            asset_listings: AtomicUsize::new(0),
            asset_revision: AtomicU64::new(0),
        }
    }

    /// Runs `f` on the asset cache if `generation` is still the open
    /// repository; `None` otherwise. Lookups and assignments only.
    pub(crate) fn with_assets<R>(
        &self,
        generation: u64,
        f: impl FnOnce(&mut AssetCache) -> R,
    ) -> Option<R> {
        let mut cache = lock(&self.assets);
        // `set_repo` clears under this lock, after the new generation shows.
        (self.current_generation() == generation).then(|| f(&mut cache))
    }

    pub(crate) async fn assets_turn(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.assets_turn.lock().await
    }

    pub(crate) fn next_asset_revision(&self) -> u64 {
        self.asset_revision.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Number of full asset listings started so far (diagnostic: tests use it
    /// to prove that a file-system event does not list everything again).
    pub fn asset_listing_count(&self) -> usize {
        self.asset_listings.load(Ordering::SeqCst)
    }

    pub(crate) fn count_asset_listing(&self) {
        self.asset_listings.fetch_add(1, Ordering::SeqCst);
    }

    /// Runs `f` on the history cache. Hold it only for synchronous work (the
    /// history walk runs inside `spawn_blocking`, never across an `.await`).
    pub(crate) fn with_history<R>(&self, f: impl FnOnce(&mut Option<HistoryCache>) -> R) -> R {
        f(&mut lock(&self.history))
    }

    /// Number of commit-history walks started so far (diagnostic: tests use
    /// it to prove pages are served from the cache).
    pub fn history_walk_count(&self) -> usize {
        self.history_walks.load(Ordering::SeqCst)
    }

    pub(crate) fn count_history_walk(&self) {
        self.history_walks.fetch_add(1, Ordering::SeqCst);
    }

    pub(crate) fn git_env(&self) -> &[(OsString, OsString)] {
        &self.git_env
    }

    pub(crate) fn store(&self) -> Arc<Mutex<Store>> {
        Arc::clone(&self.store)
    }

    /// The open repository, or `no_repository`.
    pub async fn current(&self) -> Result<OpenRepo, ApiError> {
        self.repo
            .read()
            .await
            .clone()
            .ok_or_else(ApiError::no_repository)
    }

    /// The generation for the next open.
    pub(crate) fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Ignore rules the watcher applies to working-tree events.
    pub fn ignores(&self) -> IgnoreSet {
        self.ignores.clone()
    }

    /// Number of `git status` runs started so far (diagnostic).
    pub fn status_run_count(&self) -> usize {
        self.status_runs.load(Ordering::SeqCst)
    }

    pub(crate) fn count_status_run(&self) {
        self.status_runs.fetch_add(1, Ordering::SeqCst);
    }

    /// How long the last `git status` run took (zero before the first).
    pub fn last_status_duration(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.last_status_ms.load(Ordering::SeqCst))
    }

    pub(crate) fn record_status_duration(&self, took: std::time::Duration) {
        let ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
        self.last_status_ms.store(ms, Ordering::SeqCst);
    }

    /// Makes `repo` current, cancelling work on the previous one and dropping
    /// its watcher, caches and ignore set. Returns the repository as stored,
    /// with its generation.
    ///
    /// The generation is assigned here, under the write lock, so of two opens
    /// racing each other the one that ends up current always holds the latest
    /// generation (and so keeps its watcher and ignore set); the other's
    /// late results are refused by the generation checks. The resets run
    /// after the new generation is visible and still under the lock.
    pub(crate) async fn set_repo(&self, mut repo: OpenRepo) -> OpenRepo {
        let mut slot = self.repo.write().await;
        repo.generation = self.next_generation();
        let previous = slot.replace(repo.clone());
        if let Some(old) = previous {
            old.cancel.cancel();
        }
        *lock(&self.lock_cache) = LockCache::default();
        *lock(&self.watcher) = None;
        *lock(&self.history) = None;
        *lock(&self.assets) = AssetCache::default();
        self.ignores.clear();
        repo
    }

    /// Fires the token of running fetch/pull/push of the open repository and
    /// installs a fresh one, so later network operations (and every other
    /// operation, which uses another token) are unaffected.
    pub(crate) async fn cancel_network(&self) -> Result<(), ApiError> {
        let mut slot = self.repo.write().await;
        let repo = slot.as_mut().ok_or_else(ApiError::no_repository)?;
        repo.network_cancel.cancel();
        repo.network_cancel = repo.cancel.child_token();
        Ok(())
    }

    /// The generation of the most recent open.
    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Keeps the watcher of the repository opened as `generation` alive;
    /// refuses (returns `false`) when a newer open has happened since. The
    /// check and the store share one lock, and `set_repo` clears under it.
    pub fn set_watcher(&self, generation: u64, handle: WatchHandle) -> bool {
        let mut slot = lock(&self.watcher);
        if self.current_generation() != generation {
            return false;
        }
        *slot = Some((generation, handle));
        true
    }

    /// Takes `slot` for `holder` within this app only (see
    /// [`BusyGuard::across_processes`]); the `busy` error names the operation
    /// that holds it.
    pub fn begin(
        &self,
        slot: OperationSlot,
        holder: &'static str,
    ) -> Result<BusyGuard<'_>, ApiError> {
        let mut holders = lock(&self.busy);
        if let Some((_, running)) = holders.iter().find(|(s, _)| *s == slot) {
            return Err(ApiError::busy(running));
        }
        holders.push((slot, holder));
        Ok(BusyGuard {
            holders: &self.busy,
            slot,
            across: None,
        })
    }

    /// Takes `slot` of the repository behind `git` for `holder`, against this
    /// app (`busy`) and every other Barrage program (`busy_elsewhere`). Never
    /// waits.
    pub fn begin_as(
        &self,
        slot: OperationSlot,
        holder: &'static str,
        git: &GitCli,
    ) -> Result<BusyGuard<'_>, ApiError> {
        self.begin(slot, holder)?.across_processes(git)
    }

    /// Number of lockability queries (`check-attr` + `ls-tree` rounds) run so
    /// far. Diagnostic: tests use it to prove the cache avoids processes.
    pub fn lockable_query_count(&self) -> usize {
        self.lockable_queries.load(Ordering::SeqCst)
    }

    pub(crate) fn count_lockable_query(&self) {
        self.lockable_queries.fetch_add(1, Ordering::SeqCst);
    }

    /// Entries in the operation journal (diagnostic).
    pub fn journal_len(&self) -> Result<i64, ApiError> {
        Ok(lock(&self.store).journal_count()?)
    }

    /// Reconciles the cache with `key` (dropping it on any change) and
    /// returns which of `paths` are not cached yet, plus the cached answers.
    pub(crate) fn lock_cache_plan(
        &self,
        key: &Option<LockKey>,
        paths: &[RepoPath],
    ) -> (Vec<RepoPath>, HashMap<RepoPath, bool>) {
        let mut cache = lock(&self.lock_cache);
        if cache.key != *key {
            cache.known.clear();
            cache.key.clone_from(key);
        }
        let mut missing = Vec::new();
        let mut known = HashMap::new();
        for p in paths {
            match cache.known.get(p) {
                Some(v) => {
                    known.insert(p.clone(), *v);
                }
                None => missing.push(p.clone()),
            }
        }
        (missing, known)
    }

    /// Stores query results, but only while `key` is still the cache's key.
    pub(crate) fn lock_cache_fill(&self, key: &LockKey, answers: HashMap<RepoPath, bool>) {
        let mut cache = lock(&self.lock_cache);
        if cache.key.as_ref() == Some(key) {
            cache.known.extend(answers);
        }
    }
}

/// Cheap-to-clone handle to the shared application state (an `Arc`), so a
/// background task can outlive the command that started it.
#[derive(Clone)]
pub struct AppState(Arc<Inner>);

/// Non-owning counterpart of [`AppState`].
#[derive(Clone)]
pub struct WeakState(Weak<Inner>);

impl WeakState {
    /// The state, or `None` once every strong handle is gone.
    pub fn upgrade(&self) -> Option<AppState> {
        self.0.upgrade().map(AppState)
    }
}

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl AppState {
    pub fn new(store: Store) -> Self {
        Self(Arc::new(Inner::build(store)))
    }

    /// Extra environment for every `GitCli` this state opens (hermetic tests).
    ///
    /// # Panics
    ///
    /// Panics if the state has already been cloned or downgraded: the
    /// environment cannot be changed on shared state, and silently ignoring it
    /// would let a test run against the developer's real git config.
    #[must_use]
    pub fn with_git_env(mut self, env: Vec<(OsString, OsString)>) -> Self {
        let inner = Arc::get_mut(&mut self.0).expect(
            "AppState::with_git_env must be called before the state is cloned or downgraded",
        );
        inner.git_env = env;
        self
    }

    /// A handle that does not keep the state alive: for callbacks stored
    /// inside the state itself (the file watcher), which would otherwise form
    /// an `Arc` cycle and leak the state.
    pub fn downgrade(&self) -> WeakState {
        WeakState(Arc::downgrade(&self.0))
    }

    /// Single-flight: the first caller leads; later callers wait for a run
    /// that starts after they arrived.
    pub(crate) fn status_join(&self) -> Join {
        let mut f = lock(&self.flight);
        if f.running {
            let (tx, rx) = oneshot::channel();
            f.waiters.push(tx);
            Join::Wait(rx)
        } else {
            f.running = true;
            Join::Lead(LeaderGuard {
                state: self.clone(),
                done: false,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use barrage_git::OperationSlot::{Network, Worktree};

    use super::*;

    #[test]
    fn a_slot_is_busy_until_dropped_and_the_slots_are_independent() {
        let state = AppState::new(Store::open_in_memory().unwrap());
        let guard = state.begin(Network, "network").unwrap();
        let err = state.begin(Network, "network").unwrap_err();
        assert_eq!(
            (err.kind.as_str(), err.message.as_str()),
            ("busy", "Another sync is running")
        );
        assert!(state.begin(Worktree, "switch").is_ok());
        drop(guard);
        assert!(state.begin(Network, "network").is_ok());
    }

    #[test]
    fn a_busy_worktree_names_the_operation_holding_it() {
        let state = AppState::new(Store::open_in_memory().unwrap());
        let pull = state.begin(Worktree, "pull").unwrap();
        let err = state.begin(Worktree, "switch").unwrap_err();
        assert_eq!(
            (err.kind.as_str(), err.message.as_str()),
            ("busy", "A pull is updating the working tree")
        );
        drop(pull);
        let _switch = state.begin(Worktree, "switch").unwrap();
        let err = state.begin(Worktree, "pull").unwrap_err();
        assert_eq!(err.message, "A branch switch is in progress");
    }

    #[test]
    #[should_panic(expected = "before the state is cloned")]
    fn with_git_env_on_shared_state_panics_instead_of_being_ignored() {
        let state = AppState::new(Store::open_in_memory().unwrap());
        let _other = state.clone();
        let _ = state.with_git_env(Vec::new());
    }

    #[test]
    fn weak_handle_does_not_keep_the_state_alive() {
        let state = AppState::new(Store::open_in_memory().unwrap());
        let weak = state.downgrade();
        assert!(weak.upgrade().is_some());
        drop(state);
        assert!(weak.upgrade().is_none());
    }
}
