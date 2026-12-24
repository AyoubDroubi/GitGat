//! Changes to locks, announced to whoever is watching: the hub and the event
//! stream a client reads.
//!
//! A client opens the stream, waits for `ready`, and only then lists: a change
//! made from that point on is in the list, in the stream, or both. `locks`
//! carries a [`LockEvent`]. After `resync`, which also stands in for an event too
//! large to send, or after the stream ends and it has reconnected, a client
//! lists again.
//!
//! A stream is fed by a task of its own, so that it ends on time whether or
//! not the client reads. The socket of a client that stops reading is closed by
//! the write limit of [`crate::serve`]. A quiet stream only writes a keep-alive
//! comment now and then, which that limit does not mind.
//!
//! Changes made at the same moment can arrive in the other order than they were
//! committed in. The hub lives in one process, so a change made through another
//! instance is not announced. A client's periodic list corrects both.

use std::convert::Infallible;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::http::{HeaderName, HeaderValue};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use futures_util::stream::{self, Stream, StreamExt};
use serde::Serialize;
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::{mpsc, watch};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

use crate::access::{Access, RepoAccess};
use crate::auth::Identity;
use crate::limits::Permit;
use crate::store::LockRow;

/// Events a slow subscriber can fall behind by before it has to list again.
/// With [`MAX_EVENT_BYTES`] it bounds what the hub keeps to 16 MiB of text.
const CAPACITY: usize = 256;
/// Largest event passed on, as JSON. A larger one becomes a `resync`.
const MAX_EVENT_BYTES: usize = 64 * 1024;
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
        by_oid: Uuid,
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

/// An event as its subscribers share it.
pub struct Announcement {
    repo: Uuid,
    /// The event as JSON. `None` if it was too large: list again instead.
    pub json: Option<Box<str>>,
}

impl Announcement {
    fn new(event: &LockEvent) -> Self {
        Self {
            repo: event.repo(),
            json: serde_json::to_string(event)
                .ok()
                .filter(|json| json.len() <= MAX_EVENT_BYTES)
                // Without the room it was written with.
                .map(String::into_boxed_str),
        }
    }
}

/// Where changes are published. Clones share one channel.
#[derive(Clone)]
pub struct EventHub {
    /// `None` once closed.
    sender: Arc<Mutex<Option<broadcast::Sender<Arc<Announcement>>>>>,
    /// Says so to those who are not reading their subscription.
    closed: watch::Sender<bool>,
}

impl EventHub {
    pub fn new() -> Self {
        let sender = broadcast::Sender::new(CAPACITY);
        Self {
            sender: Arc::new(Mutex::new(Some(sender))),
            closed: watch::Sender::new(false),
        }
    }

