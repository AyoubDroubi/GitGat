//! The list of locks, kept up to date for as long as somebody holds a
//! [`LiveLocks`].
//!
//! Events are hints: they can be missed or arrive in the wrong order. So the
//! list is asked for once the event stream is open, whenever an event does not
//! fit it, and from time to time.

use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use uuid::Uuid;

use crate::client::{Event, Events, Row, held};
use crate::{HeldLock, KeeperClient, LockError};

const LIST_EVERY: Duration = Duration::from_secs(60);
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// From an open stream to its `ready`.
const READY_LIMIT: Duration = Duration::from_secs(15);
const REFRESH_LIMIT: Duration = Duration::from_secs(30);
/// Refused as often as this, about ten seconds, the list counts as old.
const BUSY_LIMIT: u32 = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkState {
    /// The repository has no Keeper. Never the state of a [`LiveLocks`].
    NotLinked,
    SignInNeeded,
    Connecting,
    Connected,
    /// In seconds since 1970.
    Offline {
        since: i64,
    },
    NoAccess,
}

/// The locks as last heard of. Unless `state` is `Connected` they are old, and
/// even then they can be: a connection that died is noticed after 45 seconds of
/// silence. What must be right asks [`LiveLocks::refresh`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub state: LinkState,
    pub me: Option<Uuid>,
    pub locks: Arc<[HeldLock]>,
    /// When Keeper last gave the whole list, in seconds since 1970.
    pub fetched_at: Option<i64>,
}

type Answer = oneshot::Sender<Result<Snapshot, LockError>>;

/// Watches one repository until it is dropped.
pub struct LiveLocks {
    snapshot: watch::Receiver<Snapshot>,
    refresh: mpsc::UnboundedSender<Answer>,
    task: AbortHandle,
}

impl LiveLocks {
    /// `first` is what was known before, to show until Keeper answers. Must be
    /// called within a Tokio runtime.
    pub fn start(client: KeeperClient, repo: Uuid, first: Option<Snapshot>) -> Self {
        Self::start_listing_every(client, repo, first, LIST_EVERY)
    }

    /// For tests, which cannot wait a minute.
    #[doc(hidden)]
    pub fn start_listing_every(
        client: KeeperClient,
        repo: Uuid,
        first: Option<Snapshot>,
        every: Duration,
    ) -> Self {
        let first = Snapshot {
            state: LinkState::Connecting,
            me: client.me(),
            locks: first
                .as_ref()
                .map_or_else(|| Arc::from([]), |first| first.locks.clone()),
            fetched_at: first.and_then(|first| first.fetched_at),
        };
        let (sender, snapshot) = watch::channel(first);
        let (refresh, asked) = mpsc::unbounded_channel();
        let watcher = Watcher {
            client,
            repo,
            every,
            snapshot: sender,
            asked,
            waiting: Vec::new(),
            attempt: 0,
        };
        let task = tokio::spawn(watcher.run()).abort_handle();
        Self {
            snapshot,
            refresh,
            task,
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot.borrow().clone()
    }

    pub fn changed(&self) -> watch::Receiver<Snapshot> {
        self.snapshot.clone()
    }

    /// Asks Keeper now. The answer is no older than the call.
    pub async fn refresh(&self) -> Result<Snapshot, LockError> {
        let (sender, answer) = oneshot::channel();
        // Fails only if the task is gone, and then the answer does too.
        let _ = self.refresh.send(sender);
        match timeout(REFRESH_LIMIT, answer).await {
            Ok(Ok(answer)) => answer,
            _ => Err(LockError::Offline),
        }
    }
}

impl Drop for LiveLocks {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Watcher {
    client: KeeperClient,
    repo: Uuid,
    every: Duration,
    snapshot: watch::Sender<Snapshot>,
    asked: mpsc::UnboundedReceiver<Answer>,
    /// To be answered by the next list that starts, or by what prevents it.
    waiting: Vec<Answer>,
    /// Failures since the last list, for how long to wait.
    attempt: u32,
}

impl Watcher {
    async fn run(mut self) {
        loop {
            if let Err(error) = self.follow().await {
                self.failed(&error);
            }
            if self.waiting.is_empty() {
                tokio::select! {
                    () = sleep(wait(self.attempt)) => self.attempt += 1,
                    Some(answer) = self.asked.recv() => self.waiting.push(answer),
                }
            }
        }
    }

    /// Lists and follows the changes until the stream ends, which is normal, or
    /// something fails.
    async fn follow(&mut self) -> Result<(), LockError> {
        let mut events = match self.client.events(self.repo).await {
            Ok(mut events) => {
                let ready = async {
                    while let Some(event) = events.next().await {
                        if event == Event::Ready {
                            return true;
                        }
                    }
                    false
                };
                if !timeout(READY_LIMIT, ready).await.unwrap_or(false) {
                    return Err(LockError::Offline);
                }
                Some(events)
            }
            // No place for another stream. The list can still be had.
            Err(LockError::TooMany) => None,
            Err(error) => return Err(error),
        };
        loop {
            if self.list(&mut events).await? {
                return Ok(());
            }
            let next_list = Instant::now() + self.every;
            loop {
                tokio::select! {
                    () = sleep_until(next_list) => break,
                    Some(answer) = self.asked.recv() => {
                        self.waiting.push(answer);
                        break;
                    }
                    event = next(&mut events) => {
                        let Some(event) = event else { return Ok(()) };
                        let mut locks = self.snapshot.borrow().locks.to_vec();
                        if !apply(&mut locks, &event) {
                            break;
                        }
                        self.publish(locks, None);
                    }
                }
            }
            if events.is_none() {
                // Perhaps there is a place by now.
                return Ok(());
            }
        }
    }

