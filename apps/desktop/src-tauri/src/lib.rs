//! Barrage Gate desktop shell: Tauri application entry point.

pub mod api;
mod commands;
pub mod error;
pub mod state;
pub mod watch;

use std::error::Error;
use std::path::PathBuf;

use barrage_store::Store;
use tauri::Manager;

pub use state::AppState;

/// Builds and runs the Tauri application.
///
/// # Panics
///
/// Panics if the Tauri runtime fails to start, which is unrecoverable for a
/// desktop application.
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            app.manage(open_store(app)?);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::open_repo,
            commands::recent_repos,
            commands::remove_recent,
            commands::get_status,
            commands::head,
            commands::stage_paths,
            commands::stage_all,
            commands::unstage_paths,
            commands::discard_paths,
            commands::restore_left_over,
            commands::commit,
            commands::file_diff,
            commands::list_branches,
            commands::list_remote_branches,
            commands::create_branch,
            commands::switch_branch,
            commands::delete_branch,
            commands::fetch,
            commands::pull,
            commands::combine_preview,
            commands::combine,
            commands::push,
            commands::cancel_network,
            commands::detect_default_branch,
            commands::history_page,
            commands::commit_files,
            commands::commit_description,
            commands::commit_file_diff,
            commands::load_assets,
            commands::assets_page,
            commands::lock_rules,
            commands::tool_versions,
            commands::apply_large_repo_settings,
            commands::get_setting,
            commands::set_setting,
            commands::repo_files,
            commands::suggest_repo_file,
            commands::create_repo_file,
            commands::undo_repo_file,
            commands::preview_rules,
            commands::why_ignored,
            commands::stop_tracking,
            commands::typed_message,
            commands::keep_message,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Barrage Gate");
}

/// Opens `<app local data dir>/barrage-gate.db`: the local (never roaming or
/// synced) data directory, since the journal and recents are per machine.
fn open_store(app: &tauri::App) -> Result<AppState, Box<dyn Error>> {
    let dir = store_dir(app.path().app_local_data_dir()?, cfg!(debug_assertions));
    std::fs::create_dir_all(&dir)?;
    let store = Store::open(&dir.join("barrage-gate.db"))?;
    Ok(AppState::new(store))
}

/// A development build has a store of its own. It may be ahead of the installed
/// app, which refuses to open a store that a newer version has changed.
fn store_dir(app_data: PathBuf, development: bool) -> PathBuf {
    if development {
        app_data.join("dev")
    } else {
        app_data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_development_build_leaves_the_store_of_the_installed_app_alone() {
        let app_data = PathBuf::from("data");
        assert_eq!(store_dir(app_data.clone(), false), app_data);
        assert_eq!(store_dir(app_data.clone(), true), app_data.join("dev"));
    }
}
