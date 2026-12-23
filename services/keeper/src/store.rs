//! All of the service's SQL.
//!
//! Who holds a lock is decided by the `locks` unique constraint in Postgres,
//! never by anything in process memory.

use std::collections::HashSet;

use barrage_core::path::RepoPath;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

/// Transactions repeated when a lock is released while it is being read.
const MAX_RETRIES: u32 = 3;

/// The person asking for a lock.
pub struct Actor {
    /// The token's `oid`: this is the identity, `name` is only shown.
    pub oid: Uuid,
    pub name: String,
}

/// A held lock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct LockRow {
    /// As first spelled when the lock was taken.
    pub path: String,
    pub owner_oid: Uuid,
    pub owner_name: String,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the repository is not enrolled")]
    UnknownRepository,
    /// Other people's locks on the requested paths.
    #[error("some paths are locked by someone else")]
    Conflict(Vec<LockRow>),
    #[error("some locks belong to someone else")]
    NotOwner(Vec<LockRow>),
    /// The cause stays out of the message: it can describe the connection.
    #[error("the lock database is unavailable")]
    Unavailable(#[from] sqlx::Error),
}

/// The locks of one organization.
#[derive(Clone)]
pub struct LockStore {
    pool: PgPool,
    organization_id: String,
}

impl LockStore {
    pub fn new(pool: PgPool, organization_id: String) -> Self {
        Self {
            pool,
            organization_id,
        }
    }

    /// Registers a repository, or updates its name. One that another
    /// organization holds is left alone and reported as unknown.
    pub async fn enroll(&self, repo: Uuid, name: &str) -> Result<(), StoreError> {
        let changed = sqlx::query(
            "insert into repositories (id, organization_id, name) values ($1, $2, $3) \
             on conflict (id) do update set name = excluded.name \
             where repositories.organization_id = excluded.organization_id",
        )
        .bind(repo)
        .bind(&self.organization_id)
        .bind(name)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if changed == 0 {
            return Err(StoreError::UnknownRepository);
        }
        Ok(())
    }

    /// Locks every path, or none of them. Paths the actor already holds keep
    /// their original row. Spellings that differ only in case are one path.
    pub async fn lock(
        &self,
        repo: Uuid,
        actor: &Actor,
        paths: &[RepoPath],
        note: Option<&str>,
    ) -> Result<Vec<LockRow>, StoreError> {
        let mut seen = HashSet::new();
        let mut wanted: Vec<&RepoPath> = paths.iter().filter(|p| seen.insert(p.key())).collect();
        // Every transaction must insert in the same order: two batches that
        // overlap in opposite orders would otherwise deadlock.
        wanted.sort_unstable();

        for _ in 0..=MAX_RETRIES {
            if let Some(rows) = self.try_lock(repo, actor, &wanted, note).await? {
                return Ok(rows);
            }
        }
        Err(StoreError::Unavailable(sqlx::Error::Protocol(
            "a requested lock was released during every attempt".into(),
        )))
    }

    /// One transaction. `None` means a lock in the way was released before it
    /// could be read, so nothing was taken and the caller should try again.
    async fn try_lock(
        &self,
        repo: Uuid,
        actor: &Actor,
        wanted: &[&RepoPath],
        note: Option<&str>,
    ) -> Result<Option<Vec<LockRow>>, StoreError> {
        let paths: Vec<&str> = wanted.iter().map(|p| p.as_str()).collect();
        let keys: Vec<&str> = wanted.iter().map(|p| p.key()).collect();
        // Dropping the transaction on any early return rolls it back.
        let mut tx = self.pool.begin().await?;
        self.require_repository(&mut tx, repo).await?;

        // Waits for any transaction that is inserting one of the same keys.
        let inserted: Vec<String> = sqlx::query_scalar(
            "insert into locks \
             (id, organization_id, repository_id, path, path_key, owner_oid, owner_name, note) \
             select gen_random_uuid(), $1, $2, t.path, t.path_key, $3, $4, $5 \
             from unnest($6::text[], $7::text[]) as t(path, path_key) \
             on conflict (repository_id, path_key) do nothing \
             returning path_key",
        )
        .bind(&self.organization_id)
        .bind(repo)
        .bind(actor.oid)
        .bind(&actor.name)
        .bind(note)
        .bind(&paths)
        .bind(&keys)
        .fetch_all(&mut *tx)
        .await?;

        // Read committed: this sees what the transactions waited for left behind.
        let rows: Vec<LockRow> = sqlx::query_as(
            "select path, owner_oid, owner_name, note, created_at from locks \
             where organization_id = $1 and repository_id = $2 and path_key = any($3) \
             order by path_key",
        )
        .bind(&self.organization_id)
        .bind(repo)
        .bind(&keys)
        .fetch_all(&mut *tx)
        .await?;

        let others: Vec<LockRow> = rows
            .iter()
            .filter(|row| row.owner_oid != actor.oid)
            .cloned()
            .collect();
        if !others.is_empty() {
            return Err(StoreError::Conflict(others));
        }
        if rows.len() < keys.len() {
            return Ok(None);
        }

        sqlx::query(
            "insert into audit_events \
             (organization_id, repository_id, kind, path, path_key, actor_oid, actor_name) \
             select organization_id, repository_id, 'lock', path, path_key, $3, $4 from locks \
             where organization_id = $1 and repository_id = $2 and path_key = any($5) \
             order by path_key",
        )
        .bind(&self.organization_id)
        .bind(repo)
        .bind(actor.oid)
        .bind(&actor.name)
        .bind(&inserted)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Some(rows))
    }

    async fn require_repository(
        &self,
        connection: &mut PgConnection,
        repo: Uuid,
    ) -> Result<(), StoreError> {
        let found: bool = sqlx::query_scalar(
            "select exists(select 1 from repositories where id = $1 and organization_id = $2)",
        )
        .bind(repo)
        .bind(&self.organization_id)
        .fetch_one(connection)
        .await?;
        if !found {
            return Err(StoreError::UnknownRepository);
        }
        Ok(())
    }
}