    pub fn publish(&self, event: LockEvent) {
        // Before the hub is locked: a large batch takes a while.
        let announcement = Arc::new(Announcement::new(&event));
        if let Some(sender) = &*self.sender() {
            // An error only says that nobody is listening.
            let _ = sender.send(announcement);
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Announcement>> {
        match &*self.sender() {
            Some(sender) => sender.subscribe(),
            // Its sender is dropped here, so it is closed from the start.
            None => broadcast::channel(1).1,
        }
    }

    /// Ends every subscription, present and future: for shutdown.
    pub fn close(&self) {
        self.sender().take();
        self.closed.send_replace(true);
    }

    /// Returns once the hub is closed, or gone.
    pub(crate) fn closed(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut closed = self.closed.subscribe();
        async move {
            let _ = closed.wait_for(|closed| *closed).await;
        }
    }

    fn sender(&self) -> MutexGuard<'_, Option<broadcast::Sender<Arc<Announcement>>>> {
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
/// repository until the watch is over, the hub closes or the response is
/// dropped. `changes` must have been subscribed before anything the caller is
/// told is current, and `closed` comes from the same hub. `permit` is held for as
/// long as the response is.
pub(crate) fn stream(
    changes: broadcast::Receiver<Arc<Announcement>>,
    closed: impl Future<Output = ()> + Send + 'static,
    watch: Watch,
    permit: Permit,
) -> Response {
    // One event of room: the backlog stays in the hub, where it can be dropped.
    let (body, queued) = mpsc::channel(1);
    tokio::spawn(feed(changes, closed, watch, body));
    let mut response = Sse::new(events(queued, permit))
        .keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
        .into_response();
    // Asks proxies to pass events on as they come.
    response.headers_mut().insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    response
}

/// `ready`, then whatever the feeding task sends.
fn events(
    queued: mpsc::Receiver<Event>,
    permit: Permit,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let ready = stream::once(async { signal("ready") });
    ready
        .chain(stream::unfold(
            (queued, permit),
            |(mut queued, permit)| async move {
                let event = queued.recv().await?;
                Some((event, (queued, permit)))
            },
        ))
        .map(Ok)
}

/// Passes changes to a response body. Returning drops the watch, with its
/// token, and the subscription.
async fn feed(
    changes: broadcast::Receiver<Arc<Announcement>>,
    closed: impl Future<Output = ()>,
    watch: Watch,
    body: mpsc::Sender<Event>,
) {
    let repo = watch.repo;
    // Raced against the whole of the forwarding, so that a body nobody reads
    // cannot put off the end.
    tokio::select! {
        // In this order: nothing is taken once the watch is over.
        biased;
        () = watch.over() => {}
        () = closed => {}
        () = body.closed() => {}
        () = forward(changes, repo, &body) => {}
    }
}

/// Sends the changes of `repo` as long as there are any to come.
async fn forward(
    mut changes: broadcast::Receiver<Arc<Announcement>>,
    repo: Uuid,
    body: &mpsc::Sender<Event>,
) {
    loop {
        let event = match changes.recv().await {
            Ok(announced) if announced.repo != repo => continue,
            Ok(announced) => match &announced.json {
                Some(json) => Event::default().event("locks").data(json),
                None => signal("resync"),
            },
            // The receiver is now at the oldest event still held.
            Err(RecvError::Lagged(_)) => signal("resync"),
            Err(RecvError::Closed) => return,
        };
        if body.send(event).await.is_err() {
            return;
        }
    }
}

/// An event that is only its name. Browsers drop one without data.
fn signal(name: &'static str) -> Event {
    Event::default().event(name).data("{}")
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;

    use super::*;
    use crate::access::AccessError;
    use crate::limits::PerCaller;

    struct Reads;

    #[async_trait]
    impl RepoAccess for Reads {
        async fn access(&self, _: &Identity, _: &str, _: Uuid) -> Result<Access, AccessError> {
            Ok(Access::Read)
        }
    }

    /// A response that is never read, with what its task holds: the access
    /// check of its watch and its subscription.
    fn unread(
        hub: &EventHub,
        lifetime: chrono::Duration,
    ) -> (
        Response,
        Arc<dyn RepoAccess>,
        broadcast::Sender<Arc<Announcement>>,
    ) {
        let access: Arc<dyn RepoAccess> = Arc::new(Reads);
        let watch = Watch {
            repo: Uuid::nil(),
            identity: Identity {
                oid: Uuid::nil(),
                name: "Sara".into(),
                expires_at: Utc::now() + lifetime,
            },
            bearer: "token".into(),
            access: access.clone(),
            recheck: Duration::from_secs(300),
        };
        let permit = PerCaller::new(1).take(Uuid::nil()).unwrap();
        let response = stream(hub.subscribe(), hub.closed(), watch, permit);
        // Kept past a close, to count the receivers.
        let sender = hub.sender().clone().expect("the hub is open");
        // More than the body has room for, so the task is left waiting to send.
        for _ in 0..3 {
            hub.publish(LockEvent::Locked {
                repo: Uuid::nil(),
                locks: Vec::new(),
            });
        }
        (response, access, sender)
    }

    async fn released(access: &Arc<dyn RepoAccess>, sender: &broadcast::Sender<Arc<Announcement>>) {
        timeout(Duration::from_secs(10), async {
            while Arc::strong_count(access) > 1 || sender.receiver_count() > 0 {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the stream's task still holds its watch or subscription");
    }

    #[test]
    fn subscribers_share_one_copy_of_an_event() {
        let hub = EventHub::new();
        let (mut first, mut second) = (hub.subscribe(), hub.subscribe());
        hub.publish(LockEvent::Locked {
            repo: Uuid::nil(),
            locks: Vec::new(),
        });
        let (first, second) = (first.try_recv().unwrap(), second.try_recv().unwrap());
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[tokio::test]
    async fn expiry_releases_an_unread_stream() {
        let hub = EventHub::new();
        let (_response, access, sender) = unread(&hub, chrono::Duration::seconds(1));
        assert_eq!(sender.receiver_count(), 1);
        released(&access, &sender).await;
    }

    #[tokio::test]
    async fn closing_the_hub_releases_an_unread_stream() {
        let hub = EventHub::new();
        let (_response, access, sender) = unread(&hub, chrono::Duration::hours(1));
        // Let the task get as far as waiting to send.
        sleep(Duration::from_millis(50)).await;
        assert_eq!(sender.receiver_count(), 1);
        hub.close();
        released(&access, &sender).await;
    }

    #[tokio::test]
    async fn dropping_the_response_ends_its_task() {
        let hub = EventHub::new();
        let (response, access, sender) = unread(&hub, chrono::Duration::hours(1));
        sleep(Duration::from_millis(50)).await;
        assert_eq!(sender.receiver_count(), 1);
        drop(response);
        released(&access, &sender).await;
    }
}
