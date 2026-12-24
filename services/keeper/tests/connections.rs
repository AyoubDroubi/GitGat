//! The limits on connections, met by clients that misbehave over real ones.

mod common;

use std::sync::Arc;
use std::time::Duration;

use barrage_keeper::api::{AppState, Info, router};
use barrage_keeper::events::{EventHub, LockEvent};
use barrage_keeper::limits::{CallerLimits, PerCaller};
use barrage_keeper::serve::{Limits, serve};
use barrage_keeper::store::{LockRow, LockStore};
use common::fakes::{FakeAccess, FakeVerifier, REPO, SARA};
use sqlx::PgPool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};
use uuid::Uuid;

/// Only reached when something is broken.
const PATIENCE: Duration = Duration::from_secs(30);
/// A limit that a test does not mean to meet.
const NEVER: Duration = Duration::from_secs(3600);

const UNLIMITED: Limits = Limits {
    head: NEVER,
    stalled_write: NEVER,
    connections: 100,
};

struct Server {
    port: u16,
    pool: PgPool,
    hub: EventHub,
    stop: oneshot::Sender<()>,
    served: JoinHandle<()>,
}

/// The service with `REPO` enrolled and room for one stream of each person.
async fn server(limits: Limits) -> Server {
    let callers = CallerLimits {
        streams: PerCaller::new(1),
        ..CallerLimits::default()
    };
    server_with(limits, callers).await
}

async fn server_with(limits: Limits, callers: CallerLimits) -> Server {
    let pool = common::pool().await;
    let hub = EventHub::new();
    let state = AppState {
        store: LockStore::new(pool.clone(), "contoso".into()),
        verifier: Arc::new(FakeVerifier),
        access: Arc::new(FakeAccess),
        events: hub.clone(),
        access_recheck: NEVER,
        limits: callers,
        health: common::health(&pool),
        info: Info::new(Uuid::nil(), "api://keeper".into()),
    };
    state.store.enroll(REPO, "game").await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stop, stopped) = oneshot::channel::<()>();
    let served = tokio::spawn(serve(listener, router(state), limits, async {
        let _ = stopped.await;
    }));
    Server {
        port,
        pool,
        hub,
        stop,
        served,
    }
}

impl Server {
    async fn send(&self, bytes: &str) -> TcpStream {
        let mut connection = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        connection.write_all(bytes.as_bytes()).await.unwrap();
        connection
    }

    /// A stream of Sara's that has said `ready`.
    async fn subscribe(&self) -> TcpStream {
        let mut stream = self.send(&events("sara")).await;
        let said = read_until(&mut stream, "event: ready\ndata: {}\n\n").await;
        assert!(said.starts_with("HTTP/1.1 200"), "{said}");
        stream
    }

    fn publish(&self, path: &str, rows: usize) {
        let now = chrono::Utc::now();
        let row = LockRow {
            id: Uuid::from_u128(7),
            path: path.into(),
            owner_oid: SARA,
            owner_name: "Sara".into(),
            note: None,
            created_at: now,
            confirmed_at: now,
        };
        self.hub.publish(LockEvent::Locked {
            repo: REPO,
            locks: vec![row; rows],
        });
    }

