//! One embedded Postgres per test binary, one fresh database per test.
//!
//! The server lives in a static, and Rust never drops statics, so each binary
//! starts a watchdog: this same test executable, running only
//! `postgres_watchdog`, outside the tests' console and process group so that
//! Ctrl+C does not reach it. Its stdin is a pipe held by the tests. The pipe
//! closes when the test process ends, however it ends, and the watchdog then
//! stops the server and deletes its data.
//!
//! Under `cargo test` on Windows, Ctrl+C also ends cargo, whose job object kills
//! every descendant: no server survives, but the run directory stays in target/.

use std::fmt::Display;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use barrage_keeper::MIGRATOR;
use barrage_keeper::health::Health;
use postgresql_embedded::{PostgreSQL, Settings, VersionReq};
use sqlx::{AssertSqlSafe, PgPool};
use tokio::sync::OnceCell;

const POSTGRES_VERSION: &str = "=17.12.0";
const RUN_DIR_VAR: &str = "KEEPER_TEST_PG_RUN_DIR";
const BIN_DIR_VAR: &str = "KEEPER_TEST_PG_BIN_DIR";
/// File the watchdog creates in the run directory once it is watching.
const READY_FILE: &str = "watchdog-ready";
/// Sent to the watchdog before the server is started.
const STARTING: &[u8] = b"starting";

/// Stand-ins for Entra and Azure DevOps. Not every test binary needs them.
#[allow(dead_code)]
pub mod fakes {
    use std::sync::{Mutex, PoisonError};

    use async_trait::async_trait;
    use barrage_keeper::access::{Access, AccessError, RepoAccess};
    use barrage_keeper::auth::{AuthError, Identity, TokenVerifier};
    use chrono::{Duration, Utc};
    use uuid::Uuid;

    /// Enrolled by the tests.
    pub const REPO: Uuid = Uuid::from_u128(1);
    /// The fakes grant access to it, but it is never enrolled.
    pub const UNENROLLED: Uuid = Uuid::from_u128(2);

    pub const SARA: Uuid = Uuid::from_u128(0x5a);
    pub const OMAR: Uuid = Uuid::from_u128(0x0a);
    pub const ADMIN: Uuid = Uuid::from_u128(0xad);
    /// Signed in, with access to nothing.
    const STRANGER: Uuid = Uuid::from_u128(0x57);
    /// Signed in, but their access cannot be checked.
    const LOST: Uuid = Uuid::from_u128(0x10);

    /// A token is the person's name. `brief` is Sara's about to expire and
    /// `stale` is Sara's already expired but within the leeway. `outage` cannot
    /// be checked and `hang` never gets an answer.
    pub struct FakeVerifier;

    #[async_trait]
    impl TokenVerifier for FakeVerifier {
        async fn verify(&self, bearer: &str) -> Result<Identity, AuthError> {
            let mut lifetime = Duration::hours(1);
            let (oid, name) = match bearer {
                "sara" => (SARA, "Sara"),
                "brief" => {
                    lifetime = Duration::seconds(1);
                    (SARA, "Sara")
                }
                "stale" => {
                    lifetime = Duration::seconds(-30);
                    (SARA, "Sara")
                }
                "omar" => (OMAR, "Omar"),
                "admin" => (ADMIN, "Admin"),
                "stranger" => (STRANGER, "Stranger"),
                "lost" => (LOST, "Lost"),
                "outage" => return Err(AuthError::KeysUnavailable),
                "hang" => std::future::pending().await,
                _ => return Err(AuthError::Invalid),
            };
            Ok(Identity {
                oid,
                name: name.into(),
                expires_at: Utc::now() + lifetime,
            })
        }
    }

    /// Sara and Omar may read, Admin is an administrator.
    pub struct FakeAccess;

    #[async_trait]
    impl RepoAccess for FakeAccess {
        async fn access(
            &self,
            caller: &Identity,
            _bearer: &str,
            repo: Uuid,
        ) -> Result<Access, AccessError> {
            if caller.oid == LOST {
                return Err(AccessError);
            }
            Ok(match caller.oid {
                _ if repo != REPO && repo != UNENROLLED => Access::None,
                SARA | OMAR => Access::Read,
                ADMIN => Access::Admin,
                _ => Access::None,
            })
        }
    }

    /// What [`SwitchAccess`] answers from now on.
    #[derive(Clone, Copy, Default)]
    pub enum Answer {
        /// As [`FakeAccess`] does.
        #[default]
        Usual,
        Lost,
        Fail,
        Hang,
        Panic,
    }

