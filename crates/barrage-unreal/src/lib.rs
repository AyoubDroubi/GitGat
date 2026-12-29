//! Compares two versions of an asset in the Unreal Editor of its project.
//!
//! Barrage knows only that the editor was started. What it shows, and what it
//! asks, is between Unreal and the person.

mod engine;
mod error;
mod project;
mod session;

pub use engine::{Engine, EngineSources, check_engine_folder};
pub use error::CompareError;
pub use project::{EngineChoice, Project, find_project};
pub use session::{Prepared, Running, check_asset, check_paths, prepare, start, start_and_follow};