    /// 20 MB of locks.
    async fn fill(&self) {
        sqlx::query(
            "insert into locks (id, organization_id, repository_id, path, path_key, owner_oid, owner_name) \
             select gen_random_uuid(), 'contoso', $1, n || repeat('x', 1000), \
             n || repeat('x', 1000), $2, 'Sara' from generate_series(1, 20000) n",
        )
        .bind(REPO)
        .bind(SARA)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// More than the buffers between the server and a client hold: 12 MB, in
    /// fewer events than the hub keeps.
    fn flood(&self) {
        for _ in 0..250 {
            self.publish(&"x".repeat(1000), 50);
        }
    }
}

const INFO: &str = "GET /v1/info HTTP/1.1\r\nHost: keeper\r\n\r\n";

fn events(token: &str) -> String {
    format!(
        "GET /v1/repos/{REPO}/events HTTP/1.1\r\nHost: keeper\r\n\
         Authorization: Bearer {token}\r\n\r\n"
    )
}

fn list() -> String {
    format!(
        "GET /v1/repos/{REPO}/locks HTTP/1.1\r\nHost: keeper\r\n\
         Authorization: Bearer sara\r\n\r\n"
    )
}

/// What arrives up to and including `end`.
async fn read_until(connection: &mut TcpStream, end: &str) -> String {
    let mut said = Vec::new();
    timeout(PATIENCE, async {
        while !said.ends_with(end.as_bytes()) {
            said.push(connection.read_u8().await.expect("the connection closed"));
        }
    })
    .await
    .expect("the expected end did not arrive");
    String::from_utf8(said).unwrap()
}

/// What arrives until the server closes the connection.
async fn read_to_close(connection: &mut TcpStream) -> String {
    let mut said = Vec::new();
    let mut piece = [0; 4096];
    timeout(PATIENCE, async {
        // A reset closes it too.
        while let Ok(read @ 1..) = connection.read(&mut piece).await {
            said.extend_from_slice(&piece[..read]);
        }
    })
    .await
    .expect("the connection stayed open");
    String::from_utf8_lossy(&said).into_owned()
}

#[tokio::test]
async fn unfinished_headers_close_the_connection() {
    let server = server(Limits {
        head: Duration::from_secs(1),
        ..UNLIMITED
    })
    .await;
    let started = Instant::now();
    // One that says nothing at all, and one that never stops saying a little.
    let mut silent = server.send("").await;
    let (mut reading, mut writing) = server.send("GET /v1/info HTTP/1.1\r\n").await.into_split();
    let trickle = tokio::spawn(async move {
        while writing.write_all(b"X-More: 1\r\n").await.is_ok() {
            sleep(Duration::from_millis(50)).await;
        }
    });
    let mut byte = [0];
    let closed = timeout(PATIENCE, reading.read(&mut byte)).await.unwrap();
    assert!(!matches!(closed, Ok(1)), "it was answered");
    assert_eq!(read_to_close(&mut silent).await, "");
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(900), "{took:?}");
    assert!(took < Duration::from_secs(10), "{took:?}");
    trickle.abort();
}

#[tokio::test]
async fn a_head_may_take_64_kib_and_no_more() {
    let server = server(UNLIMITED).await;
    // More than the 32 KB that Railway's proxy lets through.
    let large = format!(
        "GET /v1/info HTTP/1.1\r\nHost: keeper\r\nX-Large: {}\r\n\r\n",
        "a".repeat(40 * 1024)
    );
    let mut large = server.send(&large).await;
    let said = read_until(&mut large, "}").await;
    assert!(said.starts_with("HTTP/1.1 200"), "{said}");

    let mut endless = server.send("GET /v1/info HTTP/1.1\r\nX-Large: ").await;
    // Fails if the connection is closed before all of it is sent.
    let _ = endless.write_all(&[b'a'; 70 * 1024]).await;
    let said = read_to_close(&mut endless).await;
    assert!(!said.starts_with("HTTP/1.1 200"), "{said}");
}

#[tokio::test]
async fn an_idle_connection_is_closed_and_a_used_one_is_kept() {
    let server = server(Limits {
        head: Duration::from_secs(2),
        ..UNLIMITED
    })
    .await;
    let mut connection = server.send(INFO).await;
    read_until(&mut connection, "}").await;
    // Used for longer than the limit in all, never idle for as long.
    let mut last = Instant::now();
    for _ in 0..5 {
        sleep(Duration::from_millis(600)).await;
        last = Instant::now();
        connection.write_all(INFO.as_bytes()).await.unwrap();
        let said = read_until(&mut connection, "}").await;
        assert!(said.starts_with("HTTP/1.1 200"), "{said}");
    }
    assert_eq!(read_to_close(&mut connection).await, "");
    let idle = last.elapsed();
    assert!(idle >= Duration::from_millis(1900), "{idle:?}");
    assert!(idle < Duration::from_secs(10), "{idle:?}");
}

