//! Plain async functions behind the Tauri commands. They take `&AppState` and
//! use no Tauri types, so integration tests call them directly.

pub mod assets;
pub mod branches;
pub mod changes;
pub mod compare;
pub mod elsewhere;
pub mod files;
pub mod history;
pub mod outside;
pub mod pictures;
pub mod repo;
pub mod settings;
