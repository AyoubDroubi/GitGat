//! The built service, run as a process against a real database.

mod common;

use std::io::Read;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use common::Login;
use sqlx::PgPool;
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{Instant, sleep, timeout};
use uuid::Uuid;

/// Everything the service reads. Nothing of the tester's own may reach it.
const VARIABLES: [&str; 6] = [
    "DATABASE_URL",
    "ENTRA_TENANT_ID",
    "ENTRA_AUDIENCE",
    "AZDO_ORGANIZATION",
    "PORT",
    "LOG_LEVEL",
];
/// Longest the service may take to answer its first health check. Under a second
/// as a rule, but the migrations wait for a disk that others keep busy.
const START_LIMIT: Duration = Duration::from_secs(30);
/// Longest a start-up that cannot succeed may take to give up.
const FAILURE_LIMIT: Duration = Duration::from_secs(20);
/// Only reached when something is broken.
const PATIENCE: Duration = Duration::from_secs(30);
/// The first run downloads Postgres.
const DATABASE_LIMIT: Duration = Duration::from_secs(600);

/// A started binary. Dropping it, as a failed assertion does, kills it.
struct Keeper {
    child: Child,
    stdout: Option<thread::JoinHandle<()>>,
    stderr: Option<thread::JoinHandle<()>>,
    /// What came through both pipes so far.
    written: Arc<Mutex<Vec<u8>>>,
}

