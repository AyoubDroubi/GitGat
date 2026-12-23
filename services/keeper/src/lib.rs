//! Barrage Keeper, the file lock service.

pub mod auth;
pub mod config;
pub mod store;

/// The database schema, applied at startup and by the tests.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();
