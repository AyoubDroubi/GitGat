//! All of the service's SQL.
//!
//! Who holds a lock is decided by the `locks` unique constraint in Postgres,
//! never by anything in process memory.

use std::collections::{HashMap, HashSet};

use barrage_core::path::RepoPath;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

/// Locking and releasing rely on each statement seeing what was committed
/// before it, so a stricter server default must not apply.
const BEGIN: &str = "begin isolation level read committed";

/// Most locks one person may hold in one repository.
const MAX_HELD: i64 = 20_000;

/// Pool options for the connections that serve requests. The database ends a
/// statement of theirs after 8 seconds: a change runs on when its request is
/// gone, and a stuck one must not keep its connection. It also ends a
/// transaction left open that long between statements, which would keep its rows
/// locked. Migrations may take longer, so they are not run on these.
pub fn request_pool_options() -> PgPoolOptions {
    PgPoolOptions::new().after_connect(|connection, _| {
        Box::pin(async move {
            sqlx::raw_sql(
                "set statement_timeout = '8s'; \
                 set idle_in_transaction_session_timeout = '8s'",
            )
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

/// A lock row with the key its path is compared by.
#[derive(sqlx::FromRow)]
struct Held {
    path_key: String,
    #[sqlx(flatten)]
    row: LockRow,
}

/// A lock row that a lock request wrote.
#[derive(sqlx::FromRow)]
struct Written {
    is_new: bool,
    #[sqlx(flatten)]
    row: LockRow,
}

/// A held lock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct LockRow {
    /// Names this grant. Locking the path again, even by its owner, gives a
    /// new one, so that a release meant for an older grant does not match.
    pub id: Uuid,
    /// As first spelled when the lock was taken.
    pub path: String,
    pub owner_oid: Uuid,
    pub owner_name: String,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
    /// When its owner last asked for it.
    pub confirmed_at: DateTime<Utc>,
}

/// What [`LockStore::lock`] left the actor holding.
#[derive(Debug)]
pub struct Taken {
    /// Every requested path's lock.
    pub locks: Vec<LockRow>,
    /// Those of `locks` that did not exist before this call.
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
    /// The locks now on paths where a release named another one.
    #[error("some locks are not the ones named")]
    Changed(Vec<LockRow>),
    /// The actor would hold more than the store allows.
    #[error("too many locks for one person")]
    LockLimit,
    /// The cause stays out of the message: it can describe the connection.
    #[error("the lock database is unavailable")]
    Unavailable(#[from] sqlx::Error),
}

/// The locks of one organization.
#[derive(Clone)]
pub struct LockStore {
    pool: PgPool,
    organization_id: String,
    max_held: i64,
}

impl LockStore {
    pub fn new(pool: PgPool, organization_id: String) -> Self {
        Self {
            pool,
            organization_id,
            max_held: MAX_HELD,
        }
    }

    /// Allows one person `max_held` locks in one repository.
    pub fn with_max_held(self, max_held: i64) -> Self {
        Self { max_held, ..self }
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
    /// their row but for a new `id` and `confirmed_at`: that they were asked for
    /// again is recorded, and a release that is still under way no longer
    /// matches. Spellings that differ only in case are one path.
    ///
    /// Fails with [`StoreError::LockLimit`] if new locks would take the actor
    /// over the limit. Asking again for what they hold always works.
    pub async fn lock(
        &self,
        repo: Uuid,
        actor: &Actor,
        paths: &[RepoPath],
        note: Option<&str>,
    ) -> Result<Taken, StoreError> {
        let mut seen = HashSet::new();
        let mut wanted: Vec<&RepoPath> = paths.iter().filter(|p| seen.insert(p.key())).collect();
        // Every transaction must take its rows in the same order: two batches
        // that overlap in opposite orders would otherwise deadlock.
        wanted.sort_unstable();
        let paths: Vec<&str> = wanted.iter().map(|p| p.as_str()).collect();
        let keys: Vec<&str> = wanted.iter().map(|p| p.key()).collect();
        // Dropping the transaction on any early return rolls it back.
        let mut tx = self.pool.begin_with(BEGIN).await?;
        self.require_repository(&mut tx, repo).await?;
        // One lock request at a time for each person and repository, until the
        // commit: two could otherwise each miss the other's rows in the count
        // below. Taken before any row, and by nothing else, so a request that
        // waits here holds nothing another one needs.
        sqlx::query("select pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("{repo}/{}", actor.oid))
            .execute(&mut *tx)
            .await?;

        // A row is new if it got the id proposed for it: an update makes another.
        // The clock is read once the row is locked, so that a wait counts too.
        let written: Vec<Written> = sqlx::query_as(
            "with wanted as materialized ( \
               select gen_random_uuid() as id, path, path_key, position \
               from unnest($6::text[], $7::text[]) \
               with ordinality as t(path, path_key, position) \
             ), written as ( \
               insert into locks \
               (id, organization_id, repository_id, path, path_key, owner_oid, owner_name, note) \
               select id, $1, $2, path, path_key, $3, $4, $5 from wanted \
               order by position \
               on conflict (repository_id, path_key) do update \
               set id = gen_random_uuid(), confirmed_at = clock_timestamp() \
               where locks.owner_oid = excluded.owner_oid \
               returning * \
             ) \
             select id, path, owner_oid, owner_name, note, created_at, confirmed_at, \
             id in (select wanted.id from wanted) as is_new \
             from written order by path_key",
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

        if written.len() < keys.len() {
            // `do update` has locked the rows its condition left alone too, so
            // none of them can be released before it is read here.
            let others: Vec<LockRow> = sqlx::query_as(
                "select id, path, owner_oid, owner_name, note, created_at, confirmed_at \
                 from locks \
                 where organization_id = $1 and repository_id = $2 and path_key = any($3) \
                 and owner_oid <> $4 \
                 order by path_key",
            )
            .bind(&self.organization_id)
            .bind(repo)
            .bind(&keys)
            .bind(actor.oid)
            .fetch_all(&mut *tx)
            .await?;
            if others.is_empty() {
                return Err(StoreError::Unavailable(sqlx::Error::Protocol(
                    "a requested lock was not written".into(),
                )));
            }
            return Err(StoreError::Conflict(others));
        }

        let new: Vec<LockRow> = written
            .iter()
            .filter(|written| written.is_new)
            .map(|written| written.row.clone())
            .collect();
        if !new.is_empty() {
            // Counts the rows just written too.
            let held: i64 = sqlx::query_scalar(
                "select count(*) from locks \
                 where organization_id = $1 and repository_id = $2 and owner_oid = $3",
            )
            .bind(&self.organization_id)
            .bind(repo)
            .bind(actor.oid)
            .fetch_one(&mut *tx)
            .await?;
            if held > self.max_held {
                return Err(StoreError::LockLimit);
            }
        }
        let ids: Vec<Uuid> = new.iter().map(|row| row.id).collect();
        sqlx::query(
            "insert into audit_events \
             (organization_id, repository_id, kind, path, path_key, actor_oid, actor_name) \
             select organization_id, repository_id, 'lock', path, path_key, $3, $4 from locks \
             where organization_id = $1 and repository_id = $2 and id = any($5) \
             order by path_key",
        )
        .bind(&self.organization_id)
        .bind(repo)
        .bind(actor.oid)
        .bind(&actor.name)
        .bind(&ids)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        let locks = written.into_iter().map(|written| written.row).collect();
        Ok(Taken { locks, new })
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
            "select id, path, owner_oid, owner_name, note, created_at, confirmed_at from locks \
             where organization_id = $1 and repository_id = $2 \
             and ($3::text is null or path_key = $3 or starts_with(path_key, $3 || '/')) \
             and ($4::uuid is null or owner_oid = $4) \
             order by path_key",
        )
        .bind(&self.organization_id)
        .bind(repo)
        .bind(prefix)
        .bind(owner)
        .fetch_all(&mut *connection)
        .await?;
        Ok(rows)
    }

    /// Releases the actor's `locks`, each named by its path and id, and returns
    /// them. Paths nobody holds are ignored. If any path is someone else's, or
    /// holds another lock than the one named, nothing is released.
    pub async fn unlock(
        &self,
        repo: Uuid,
        actor: &Actor,
        locks: &HashMap<RepoPath, Uuid>,
    ) -> Result<Vec<LockRow>, StoreError> {
        self.release(repo, actor, locks, None).await
    }

    /// Releases `locks` whoever owns them, and audits who did and why. If any
    /// path holds another lock than the one named, nothing is released.
    /// The caller must already have checked that the actor is an admin.
    pub async fn force_unlock(
        &self,
        repo: Uuid,
        actor: &Actor,
        locks: &HashMap<RepoPath, Uuid>,
        reason: &str,
    ) -> Result<Vec<LockRow>, StoreError> {
        self.release(repo, actor, locks, Some(reason)).await
    }

    /// One transaction. A `force_reason` makes it a forced release.
    async fn release(
        &self,
        repo: Uuid,
        actor: &Actor,
        locks: &HashMap<RepoPath, Uuid>,
        force_reason: Option<&str>,
    ) -> Result<Vec<LockRow>, StoreError> {
        let keys: Vec<&str> = locks.keys().map(RepoPath::key).collect();
        let mut tx = self.pool.begin_with(BEGIN).await?;
        self.require_repository(&mut tx, repo).await?;

        // The row locks keep each row as read until the commit, and a row that
        // had to be waited for is read as it is by then. They are taken in byte
        // order, as `lock` does.
        let held: Vec<Held> = sqlx::query_as(
            "select id, path, path_key, owner_oid, owner_name, note, created_at, confirmed_at \
             from locks \
             where organization_id = $1 and repository_id = $2 and path_key = any($3) \
             order by path_key for update",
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
        let named: HashMap<&str, Uuid> = locks.iter().map(|(path, id)| (path.key(), *id)).collect();
        let changed: Vec<LockRow> = held
            .iter()
            .filter(|held| named.get(held.path_key.as_str()) != Some(&held.row.id))
            .map(|held| held.row.clone())
            .collect();
        if !changed.is_empty() {
            return Err(StoreError::Changed(changed));
        }

        // By id: a lock taken on the same path since the select stays.
        let ids: Vec<Uuid> = held.iter().map(|held| held.row.id).collect();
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
             order by path_key",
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