    /// [`FakeAccess`] that can change its answer, and keeps every token it saw.
    #[derive(Default)]
    pub struct SwitchAccess {
        answer: Mutex<Answer>,
        seen: Mutex<Vec<String>>,
    }

    impl SwitchAccess {
        pub fn switch(&self, answer: Answer) {
            *self.answer.lock().unwrap_or_else(PoisonError::into_inner) = answer;
        }

        /// The `bearer` of every check so far.
        pub fn seen(&self) -> Vec<String> {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }
    }

    #[async_trait]
    impl RepoAccess for SwitchAccess {
        async fn access(
            &self,
            caller: &Identity,
            bearer: &str,
            repo: Uuid,
        ) -> Result<Access, AccessError> {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(bearer.to_owned());
            let answer = *self.answer.lock().unwrap_or_else(PoisonError::into_inner);
            match answer {
                Answer::Usual => FakeAccess.access(caller, bearer, repo).await,
                Answer::Lost => Ok(Access::None),
                Answer::Fail => Err(AccessError),
                Answer::Hang => std::future::pending().await,
                Answer::Panic => panic!("secret-panic-text"),
            }
        }
    }
}

struct Server {
    postgres: PostgreSQL,
    /// Kept so that the pipe to the watchdog stays open while tests run.
    _watchdog: Child,
}

static SERVER: OnceCell<Server> = OnceCell::const_new();
static NEXT_DATABASE: AtomicUsize = AtomicUsize::new(0);

/// A new, empty database with a login of its own, for the real binary.
#[allow(dead_code)]
pub struct Login {
    pub port: u16,
    pub database: String,
    pub user: String,
    /// Made up for this run, and unlike anything a log could say by chance.
    pub password: String,
}

#[allow(dead_code)]
impl Login {
    pub fn url(&self) -> String {
        format!(
            "postgres://{}:{}@127.0.0.1:{}/{}",
            self.user, self.password, self.port, self.database
        )
    }
}

#[allow(dead_code)]
pub async fn empty_database() -> Login {
    let server = SERVER.get_or_init(start).await;
    let number = NEXT_DATABASE.fetch_add(1, Ordering::Relaxed);
    let mut random = [0; 16];
    getrandom::fill(&mut random).expect("no randomness");
    let settings = server.postgres.settings();
    let login = Login {
        port: settings.port,
        database: format!("empty_{number}"),
        user: format!("keeper_{number}"),
        password: format!("distinctive{:032x}", u128::from_ne_bytes(random)),
    };
    let fail = |error: sqlx::Error| -> ! {
        let error = scrubbed(error, &settings.password);
        panic!(
            "could not make an empty database: {}",
            scrubbed(error, &login.password)
        )
    };
    let admin = match PgPool::connect(&settings.url("postgres")).await {
        Ok(admin) => admin,
        Err(error) => fail(error),
    };
    // The names and the password are made here: nothing needs quoting.
    for statement in [
        format!(
            "create role {} login password '{}'",
            login.user, login.password
        ),
        format!("create database {} owner {}", login.database, login.user),
    ] {
        if let Err(error) = sqlx::query(AssertSqlSafe(statement)).execute(&admin).await {
            fail(error);
        }
    }
    admin.close().await;
    login
}

/// Runs one statement as the server's administrator.
#[allow(dead_code)]
pub async fn as_administrator(sql: &str) {
    let settings = SERVER.get_or_init(start).await.postgres.settings();
    let done = async {
        let admin = PgPool::connect(&settings.url("postgres")).await?;
        sqlx::query(AssertSqlSafe(sql)).execute(&admin).await?;
        admin.close().await;
        Ok::<_, sqlx::Error>(())
    };
    if let Err(error) = done.await {
        panic!("{sql}: {}", scrubbed(error, &settings.password));
    }
}

/// Returns a pool on a new, migrated database.
#[allow(dead_code)]
pub async fn pool() -> PgPool {
    let server = SERVER.get_or_init(start).await;
    let name = format!("test_{}", NEXT_DATABASE.fetch_add(1, Ordering::Relaxed));
    let settings = server.postgres.settings();
    // Error texts can carry the connection URL, which holds the server password.
    let fail = |what: &str, error: &dyn Display| -> ! {
        panic!("{what}: {}", scrubbed(error, &settings.password))
    };
    if let Err(error) = server.postgres.create_database(&name).await {
        fail("could not create the test database", &error);
    }
    let pool = match PgPool::connect(&settings.url(&name)).await {
        Ok(pool) => pool,
        Err(error) => fail("could not connect to the test database", &error),
    };
    if let Err(error) = MIGRATOR.run(&pool).await {
        fail("migrations failed", &error);
    }
    pool
}

