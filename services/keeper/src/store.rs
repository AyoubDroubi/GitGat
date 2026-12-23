//! All of the service's SQL.
//!
//! Who holds a lock is decided by the `locks` unique constraint in Postgres,
//! never by anything in process memory.

use std::collections::HashSet;

use barrage_core::path::RepoPath;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

/// Transactions repeated when a lock is released while it is being read.
const MAX_RETRIES: u32 = 3;

/// Locking and releasing rely on each statement seeing what was committed
/// before it, so a stricter server default must not apply.
const BEGIN: &str = "begin isolation level read committed";

/// Pool options for the connections that serve requests. The database ends a
/// statement of theirs after 8 seconds: a change runs on when its request is
/// gone, and a stuck one must not keep its connection. Migrations may take
/// longer, so they are not run on these.
pub fn request_pool_options() -> PgPoolOptions {
    PgPoolOptions::new().after_connect(|connection, _| {
        Box::pin(async move {
            sqlx::query("set statement_timeout = '8s'")
                .execute(connection)
                .await?;
            Ok(())
        })
    })
}

/// The person asking for a lock.
pub struct Actor {
    /// The token's `oid`: this is the identity, `name` is only shown.
    pub oid: Uuid,
    pub name: String,
}

/// A lock row with the id that tells it from a later lock on the same path.
#[derive(sqlx::FromRow)]
struct Held {
    id: Uuid,
    #[sqlx(flatten)]
    row: LockRow,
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

/// What [`LockStore::lock`] left the actor holding.
#[derive(Debug)]
pub struct Taken {
    /// Every requested path's lock.
    pub locks: Vec<LockRow>,
    /// Those of `locks` that this call took.
    pub new: Vec<LockRow>,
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

    /// Succeeds if the database answers.
    pub async fn ping(&self) -> Result<(), StoreError> {
        sqlx::query("select 1").execute(&self.pool).await?;
        Ok(())
    }

