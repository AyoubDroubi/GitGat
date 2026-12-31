//! Application state shared by every command.

use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::SystemTime,
};

use barrage_core::RepoPath;
use barrage_git::{GitCli, OnProgress, OperationError, OperationGuard, OperationSlot, Progress};
use barrage_store::Store;
use barrage_unreal::EngineSources;
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;

use tokio::sync::oneshot;

use crate::{
    api::{
        assets::{Base, LocalChanges, Snapshot},
        changes::StatusView,
        compare::Comparisons,
        history::HistoryCache,
    },
    error::ApiError,
    watch::{IgnoreRules, IgnoreSet, WatchHandle},
};

/// The repository the user has open. Cheap to clone: commands copy it out of
/// the lock so nothing is held across an `.await`.
#[derive(Clone)]
pub struct OpenRepo {
    pub git: GitCli,
    pub root: PathBuf,
    /// Cancelled when another repository replaces this one: that is for
    /// reading. An operation has a token of its own (see [`Inner::operate`]).
    pub cancel: CancellationToken,
    /// `$GIT_DIR/info/attributes`, part of the lockability cache key.
    pub info_attributes: PathBuf,
    /// The identity of this open, from [`Inner::next_generation`]: every
    /// command names it, and it is never given out twice in a process.
    pub generation: u64,
    /// Set once the operation it was given to only writes its line in the
    /// journal (see [`Self::has_ended`]).
    pub(crate) ended: Arc<AtomicBool>,
}

impl OpenRepo {
    /// The operation is done, and what it changed may be on the screen before
    /// its line is in the journal: on a busy disk that takes seconds. Whoever
    /// starts the next one meanwhile waits for it, and is not refused.
    pub(crate) fn has_ended(&self) {
        self.ended.store(true, Ordering::SeqCst);
    }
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

/// An operation of this process that excludes others in its repository.
#[derive(Debug)]
struct Holder {
    slot: OperationSlot,
    /// What the slot belongs to (see [`slot_dir`]): the same folder opened
    /// again is the same repository, whatever its generation.
    dir: PathBuf,
    operation: &'static str,
    cancel: CancellationToken,
    /// How far it is, as git said last.
    progress: Arc<Mutex<Option<Progress>>>,
    /// Of the [`OpenRepo`] that the operation works with.
    ended: Arc<AtomicBool>,
}

type Holders = Vec<Holder>;

/// Stands for the directory of a clone, which has no lock file. No path.
const CLONE: &str = "<clone>";

/// The directory whose lock file the engine uses for `slot`.
fn slot_dir(slot: OperationSlot, git: &GitCli) -> &Path {
    match slot {
        OperationSlot::Worktree => git.git_dir(),
        OperationSlot::Network => git.common_dir(),
    }
}

/// Held while an operation that excludes others runs; released on drop.
#[derive(Debug)]
pub struct BusyGuard<'a> {
    holders: &'a Mutex<Holders>,
    slot: OperationSlot,
    dir: PathBuf,
    across: Option<OperationGuard>,
}

