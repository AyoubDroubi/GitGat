//! Local SQLite store for Barrage Gate-only metadata: recent repositories,
//! settings, the operation journal and a cache of locks fetched from the lock
//! service. It never holds tokens or secrets and never shadows Git state.
//!
//! `Store` owns a single connection and is `Send`; share it between threads
//! as `Arc<Mutex<Store>>`.

mod migrations;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use barrage_core::RepoPath;
use rusqlite::{Connection, OptionalExtension, params};

/// Errors from the local store.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    #[error("path is not valid UTF-8: {0}")]
    NonUtf8Path(PathBuf),
    #[error("database schema version {found} is newer than supported version {supported}")]
    SchemaTooNew { found: i64, supported: i64 },
}

/// A recently opened repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentRepo {
    pub path: PathBuf,
    pub last_opened: i64,
}

/// One entry of the operation journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalEntry {
    pub repo: PathBuf,
    pub operation: String,
    pub detail: String,
    pub outcome: String,
}

/// A lock as the lock service last reported it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedLock {
    /// Names the grant, for its release.
    pub id: String,
    pub path: RepoPath,
    pub owner_oid: String,
    pub owner_name: String,
    pub note: Option<String>,
    pub created_at: i64,
    pub confirmed_at: i64,
}

/// The lock service a repository uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeeperLink {
    pub address: String,
    /// The GUID the service knows the repository by, once that is known.
    pub repo_id: Option<String>,
}

/// The program that took a lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TakenWith {
    Gate,
    Cli,
}

/// A lock that was taken in this clone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnGrant {
    pub lock_id: String,
    pub taken_with: TakenWith,
}

/// A commit message that is being written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypedMessage {
    pub summary: String,
    pub description: String,
}

/// Where the state of the database at `path` is kept before a migration away
/// from schema `version`. A version of Barrage Gate that uses this schema can
/// open it in place of `path`.
pub fn backup_path(path: &Path, version: i64) -> PathBuf {
    path.with_extension(format!("v{version}.db"))
}

/// The local metadata store.
pub struct Store {
    conn: Connection,
    journal_mode: String,
    backup_error: Option<String>,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn utf8(path: &Path) -> Result<&str, StoreError> {
    path.to_str()
        .ok_or_else(|| StoreError::NonUtf8Path(path.to_path_buf()))
}

impl Store {
    /// Open (creating if needed) the database at `path` and migrate it. Before
    /// a migration its old state is copied to [`backup_path`].
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        Self::init(Connection::open(path)?, Some(path))
    }

    /// Open a private in-memory database (tests, ephemeral use).
    pub fn open_in_memory() -> Result<Store, StoreError> {
        Self::init(Connection::open_in_memory()?, None)
    }

    fn init(mut conn: Connection, path: Option<&Path>) -> Result<Store, StoreError> {
        // Another program may be migrating, and a slow disk can take seconds.
        conn.busy_timeout(Duration::from_secs(30))?;
        // `journal_mode` returns the mode granted; never fail on a refusal.
        let journal_mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        // Only a help for a way back: without it the app still starts.
        let backup_error = path
            .and_then(|path| migrations::back_up(&conn, path).err())
            .map(|e| e.to_string());
        migrations::run(&mut conn)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        Ok(Store {
            conn,
            journal_mode,
            backup_error,
        })
    }

    /// Why the state before a migration was not kept when this was opened.
    /// `None` when it was, or when nothing was migrated.
    pub fn backup_error(&self) -> Option<&str> {
        self.backup_error.as_deref()
    }

    /// Journal mode SQLite actually granted (`wal`, or `memory` for in-memory
    /// databases). Anything else means WAL was refused; the app may warn.
    pub fn journal_mode(&self) -> &str {
        &self.journal_mode
    }