    /// Fails with [`StoreError::UnknownRepository`] unless the organization
    /// has enrolled `repo`.
    pub async fn check_enrolled(&self, repo: Uuid) -> Result<(), StoreError> {
        let mut connection = self.pool.acquire().await?;
        self.require_repository(&mut connection, repo).await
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
    ) -> Result<Taken, StoreError> {
        let mut seen = HashSet::new();
        let mut wanted: Vec<&RepoPath> = paths.iter().filter(|p| seen.insert(p.key())).collect();
        // Every transaction must insert in the same order: two batches that
        // overlap in opposite orders would otherwise deadlock.
        wanted.sort_unstable();

        for _ in 0..=MAX_RETRIES {
            if let Some(taken) = self.try_lock(repo, actor, &wanted, note).await? {
                return Ok(taken);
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
    ) -> Result<Option<Taken>, StoreError> {
        let paths: Vec<&str> = wanted.iter().map(|p| p.as_str()).collect();
        let keys: Vec<&str> = wanted.iter().map(|p| p.key()).collect();
        // Dropping the transaction on any early return rolls it back.
        let mut tx = self.pool.begin_with(BEGIN).await?;
        self.require_repository(&mut tx, repo).await?;

        // Waits for any transaction that is inserting one of the same keys.
        let inserted: Vec<Uuid> = sqlx::query_scalar(
            "insert into locks \
             (id, organization_id, repository_id, path, path_key, owner_oid, owner_name, note) \
             select gen_random_uuid(), $1, $2, t.path, t.path_key, $3, $4, $5 \
             from unnest($6::text[], $7::text[]) \
             with ordinality as t(path, path_key, position) \
             order by t.position \
             on conflict (repository_id, path_key) do nothing \
             returning id",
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
        let rows: Vec<Held> = sqlx::query_as(
            "select id, path, owner_oid, owner_name, note, created_at from locks \
             where organization_id = $1 and repository_id = $2 and path_key = any($3) \
             order by path_key collate \"C\"",
        )
        .bind(&self.organization_id)
        .bind(repo)
        .bind(&keys)
        .fetch_all(&mut *tx)
        .await?;

        let others: Vec<LockRow> = rows
            .iter()
            .filter(|held| held.row.owner_oid != actor.oid)
            .map(|held| held.row.clone())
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
             where organization_id = $1 and repository_id = $2 and id = any($5) \
             order by path_key collate \"C\"",
        )
        .bind(&self.organization_id)
        .bind(repo)
        .bind(actor.oid)
        .bind(&actor.name)
        .bind(&inserted)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        let inserted: HashSet<Uuid> = inserted.into_iter().collect();
        let new = rows
            .iter()
            .filter(|held| inserted.contains(&held.id))
            .map(|held| held.row.clone())
            .collect();
        let locks = rows.into_iter().map(|held| held.row).collect();
        Ok(Some(Taken { locks, new }))
    }

    /// Locks in `path_key` byte order, optionally only those at or under
    /// `path_prefix` and those of `owner`. A trailing slash on the prefix
    /// changes nothing, and an empty prefix is no filter.
    pub async fn list(
        &self,
        repo: Uuid,
        path_prefix: Option<&str>,
        owner: Option<Uuid>,
    ) -> Result<Vec<LockRow>, StoreError> {
        // Lower-cased as `RepoPath::key` does.
        let prefix = path_prefix
            .map(|prefix| prefix.trim_end_matches('/').to_lowercase())
            .filter(|prefix| !prefix.is_empty());
        let mut connection = self.pool.acquire().await?;
        self.require_repository(&mut connection, repo).await?;
        let rows = sqlx::query_as(
            "select path, owner_oid, owner_name, note, created_at from locks \
             where organization_id = $1 and repository_id = $2 \
             and ($3::text is null or path_key = $3 or starts_with(path_key, $3 || '/')) \
             and ($4::uuid is null or owner_oid = $4) \
             order by path_key collate \"C\"",
        )
        .bind(&self.organization_id)
        .bind(repo)
        .bind(prefix)
        .bind(owner)
        .fetch_all(&mut *connection)
        .await?;
        Ok(rows)
    }

    /// Releases the actor's locks and returns them. Paths nobody holds are
    /// ignored. If any path is someone else's, nothing is released.
    pub async fn unlock(
        &self,
        repo: Uuid,
        actor: &Actor,
        paths: &[RepoPath],
    ) -> Result<Vec<LockRow>, StoreError> {
        self.release(repo, actor, paths, None).await
    }

    /// Releases the paths' locks whoever owns them, and audits who did and why.
    /// The caller must already have checked that the actor is an admin.
    pub async fn force_unlock(
        &self,
        repo: Uuid,
        actor: &Actor,
        paths: &[RepoPath],
        reason: &str,
    ) -> Result<Vec<LockRow>, StoreError> {
        self.release(repo, actor, paths, Some(reason)).await
    }

    /// One transaction. A `force_reason` makes it a forced release.
    async fn release(
        &self,
        repo: Uuid,
        actor: &Actor,
        paths: &[RepoPath],
        force_reason: Option<&str>,
    ) -> Result<Vec<LockRow>, StoreError> {
        let keys: Vec<&str> = paths.iter().map(RepoPath::key).collect();
        let mut tx = self.pool.begin_with(BEGIN).await?;
        self.require_repository(&mut tx, repo).await?;

        // The row locks keep each owner as read until the commit. They are
        // taken in byte order, the order `lock` inserts in.
        let held: Vec<Held> = sqlx::query_as(
            "select id, path, owner_oid, owner_name, note, created_at from locks \
             where organization_id = $1 and repository_id = $2 and path_key = any($3) \
             order by path_key collate \"C\" for update",
        )
        .bind(&self.organization_id)
        .bind(repo)
        .bind(&keys)
        .fetch_all(&mut *tx)
        .await?;

        if force_reason.is_none() {
            let others: Vec<LockRow> = held
                .iter()
                .filter(|held| held.row.owner_oid != actor.oid)
                .map(|held| held.row.clone())
                .collect();
            if !others.is_empty() {
                return Err(StoreError::NotOwner(others));
            }
        }

        // By id: a lock taken on the same path since the select stays.
        let ids: Vec<Uuid> = held.iter().map(|held| held.id).collect();
        sqlx::query(
            "insert into audit_events \
             (organization_id, repository_id, kind, path, path_key, actor_oid, actor_name, \
              previous_owner_oid, previous_owner_name, reason) \
             select organization_id, repository_id, \
             case when $5::text is null then 'unlock' else 'force_unlock' end, \
             path, path_key, $3, $4, \
             case when $5::text is not null then owner_oid end, \
             case when $5::text is not null then owner_name end, $5 \
             from locks \
             where organization_id = $1 and repository_id = $2 and id = any($6) \
             order by path_key collate \"C\"",
        )
        .bind(&self.organization_id)
        .bind(repo)
        .bind(actor.oid)
        .bind(&actor.name)
        .bind(force_reason)
        .bind(&ids)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "delete from locks \
             where organization_id = $1 and repository_id = $2 and id = any($3)",
        )
        .bind(&self.organization_id)
        .bind(repo)
        .bind(&ids)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(held.into_iter().map(|held| held.row).collect())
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