impl Keeper {
    /// Starts the binary with `variables` and no others of its own.
    fn start(variables: &[(&str, &str)]) -> Keeper {
        let mut command = Command::new(env!("CARGO_BIN_EXE_barrage-keeper"));
        for name in VARIABLES {
            command.env_remove(name);
        }
        let mut child = command
            .envs(variables.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("could not start the binary");
        // Read as it comes, so that a full pipe cannot stall the service.
        let written = Arc::default();
        let stdout = collect(child.stdout.take().expect("stdout is piped"), &written);
        let stderr = collect(child.stderr.take().expect("stderr is piped"), &written);
        Keeper {
            child,
            stdout: Some(stdout),
            stderr: Some(stderr),
            written,
        }
    }

    fn so_far(&self) -> String {
        String::from_utf8_lossy(&self.written.lock().unwrap()).into_owned()
    }

    /// Returns once the process has written `text`. How long it takes to get
    /// there depends on the disk, so no fixed pause will do.
    async fn until_written(&self, text: &str) {
        let deadline = Instant::now() + START_LIMIT;
        while !self.so_far().contains(text) {
            assert!(Instant::now() < deadline, "{text} was not written");
            sleep(Duration::from_millis(20)).await;
        }
    }

    /// Kills the process and returns everything it wrote.
    fn stop(mut self) -> String {
        self.kill();
        self.output()
    }

    /// The status and output of a process that ends by itself.
    async fn exit(mut self) -> (ExitStatus, String) {
        let deadline = Instant::now() + FAILURE_LIMIT;
        loop {
            if let Some(status) = self.child.try_wait().expect("process status") {
                return (status, self.output());
            }
            assert!(Instant::now() < deadline, "the service did not give up");
            sleep(Duration::from_millis(20)).await;
        }
    }

    fn kill(&mut self) {
        // Fails only for a process that has already ended.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// For a process that has ended: its pipes are closed.
    fn output(&mut self) -> String {
        for reader in [self.stdout.take(), self.stderr.take()]
            .into_iter()
            .flatten()
        {
            reader.join().unwrap();
        }
        self.so_far()
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.kill();
    }
}

fn collect(
    mut pipe: impl Read + Send + 'static,
    written: &Arc<Mutex<Vec<u8>>>,
) -> thread::JoinHandle<()> {
    let written = Arc::clone(written);
    thread::spawn(move || {
        let mut bytes = [0; 4096];
        while let Ok(read @ 1..) = pipe.read(&mut bytes) {
            written.lock().unwrap().extend_from_slice(&bytes[..read]);
        }
    })
}

/// A port nothing listens on.
fn free_port() -> u16 {
    std::net::TcpListener::bind("0.0.0.0:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

async fn database() -> Login {
    timeout(DATABASE_LIMIT, common::empty_database())
        .await
        .expect("no test database")
}

/// Every variable the service needs, with its database at `url`.
fn variables<'a>(url: &'a str, port: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("DATABASE_URL", url),
        ("ENTRA_TENANT_ID", "00000000-0000-0000-0000-000000000001"),
        ("ENTRA_AUDIENCE", "api://keeper-test"),
        ("AZDO_ORGANIZATION", "contoso"),
        ("PORT", port),
        ("LOG_LEVEL", "trace"),
    ]
}

/// The status of one request. `None` while nothing is listening.
async fn status(port: u16, method: &str, path: &str, token: Option<&str>) -> Option<u16> {
    let authorization = token.map_or(String::new(), |token| {
        format!("Authorization: Bearer {token}\r\n")
    });
    let request = format!("{method} {path} HTTP/1.0\r\n{authorization}Content-Length: 0\r\n\r\n");
    let exchange = async {
        let mut connection = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
        connection.write_all(request.as_bytes()).await.ok()?;
        let mut response = Vec::new();
        connection.read_to_end(&mut response).await.ok()?;
        let response = String::from_utf8_lossy(&response);
        response.split(' ').nth(1)?.parse().ok()
    };
    timeout(PATIENCE, exchange).await.expect("no answer")
}

/// A service that answers its health check, on an empty database.
async fn healthy() -> (Keeper, u16, Login) {
    let login = database().await;
    let port = free_port();
    let url = login.url();
    let keeper = Keeper::start(&variables(&url, &port.to_string()));
    let started = timeout(START_LIMIT, async {
        while status(port, "GET", "/healthz", None).await != Some(200) {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    if started.is_err() {
        let output = common::scrubbed(keeper.stop(), &login.password);
        panic!("not healthy within {START_LIMIT:?}:\n{output}");
    }
    (keeper, port, login)
}

#[tokio::test]
async fn binary_starts_migrates_and_reports_health() {
    let (keeper, port, login) = healthy().await;
    let locks = format!("/v1/repos/{}/locks", Uuid::from_u128(1));
    assert_eq!(status(port, "GET", &locks, None).await, Some(401));
    assert_eq!(status(port, "GET", "/v1/info", None).await, Some(200));

    let tables = timeout(PATIENCE, async {
        let pool = PgPool::connect(&login.url()).await.ok()?;
        let tables: i64 = sqlx::query_scalar(
            "select count(*) from information_schema.tables \
             where table_name in ('repositories', 'locks', 'audit_events')",
        )
        .fetch_one(&pool)
        .await
        .ok()?;
        pool.close().await;
        Some(tables)
    })
    .await;
    assert_eq!(tables, Ok(Some(3)));

    let output = keeper.stop();
    assert!(output.contains("listening"), "no log was captured");
    assert!(
        !output.contains(&login.password),
        "the password was written"
    );
}

#[tokio::test]
async fn the_output_holds_no_token_repository_or_path() {
    let (keeper, port, _login) = healthy().await;
    let repo = Uuid::from_u128(0xfeed_face_cafe).to_string();
    let locks = format!("/v1/repos/{repo}/locks");
    let query = format!("{locks}?path_prefix=Secret/Hero.uasset");
    let events = format!("/v1/repos/{repo}/events");
    let hidden = format!("/hidden/{repo}");
    for (method, path, expected) in [
        ("GET", &query, 401),
        ("POST", &locks, 401),
        ("GET", &events, 401),
        ("GET", &hidden, 404),
    ] {
        let answered = status(port, method, path, Some("fake-bearer-token")).await;
        assert_eq!(answered, Some(expected), "{method} {path}");
    }

    let output = keeper.stop();
    // The requests did reach the log.
    assert!(
        output.contains("route=\"/v1/repos/{id}/locks\" status=401"),
        "{output}"
    );
    for secret in ["fake-bearer-token", &repo, "Secret", "Hero", "path_prefix"] {
        assert!(!output.contains(secret), "{secret}\n{output}");
    }
}

/// Runs a start-up that must fail, and returns what it wrote: never the
/// database URL nor `password`.
async fn refused(variables: &[(&str, &str)], password: &str) -> String {
    let (status, output) = Keeper::start(variables).exit().await;
    assert!(!status.success(), "{status}");
    assert!(!output.contains(password), "the password was written");
    assert!(!output.contains("postgres://"), "the URL was written");
    output
}

#[tokio::test]
async fn a_missing_variable_stops_the_start() {
    let password = "distinctive-never-printed";
    let url = format!("postgres://keeper:{password}@127.0.0.1:1/keeper");
    let port = free_port().to_string();
    for missing in [
        "DATABASE_URL",
        "ENTRA_TENANT_ID",
        "ENTRA_AUDIENCE",
        "AZDO_ORGANIZATION",
    ] {
        let mut given = variables(&url, &port);
        given.retain(|(name, _)| *name != missing);
        let output = refused(&given, password).await;
        assert!(output.contains(missing), "{output}");
    }
}

#[tokio::test]
async fn a_wrong_password_stops_the_start() {
    let login = database().await;
    // The right password is part of the wrong one: neither may appear.
    let right = login.password.clone();
    let wrong = Login {
        password: format!("{right}wrong"),
        ..login
    };
    let url = wrong.url();
    let port = free_port().to_string();
    let output = refused(&variables(&url, &port), &right).await;
    assert!(
        output.contains("could not connect to the database (database 28P01)"),
        "{output}"
    );
}

/// Stands between the service and its database, and can be cut.
struct Link {
    port: u16,
    accepting: Option<JoinHandle<()>>,
}

impl Link {
    /// Nothing listens until it is mended.
    fn cut() -> Self {
        Self {
            port: free_port(),
            accepting: None,
        }
    }

    async fn mend(&mut self, database: u16) {
        let listener = TcpListener::bind(("127.0.0.1", self.port)).await.unwrap();
        self.accepting = Some(tokio::spawn(async move {
            // Dropped with this task, and every connection with it.
            let mut links = JoinSet::new();
            loop {
                let (mut service, _) = listener.accept().await.unwrap();
                links.spawn(async move {
                    let mut database = TcpStream::connect(("127.0.0.1", database)).await.unwrap();
                    let _ = copy_bidirectional(&mut service, &mut database).await;
                });
            }
        }));
    }

    async fn break_again(&mut self) {
        let accepting = self.accepting.take().unwrap();
        accepting.abort();
        let _ = accepting.await;
    }
}

/// Returns once `path` answers `expected`.
async fn until(port: u16, path: &str, expected: Option<u16>) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let answered = status(port, "GET", path, None).await;
        if answered == expected {
            return;
        }
        assert!(Instant::now() < deadline, "{path} still {answered:?}");
        sleep(Duration::from_millis(50)).await;
    }
}

/// The platform restarts what exits or fails its check, and in the end stops
/// trying. An outage must lead to neither.
#[tokio::test]
async fn an_outage_neither_stops_the_start_nor_the_service() {
    let login = database().await;
    let mut link = Link::cut();
    let through = Login {
        port: link.port,
        database: login.database.clone(),
        user: login.user.clone(),
        password: login.password.clone(),
    };
    let (url, port) = (through.url(), free_port());
    let mut keeper = Keeper::start(&variables(&url, &port.to_string()));
    keeper.until_written("waiting for the database").await;
    // Longer than a try, and than the pause after it.
    sleep(Duration::from_secs(8)).await;
    let ended = keeper.child.try_wait().unwrap();
    assert!(ended.is_none(), "{ended:?}\n{}", keeper.output());
    // Nothing answers before the schema is there, so a new deployment does not
    // take over.
    assert_eq!(status(port, "GET", "/healthz", None).await, None);

    link.mend(login.port).await;
    until(port, "/healthz", Some(200)).await;
    until(port, "/readyz", Some(200)).await;

    link.break_again().await;
    until(port, "/readyz", Some(503)).await;
    assert_eq!(status(port, "GET", "/healthz", None).await, Some(200));
    link.mend(login.port).await;
    until(port, "/readyz", Some(200)).await;

    let output = keeper.stop();
    let output = common::scrubbed(output, &login.password);
    assert!(!output.contains("[redacted]"), "the password was written");
    assert_eq!(
        output.matches("waiting for the database").count(),
        1,
        "{output}"
    );
    assert_eq!(
        output.matches("the database answers").count(),
        1,
        "{output}"
    );
}

#[tokio::test]
async fn a_database_without_a_free_connection_is_waited_for() {
    let login = database().await;
    let pool = PgPool::connect(&login.url()).await.unwrap();
    let allow = async |connections: i32| {
        let sql = format!("alter role {} connection limit {connections}", login.user);
        common::as_administrator(&sql).await;
    };
    allow(0).await;
    let port = free_port();
    let url = login.url();
    let mut keeper = Keeper::start(&variables(&url, &port.to_string()));
    keeper.until_written("waiting for the database").await;
    assert!(keeper.child.try_wait().unwrap().is_none());
    pool.close().await;
    allow(-1).await;
    until(port, "/readyz", Some(200)).await;
    let output = common::scrubbed(keeper.stop(), &login.password);
    let line = "waiting for the database cause=\"database 53300\"";
    assert!(output.contains(line), "{output}");
}

#[tokio::test]
async fn a_failed_migration_stops_the_start() {
    let login = database().await;
    let pool = PgPool::connect(&login.url()).await.unwrap();
    // In the way of the migration that makes it.
    sqlx::query("create table locks ()")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let port = free_port().to_string();
    let output = refused(&variables(&login.url(), &port), &login.password).await;
    assert!(
        output.contains("could not migrate the database (database 42P07)"),
        "{output}"
    );
}

#[tokio::test]
async fn a_database_url_that_is_none_stops_the_start() {
    let password = "distinctive-never-printed";
    let url = format!("postgres://keeper:{password}@127.0.0.1:port/keeper");
    let port = free_port().to_string();
    let output = refused(&variables(&url, &port), password).await;
    assert!(
        output.contains("could not connect to the database (configuration)"),
        "{output}"
    );
}

/// SIGTERM, as the platform sends it. Windows has none.
#[cfg(unix)]
async fn terminated(keeper: Keeper) -> String {
    let id = keeper.child.id().to_string();
    let sent = Command::new("kill").args(["-TERM", &id]).status().unwrap();
    assert!(sent.success());
    let started = Instant::now();
    let (status, output) = keeper.exit().await;
    assert!(status.success(), "{status}\n{output}");
    assert!(started.elapsed() < Duration::from_secs(5), "{output}");
    assert!(output.contains("shutting down"), "{output}");
    output
}

#[cfg(unix)]
#[tokio::test]
async fn sigterm_stops_a_running_service() {
    let (keeper, _port, _login) = healthy().await;
    terminated(keeper).await;
}

#[cfg(unix)]
#[tokio::test]
async fn sigterm_stops_a_start_that_waits_for_the_database() {
    let url = format!("postgres://keeper@127.0.0.1:{}/keeper", free_port());
    let keeper = Keeper::start(&variables(&url, &free_port().to_string()));
    sleep(Duration::from_secs(1)).await;
    let output = terminated(keeper).await;
    assert!(output.contains("waiting for the database"), "{output}");
}