impl BusyGuard<'_> {
    /// Takes the engine's slot of the same repository as well, which the
    /// `barrage` command line and other windows also take: `busy_elsewhere`
    /// when one of them holds it.
    ///
    /// Where the file system has no locks the operation runs without: the
    /// command line refuses to run there, so it cannot be in the way.
    fn across_processes(mut self, git: &GitCli) -> Result<Self, ApiError> {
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
        lock(self.holders).retain(|h| h.slot != self.slot || h.dir != self.dir);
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
    /// The last generation given out, also to an open that then failed.
    generation: AtomicU64,
    /// The generation of the open repository.
    open_generation: AtomicU64,
    ignores: IgnoreSet,
    status_runs: AtomicUsize,
    /// Wall time of the last finished `git status` run, in milliseconds.
    last_status_ms: AtomicU64,
    flights: Mutex<Flights>,
    history: Mutex<Option<HistoryCache>>,
    history_walks: AtomicUsize,
    assets: Mutex<AssetCache>,
    /// Held by the one load that runs; a later one waits and then finds the
    /// list in the cache.
    assets_turn: tokio::sync::Mutex<()>,
    asset_listings: AtomicUsize,
    asset_revision: AtomicU64,
    comparisons: Mutex<Comparisons>,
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

/// By generation, so that nobody gets the status of another repository: who
/// waits for the next run. No entry means that none runs.
type Flights = HashMap<u64, Vec<oneshot::Sender<StatusResult>>>;

/// What a `status` caller does: run git itself, or wait for a run in flight.
pub(crate) enum Join {
    Lead(LeaderGuard),
    Wait(oneshot::Receiver<StatusResult>),
}

/// Held by the caller that runs `git status`; if it is dropped before
/// finishing, the waiters are released with an error instead of hanging.
pub(crate) struct LeaderGuard {
    state: AppState,
    generation: u64,
    done: bool,
}

impl LeaderGuard {
    /// Callers that arrived during the last run. When there are none the
    /// flight ends atomically, so the next caller becomes the leader.
    pub(crate) fn take_waiters(&mut self) -> Vec<oneshot::Sender<StatusResult>> {
        let mut flights = lock(&self.state.flights);
        let waiters = flights
            .get_mut(&self.generation)
            .map(std::mem::take)
            .unwrap_or_default();
        if waiters.is_empty() {
            flights.remove(&self.generation);
            self.done = true;
        }
        waiters
    }
}

impl Drop for LeaderGuard {
    fn drop(&mut self) {
        if !self.done {
            lock(&self.state.flights).remove(&self.generation);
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
            open_generation: AtomicU64::new(0),
            ignores: IgnoreSet::default(),
            status_runs: AtomicUsize::new(0),
            last_status_ms: AtomicU64::new(0),
            flights: Mutex::default(),
            history: Mutex::new(None),
            history_walks: AtomicUsize::new(0),
            assets: Mutex::default(),
            assets_turn: tokio::sync::Mutex::default(),
            asset_listings: AtomicUsize::new(0),
            asset_revision: AtomicU64::new(0),
            comparisons: Mutex::default(),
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
        // `publish` clears under this lock, after the new generation shows.
        (self.current_generation() == generation).then(|| f(&mut cache))
    }

    pub(crate) async fn assets_turn(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.assets_turn.lock().await
    }

    /// Lookups and assignments only.
    pub(crate) fn with_comparisons<R>(&self, f: impl FnOnce(&mut Comparisons) -> R) -> R {
        f(&mut lock(&self.comparisons))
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

    /// The open repository, if it is still the one opened as `generation`;
    /// `repository_changed` otherwise. The only way to it: checked and taken
    /// under one lock, so a command never gets another one than it is meant for.
    pub async fn repo(&self, generation: u64) -> Result<OpenRepo, ApiError> {
        match &*self.repo.read().await {
            None => Err(ApiError::no_repository()),
            Some(repo) if repo.generation == generation => Ok(repo.clone()),
            Some(_) => Err(ApiError::repository_changed()),
        }
    }

    /// Starts an operation on the repository opened as `generation`: it holds
    /// `slot` (see [`Self::begin_as`]) and its repository until the guard is
    /// dropped. `cancel` of the returned repository is the operation's own:
    /// opening another repository does not stop what changes files half way.
    pub(crate) async fn operate(
        &self,
        generation: u64,
        slot: OperationSlot,
        operation: &'static str,
    ) -> Result<(OpenRepo, BusyGuard<'_>), ApiError> {
        let mut repo = self.repo(generation).await?;
        if slot == OperationSlot::Network && operation != CHECK {
            self.end_check(slot_dir(slot, &repo.git)).await;
        }
        repo.cancel = CancellationToken::new();
        repo.ended = Arc::default();
        let busy = self.begin_as(slot, operation, &repo).await?;
        let heard = lock(&self.busy)
            .iter()
            .find(|h| h.slot == slot && h.dir == busy.dir)
            .map(|h| h.progress.clone());
        if let Some(heard) = heard {
            repo.git = repo
                .git
                .with_progress(OnProgress::new(move |p| *lock(&heard) = Some(p)));
        }
        Ok((repo, busy))
    }

    /// Stops the check of the server that runs for the repository at `dir`, and
    /// waits until its git has ended: what a person clicked goes first.
    async fn end_check(&self, dir: &Path) {
        // Long enough for a slow disk; after that the caller is told `busy`.
        for _ in 0..1000 {
            let running = lock(&self.busy)
                .iter()
                .find(|h| h.slot == OperationSlot::Network && h.dir == dir && h.operation == CHECK)
                .map(|h| h.cancel.cancel())
                .is_some();
            if !running {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    /// The generation for an open that starts now.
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

    /// Makes `repo` the open one: reading of the previous one is cancelled,
    /// its watcher and caches are dropped, and `rules` replace its ignore set.
    /// From here on, commands for the previous one are refused.
    ///
    /// Of two opens racing each other the one that started last stays, so the
    /// other is refused (`repository_changed`) when it comes after it. The
    /// resets run after the new generation is visible and still under the lock.
    pub(crate) async fn publish(
        &self,
        repo: OpenRepo,
        rules: Option<IgnoreRules>,
    ) -> Result<(), ApiError> {
        let mut slot = self.repo.write().await;
        if slot
            .as_ref()
            .is_some_and(|open| open.generation > repo.generation)
        {
            return Err(ApiError::repository_changed());
        }
        self.open_generation
            .store(repo.generation, Ordering::SeqCst);
        if let Some(old) = slot.replace(repo) {
            old.cancel.cancel();
        }
        *lock(&self.lock_cache) = LockCache::default();
        *lock(&self.watcher) = None;
        *lock(&self.history) = None;
        *lock(&self.assets) = AssetCache::default();
        lock(&self.comparisons).forget();
        match rules {
            Some(rules) => self.ignores.replace(rules),
            None => self.ignores.clear(),
        }
        Ok(())
    }

    /// Replaces the ignore set, unless another repository is open by now.
    pub(crate) async fn replace_ignores(&self, generation: u64, rules: IgnoreRules) {
        let slot = self.repo.read().await;
        if slot.as_ref().is_some_and(|r| r.generation == generation) {
            self.ignores.replace(rules);
        }
    }

    /// How far the running operation is in the repository opened as
    /// `generation`. `None` when nothing runs or git has not said yet.
    pub(crate) async fn progress(&self, generation: u64) -> Result<Option<Progress>, ApiError> {
        let repo = self.repo(generation).await?;
        let dirs =
            [OperationSlot::Network, OperationSlot::Worktree].map(|s| (s, slot_dir(s, &repo.git)));
        Ok(lock(&self.busy)
            .iter()
            .filter(|h| dirs.contains(&(h.slot, h.dir.as_path())))
            .find_map(|h| *lock(&h.progress)))
    }

    /// Takes the one place for a clone, which belongs to no repository.
    pub(crate) fn begin_clone(
        &self,
        cancel: CancellationToken,
    ) -> Result<(BusyGuard<'_>, OnProgress), ApiError> {
        let busy = self.hold(
            OperationSlot::Network,
            Path::new(CLONE),
            "clone",
            cancel,
            Arc::default(),
        )?;
        let heard = lock(&self.busy)
            .iter()
            .find(|h| h.operation == "clone")
            .map(|h| h.progress.clone())
            .unwrap_or_default();
        Ok((busy, OnProgress::new(move |p| *lock(&heard) = Some(p))))
    }

    /// How far the running clone is.
    pub(crate) fn clone_progress(&self) -> Option<Progress> {
        let holders = lock(&self.busy);
        let clone = holders.iter().find(|h| h.operation == "clone")?;
        *lock(&clone.progress)
    }

    /// Stops the running clone, if one runs.
    pub(crate) fn cancel_clone(&self) {
        for holder in lock(&self.busy).iter().filter(|h| h.operation == "clone") {
            holder.cancel.cancel();
        }
    }

    /// Stops the running fetch, pull or push of the repository opened as
    /// `generation`, and no other operation.
    pub(crate) async fn cancel_network(&self, generation: u64) -> Result<(), ApiError> {
        let repo = self.repo(generation).await?;
        let dir = slot_dir(OperationSlot::Network, &repo.git);
        for holder in lock(&self.busy).iter() {
            if holder.slot == OperationSlot::Network && holder.dir == dir {
                holder.cancel.cancel();
            }
        }
        Ok(())
    }

    /// What closing the program now would stop half way, in words for the
    /// person. A fetch is left out: the next one goes on where it stopped.
    pub fn stops_half_way(&self) -> Option<&'static str> {
        lock(&self.busy).iter().find_map(|h| match h.operation {
            "push" => Some("A push"),
            "pull" => Some("A pull"),
            "clone" => Some("A clone"),
            "switch" => Some("A switch"),
            "combine" => Some("A combine"),
            "download" => Some("A download of assets"),
            "revert" => Some("A revert"),
            "discard" => Some("A discard"),
            "commit" => Some("A commit"),
            _ => None,
        })
    }

    /// The generation of the open repository.
    pub fn current_generation(&self) -> u64 {
        self.open_generation.load(Ordering::SeqCst)
    }

    /// Keeps the watcher of the repository opened as `generation` alive;
    /// refuses (returns `false`) when a newer open has happened since. The
    /// check and the store share one lock, and `publish` clears under it.
    pub fn set_watcher(&self, generation: u64, handle: WatchHandle) -> bool {
        let mut slot = lock(&self.watcher);
        if self.current_generation() != generation {
            return false;
        }
        *slot = Some((generation, handle));
        true
    }

    /// Waits for an operation that only writes its line in the journal still.
    async fn let_end(&self, slot: OperationSlot, dir: &Path) {
        // Long enough for a busy disk; after that the caller is told `busy`.
        for _ in 0..1000 {
            let ending = lock(&self.busy)
                .iter()
                .any(|h| h.slot == slot && h.dir == dir && h.ended.load(Ordering::SeqCst));
            if !ending {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    /// Takes `slot` of the repository at `dir` within this app only; the
    /// `busy` error names the operation that holds it.
    fn hold(
        &self,
        slot: OperationSlot,
        dir: &Path,
        operation: &'static str,
        cancel: CancellationToken,
        ended: Arc<AtomicBool>,
    ) -> Result<BusyGuard<'_>, ApiError> {
        let mut holders = lock(&self.busy);
        if let Some(running) = holders.iter().find(|h| h.slot == slot && h.dir == dir) {
            return Err(ApiError::busy(running.operation));
        }
        holders.push(Holder {
            slot,
            dir: dir.to_owned(),
            operation,
            cancel,
            progress: Arc::default(),
            ended,
        });
        Ok(BusyGuard {
            holders: &self.busy,
            slot,
            dir: dir.to_owned(),
            across: None,
        })
    }

    /// Takes `slot` of `repo` for `operation`, against this app (`busy`) and
    /// every other Barrage program (`busy_elsewhere`). Waits for nothing but
    /// the last line of an operation that is done.
    pub async fn begin_as(
        &self,
        slot: OperationSlot,
        operation: &'static str,
        repo: &OpenRepo,
    ) -> Result<BusyGuard<'_>, ApiError> {
        let dir = slot_dir(slot, &repo.git);
        self.let_end(slot, dir).await;
        self.hold(
            slot,
            dir,
            operation,
            repo.cancel.clone(),
            repo.ended.clone(),
        )?
        .across_processes(&repo.git)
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

/// [`Inner::operate`] for the check of the server that nobody clicked. It gives
/// way to every other operation.
pub(crate) const CHECK: &str = "check";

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

    /// The engines that comparisons find, in place of those of this computer
    /// (tests). Folders that the person added still come from the store.
    pub fn with_engines(self, sources: EngineSources) -> Self {
        self.with_comparisons(|c| c.sources = Some(sources));
        self
    }

    /// A handle that does not keep the state alive: for callbacks stored
    /// inside the state itself (the file watcher), which would otherwise form
    /// an `Arc` cycle and leak the state.
    pub fn downgrade(&self) -> WeakState {
        WeakState(Arc::downgrade(&self.0))
    }

    /// Single-flight per open repository: the first caller leads; later
    /// callers wait for a run that starts after they arrived.
    pub(crate) fn status_join(&self, generation: u64) -> Join {
        let mut flights = lock(&self.flights);
        if let Some(waiters) = flights.get_mut(&generation) {
            let (tx, rx) = oneshot::channel();
            waiters.push(tx);
            Join::Wait(rx)
        } else {
            flights.insert(generation, Vec::new());
            Join::Lead(LeaderGuard {
                state: self.clone(),
                generation,
                done: false,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use barrage_git::OperationSlot::{Network, Worktree};

    use super::*;

    fn hold<'a>(
        state: &'a AppState,
        slot: OperationSlot,
        dir: &str,
        operation: &'static str,
    ) -> Result<BusyGuard<'a>, ApiError> {
        state.hold(
            slot,
            Path::new(dir),
            operation,
            CancellationToken::new(),
            Arc::default(),
        )
    }

    #[test]
    fn a_slot_is_busy_until_dropped_and_the_slots_are_independent() {
        let state = AppState::new(Store::open_in_memory().unwrap());
        let guard = hold(&state, Network, "a", "network").unwrap();
        let err = hold(&state, Network, "a", "network").unwrap_err();
        assert_eq!(
            (err.kind.as_str(), err.message.as_str()),
            ("busy", "Another sync is running")
        );
        assert!(hold(&state, Worktree, "a", "switch").is_ok());
        let other = hold(&state, Network, "b", "network").unwrap();
        drop(guard);
        assert!(hold(&state, Network, "a", "network").is_ok());
        assert!(hold(&state, Network, "b", "network").is_err());
        drop(other);
    }

    #[test]
    fn closing_asks_only_for_what_would_stop_half_way() {
        let state = AppState::new(Store::open_in_memory().unwrap());
        assert_eq!(state.stops_half_way(), None);
        let fetch = hold(&state, Network, "a", "network").unwrap();
        assert_eq!(state.stops_half_way(), None);
        let pull = hold(&state, Worktree, "a", "pull").unwrap();
        assert_eq!(state.stops_half_way(), Some("A pull"));
        drop((fetch, pull));
        let _push = hold(&state, Network, "b", "push").unwrap();
        assert_eq!(state.stops_half_way(), Some("A push"));
    }

    #[test]
    fn a_busy_worktree_names_the_operation_holding_it() {
        let state = AppState::new(Store::open_in_memory().unwrap());
        let pull = hold(&state, Worktree, "a", "pull").unwrap();
        let err = hold(&state, Worktree, "a", "switch").unwrap_err();
        assert_eq!(
            (err.kind.as_str(), err.message.as_str()),
            ("busy", "A pull is updating the working tree")
        );
        drop(pull);
        let _switch = hold(&state, Worktree, "a", "switch").unwrap();
        let err = hold(&state, Worktree, "a", "pull").unwrap_err();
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
