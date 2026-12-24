//! The event stream, read from a served router over real connections.

mod common;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use barrage_keeper::api::{AppState, Info, router};
use barrage_keeper::events::{EventHub, LockEvent};
use barrage_keeper::limits::CallerLimits;
use barrage_keeper::serve::{Limits, serve};
use barrage_keeper::store::{LockRow, LockStore};
use common::fakes::{ADMIN, Answer, FakeVerifier, REPO, SARA, SwitchAccess, UNENROLLED};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};
use tower::ServiceExt;
use uuid::Uuid;

/// Only reached when something is broken.
const PATIENCE: Duration = Duration::from_secs(30);

struct Server {
    port: u16,
    pool: PgPool,
    app: Router,
    hub: EventHub,
    access: Arc<SwitchAccess>,
    stop: oneshot::Sender<()>,
    served: JoinHandle<()>,
}

/// The service on an ephemeral port with `REPO` enrolled, re-checking access
/// every 100 ms.
async fn server() -> Server {
    server_rechecking(Duration::from_millis(100)).await
}

async fn server_rechecking(access_recheck: Duration) -> Server {
    let access = Arc::new(SwitchAccess::default());
    let hub = EventHub::new();
    let pool = common::pool().await;
    let state = AppState {
        store: LockStore::new(pool.clone(), "contoso".into()),
        verifier: Arc::new(FakeVerifier),
        access: access.clone(),
        events: hub.clone(),
        access_recheck,
        limits: CallerLimits::default(),
        health: common::health(&pool),
        info: Info::new(Uuid::nil(), "api://keeper".into()),
    };
    state.store.enroll(REPO, "game").await.unwrap();
    let app = router(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop, stopped) = oneshot::channel::<()>();
    // As the binary does, with the limits it has.
    let served = tokio::spawn(serve(listener, app.clone(), Limits::default(), async {
        let _ = stopped.await;
    }));
    Server {
        port,
        pool,
        app,
        hub,
        access,
        stop,
        served,
    }
}

/// An open response. HTTP/1.0, so that the body is not chunked and ends when
/// the connection does.
struct Stream {
    status: u16,
    headers: Vec<String>,
    body: BufReader<TcpStream>,
}

impl Server {
    async fn open(&self, repo: &str, token: Option<&str>) -> Stream {
        let mut connection = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        let authorization = token.map_or(String::new(), |token| {
            format!("Authorization: Bearer {token}\r\n")
        });
        let request = format!("GET /v1/repos/{repo}/events HTTP/1.0\r\n{authorization}\r\n");
        connection.write_all(request.as_bytes()).await.unwrap();
        let mut body = BufReader::new(connection);
        let mut head = Vec::new();
        timeout(PATIENCE, async {
            loop {
                let line = line(&mut body).await.expect("the response head ended");
                if line.is_empty() {
                    break;
                }
                head.push(line.to_ascii_lowercase());
            }
        })
        .await
        .expect("no response head");
        let status = head[0].split(' ').nth(1).unwrap().parse().unwrap();
        Stream {
            status,
            headers: head.split_off(1),
            body,
        }
    }

    /// A stream that has said `ready`.
    async fn subscribe(&self, repo: Uuid, token: &str) -> Stream {
        let mut stream = self.open(&repo.to_string(), Some(token)).await;
        assert_eq!(stream.status, 200);
        assert_eq!(stream.next().await, Some(("ready".into(), json!({}))));
        stream
    }

    /// Calls a lock route and returns the status.
    async fn call(&self, method: &str, path: &str, token: &str, body: Value) -> StatusCode {
        self.answer(method, path, token, body).await.0
    }

    async fn answer(
        &self,
        method: &str,
        path: &str,
        token: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    async fn lock(&self, repo: Uuid, token: &str, path: &str) -> StatusCode {
        let url = format!("/v1/repos/{repo}/locks");
        self.call("POST", &url, token, json!({"paths": [path]}))
            .await
    }

    /// Locks `path` in `REPO` and returns its row.
    async fn taken(&self, token: &str, path: &str) -> Value {
        let url = format!("/v1/repos/{REPO}/locks");
        let body = json!({"paths": [path]});
        let (status, body) = self.answer("POST", &url, token, body).await;
        assert_eq!(status, 200, "{body}");
        body["locks"][0].clone()
    }
}

/// The next line without its ending. `None` when the connection closed. It has
/// no limit of its own: keep-alives would restart it, so whoever reads bounds
/// the whole of what they wait for.
async fn line(body: &mut BufReader<TcpStream>) -> Option<String> {
    let mut line = String::new();
    let read = body.read_line(&mut line).await.unwrap();
    (read > 0).then(|| line.trim_end().to_owned())
}

impl Stream {
    /// The next event's name and data, keep-alives skipped. `None` at the end.
    async fn next(&mut self) -> Option<(String, Value)> {
        let event = async {
            let (mut name, mut data) = (None, None);
            loop {
                let line = line(&mut self.body).await?;
                if let Some(value) = line.strip_prefix("event: ") {
                    name = Some(value.to_owned());
                } else if let Some(value) = line.strip_prefix("data: ") {
                    data = Some(serde_json::from_str(value).unwrap());
                } else if line.is_empty()
                    && let Some(name) = name.take()
                {
                    return Some((name, data.expect("an event without data")));
                }
            }
        };
        timeout(PATIENCE, event)
            .await
            .expect("neither an event nor the end arrived")
    }