/// The body never ends. The limits of connections do not come into it: this is
/// the 10 second limit of a request.
#[tokio::test]
async fn a_slow_body_is_cut_off_with_its_request() {
    let server = server(UNLIMITED).await;
    let head = |token: &str| {
        format!(
            "POST /v1/repos/{REPO}/locks HTTP/1.1\r\nHost: keeper\r\n\
             Authorization: Bearer {token}\r\nContent-Type: application/json\r\n\
             Content-Length: 100000\r\n\r\n"
        )
    };
    // Without a valid token the body is not waited for at all.
    let started = Instant::now();
    let mut refused = server.send(&head("forged")).await;
    let said = read_to_close(&mut refused).await;
    assert!(said.starts_with("HTTP/1.1 401"), "{said}");
    assert!(started.elapsed() < Duration::from_secs(5));

    let started = Instant::now();
    let (mut reading, mut writing) = server.send(&head("sara")).await.into_split();
    let trickle = tokio::spawn(async move {
        while writing.write_all(b" ").await.is_ok() {
            sleep(Duration::from_millis(100)).await;
        }
    });
    let mut said = vec![0; 12];
    timeout(PATIENCE, reading.read_exact(&mut said))
        .await
        .expect("no answer")
        .unwrap();
    let took = started.elapsed();
    assert_eq!(said, b"HTTP/1.1 503");
    assert!(took >= Duration::from_secs(10), "{took:?}");
    assert!(took < Duration::from_secs(15), "{took:?}");
    // And the rest of the body has nowhere to go: writing it fails.
    timeout(PATIENCE, trickle)
        .await
        .expect("the connection stayed open")
        .unwrap();
}

/// Whether Sara can open a stream: there is room for one.
async fn has_room(server: &Server) -> bool {
    let mut stream = server.send(&events("sara")).await;
    let status = read_until(&mut stream, "\r\n").await;
    match status.trim_end() {
        "HTTP/1.1 200 OK" => true,
        "HTTP/1.1 429 Too Many Requests" => false,
        other => panic!("{other}"),
    }
}

#[tokio::test]
async fn a_stream_nobody_reads_is_closed_and_gives_its_place_back() {
    let server = server(Limits {
        stalled_write: Duration::from_secs(2),
        ..UNLIMITED
    })
    .await;
    let mut stream = server.subscribe().await;
    let started = Instant::now();
    server.flood();
    assert!(!has_room(&server).await);
    while !has_room(&server).await {
        assert!(started.elapsed() < PATIENCE, "the stream is still open");
        sleep(Duration::from_millis(50)).await;
    }
    let took = started.elapsed();
    assert!(took >= Duration::from_secs(2), "{took:?}");
    // The socket itself is gone, not only the stream.
    read_to_close(&mut stream).await;
}

#[tokio::test]
async fn an_answer_nobody_reads_is_closed() {
    let server = server(Limits {
        stalled_write: Duration::from_secs(1),
        connections: 1,
        ..UNLIMITED
    })
    .await;
    server.fill().await;
    // Asked for three times: Windows can take one whole answer off the server's
    // hands, however large.
    let mut stalled = server.send(&list().repeat(3)).await;
    read_until(&mut stalled, "\r\n").await;
    // There is room for one connection, so an answer means the other is gone.
    let mut next = server.send(INFO).await;
    read_until(&mut next, "}").await;
}

