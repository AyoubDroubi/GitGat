//! Barrage Keeper, the file lock service.

pub mod config;

/// The database schema, applied at startup and by the tests.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();
