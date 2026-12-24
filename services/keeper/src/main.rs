//! The Barrage Keeper service: configuration, database, then HTTP.

use std::io;
use std::net::Ipv4Addr;
use std::pin::pin;
use std::process::{self, ExitCode};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use barrage_keeper::MIGRATOR;
use barrage_keeper::access::DenyAll;
use barrage_keeper::api::{AppState, Info, router};
use barrage_keeper::auth::{AuthError, EntraVerifier, HttpKeySource};
use barrage_keeper::config::{Config, ConfigError};
use barrage_keeper::error::{database_cause, hide_panic_text, is_outage};
use barrage_keeper::events::EventHub;
use barrage_keeper::health::Health;
use barrage_keeper::limits::CallerLimits;
use barrage_keeper::serve::{Limits, serve};
use barrage_keeper::store::{LockStore, request_pool_options};
use sqlx::migrate::MigrateError;
use sqlx::postgres::PgConnectOptions;
use sqlx::{ConnectOptions, Connection};
use tokio::net::TcpListener;
use tokio::time::{sleep, timeout};
use tracing::Level;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

const MAX_CONNECTIONS: u32 = 10;
/// How often an open event stream has its access checked again.
const ACCESS_RECHECK: Duration = Duration::from_secs(5 * 60);
/// Pause between two health checks of the database.
const HEALTH_PAUSE: Duration = Duration::from_secs(5);
/// Short, so that a dead database is answered with 503 and not a long wait.
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(3);
/// Longest one try to connect may take at start-up.
const CONNECT_LIMIT: Duration = Duration::from_secs(3);
/// Pause after the first try that failed. It doubles up to the longest.
const FIRST_PAUSE: Duration = Duration::from_millis(500);
const LONGEST_PAUSE: Duration = Duration::from_secs(5);
/// Longest a shutdown may take, from the signal to the end of the process.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(10);

/// Why the service stopped. No message holds the database URL.
#[derive(Debug, thiserror::Error)]
enum Failure {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("could not connect to the database ({0})")]
    Database(String),
    #[error("could not migrate the database ({0})")]
    Migration(String),
    #[error(transparent)]
    Keys(#[from] AuthError),
    #[error("could not listen for signals: {0}")]
    Signals(io::Error),
    #[error("could not serve HTTP: {0}")]
    Http(#[from] io::Error),
}

#[tokio::main]
async fn main() -> ExitCode {
    start_logging();
    hide_panic_text();
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            tracing::error!("{failure}");
            ExitCode::FAILURE
        }
    }
}

/// Logs this crate to stdout at `LOG_LEVEL`, by default `info`. Libraries are
/// left out: what they log can describe connections and requests.
fn start_logging() {
    let level = std::env::var("LOG_LEVEL")
        .ok()
        .and_then(|value| value.parse::<Level>().ok())
        .unwrap_or(Level::INFO);
    let ours = Targets::new().with_target("barrage_keeper", LevelFilter::from_level(level));
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(level)
        .finish()
        .with(ours)
        .init();
}

async fn run() -> Result<(), Failure> {
    // First: as process 1 of a container, the service would not be stopped by a
    // signal that nothing listens for.
    let mut signal = pin!(stop_signal().map_err(Failure::Signals)?);
    let config = Config::from_env()?;
    let database: PgConnectOptions = config
        .database_url
        .parse()
        .map_err(|error| Failure::Database(database_cause(&error)))?;
    // Nothing is served before this, so the platform does not let a deployment
    // take over that has not reached its database or has the wrong schema.
    tokio::select! {
        () = &mut signal => {
            exit_after(SHUTDOWN_LIMIT);
            tracing::info!("shutting down before the start was complete");
            return Ok(());
        }
        migrated = migrate(&database) => migrated?,
    }
    // Connects when needed: an outage from here on is no reason to stop.
    let pool = request_pool_options()
        .max_connections(MAX_CONNECTIONS)
        .acquire_timeout(ACQUIRE_TIMEOUT)
        .connect_lazy_with(database.clone());

    let keys = HttpKeySource::new(config.tenant_id)?;
    let info = Info::new(config.tenant_id, config.audience.clone());
    let state = AppState {
        store: LockStore::new(pool, config.organization_id),
        verifier: Arc::new(EntraVerifier::new(
            Arc::new(keys),
            config.tenant_id,
            config.audience,
        )),
        access: Arc::new(DenyAll),
        events: EventHub::new(),
        access_recheck: ACCESS_RECHECK,
        limits: CallerLimits::default(),
        health: Health::watch(database, HEALTH_PAUSE),
        info,
    };

    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, config.port)).await?;
    tracing::info!(port = config.port, "listening");
    let shutdown = shutdown(signal, state.events.clone(), SHUTDOWN_LIMIT);
    serve(listener, router(state), Limits::default(), shutdown).await;
    Ok(())
}

