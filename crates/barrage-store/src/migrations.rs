//! Schema migrations keyed on `PRAGMA user_version`.
//!
//! Each entry in `MIGRATIONS` upgrades the schema by one version. The store
//! holds Barrage Gate-only metadata: no tokens, no secrets, no shadow of Git state.

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use rusqlite::{Connection, TransactionBehavior};

pub(crate) const MIGRATIONS: &[&str] = &[
    // v1
    "CREATE TABLE recent_repos (
        path        TEXT PRIMARY KEY NOT NULL,
        last_opened INTEGER NOT NULL
     );
     CREATE INDEX idx_recent_repos_last_opened ON recent_repos(last_opened DESC);
     CREATE TABLE settings (
        key   TEXT PRIMARY KEY NOT NULL,
        value TEXT NOT NULL
     );
     CREATE TABLE journal (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        at         INTEGER NOT NULL,
        repo       TEXT NOT NULL,
        operation  TEXT NOT NULL,
        detail     TEXT NOT NULL,
        outcome    TEXT NOT NULL
     );
     CREATE TABLE lock_cache (
        repo_id    TEXT NOT NULL,
        path_key   TEXT NOT NULL,
        path       TEXT NOT NULL,
        owner_oid  TEXT NOT NULL,
        owner_name TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (repo_id, path_key)
     );
     CREATE TABLE lock_cache_meta (
        repo_id    TEXT PRIMARY KEY NOT NULL,
        fetched_at INTEGER NOT NULL
     );",
    // v2: the cache had no id, without which a lock cannot be released. Both of
    // its tables start empty: a time without its rows would say "no locks".
    "DROP TABLE lock_cache;
     DELETE FROM lock_cache_meta;
     CREATE TABLE lock_cache (
        repo_id      TEXT NOT NULL,
        path_key     TEXT NOT NULL,
        id           TEXT NOT NULL,
        path         TEXT NOT NULL,
        owner_oid    TEXT NOT NULL,
        owner_name   TEXT NOT NULL,
        note         TEXT,
        created_at   INTEGER NOT NULL,
        confirmed_at INTEGER NOT NULL,
        PRIMARY KEY (repo_id, path_key)
     );
     CREATE TABLE keeper_link (
        repo_root TEXT PRIMARY KEY NOT NULL,
        address   TEXT NOT NULL,
        repo_id   TEXT
     );",
    // v3: the commit message that is being written, gone with its repository.
    "CREATE TABLE typed_message (
        path        TEXT PRIMARY KEY NOT NULL
                    REFERENCES recent_repos(path) ON DELETE CASCADE,
        summary     TEXT NOT NULL,
        description TEXT NOT NULL
     );",
    // v4: the locks taken in this clone. The lock service knows the person, not
    // the computer.
    "CREATE TABLE own_grant (
        repo_root  TEXT NOT NULL,
        lock_id    TEXT NOT NULL,
        taken_with TEXT NOT NULL,
        PRIMARY KEY (repo_root, lock_id)
     );",
];

use crate::StoreError;

/// Apply every migration newer than the database's `user_version`.
/// Refuses databases written by a newer Barrage Gate (`SchemaTooNew`).
pub fn run(conn: &mut Connection) -> Result<(), StoreError> {
    let supported = MIGRATIONS.len() as i64;
    let found = version(conn)?;
    if found > supported {
        return Err(StoreError::SchemaTooNew { found, supported });
    }
    if found == supported {
        return Ok(());
    }
    // Another program may be doing the same: the version counts only once
    // nobody else can write.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let found = version(&tx)?;
    if found > supported {
        return Err(StoreError::SchemaTooNew { found, supported });
    }
    for sql in &MIGRATIONS[found as usize..] {
        tx.execute_batch(sql)?;
    }
    tx.pragma_update(None, "user_version", supported)?;
    tx.commit()?;
    Ok(())
}

/// Copies the database to [`crate::backup_path`] when a migration is due. A copy
/// made by SQLite, because most of the data can still be in the `-wal` file.
pub fn back_up(conn: &Connection, path: &Path) -> Result<(), StoreError> {
    let found = version(conn)?;
    if found == 0 || found >= MIGRATIONS.len() as i64 {
        return Ok(());
    }
    // Written under a name of its own, so half a copy never looks like one, and
    // nobody who opens the database at the same time takes it away.
    static COPIES: AtomicU32 = AtomicU32::new(0);
    let copy_number = COPIES.fetch_add(1, Ordering::Relaxed);
    let part = path.with_extension(format!("{}-{copy_number}.part", std::process::id()));
    let _ = std::fs::remove_file(&part);
    let copied = copy(conn, &part, found, &crate::backup_path(path, found));
    let _ = std::fs::remove_file(&part);
    copied
}

fn copy(conn: &Connection, part: &Path, found: i64, target: &Path) -> Result<(), StoreError> {
    conn.execute("VACUUM INTO ?1", [crate::utf8(part)?])?;
    // Another program may have migrated in the meantime.
    let is_old = version(&Connection::open(part)?)? == found;
    if is_old {
        std::fs::rename(part, target)?;
    }
    Ok(())
}

pub(crate) fn version(conn: &Connection) -> Result<i64, StoreError> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}
