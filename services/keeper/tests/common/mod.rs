//! One embedded Postgres per test binary, one fresh database per test.
//!
//! The server lives in a static, and Rust never drops statics, so each binary
//! starts a watchdog: this same test executable, running only
//! `postgres_watchdog`. Its stdin is a pipe held by the tests. The pipe closes
//! when the test process ends, however it ends, and the watchdog then stops the
//! server and deletes its data.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use barrage_keeper::MIGRATOR;
use postgresql_embedded::{PostgreSQL, Settings, VersionReq};
use sqlx::PgPool;
use tokio::sync::OnceCell;

const POSTGRES_VERSION: &str = "=17.12.0";
const RUN_DIR_VAR: &str = "KEEPER_TEST_PG_RUN_DIR";
const BIN_DIR_VAR: &str = "KEEPER_TEST_PG_BIN_DIR";

struct Server {
    postgres: PostgreSQL,
    /// Kept so that the pipe to the watchdog stays open while tests run.
    _watchdog: Child,
}

static SERVER: OnceCell<Server> = OnceCell::const_new();
static NEXT_DATABASE: AtomicUsize = AtomicUsize::new(0);

/// Returns a pool on a new, migrated database.
pub async fn pool() -> PgPool {
    let server = SERVER.get_or_init(start).await;
    let name = format!("test_{}", NEXT_DATABASE.fetch_add(1, Ordering::Relaxed));
    // Errors are reported without their text: it can carry the connection URL,
    // which holds the server password.
    assert!(
        server.postgres.create_database(&name).await.is_ok(),
        "could not create the test database"
    );
    let url = server.postgres.settings().url(&name);
    let Ok(pool) = PgPool::connect(&url).await else {
        panic!("could not connect to the test database");
    };
    MIGRATOR.run(&pool).await.expect("migrations failed");
    pool
}

async fn start() -> Server {
    // Under target/, so the download is reused between runs and stays out of git.
    let cache = Path::new(env!("CARGO_TARGET_TMPDIR")).join("postgres");
    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock before 1970")
        .as_nanos();
    let run_dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("postgres-run-{}-{started}", process::id()));
    fs::create_dir_all(&run_dir).expect("could not create the run directory");

    let mut settings = Settings::default();
    // `Settings::default` creates two empty temporary directories; we use ours.
    let _ = fs::remove_dir(&settings.data_dir);
    if let Some(parent) = settings.password_file.parent() {
        let _ = fs::remove_dir(parent);
    }
    settings.version = VersionReq::parse(POSTGRES_VERSION).expect("version");
    settings.installation_dir = cache;
    settings.data_dir = run_dir.join("data");
    settings.password_file = run_dir.join("pgpass");
    settings.host = "127.0.0.1".into();
    // The watchdog owns the data directory.
    settings.temporary = false;
    // initdb can take longer than the 5 second default.
    settings.timeout = Some(Duration::from_secs(120));

    let mut postgres = PostgreSQL::new(settings);
    // Started first, so that a run killed during setup is cleaned up too.
    let watchdog = spawn_watchdog(&run_dir, &postgres.settings().binary_dir());
    // Downloads Postgres if the cache does not hold it, and creates the cluster.
    if let Err(error) = postgres.setup().await {
        panic!("embedded Postgres setup failed: {error}");
    }
    if postgres.start().await.is_err() {
        // Read now: the watchdog deletes the log when this panic drops its pipe.
        let log = fs::read_to_string(run_dir.join("data/start.log")).unwrap_or_default();
        panic!("embedded Postgres did not start:\n{log}");
    }
    Server {
        postgres,
        _watchdog: watchdog,
    }
}

fn spawn_watchdog(run_dir: &Path, bin_dir: &Path) -> Child {
    let mut command = Command::new(std::env::current_exe().expect("test executable"));
    command
        .args(["--exact", "common::postgres_watchdog", "--ignored"])
        .env(RUN_DIR_VAR, run_dir)
        .env(BIN_DIR_VAR, bin_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.spawn().expect("could not start the watchdog")
}

#[test]
#[ignore = "helper process that stops the embedded Postgres"]
fn postgres_watchdog() {
    let (Some(run_dir), Some(bin_dir)) = (
        std::env::var_os(RUN_DIR_VAR).map(PathBuf::from),
        std::env::var_os(BIN_DIR_VAR).map(PathBuf::from),
    ) else {
        return;
    };
    // Blocks until the test process ends.
    let _ = io::stdin().read_to_end(&mut Vec::new());
    // Retried: if the tests were killed while the server was starting, the first
    // stop can come too early, and the running server keeps the directory busy.
    for _ in 0..60 {
        let _ = Command::new(bin_dir.join("pg_ctl"))
            .args(["stop", "--mode=fast", "--wait", "--pgdata"])
            .arg(run_dir.join("data"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if fs::remove_dir_all(&run_dir).is_ok() {
            break;
        }
        thread::sleep(Duration::from_millis(500));
    }
}
