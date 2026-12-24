//! The live list, with a Keeper that is played by hand: each test decides when
//! what is answered.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use barrage_locks::{
    KeeperAddress, KeeperClient, LinkState, LiveLocks, LockError, Snapshot, Token, TokenSource,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

/// Only reached when something is broken.
const PATIENCE: Duration = Duration::from_secs(20);
const NEVER: Duration = Duration::from_secs(3600);
const ME: Uuid = Uuid::from_u128(7);
const READY: &str = "event: ready\ndata: {}\n\n";

struct SignedIn;

#[async_trait]
impl TokenSource for SignedIn {
    async fn token(&self, refused: Option<&Token>) -> Result<Token, LockError> {
        match refused {
            None => Ok(Token::new("me".into())),
            Some(_) => Err(LockError::SignInNeeded),
        }
    }

    fn me(&self) -> Option<Uuid> {
        Some(ME)
    }
}

struct Keeper {
    requests: mpsc::UnboundedReceiver<(String, TcpStream)>,
    client: KeeperClient,
}

impl Keeper {
    async fn new() -> Self {
        Self::with(Arc::new(SignedIn)).await
    }

    async fn with(tokens: Arc<dyn TokenSource>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (sender, requests) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                let (mut connection, _) = listener.accept().await.unwrap();
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(connection.read_u8().await.unwrap());
                }
                let head = String::from_utf8(head).unwrap();
                let path = head.split(' ').nth(1).unwrap().to_owned();
                if sender.send((path, connection)).is_err() {
                    return;
                }
            }
        });
        let address = KeeperAddress::parse(&url).unwrap();
        let client = KeeperClient::new(address, tokens).unwrap();
        Self { requests, client }
    }

    /// The next request, which must be for this.
    async fn asked_for(&mut self, what: &str) -> Asked {
        let (path, connection) = timeout(PATIENCE, self.requests.recv())
            .await
            .unwrap_or_else(|_| panic!("nobody asked for {what}"))
            .unwrap();
        assert!(path.ends_with(what), "asked for {path}, not {what}");
        Asked(connection)
    }

    /// Refuses the stream until `refresh` gives up. It may already be trying
    /// when it is asked, and then tries again.
    async fn refuse_refresh(&mut self, live: &LiveLocks, status: &str, body: &str) -> LockError {
        let refusing = async {
            loop {
                self.asked_for("/events").await.answer(status, body).await;
            }
        };
        tokio::select! {
            refreshed = live.refresh() => refreshed.unwrap_err(),
            () = refusing => unreachable!(),
        }
    }

    /// Lets the list connect, and returns the open stream.
    async fn connect(&mut self, locks: &[&str]) -> Asked {
        let mut stream = self.asked_for("/events").await;
        stream.open().await;
        stream.say(READY).await;
        self.asked_for("/locks").await.list(locks).await;
        stream
    }
}

struct Asked(TcpStream);

impl Asked {
    async fn say(&mut self, text: &str) {
        self.0.write_all(text.as_bytes()).await.unwrap();
    }

    async fn open(&mut self) {
        self.say("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/event-stream\r\n\r\n")
            .await;
    }

    async fn answer(mut self, status: &str, body: &str) {
        let length = body.len();
        self.say(&format!(
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {length}\r\n\r\n{body}"
        ))
        .await;
    }

    async fn list(self, locks: &[&str]) {
        let rows: Vec<_> = locks.iter().map(|path| row(path)).collect();
        let body = format!(r#"{{"locks":[{}]}}"#, rows.join(","));
        self.answer("200 OK", &body).await;
    }

    async fn tell(&mut self, kind: &str, path: &str) {
        let (repo, row) = (Uuid::nil(), row(path));
        self.say(&format!(
            "event: locks\ndata: {{\"kind\":\"{kind}\",\"repo\":\"{repo}\",\"locks\":[{row}]}}\n\n"
        ))
        .await;
    }
}

/// A lock whose id follows from its path.
fn row(path: &str) -> String {
    let id = path.bytes().fold(0, |id, byte| id * 256 + u128::from(byte));
    format!(
        r#"{{"id":"{}","path":"{path}","owner_oid":"{}","owner_name":"Sara","note":null,
"created_at":"2026-12-24T10:00:00Z","confirmed_at":"2026-12-24T10:00:00Z"}}"#,
        Uuid::from_u128(id),
        Uuid::nil()
    )
    .replace('\n', "")
}

