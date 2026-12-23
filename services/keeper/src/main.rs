//! The Barrage Keeper service: configuration, database, then HTTP.

use std::future::pending;
use std::io;
use std::net::Ipv4Addr;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use barrage_keeper::MIGRATOR;
use barrage_keeper::access::DenyAll;
use barrage_keeper::api::{AppState, router};
use barrage_keeper::auth::{AuthError, EntraVerifier, HttpKeySource};
use barrage_keeper::config::{Config, ConfigError};
use barrage_keeper::error::{database_cause, hide_panic_text};
use barrage_keeper::events::EventHub;
use barrage_keeper::store::LockStore;
use sqlx::migrate::MigrateError;
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tracing::Level;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

const MAX_CONNECTIONS: u32 = 10;
/// How often an open event stream has its access checked again.
const ACCESS_RECHECK: Duration = Duration::from_secs(5 * 60);
/// Short, so that a dead database is answered with 503 and not a long wait.
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(3);
/// Longest the requests in flight may hold up a shutdown.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(10);

/// Why the service stopped. No message holds the database URL.
#[derive(Debug, thiserror::Error)]
enum Failure {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("could not connect to the database ({0})")]
    Database(&'static str),
    #[error("could not migrate the database ({0})")]
    Migration(&'static str),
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
    let pool = PgPoolOptions::new()
        .max_connections(MAX_CONNECTIONS)
        .acquire_timeout(ACQUIRE_TIMEOUT)
        .connect(&config.database_url)
        .await
        .map_err(|error| Failure::Database(database_cause(&error)))?;
    MIGRATOR.run(&pool).await.map_err(|error| {
        Failure::Migration(match &error {
            MigrateError::Execute(cause) | MigrateError::ExecuteMigration(cause, _) => {
                database_cause(cause)
            }
            _ => "the migrations do not match the database",
        })
    })?;

    let keys = HttpKeySource::new(config.tenant_id)?;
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
    };

    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, config.port)).await?;
    tracing::info!(port = config.port, "listening");
    let (stopping, stopped) = oneshot::channel();
    let events = state.events.clone();
    let server = axum::serve(listener, router(state)).with_graceful_shutdown(async move {
        shutdown_signal().await;
        tracing::info!("shutting down");
        // Open event streams would otherwise hold up the shutdown.
        events.close();
        let _ = stopping.send(());
    });
    tokio::select! {
        served = server => served?,
        () = async {
            let _ = stopped.await;
            tokio::time::sleep(SHUTDOWN_LIMIT).await;
        } => tracing::warn!("requests were still running at the shutdown limit"),
    }
    Ok(())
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