    /// The data of the next event, which must be a `locks` one.
    async fn locks(&mut self) -> Value {
        let (name, data) = self.next().await.expect("the stream ended");
        assert_eq!(name, "locks", "{data}");
        data
    }

    async fn ends(mut self) {
        assert_eq!(self.next().await, None);
    }
}

fn row(path: &str) -> LockRow {
    let now = chrono::Utc::now();
    LockRow {
        id: Uuid::from_u128(7),
        path: path.into(),
        owner_oid: SARA,
        owner_name: "Sara".into(),
        note: None,
        created_at: now,
        confirmed_at: now,
    }
}

fn locked(path: &str) -> LockEvent {
    LockEvent::Locked {
        repo: REPO,
        locks: vec![row(path)],
    }
}

#[tokio::test]
async fn subscriber_sees_lock_and_unlock() {
    let server = server().await;
    let mut stream = server.subscribe(REPO, "omar").await;
    let url = format!("/v1/repos/{REPO}/locks");
    let hero = server.taken("sara", "Hero.uasset").await;
    let body = json!({"locks": [{"path": "hero.uasset", "id": hero["id"]}]});
    assert_eq!(server.call("DELETE", &url, "sara", body).await, 200);
    let b = server.taken("sara", "b").await;
    let body = json!({"locks": [{"path": "b", "id": b["id"]}], "reason": "on leave"});
    let force = format!("{url}/force-unlock");
    assert_eq!(server.call("POST", &force, "admin", body).await, 200);

    for (kind, row) in [("locked", &hero), ("unlocked", &hero), ("locked", &b)] {
        let event = stream.locks().await;
        assert_eq!(event["kind"], kind);
        assert_eq!(event["repo"], REPO.to_string());
        assert_eq!(event["locks"], json!([row]));
    }
    let forced = stream.locks().await;
    assert_eq!(forced["kind"], "force_unlocked");
    assert_eq!(forced["by"], "Admin");
    assert_eq!(forced["by_oid"], ADMIN.to_string());
    assert_eq!(forced["reason"], "on leave");
    assert_eq!(forced["locks"], json!([b]));
}

#[tokio::test]
async fn events_do_not_cross_repositories() {
    let server = server().await;
    // The fakes grant access to a second repository; an event for it must not
    // reach the first one's subscriber.
    let mut stream = server.subscribe(REPO, "sara").await;
    server.hub.publish(LockEvent::Locked {
        repo: UNENROLLED,
        locks: vec![row("elsewhere")],
    });
    server.hub.publish(locked("here"));
    assert_eq!(stream.locks().await["locks"][0]["path"], "here");
}

#[tokio::test]
async fn failed_lock_publishes_nothing() {
    let server = server().await;
    assert_eq!(server.lock(REPO, "omar", "b").await, 200);
    let mut stream = server.subscribe(REPO, "sara").await;
    assert_eq!(server.lock(REPO, "sara", "B").await, 409);
    // Nor does asking again for what one holds, or releasing what nobody holds.
    assert_eq!(server.lock(REPO, "omar", "b").await, 200);
    let url = format!("/v1/repos/{REPO}/locks");
    let body = json!({"locks": [{"path": "nothing", "id": Uuid::nil()}]});
    assert_eq!(server.call("DELETE", &url, "sara", body).await, 200);
    assert_eq!(server.lock(REPO, "sara", "c").await, 200);
    assert_eq!(stream.locks().await["locks"][0]["path"], "c");
}

#[tokio::test]
async fn slow_subscriber_gets_resync() {
    let server = server().await;
    let mut stream = server.subscribe(REPO, "sara").await;
    // Nothing here awaits, so on this one-thread runtime the server cannot read
    // any of them before the buffer of 256 has overflowed.
    for number in 0..300 {
        server.hub.publish(locked(&number.to_string()));
    }
    assert_eq!(stream.next().await, Some(("resync".into(), json!({}))));
    for number in 44..300 {
        assert_eq!(stream.locks().await["locks"][0]["path"], number.to_string());
    }
    server.hub.publish(locked("after"));
    assert_eq!(stream.locks().await["locks"][0]["path"], "after");
}

#[tokio::test]
async fn an_event_over_64_kib_is_a_resync_for_its_repository_only() {
    let server = server().await;
    let mut here = server.subscribe(REPO, "sara").await;
    // The fakes grant it, but only an enrolled repository can be watched.
    let store = LockStore::new(server.pool.clone(), "contoso".into());
    store.enroll(UNENROLLED, "other").await.unwrap();
    let mut elsewhere = server.subscribe(UNENROLLED, "sara").await;

    let largest = locked_of_size(64 * 1024);
    server.hub.publish(largest.clone());
    server.hub.publish(locked_of_size(64 * 1024 + 1));
    server.hub.publish(locked("after"));
    assert_eq!(here.locks().await, serde_json::to_value(&largest).unwrap());
    assert_eq!(here.next().await, Some(("resync".into(), json!({}))));
    assert_eq!(here.locks().await["locks"][0]["path"], "after");

    server.hub.publish(LockEvent::Locked {
        repo: UNENROLLED,
        locks: vec![row("theirs")],
    });
    assert_eq!(elsewhere.locks().await["locks"][0]["path"], "theirs");
}

/// An event whose JSON has exactly `bytes` bytes.
fn locked_of_size(bytes: usize) -> LockEvent {
    let mut row = row("");
    let event = |row: &LockRow| LockEvent::Locked {
        repo: REPO,
        locks: vec![row.clone()],
    };
    // Measured with this row: the length of a time varies.
    let empty = serde_json::to_string(&event(&row)).unwrap().len();
    row.path = "x".repeat(bytes - empty);
    event(&row)
}

#[tokio::test]
async fn stream_ends_when_token_expires() {
    let server = server().await;
    let started = Instant::now();
    let stream = server.subscribe(REPO, "brief").await;
    stream.ends().await;
    let lasted = started.elapsed();
    assert!(lasted >= Duration::from_millis(500), "{lasted:?}");
    assert!(lasted < Duration::from_secs(3), "{lasted:?}");
}

#[tokio::test]
async fn a_token_within_the_leeway_gets_ready_and_no_more() {
    let server = server().await;
    server.subscribe(REPO, "stale").await.ends().await;
}

#[tokio::test]
async fn stream_ends_when_access_is_lost() {
    let server = server().await;
    let mut stream = server.subscribe(REPO, "sara").await;
    // It survives re-checks while access stands.
    let deadline = Instant::now() + PATIENCE;
    while server.access.seen().len() < 4 {
        assert!(Instant::now() < deadline, "access was not re-checked");
        sleep(Duration::from_millis(10)).await;
    }
    server.hub.publish(locked("kept"));
    assert_eq!(stream.locks().await["locks"][0]["path"], "kept");

    server.access.switch(Answer::Lost);
    stream.ends().await;
    // Every check was given the token alone.
    let seen = server.access.seen();
    assert!(seen.iter().all(|bearer| bearer == "sara"), "{seen:?}");
}

#[tokio::test]
async fn stream_ends_when_access_cannot_be_checked() {
    let server = server().await;
    let stream = server.subscribe(REPO, "sara").await;
    server.access.switch(Answer::Fail);
    stream.ends().await;
}

#[tokio::test]
async fn a_check_that_never_answers_ends_the_stream() {
    let server = server().await;
    let stream = server.subscribe(REPO, "sara").await;
    server.access.switch(Answer::Hang);
    stream.ends().await;
}

#[tokio::test]
async fn a_check_that_never_answers_does_not_delay_expiry() {
    let server = server().await;
    let started = Instant::now();
    let mut stream = server.subscribe(REPO, "brief").await;
    server.access.switch(Answer::Hang);
    server.hub.publish(locked("meanwhile"));
    assert_eq!(stream.locks().await["locks"][0]["path"], "meanwhile");
    stream.ends().await;
    // The check's own limit is 10 seconds.
    assert!(started.elapsed() < Duration::from_secs(8));
}

#[tokio::test]
async fn stream_needs_a_token() {
    let server = server().await;
    let repo = REPO.to_string();
    let unenrolled = UNENROLLED.to_string();
    for (repo, token, status, code) in [
        (&repo, None, 401, "unauthenticated"),
        (&repo, Some("forged"), 401, "unauthenticated"),
        (&repo, Some("stranger"), 404, "not_found"),
        (&repo, Some("outage"), 503, "unavailable"),
        (&repo, Some("lost"), 503, "unavailable"),
        // Access granted, but the service does not know the repository.
        (&unenrolled, Some("sara"), 404, "not_found"),
    ] {
        let mut refused = server.open(repo, token).await;
        assert_eq!(refused.status, status, "{token:?}");
        let mut body = String::new();
        timeout(PATIENCE, refused.body.read_to_string(&mut body))
            .await
            .unwrap()
            .unwrap();
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["error"]["code"], code, "{token:?}");
    }
}