fn paths(snapshot: &Snapshot) -> Vec<&str> {
    snapshot
        .locks
        .iter()
        .map(|lock| lock.path.as_str())
        .collect()
}

fn start(keeper: &Keeper) -> LiveLocks {
    LiveLocks::start_listing_every(keeper.client.clone(), Uuid::nil(), None, NEVER)
}

async fn until(live: &LiveLocks, wanted: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let mut changed: watch::Receiver<Snapshot> = live.changed();
    let found = timeout(PATIENCE, changed.wait_for(|snapshot| wanted(snapshot))).await;
    match found {
        Ok(snapshot) => snapshot.unwrap().clone(),
        Err(_) => panic!("still {:?}", live.snapshot()),
    }
}

fn connected(snapshot: &Snapshot) -> bool {
    snapshot.state == LinkState::Connected
}

#[tokio::test]
async fn an_event_during_a_list_is_applied_after_it() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    assert_eq!(live.snapshot().state, LinkState::Connecting);
    let mut stream = keeper.asked_for("/events").await;
    stream.open().await;
    stream.say(READY).await;
    let list = keeper.asked_for("/locks").await;
    stream.tell("locked", "b").await;
    stream.tell("unlocked", "a").await;
    sleep(Duration::from_millis(200)).await;
    list.list(&["a", "c"]).await;

    // They fit the list, however late they are read, so it is not asked for again.
    let snapshot = until(&live, |snapshot| paths(snapshot) == ["b", "c"]).await;
    assert_eq!(snapshot.me, Some(ME));
    assert!(snapshot.fetched_at.is_some());
}

#[tokio::test]
async fn the_list_is_asked_for_only_after_ready() {
    let mut keeper = Keeper::new().await;
    let _live = start(&keeper);
    let mut stream = keeper.asked_for("/events").await;
    stream.open().await;
    let early = timeout(Duration::from_millis(300), keeper.requests.recv()).await;
    assert!(early.is_err());
    stream.say(": still here\n\nevent: rea").await;
    stream.say("dy\ndata: {}\n\n").await;
    keeper.asked_for("/locks").await;
}

#[tokio::test]
async fn what_an_event_does_not_explain_is_listed_again() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    let mut stream = keeper.connect(&["a"]).await;
    until(&live, connected).await;

    // The release of a grant that is not on the list.
    stream.tell("unlocked", "x").await;
    keeper.asked_for("/locks").await.list(&["b"]).await;
    until(&live, |snapshot| paths(snapshot) == ["b"]).await;

    stream.tell("renamed", "b").await;
    keeper.asked_for("/locks").await.list(&["c"]).await;
    until(&live, |snapshot| paths(snapshot) == ["c"]).await;

    stream.say("event: resync\ndata: {}\n\n").await;
    keeper.asked_for("/locks").await.list(&["d"]).await;
    until(&live, |snapshot| paths(snapshot) == ["d"]).await;

    stream.say("event: locks\ndata: {\n\n").await;
    keeper.asked_for("/locks").await.list(&["e"]).await;
    until(&live, |snapshot| paths(snapshot) == ["e"]).await;
}

#[tokio::test]
async fn the_list_is_asked_for_again_from_time_to_time() {
    let mut keeper = Keeper::new().await;
    let often = Duration::from_millis(200);
    let live = LiveLocks::start_listing_every(keeper.client.clone(), Uuid::nil(), None, often);
    let _stream = keeper.connect(&["a"]).await;
    keeper.asked_for("/locks").await.list(&["b"]).await;
    until(&live, |snapshot| paths(snapshot) == ["b"]).await;
}

#[tokio::test]
async fn a_stream_that_ends_is_opened_again_without_a_word() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    let stream = keeper.connect(&["a"]).await;
    until(&live, connected).await;

    let states = Arc::new(Mutex::new(Vec::new()));
    let (mut changed, seen) = (live.changed(), states.clone());
    changed.mark_unchanged();
    tokio::spawn(async move {
        while changed.changed().await.is_ok() {
            let state = changed.borrow_and_update().state.clone();
            seen.lock().unwrap().push(state);
        }
    });
    drop(stream);
    let _stream = keeper.connect(&["b"]).await;
    until(&live, |snapshot| paths(snapshot) == ["b"]).await;
    sleep(Duration::from_millis(100)).await;
    assert_eq!(*states.lock().unwrap(), [LinkState::Connected]);
}

