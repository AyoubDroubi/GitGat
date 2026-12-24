//! The built service, run as a process against a real database.

mod common;

use std::io::Read;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::Duration;

use common::Login;
use sqlx::PgPool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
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
/// Longest the service may take to answer its first health check.
const START_LIMIT: Duration = Duration::from_secs(10);
/// Longest a start-up that cannot succeed may take to give up.
const FAILURE_LIMIT: Duration = Duration::from_secs(20);
/// Only reached when something is broken.
const PATIENCE: Duration = Duration::from_secs(30);
/// The first run downloads Postgres.
const DATABASE_LIMIT: Duration = Duration::from_secs(600);

/// A started binary. Dropping it, as a failed assertion does, kills it.
struct Keeper {
    child: Child,
    stdout: Option<thread::JoinHandle<Vec<u8>>>,
    stderr: Option<thread::JoinHandle<Vec<u8>>>,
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
        let stdout = collect(child.stdout.take().expect("stdout is piped"));
        let stderr = collect(child.stderr.take().expect("stderr is piped"));
        Keeper {
            child,
            stdout: Some(stdout),
            stderr: Some(stderr),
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
        [self.stdout.take(), self.stderr.take()]
            .into_iter()
            .flatten()
            .map(|reader| String::from_utf8_lossy(&reader.join().unwrap()).into_owned())
            .collect()
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.kill();
    }
}

fn collect(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        bytes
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

#[tokio::test]
async fn an_unreachable_database_stops_the_start() {
    let password = "distinctive-never-printed";
    let url = format!(
        "postgres://keeper:{password}@127.0.0.1:{}/keeper",
        free_port()
    );
    let port = free_port().to_string();
    let output = refused(&variables(&url, &port), password).await;
    assert!(
        output.contains("could not connect to the database ("),
        "{output}"
    );
}