#[tokio::test]
async fn the_stream_is_not_cached_or_buffered() {
    let server = server().await;
    let stream = server.subscribe(REPO, "sara").await;
    for header in [
        "content-type: text/event-stream",
        "cache-control: no-store",
        "x-accel-buffering: no",
    ] {
        assert!(
            stream.headers.iter().any(|line| line == header),
            "{header}: {:?}",
            stream.headers
        );
    }
}

#[tokio::test]
async fn closing_the_hub_ends_streams_and_lets_shutdown_finish() {
    let server = server().await;
    let stream = server.subscribe(REPO, "sara").await;
    let _ = server.stop.send(());
    server.hub.close();
    stream.ends().await;
    timeout(PATIENCE, server.served).await.unwrap().unwrap();
}

#[tokio::test]
async fn a_subscription_after_close_ends_too() {
    let server = server().await;
    server.hub.close();
    server.hub.publish(locked("unheard"));
    server.subscribe(REPO, "sara").await.ends().await;
}

#[tokio::test]
async fn a_quiet_stream_outlives_every_limit_with_keep_alives() {
    let server = server_rechecking(Duration::from_secs(300)).await;
    let mut stream = server.subscribe(REPO, "sara").await;
    // From here the clock jumps to the next timer whenever all is idle.
    tokio::time::pause();
    let mut keep_alives = Vec::new();
    let mut text = String::new();
    // In the clock's own time, far past the nine that are waited for.
    timeout(Duration::from_secs(3600), async {
        while keep_alives.len() < 9 {
            text.clear();
            assert_ne!(stream.body.read_line(&mut text).await.unwrap(), 0);
            if text.starts_with(':') {
                keep_alives.push(Instant::now());
            }
        }
    })
    .await
    .expect("the keep-alives stopped");
    // Timed from the first: its own timer began in real time.
    let quiet = keep_alives[8] - keep_alives[0];
    assert_eq!(quiet.as_secs_f64().round(), 120.0);
    let limits = Limits::default();
    assert!(quiet > limits.head && quiet > limits.stalled_write);
}