#[tokio::test]
async fn offline_keeps_the_list_and_says_since_when() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    let stream = keeper.connect(&["a"]).await;
    let before = until(&live, connected).await;
    drop(stream);
    let events = keeper.asked_for("/events").await;
    events.answer("503 Service Unavailable", "").await;
    let offline = until(&live, |snapshot| !connected(snapshot)).await;
    assert!(matches!(offline.state, LinkState::Offline { .. }));
    assert_eq!(paths(&offline), ["a"]);
    assert_eq!(offline.fetched_at, before.fetched_at);

    // A second later it is still the same outage.
    sleep(Duration::from_millis(1100)).await;
    let refused = keeper.refuse_refresh(&live, "503 Service Unavailable", "");
    assert_eq!(refused.await, LockError::Offline);
    assert_eq!(live.snapshot().state, offline.state);

    let _stream = keeper.connect(&["b"]).await;
    assert_eq!(paths(&until(&live, connected).await), ["b"]);
}

#[tokio::test]
async fn refresh_asks_now() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    let _stream = keeper.connect(&["a"]).await;
    until(&live, connected).await;
    let (refreshed, ()) = tokio::join!(live.refresh(), async {
        keeper.asked_for("/locks").await.list(&["b"]).await;
    });
    assert_eq!(paths(&refreshed.unwrap()), ["b"]);
    assert_eq!(paths(&live.snapshot()), ["b"]);
}

#[tokio::test]
async fn refresh_is_not_answered_by_a_list_already_under_way() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    let mut stream = keeper.asked_for("/events").await;
    stream.open().await;
    stream.say(READY).await;
    let early = keeper.asked_for("/locks").await;
    let (refreshed, ()) = tokio::join!(live.refresh(), async {
        sleep(Duration::from_millis(100)).await;
        early.list(&["a"]).await;
        keeper.asked_for("/locks").await.list(&["b"]).await;
    });
    assert_eq!(paths(&refreshed.unwrap()), ["b"]);
}

#[tokio::test]
async fn refresh_says_why_it_failed() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    let refusals = [
        ("503 Service Unavailable", "", LockError::Offline),
        (
            "404 Not Found",
            r#"{"error":{"code":"not_found","message":""}}"#,
            LockError::NoAccess,
        ),
        ("401 Unauthorized", "", LockError::SignInNeeded),
    ];
    for (status, body, expected) in refusals {
        let refused = keeper.refuse_refresh(&live, status, body).await;
        assert_eq!(refused, expected);
        let state = live.snapshot().state;
        match expected {
            LockError::NoAccess => assert_eq!(state, LinkState::NoAccess),
            LockError::SignInNeeded => assert_eq!(state, LinkState::SignInNeeded),
            _ => assert!(matches!(state, LinkState::Offline { .. })),
        }
    }
}

#[tokio::test]
async fn events_that_do_not_fit_leave_no_trace() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    let mut stream = keeper.connect(&["a"]).await;
    until(&live, connected).await;

    // Keeper is past all three when it lists, but only the last of them tells
    // that the first is over.
    let (refreshed, ()) = tokio::join!(live.refresh(), async {
        let list = keeper.asked_for("/locks").await;
        stream.tell("locked", "x").await;
        stream.tell("unlocked", "z").await;
        stream.tell("unlocked", "x").await;
        sleep(Duration::from_millis(500)).await;
        list.list(&[]).await;
    });
    assert_eq!(paths(&refreshed.unwrap()), [""; 0]);
    let _asked_again = keeper.asked_for("/locks").await;
    assert_eq!(paths(&live.snapshot()), [""; 0]);
}

#[tokio::test]
async fn a_stream_cut_soon_after_an_outage_is_opened_at_once() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    for _ in 0..7 {
        keeper
            .refuse_refresh(&live, "503 Service Unavailable", "")
            .await;
    }
    let (refreshed, stream) = tokio::join!(live.refresh(), keeper.connect(&[]));
    refreshed.unwrap();
    drop(stream);
    timeout(Duration::from_secs(5), keeper.asked_for("/events"))
        .await
        .expect("it waits as if the outage went on");
}

