//! Schema migrations keyed on `PRAGMA user_version`.
//!
//! Each entry in `MIGRATIONS` upgrades the schema by one version. The store
//! holds Barrage Gate-only metadata: no tokens, no secrets, no shadow of Git state.

use rusqlite::Connection;

const MIGRATIONS: &[&str] = &[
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
];

use crate::StoreError;

/// Apply every migration newer than the database's `user_version`.
/// Refuses databases written by a newer Barrage Gate (`SchemaTooNew`).
pub fn run(conn: &mut Connection) -> Result<(), StoreError> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let supported = MIGRATIONS.len() as i64;
    if current > supported {
        return Err(StoreError::SchemaTooNew {
            found: current,
            supported,
        });
    }
    for (idx, sql) in MIGRATIONS.iter().enumerate() {
        let version = idx as i64 + 1;
        if version <= current {
            continue;
        }
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
    }
    Ok(())
}
