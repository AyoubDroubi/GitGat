//! Changes to locks, announced to whoever is watching: the hub and the event
//! stream a client reads.
//!
//! A client opens the stream, waits for `ready`, and only then lists: a change
//! made from that point on is in the list, in the stream, or both. `locks`
//! carries a [`LockEvent`]. After `resync`, or after the stream ends and it has
//! reconnected, a client lists again.
//!
//! Changes made at the same moment can arrive in the other order than they were
//! committed in. The hub lives in one process, so a change made through another
//! instance is not announced. A client's periodic list corrects both.

use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::http::{HeaderName, HeaderValue, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use futures_util::stream::{self, Stream, StreamExt};
use serde::Serialize;
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

use crate::access::{Access, RepoAccess};
use crate::auth::Identity;
use crate::store::LockRow;

/// Events a slow subscriber can fall behind by before it has to list again.
const CAPACITY: usize = 1024;
const KEEP_ALIVE: Duration = Duration::from_secs(15);
/// Longest a re-check of access may take.
const CHECK_LIMIT: Duration = Duration::from_secs(10);

/// Rows that changed in one repository.
#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LockEvent {
    Locked {
        repo: Uuid,
        locks: Vec<LockRow>,
    },
    Unlocked {
        repo: Uuid,
        locks: Vec<LockRow>,
    },
    ForceUnlocked {
        repo: Uuid,
        locks: Vec<LockRow>,
        by: String,
        reason: String,
    },
}

impl LockEvent {
    fn repo(&self) -> Uuid {
        match self {
            Self::Locked { repo, .. }
            | Self::Unlocked { repo, .. }
            | Self::ForceUnlocked { repo, .. } => *repo,
        }
    }
}

/// Where changes are published. Clones share one channel.
#[derive(Clone)]
pub struct EventHub {
    /// `None` once closed.
    sender: Arc<Mutex<Option<broadcast::Sender<LockEvent>>>>,
}

impl EventHub {
    pub fn new() -> Self {
        let sender = broadcast::Sender::new(CAPACITY);
        Self {
            sender: Arc::new(Mutex::new(Some(sender))),
        }
    }

    pub fn publish(&self, event: LockEvent) {
        if let Some(sender) = &*self.sender() {
            // An error only says that nobody is listening.
            let _ = sender.send(event);
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LockEvent> {
        match &*self.sender() {
            Some(sender) => sender.subscribe(),
            // Its sender is dropped here, so it is closed from the start.
            None => broadcast::channel(1).1,
        }
    }

    /// Ends every subscription, present and future: for shutdown.
    pub fn close(&self) {
        self.sender().take();
    }

    fn sender(&self) -> MutexGuard<'_, Option<broadcast::Sender<LockEvent>>> {
        self.sender.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for EventHub {
    fn default() -> Self {
        Self::new()
    }
}

/// What keeps one caller's stream open. It holds their token, so it is never
/// formatted.
pub(crate) struct Watch {
    pub repo: Uuid,
    pub identity: Identity,
    pub bearer: String,
    pub access: Arc<dyn RepoAccess>,
    pub recheck: Duration,
}

impl Watch {
    /// Returns once the caller may no longer watch.
    async fn over(self) {
        // Nothing is left of a token already past its expiry.
        let left = (self.identity.expires_at - Utc::now())
            .to_std()
            .unwrap_or_default();
        // Raced, so that a slow check cannot put off the expiry.
        tokio::select! {
            () = sleep(left) => {}
            () = self.access_ended() => {}
        }
    }

    /// Returns once a check finds the access gone, or cannot tell.
    async fn access_ended(&self) {
        loop {
            sleep(self.recheck).await;
            let check = self.access.access(&self.identity, &self.bearer, self.repo);
            match timeout(CHECK_LIMIT, check).await {
                Ok(Ok(Access::None)) => return,
                Ok(Ok(Access::Read | Access::Admin)) => {}
                Ok(Err(error)) => return tracing::warn!("{error}"),
                Err(_) => return tracing::warn!("an access check timed out"),
            }
        }
    }
}

/// The response of an event stream: `ready`, then the changes of the watched
/// repository until the watch is over or the hub closes. `changes` must have
/// been subscribed before anything the caller is told is current.
pub(crate) fn stream(changes: broadcast::Receiver<LockEvent>, watch: Watch) -> Response {
    let mut response = Sse::new(events(changes, watch))
        .keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
        .into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    // Asks proxies to pass events on as they come.
    headers.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    response
}

fn events(
    changes: broadcast::Receiver<LockEvent>,
    watch: Watch,
) -> impl Stream<Item = Result<Event, axum::Error>> {
    let repo = watch.repo;
    let over: Pin<Box<dyn Future<Output = ()> + Send>> = Box::pin(watch.over());
    let ready = stream::once(async { Ok(signal("ready")) });
    ready.chain(stream::unfold(
        (changes, over),
        move |(mut changes, mut over)| async move {
            loop {
                let received = tokio::select! {
                    // First: nothing is sent once the watch is over.
                    biased;
                    () = &mut over => return None,
                    received = changes.recv() => received,
                };
                let event = match received {
                    Ok(event) if event.repo() == repo => {
                        Event::default().event("locks").json_data(&event)
                    }
                    Ok(_) => continue,
                    // The receiver is now at the oldest event still held.
                    Err(RecvError::Lagged(_)) => Ok(signal("resync")),
                    Err(RecvError::Closed) => return None,
                };
                return Some((event, (changes, over)));
            }
        },
    ))
}

/// An event that is only its name. Browsers drop one without data.
fn signal(name: &'static str) -> Event {
    Event::default().event(name).data("{}")
}