#[tokio::test]
async fn a_busy_keeper_is_not_offline() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    let mut stream = keeper.connect(&["a"]).await;
    until(&live, connected).await;
    let busy = r#"{"error":{"code":"too_many_requests","message":""}}"#;
    let (refreshed, ()) = tokio::join!(live.refresh(), async {
        for _ in 0..2 {
            let list = keeper.asked_for("/locks").await;
            list.answer("429 Too Many Requests", busy).await;
        }
    });
    assert_eq!(refreshed.unwrap_err(), LockError::TooMany);
    assert_eq!(live.snapshot().state, LinkState::Connected);

    // The same stream goes on, and the list is asked for once more.
    keeper.asked_for("/locks").await.list(&["b"]).await;
    until(&live, |snapshot| paths(snapshot) == ["b"]).await;
    stream.tell("locked", "c").await;
    until(&live, |snapshot| paths(snapshot) == ["b", "c"]).await;
}

#[tokio::test]
async fn a_keeper_that_stays_busy_does_not_pass_an_old_list_for_a_new_one() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    let _stream = keeper.connect(&["a"]).await;
    until(&live, connected).await;
    let busy = r#"{"error":{"code":"too_many_requests","message":""}}"#;
    let mut changes = live.changed();
    let refuse = async {
        loop {
            keeper
                .asked_for("/locks")
                .await
                .answer("429 Too Many Requests", busy)
                .await;
        }
    };
    let offline = changes.wait_for(|snapshot| matches!(snapshot.state, LinkState::Offline { .. }));
    let (refreshed, snapshot) = tokio::select! {
        both = async { tokio::join!(live.refresh(), tokio::time::timeout(Duration::from_secs(20), offline)) } => both,
        () = refuse => unreachable!(),
    };
    assert_eq!(refreshed.unwrap_err(), LockError::TooMany);
    assert_eq!(paths(&snapshot.expect("still connected").unwrap()), ["a"]);
}

/// Gives a token twice, for the stream and the list, and then never again.
struct Stuck(AtomicU32);

#[async_trait]
impl TokenSource for Stuck {
    async fn token(&self, _refused: Option<&Token>) -> Result<Token, LockError> {
        if self.0.fetch_add(1, Ordering::Relaxed) >= 2 {
            std::future::pending::<()>().await;
        }
        Ok(Token::new("me".into()))
    }

    fn me(&self) -> Option<Uuid> {
        Some(ME)
    }
}

#[tokio::test]
async fn a_token_that_never_comes_does_not_hold_up_a_refresh() {
    let mut keeper = Keeper::with(Arc::new(Stuck(AtomicU32::new(0)))).await;
    let live = start(&keeper);
    let _stream = keeper.connect(&["a"]).await;
    until(&live, connected).await;
    // From here on time jumps to whatever is waited for.
    tokio::time::pause();
    let refreshed = timeout(Duration::from_secs(40), live.refresh()).await;
    assert_eq!(
        refreshed.expect("no limit").unwrap_err(),
        LockError::Offline
    );
    assert!(matches!(live.snapshot().state, LinkState::Offline { .. }));
}

#[tokio::test]
async fn without_a_place_for_a_stream_it_still_lists() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    let mut events = keeper.asked_for("/events").await;
    events
        .say("HTTP/1.1 429 Too Many Requests\r\nRetry-After: 30\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
        .await;
    keeper.asked_for("/locks").await.list(&["a"]).await;
    assert_eq!(paths(&until(&live, connected).await), ["a"]);
}

#[tokio::test]
async fn it_starts_with_what_was_known() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    let _stream = keeper.connect(&["a"]).await;
    let known = until(&live, connected).await;
    drop(live);

    let other = Keeper::new().await;
    let live = LiveLocks::start(other.client.clone(), Uuid::nil(), Some(known.clone()));
    let first = live.snapshot();
    assert_eq!(first.state, LinkState::Connecting);
    assert_eq!(first.locks, known.locks);
    assert_eq!(first.fetched_at, known.fetched_at);
}

#[tokio::test]
async fn it_ends_when_dropped() {
    let mut keeper = Keeper::new().await;
    let live = start(&keeper);
    let mut stream = keeper.connect(&[]).await;
    until(&live, connected).await;
    drop(live);
    let ended = timeout(PATIENCE, stream.0.read(&mut [0; 16])).await;
    // Closed or cut: either way nobody is there.
    assert!(matches!(ended.expect("still open"), Ok(0) | Err(_)));
}