/// Holds of the fake access: a stream's watch is one, beside the service's own.
fn holds(server: &Server) -> usize {
    Arc::strong_count(&server.access)
}

async fn until_holds(server: &Server, most: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while holds(server) > most {
        assert!(Instant::now() < deadline, "the watch is still held");
        sleep(Duration::from_millis(10)).await;
    }
}

/// Far more than the buffers between the server and a client hold, in fewer
/// events than the hub does, each small enough to be sent as it is.
fn flood(server: &Server) {
    let path = "x".repeat(1000);
    let locks = vec![row(&path); 50];
    for _ in 0..250 {
        server.hub.publish(LockEvent::Locked {
            repo: REPO,
            locks: locks.clone(),
        });
    }
}

/// A subscribed client that reads nothing more, with its stream backed up, and
/// the holds that are left once its watch is gone. Its connection stays, with
/// holds of its own.
async fn stalled(server: &Server, token: &str) -> (Stream, usize) {
    let stream = server.subscribe(REPO, token).await;
    let without_watch = holds(server) - 1;
    flood(server);
    (stream, without_watch)
}

/// Time for the server to fill the buffers. Nothing outside it says when it
/// has; too short a wait could only let a broken stream pass.
async fn back_up() {
    sleep(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn a_client_that_does_not_read_is_released_when_its_token_expires() {
    let server = server().await;
    let (_stream, without_watch) = stalled(&server, "brief").await;
    until_holds(&server, without_watch).await;
}

#[tokio::test]
async fn a_client_that_does_not_read_is_released_when_access_is_lost() {
    let server = server().await;
    let (_stream, without_watch) = stalled(&server, "sara").await;
    back_up().await;
    server.access.switch(Answer::Lost);
    until_holds(&server, without_watch).await;
}

#[tokio::test]
async fn a_client_that_does_not_read_is_released_when_the_hub_closes() {
    let server = server().await;
    let (_stream, without_watch) = stalled(&server, "sara").await;
    back_up().await;
    server.hub.close();
    until_holds(&server, without_watch).await;
}

#[tokio::test]
async fn a_client_that_leaves_a_quiet_repository_is_released() {
    let server = server_rechecking(Duration::from_secs(300)).await;
    let idle = holds(&server);
    let stream = server.subscribe(REPO, "sara").await;
    assert!(holds(&server) > idle, "the watch cannot be seen");
    drop(stream);
    until_holds(&server, idle).await;
}
