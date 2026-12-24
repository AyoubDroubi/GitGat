//! The Barrage Keeper service: configuration, database, then HTTP.

use std::future::pending;
use std::io;
use std::net::Ipv4Addr;
use std::process::{self, ExitCode};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use barrage_keeper::MIGRATOR;
use barrage_keeper::access::DenyAll;
use barrage_keeper::api::{AppState, Info, router};
use barrage_keeper::auth::{AuthError, EntraVerifier, HttpKeySource};
use barrage_keeper::config::{Config, ConfigError};
use barrage_keeper::error::{database_cause, hide_panic_text};
use barrage_keeper::events::EventHub;
use barrage_keeper::health::Health;
use barrage_keeper::limits::CallerLimits;
use barrage_keeper::serve::{Limits, serve};
use barrage_keeper::store::{LockStore, request_pool_options};
use sqlx::migrate::MigrateError;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use tokio::net::TcpListener;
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
    let config = Config::from_env()?;
    migrate(&config.database_url).await?;
    let database: PgConnectOptions = config
        .database_url
        .parse()
        .map_err(|error| Failure::Database(database_cause(&error)))?;
    let pool = request_pool_options()
        .max_connections(MAX_CONNECTIONS)
        .acquire_timeout(ACQUIRE_TIMEOUT)
        .connect_with(database.clone())
        .await
        .map_err(|error| Failure::Database(database_cause(&error)))?;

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
    let events = state.events.clone();
    let shutdown = async move {
        shutdown_signal().await;
        // Armed first: nothing after this may keep the process alive, not even
        // a log line that nobody reads.
        exit_after(SHUTDOWN_LIMIT);
        // Open event streams would otherwise hold up the shutdown.
        events.close();
        tracing::info!("shutting down");
    };
    serve(listener, router(state), Limits::default(), shutdown).await;
    Ok(())
}

/// Brings the schema up to date, on a connection that serves no request.
async fn migrate(database_url: &str) -> Result<(), Failure> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(ACQUIRE_TIMEOUT)
        .connect(database_url)
        .await
        .map_err(|error| Failure::Database(database_cause(&error)))?;
    MIGRATOR.run(&pool).await.map_err(|error| {
        Failure::Migration(match &error {
            MigrateError::Execute(cause) | MigrateError::ExecuteMigration(cause, _) => {
                database_cause(cause)
            }
            _ => "the migrations do not match the database".into(),
        })
    })?;
    pool.close().await;
    Ok(())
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

/// Ctrl+C, or SIGTERM where there is one.
async fn shutdown_signal() {
    let interrupt = async {
        if tokio::signal::ctrl_c().await.is_err() {
            pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut signals) => {
                signals.recv().await;
            }
            Err(_) => pending().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = pending::<()>();
    tokio::select! {
        () = interrupt => {}
        () = terminate => {}
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};
    use std::time::Instant;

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