/// Returns once `signal` has come and the shutdown is under way.
async fn shutdown(signal: impl Future<Output = ()>, events: EventHub, limit: Duration) {
    signal.await;
    // Armed first: nothing after this may keep the process alive, not even a log
    // line that nobody reads.
    exit_after(limit);
    // Open event streams would otherwise hold up the shutdown.
    events.close();
    tracing::info!("shutting down");
}

/// Brings the schema up to date, however long the database takes to be there.
/// Exiting instead would use up the restarts the platform allows.
async fn migrate(database: &PgConnectOptions) -> Result<(), Failure> {
    let mut pause = FIRST_PAUSE;
    let mut waiting = false;
    while let Some(cause) = try_to_migrate(database).await? {
        // One line for each outage, however long.
        if !waiting {
            tracing::error!(cause, "waiting for the database");
            waiting = true;
        }
        sleep(pause).await;
        pause = LONGEST_PAUSE.min(pause * 2);
    }
    if waiting {
        tracing::info!("the database answers");
    }
    Ok(())
}

/// One try, on a connection that serves no request. Returns the cause of an
/// outage, and fails for anything that waiting would not mend.
async fn try_to_migrate(database: &PgConnectOptions) -> Result<Option<String>, Failure> {
    let mut connection = match timeout(CONNECT_LIMIT, database.connect()).await {
        Ok(Ok(connection)) => connection,
        Ok(Err(error)) if is_outage(&error) => return Ok(Some(database_cause(&error))),
        Ok(Err(error)) => return Err(Failure::Database(database_cause(&error))),
        Err(_) => return Ok(Some("timeout".into())),
    };
    // Not timed: a migration may take long.
    if let Err(error) = MIGRATOR.run(&mut connection).await {
        let (MigrateError::Execute(cause) | MigrateError::ExecuteMigration(cause, _)) = &error
        else {
            let cause = "the migrations do not match the database";
            return Err(Failure::Migration(cause.into()));
        };
        return if is_outage(cause) {
            Ok(Some(database_cause(cause)))
        } else {
            Err(Failure::Migration(database_cause(cause)))
        };
    }
    // Only a courtesy to the database.
    let _ = timeout(CONNECT_LIMIT, connection.close()).await;
    Ok(None)
}

/// Ends the process `limit` from now, whatever still runs then: a connection
/// that stays open, or a blocking task, which dropping the runtime would wait
/// for. It waits on a thread of its own, which no stuck runtime can delay, and
/// logs nothing: writing to a full pipe would block it.
fn exit_after(limit: Duration) {
    thread::spawn(move || {
        thread::sleep(limit);
        process::exit(0);
    });
}

/// Ctrl+C, or SIGTERM where there is one. Listens from this call on, not from the
/// first wait.
#[cfg(unix)]
fn stop_signal() -> io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
        }
    })
}

#[cfg(windows)]
fn stop_signal() -> io::Result<impl Future<Output = ()>> {
    let mut interrupt = tokio::signal::windows::ctrl_c()?;
    Ok(async move {
        interrupt.recv().await;
    })
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};
    use std::time::Instant;

    use tokio::sync::broadcast::error::TryRecvError;

    use super::*;

    /// Set for the helper process only: [`exit_after`] would end a test run.
    const HELPER: &str = "KEEPER_TEST_STUCK_PROCESS";

    /// Run by `the_shutdown_limit_ends_a_process_that_will_not_stop`, in a
    /// process of its own.
    #[test]
    #[ignore = "helper process that does not stop by itself"]
    fn stuck_process() {
        if std::env::var_os(HELPER).is_none() {
            return;
        }
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            // Dropping the runtime waits for this.
            tokio::task::spawn_blocking(|| thread::sleep(Duration::from_secs(60)));
            exit_after(Duration::from_secs(1));
        });
    }

    #[tokio::test]
    async fn shutdown_ends_the_event_streams() {
        let events = EventHub::new();
        let mut open = events.subscribe();
        // The service has more of them, and only the last to go would end the
        // streams by itself.
        let _in_use = events.clone();
        // Longer than this process lives.
        shutdown(async {}, events, Duration::from_secs(3600)).await;
        assert!(matches!(open.try_recv(), Err(TryRecvError::Closed)));
    }

    #[test]
    fn the_shutdown_limit_ends_a_process_that_will_not_stop() {
        let started = Instant::now();
        let mut helper = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::stuck_process", "--ignored"])
            .env(HELPER, "1")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let status = loop {
            if let Some(status) = helper.try_wait().unwrap() {
                break status;
            }
            if started.elapsed() > Duration::from_secs(20) {
                helper.kill().unwrap();
                helper.wait().unwrap();
                panic!("the process outlived its limit");
            }
            thread::sleep(Duration::from_millis(20));
        };
        assert!(status.success(), "{status}");
        // Not before the limit: what is running gets that long to finish.
        assert!(started.elapsed() >= Duration::from_secs(1));
    }
}
