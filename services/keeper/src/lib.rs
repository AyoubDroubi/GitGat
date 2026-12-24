//! Barrage Keeper, the file lock service.

pub mod access;
pub mod api;
pub mod auth;
pub mod config;
pub mod error;
pub mod events;
pub mod health;
pub mod limits;
pub mod serve;
pub mod store;

/// The database schema, applied at startup and by the tests.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();