/// The answer has left its body for the connection's buffer, and nobody reads.
#[tokio::test]
async fn an_unsent_answer_counts_against_its_caller() {
    let callers = CallerLimits {
        requests: PerCaller::new(1),
        ..CallerLimits::default()
    };
    let limits = Limits {
        stalled_write: Duration::from_secs(5),
        ..UNLIMITED
    };
    let server = server_with(limits, callers).await;
    server.fill().await;
    let mut stalled = server.send(&list().repeat(3)).await;
    read_until(&mut stalled, "\r\n").await;
    // Long enough for the queries, not for the connection to be given up.
    sleep(Duration::from_secs(2)).await;
    let status = async || {
        let mut next = server.send(&list()).await;
        read_until(&mut next, "\r\n").await
    };
    assert_eq!(status().await, "HTTP/1.1 429 Too Many Requests\r\n");
    let deadline = Instant::now() + PATIENCE;
    while status().await != "HTTP/1.1 200 OK\r\n" {
        assert!(Instant::now() < deadline, "its place is not given back");
        sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn a_slow_reader_that_keeps_reading_is_not_cut_off() {
    // Many times what the reads below need to make room: the system reports room
    // only after a good part of its buffer has been read.
    let limit = Duration::from_secs(4);
    let server = server(Limits {
        stalled_write: limit,
        ..UNLIMITED
    })
    .await;
    let mut stream = server.subscribe().await;
    let started = Instant::now();
    server.flood();
    server.publish("the-last-one", 1);
    let mut piece = vec![0; 64 * 1024];
    let mut tail = Vec::new();
    while !String::from_utf8_lossy(&tail).contains("the-last-one") {
        let read = timeout(PATIENCE, stream.read(&mut piece)).await.unwrap();
        let read = read.expect("it was cut off");
        assert_ne!(read, 0, "it was cut off");
        // The marker can be split over two reads.
        let kept = tail.len().saturating_sub(100);
        tail.drain(..kept);
        tail.extend_from_slice(&piece[..read]);
        sleep(Duration::from_millis(50)).await;
    }
    assert!(started.elapsed() > 2 * limit, "too fast to show anything");
}

#[tokio::test]
async fn a_quiet_stream_is_not_cut_off() {
    let limit = Duration::from_millis(300);
    let server = server(Limits {
        head: limit,
        stalled_write: limit,
        ..UNLIMITED
    })
    .await;
    let mut stream = server.subscribe().await;
    sleep(5 * limit).await;
    server.publish("still-here", 1);
    let said = read_until(&mut stream, "\n\n").await;
    assert!(said.contains("still-here"), "{said}");
}

#[tokio::test]
async fn connections_over_the_cap_wait_for_room() {
    let server = server(Limits {
        connections: 2,
        ..UNLIMITED
    })
    .await;
    let first = server.send("").await;
    let _second = server.subscribe().await;
    let mut third = server.send(INFO).await;
    let mut byte = [0];
    let early = timeout(Duration::from_millis(500), third.read(&mut byte)).await;
    assert!(early.is_err(), "it was answered over the cap");
    drop(first);
    let said = read_until(&mut third, "}").await;
    assert!(said.starts_with("HTTP/1.1 200"), "{said}");
}

/// Client and server share this process here, so the default cap is not opened.
#[test]
fn the_default_cap_fits_the_file_handles_of_a_process() {
    // 1,024 on many systems, some of them for the database, the listener and
    // the service's own requests.
    let connections = Limits::default().connections;
    assert!((100..=900).contains(&connections), "{connections}");
}

#[tokio::test]
async fn shutdown_does_not_wait_for_half_a_request() {
    let server = server(UNLIMITED).await;
    let mut first = server.send("GET /v1/in").await;
    let mut second = server.send(INFO).await;
    read_until(&mut second, "}").await;
    second.write_all(b"GET /v1/in").await.unwrap();
    // Let the halves arrive.
    sleep(Duration::from_millis(300)).await;
    let started = Instant::now();
    server.stop.send(()).unwrap();
    timeout(PATIENCE, server.served)
        .await
        .expect("it waits for the rest")
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(read_to_close(&mut first).await, "");
    assert_eq!(read_to_close(&mut second).await, "");
}

#[tokio::test]
async fn shutdown_finishes_requests_and_closes_the_rest() {
    let server = server(UNLIMITED).await;
    let mut silent = server.send("").await;
    let mut idle = server.send(INFO).await;
    read_until(&mut idle, "}").await;
    let mut stream = server.subscribe().await;
    // A request that is waiting for the database.
    let mut audit = server.pool.begin().await.unwrap();
    sqlx::query("lock table audit_events in exclusive mode")
        .execute(&mut *audit)
        .await
        .unwrap();
    let body = r#"{"paths":["a"]}"#;
    let mut busy = server
        .send(&format!(
            "POST /v1/repos/{REPO}/locks HTTP/1.1\r\nHost: keeper\r\n\
             Authorization: Bearer sara\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await;
    let waiting = "select count(*) from pg_stat_activity \
                   where datname = current_database() and wait_event_type = 'Lock'";
    let deadline = Instant::now() + PATIENCE;
    while sqlx::query_scalar::<_, i64>(waiting)
        .fetch_one(&server.pool)
        .await
        .unwrap()
        == 0
    {
        assert!(Instant::now() < deadline, "the request is not waiting");
        sleep(Duration::from_millis(10)).await;
    }

    // In the order the binary does it.
    server.hub.close();
    server.stop.send(()).unwrap();
    read_to_close(&mut stream).await;
    assert_eq!(read_to_close(&mut idle).await, "");
    assert_eq!(read_to_close(&mut silent).await, "");
    assert!(!server.served.is_finished(), "a request was abandoned");
    let refused = timeout(PATIENCE, TcpStream::connect(("127.0.0.1", server.port))).await;
    assert!(refused.unwrap().is_err(), "it still accepts connections");

    audit.rollback().await.unwrap();
    let said = read_to_close(&mut busy).await;
    assert!(said.starts_with("HTTP/1.1 200"), "{said}");
    timeout(PATIENCE, server.served).await.unwrap().unwrap();
}
