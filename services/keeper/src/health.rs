//! Whether the database answers, asked on a connection of its own.
//!
//! One task asks at a fixed pace, and a health check only reads its last
//! result. A service whose request connections are all busy is then not reported
//! dead, and nobody can reach the database by calling the health check.

use std::time::Duration;

use sqlx::postgres::PgConnectOptions;
use sqlx::{ConnectOptions, PgConnection};
use tokio::sync::watch;
use tokio::time::{sleep, timeout};

use crate::error::database_cause;

/// Longest one check may take, connecting included.
const CHECK_LIMIT: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct Health {
    /// `None` until the first check is done.
    answers: watch::Receiver<Option<bool>>,
}

impl Health {
    /// Checks `database` now and then `pause` after each check, until every
    /// clone is dropped. Needs a Tokio runtime.
    pub fn watch(database: PgConnectOptions, pause: Duration) -> Self {
        let (sender, answers) = watch::channel(None);
        // Told apart from the others in the list of connections.
        let database = database.application_name("barrage-keeper-health");
        tokio::spawn(keep_checking(database, pause, sender));
        Self { answers }
    }

    /// The result of the last check. Waits only for the very first one.
    pub(crate) async fn is_good(&self) -> bool {
        let mut answers = self.answers.clone();
        let good = matches!(
            answers.wait_for(Option::is_some).await.as_deref(),
            Ok(Some(true))
        );
        // Without its task, a result would stay as it is for ever.
        good && self.answers.has_changed().is_ok()
    }
}

async fn keep_checking(
    database: PgConnectOptions,
    pause: Duration,
    answers: watch::Sender<Option<bool>>,
) {
    let mut connection = None;
    loop {
        let failure = match timeout(CHECK_LIMIT, check(&database, &mut connection)).await {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(database_cause(&error)),
            Err(_) => Some("timeout".into()),
        };
        if failure.is_some() {
            // It may have been left in the middle of an exchange.
            connection = None;
        }
        let before = answers.send_replace(Some(failure.is_none()));
        // Only changes are logged: an outage is one line, however long.
        match failure {
            Some(cause) if before != Some(false) => {
                tracing::error!(cause, "the health check failed");
            }
            None if before == Some(false) => tracing::info!("the health check passes again"),
            _ => {}
        }
        tokio::select! {
            () = sleep(pause) => {}
            () = answers.closed() => return,
        }
    }
}

/// Asks on the connection held. If that is broken, as after a restart of the
/// database, a new one decides.
async fn check(
    database: &PgConnectOptions,
    connection: &mut Option<PgConnection>,
) -> Result<(), sqlx::Error> {
    if let Some(held) = connection
        && ask(held).await.is_ok()
    {
        return Ok(());
    }
    let fresh = connection.insert(database.connect().await?);
    ask(fresh).await
}

async fn ask(connection: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query("select 1").execute(connection).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_good_result_does_not_outlive_its_task() {
        let (task, answers) = watch::channel(Some(true));
        let health = Health { answers };
        assert!(health.is_good().await);
        drop(task);
        assert!(!health.is_good().await);
    }
}