    /// Asks for the whole list, again if an event that came meanwhile does not
    /// fit it. Returns whether the stream has ended.
    async fn list(&mut self, events: &mut Option<Events>) -> Result<bool, LockError> {
        let mut ended = false;
        let mut refused = 0;
        loop {
            while let Ok(answer) = self.asked.try_recv() {
                self.waiting.push(answer);
            }
            let mut meanwhile = Vec::new();
            let locks = {
                let list = self.client.list(self.repo);
                tokio::pin!(list);
                loop {
                    tokio::select! {
                        locks = &mut list => break locks,
                        event = next(events) => match event {
                            Some(event) => meanwhile.push(event),
                            None => {
                                ended = true;
                                *events = None;
                            }
                        },
                    }
                }
            };
            let locks = match locks {
                // Keeper is there, and so is the stream.
                Err(LockError::TooMany) if refused + 1 < BUSY_LIMIT => {
                    self.answer(&Err(LockError::TooMany));
                    sleep(wait(refused)).await;
                    refused += 1;
                    continue;
                }
                locks => locks?,
            };
            self.attempt = 0;
            // First as Keeper gave it. Events may be about what it already holds,
            // and some of those that explain them may still be on their way.
            self.publish(locks.clone(), Some(now()));
            let listed = self.snapshot.borrow().clone();
            self.answer(&Ok(listed));
            let mut followed = locks;
            if meanwhile.iter().all(|event| apply(&mut followed, event)) {
                self.publish(followed, None);
                return Ok(ended);
            }
        }
    }

    fn publish(&self, mut locks: Vec<HeldLock>, fetched_at: Option<i64>) {
        locks.sort_by(|a, b| a.path.cmp(&b.path));
        let new = |old: &Snapshot| Snapshot {
            state: LinkState::Connected,
            me: self.client.me(),
            locks: locks.into(),
            fetched_at: fetched_at.or(old.fetched_at),
        };
        self.replace(new);
    }

    fn failed(&mut self, error: &LockError) {
        self.replace(|old| Snapshot {
            state: match (error, &old.state) {
                (LockError::SignInNeeded, _) => LinkState::SignInNeeded,
                (LockError::NoAccess, _) => LinkState::NoAccess,
                (_, offline @ LinkState::Offline { .. }) => offline.clone(),
                _ => LinkState::Offline { since: now() },
            },
            me: self.client.me(),
            ..old.clone()
        });
        self.answer(&Err(error.clone()));
    }

    fn answer(&mut self, answer: &Result<Snapshot, LockError>) {
        for waiting in self.waiting.drain(..) {
            // Whoever asked may have stopped waiting.
            let _ = waiting.send(answer.clone());
        }
    }

    /// Wakes those who watch only if something is different.
    fn replace(&self, new: impl FnOnce(&Snapshot) -> Snapshot) {
        self.snapshot.send_if_modified(|snapshot| {
            let new = new(snapshot);
            let changed = *snapshot != new;
            *snapshot = new;
            changed
        });
    }
}

/// The next event, or never without a stream.
async fn next(events: &mut Option<Events>) -> Option<Event> {
    match events {
        Some(events) => events.next().await,
        None => std::future::pending().await,
    }
}

#[derive(Deserialize)]
struct Change {
    kind: String,
    locks: Vec<Row>,
}

/// Works an event into the list. `false` if the list has to be asked for again.
fn apply(locks: &mut Vec<HeldLock>, event: &Event) -> bool {
    let data = match event {
        Event::Ready => return true,
        Event::Locks(data) => data,
        Event::Other => return false,
    };
    let Ok(change) = serde_json::from_str::<Change>(data) else {
        return false;
    };
    let Some(rows) = held(change.locks) else {
        return false;
    };
    match change.kind.as_str() {
        "locked" => rows.into_iter().all(|new| {
            match locks.iter().find(|lock| lock.path == new.path) {
                // Two grants on one file: one of them is over, but which?
                Some(old) => old.id == new.id,
                None => {
                    locks.push(new);
                    true
                }
            }
        }),
        "unlocked" | "force_unlocked" => rows.iter().all(|gone| {
            let place = locks.iter().position(|lock| lock.id == gone.id);
            place.map(|place| locks.remove(place)).is_some()
        }),
        _ => false,
    }
}

/// 1, 2, 4 … 60 seconds, less up to half: not everyone comes back at once.
fn wait(attempt: u32) -> Duration {
    let longest = Duration::from_secs(1 << attempt.min(6)).min(LONGEST_WAIT);
    let random = RandomState::new().build_hasher().finish() % 1000;
    longest.mul_f64(1.0 - random as f64 / 2000.0)
}

fn now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| now.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_grow_to_a_minute_and_differ() {
        for (attempt, longest) in [(0, 1), (1, 2), (5, 32), (6, 60), (u32::MAX, 60)] {
            let longest = Duration::from_secs(longest);
            for _ in 0..50 {
                let wait = wait(attempt);
                assert!(
                    wait <= longest && wait >= longest / 2,
                    "{attempt}: {wait:?}"
                );
            }
        }
        assert!((0..50).any(|_| wait(6) != wait(6)));
    }
}