/// A health check of the database behind `pool`, on a connection of its own.
#[allow(dead_code)]
pub fn health(pool: &PgPool) -> Health {
    Health::watch(
        (*pool.connect_options()).clone(),
        Duration::from_millis(100),
    )
}

#[allow(dead_code)]
pub fn scrubbed(error: impl Display, password: &str) -> String {
    error.to_string().replace(password, "[redacted]")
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
    // initdb takes seconds, but was seen to need minutes on a busy hard disk.
    settings.timeout = Some(Duration::from_secs(900));
    // The data is deleted afterwards: nothing has to survive a power cut.
    settings.configuration.insert("fsync".into(), "off".into());

    let mut postgres = PostgreSQL::new(settings);
    // Started first, so that a run killed during setup is cleaned up too.
    let mut watchdog = spawn_watchdog(&run_dir, &postgres.settings().binary_dir());
    // Downloads Postgres if the cache does not hold it, and creates the cluster.
    if let Err(error) = postgres.setup().await {
        let error = scrubbed(error, &postgres.settings().password);
        panic!("embedded Postgres setup failed: {error}");
    }
    watchdog
        .stdin
        .as_mut()
        .expect("watchdog stdin is piped")
        .write_all(STARTING)
        .expect("could not reach the watchdog");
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

/// Returns once the watchdog is watching.
fn spawn_watchdog(run_dir: &Path, bin_dir: &Path) -> Child {
    let mut command = Command::new(std::env::current_exe().expect("test executable"));
    command
        .args(["--exact", "common::postgres_watchdog", "--ignored"])
        .env(RUN_DIR_VAR, run_dir)
        .env(BIN_DIR_VAR, bin_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detach(&mut command);
    let mut watchdog = command.spawn().expect("could not start the watchdog");

    let deadline = Instant::now() + Duration::from_secs(30);
    while !run_dir.join(READY_FILE).exists() {
        // A wrong test path runs no test and exits successfully.
        let exited = watchdog.try_wait().expect("watchdog status");
        if exited.is_some() || Instant::now() >= deadline {
            // No watchdog will delete it.
            let _ = fs::remove_dir(run_dir);
            panic!(
                "the Postgres watchdog did not start ({exited:?}): \
                 is it still the test `common::postgres_watchdog`?"
            );
        }
        thread::sleep(Duration::from_millis(10));
    }
    watchdog
}

/// Keeps a Ctrl+C aimed at the tests away from the watchdog.
#[cfg(windows)]
fn detach(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(unix)]
fn detach(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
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
    fs::write(run_dir.join(READY_FILE), "").expect("could not report ready");
    // Blocks until the test process ends.
    let mut said = Vec::new();
    let _ = io::stdin().read_to_end(&mut said);
    let pg_ctl = bin_dir.join("pg_ctl");
    clean_up(&pg_ctl, &run_dir, said == STARTING, 60);
}

/// Stops the server and deletes its run directory. The directory stays if a
/// started server cannot be confirmed stopped.
pub fn clean_up(pg_ctl: &Path, run_dir: &Path, may_be_running: bool, attempts: u32) {
    let pg_ctl = |args: &[&str]| {
        Command::new(pg_ctl)
            .args(args)
            .arg("--pgdata")
            .arg(run_dir.join("data"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    };
    let pause = || thread::sleep(Duration::from_millis(500));
    if may_be_running {
        // Retried: if the tests were killed while the server was starting, the
        // first stop can come too early.
        let stopped = (0..attempts).any(|_| {
            let stopped =
                pg_ctl(&["stop", "--mode=fast", "--wait"]).is_ok_and(|status| status.success());
            if !stopped {
                pause();
            }
            stopped
        });
        // `status` exits with 3 when no server runs, for one that failed to start.
        if !stopped && pg_ctl(&["status"]).ok().and_then(|status| status.code()) != Some(3) {
            return;
        }
    }
    // Retried: a process that is just exiting can still hold a file.
    for _ in 0..attempts {
        if fs::remove_dir_all(run_dir).is_ok() {
            break;
        }
        pause();
    }
}