    /// Record `path` as opened now (upsert).
    pub fn touch_recent(&self, path: &Path) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO recent_repos (path, last_opened) VALUES (?1, ?2)
             ON CONFLICT(path) DO UPDATE SET last_opened = excluded.last_opened",
            params![utf8(path)?, now_secs()],
        )?;
        Ok(())
    }

    /// Forgets the recent entry stored under exactly `path`; `false` when
    /// there was none.
    pub fn remove_recent(&self, path: &Path) -> Result<bool, StoreError> {
        let removed = self.conn.execute(
            "DELETE FROM recent_repos WHERE path = ?1",
            params![utf8(path)?],
        )?;
        Ok(removed > 0)
    }

    /// Puts an entry back that [`Self::remove_recent`] forgot. One that was
    /// opened again meanwhile stays as it is.
    pub fn put_back_recent(
        &self,
        recent: &RecentRepo,
        message: Option<&TypedMessage>,
    ) -> Result<(), StoreError> {
        let added = self.conn.execute(
            "INSERT OR IGNORE INTO recent_repos (path, last_opened) VALUES (?1, ?2)",
            params![utf8(&recent.path)?, recent.last_opened],
        )?;
        if added > 0
            && let Some(message) = message
        {
            self.keep_message(&recent.path, message)?;
        }
        Ok(())
    }

    /// Most recently opened repositories, newest first.
    pub fn recents(&self, limit: usize) -> Result<Vec<RecentRepo>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT path, last_opened FROM recent_repos
             ORDER BY last_opened DESC, rowid DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(RecentRepo {
                    path: PathBuf::from(r.get::<_, String>(0)?),
                    last_opened: r.get(1)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// The message kept for the recent repository `path`.
    pub fn typed_message(&self, path: &Path) -> Result<Option<TypedMessage>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT summary, description FROM typed_message WHERE path = ?1",
                params![utf8(path)?],
                |r| {
                    Ok(TypedMessage {
                        summary: r.get(0)?,
                        description: r.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    /// Keeps the message for the recent repository `path`; an empty one is
    /// forgotten. `false` when `path` is no recent repository.
    pub fn keep_message(&self, path: &Path, message: &TypedMessage) -> Result<bool, StoreError> {
        if *message == TypedMessage::default() {
            self.conn.execute(
                "DELETE FROM typed_message WHERE path = ?1",
                params![utf8(path)?],
            )?;
            return Ok(true);
        }
        let kept = self.conn.execute(
            "INSERT INTO typed_message (path, summary, description)
             SELECT path, ?2, ?3 FROM recent_repos WHERE path = ?1
             ON CONFLICT(path) DO UPDATE SET
                summary = excluded.summary, description = excluded.description",
            params![utf8(path)?, message.summary, message.description],
        )?;
        Ok(kept > 0)
    }

    /// Append to the operation journal; returns the new entry id.
    pub fn journal_append(&self, e: &JournalEntry) -> Result<i64, StoreError> {
        self.conn.execute(
            "INSERT INTO journal (at, repo, operation, detail, outcome)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![now_secs(), utf8(&e.repo)?, e.operation, e.detail, e.outcome],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Deletes journal entries recorded before `cutoff` (unix seconds);
    /// returns how many were removed.
    pub fn journal_prune_before(&self, cutoff: i64) -> Result<usize, StoreError> {
        Ok(self
            .conn
            .execute("DELETE FROM journal WHERE at < ?1", params![cutoff])?)
    }

    /// Number of journal entries.
    pub fn journal_count(&self) -> Result<i64, StoreError> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM journal", [], |r| r.get(0))?)
    }

    /// Deletes journal entries older than `days` days; returns how many.
    pub fn journal_prune_older_than_days(&self, days: u32) -> Result<usize, StoreError> {
        self.journal_prune_before(now_secs() - i64::from(days) * 86_400)
    }

    /// Replace the cached lock list of `repo_id` atomically and record when it
    /// was fetched. If entries collide case-insensitively, later entries win.
    pub fn replace_lock_cache(
        &self,
        repo_id: &str,
        locks: &[CachedLock],
        fetched_at: i64,
    ) -> Result<(), StoreError> {
        // `unchecked_transaction` because we only hold `&self`; it must not be
        // nested inside another transaction on this connection.
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM lock_cache WHERE repo_id = ?1", [repo_id])?;
        {
            let mut ins = tx.prepare(
                "INSERT OR REPLACE INTO lock_cache
                 (repo_id, path_key, id, path, owner_oid, owner_name, note,
                  created_at, confirmed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for l in locks {
                ins.execute(params![
                    repo_id,
                    l.path.key(),
                    l.id,
                    l.path.as_str(),
                    l.owner_oid,
                    l.owner_name,
                    l.note,
                    l.created_at,
                    l.confirmed_at
                ])?;
            }
        }
        tx.execute(
            "INSERT INTO lock_cache_meta (repo_id, fetched_at) VALUES (?1, ?2)
             ON CONFLICT(repo_id) DO UPDATE SET fetched_at = excluded.fetched_at",
            params![repo_id, fetched_at],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Cached locks for `repo_id` plus when they were fetched; the timestamp
    /// is `None` when the repo was never cached.
    pub fn cached_locks(
        &self,
        repo_id: &str,
    ) -> Result<(Vec<CachedLock>, Option<i64>), StoreError> {
        let fetched_at: Option<i64> = self
            .conn
            .query_row(
                "SELECT fetched_at FROM lock_cache_meta WHERE repo_id = ?1",
                [repo_id],
                |r| r.get(0),
            )
            .optional()?;
        let mut stmt = self.conn.prepare(
            "SELECT path, id, owner_oid, owner_name, note, created_at, confirmed_at
             FROM lock_cache WHERE repo_id = ?1 ORDER BY path_key",
        )?;
        let rows = stmt
            .query_map([repo_id], |r| {
                // A row whose stored path no longer parses is treated as a cache
                // miss for that path; the rest of the cache stays usable.
                let Ok(path) = RepoPath::parse(&r.get::<_, String>(0)?) else {
                    return Ok(None);
                };
                Ok(Some(CachedLock {
                    path,
                    id: r.get(1)?,
                    owner_oid: r.get(2)?,
                    owner_name: r.get(3)?,
                    note: r.get(4)?,
                    created_at: r.get(5)?,
                    confirmed_at: r.get(6)?,
                }))
            })?
            .filter_map(Result::transpose)
            .collect::<Result<Vec<_>, _>>()?;
        Ok((rows, fetched_at))
    }

    /// The lock service of the repository at `root`, if it uses one.
    pub fn keeper_link(&self, root: &Path) -> Result<Option<KeeperLink>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT address, repo_id FROM keeper_link WHERE repo_root = ?1",
                [utf8(root)?],
                |r| {
                    Ok(KeeperLink {
                        address: r.get(0)?,
                        repo_id: r.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    /// The locks known from another service are forgotten.
    pub fn set_keeper_link(&self, root: &Path, link: &KeeperLink) -> Result<(), StoreError> {
        let before = self.keeper_link(root)?;
        let tx = self.conn.unchecked_transaction()?;
        if let Some(before) = before
            && before.address != link.address
        {
            forget_locks(&tx, before.repo_id.as_deref())?;
            forget_locks(&tx, link.repo_id.as_deref())?;
            forget_own_grants(&tx, root)?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO keeper_link (repo_root, address, repo_id)
             VALUES (?1, ?2, ?3)",
            params![utf8(root)?, link.address, link.repo_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Returns whether there was a link. The locks known from it are forgotten.
    pub fn remove_keeper_link(&self, root: &Path) -> Result<bool, StoreError> {
        let Some(link) = self.keeper_link(root)? else {
            return Ok(false);
        };
        let tx = self.conn.unchecked_transaction()?;
        forget_locks(&tx, link.repo_id.as_deref())?;
        forget_own_grants(&tx, root)?;
        tx.execute(
            "DELETE FROM keeper_link WHERE repo_root = ?1",
            [utf8(root)?],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// The locks taken in the clone at `root`, also those that ended since.
    pub fn own_grants(&self, root: &Path) -> Result<Vec<OwnGrant>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT lock_id, taken_with FROM own_grant WHERE repo_root = ?1 ORDER BY lock_id",
        )?;
        let rows = stmt.query_map([utf8(root)?], |r| {
            Ok(OwnGrant {
                lock_id: r.get(0)?,
                // Anything unknown gets the more careful treatment.
                taken_with: match r.get::<_, String>(1)?.as_str() {
                    "cli" => TakenWith::Cli,
                    _ => TakenWith::Gate,
                },
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn add_own_grants(&self, root: &Path, grants: &[OwnGrant]) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        for grant in grants {
            let taken_with = match grant.taken_with {
                TakenWith::Gate => "gate",
                TakenWith::Cli => "cli",
            };
            tx.execute(
                "INSERT OR REPLACE INTO own_grant (repo_root, lock_id, taken_with)
                 VALUES (?1, ?2, ?3)",
                params![utf8(root)?, grant.lock_id, taken_with],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove_own_grants(&self, root: &Path, ids: &[&str]) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        for id in ids {
            tx.execute(
                "DELETE FROM own_grant WHERE repo_root = ?1 AND lock_id = ?2",
                params![utf8(root)?, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn forget_own_grants(conn: &Connection, root: &Path) -> Result<(), StoreError> {
    conn.execute("DELETE FROM own_grant WHERE repo_root = ?1", [utf8(root)?])?;
    Ok(())
}

fn forget_locks(conn: &Connection, repo_id: Option<&str>) -> Result<(), StoreError> {
    conn.execute("DELETE FROM lock_cache WHERE repo_id = ?1", [repo_id])?;
    conn.execute("DELETE FROM lock_cache_meta WHERE repo_id = ?1", [repo_id])?;
    Ok(())
}
