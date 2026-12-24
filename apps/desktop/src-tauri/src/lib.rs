//! Barrage Gate desktop shell: Tauri application entry point.

pub mod api;
mod commands;
pub mod error;
pub mod state;
pub mod watch;

use std::error::Error;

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
            commands::push,
            commands::cancel_network,
            commands::detect_default_branch,
            commands::history_page,
            commands::commit_files,
            commands::commit_file_diff,
            commands::load_assets,
            commands::assets_page,
            commands::lock_rules,
            commands::tool_versions,
            commands::apply_large_repo_settings,
            commands::get_setting,
            commands::set_setting,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Barrage Gate");
}

/// Opens `<app local data dir>/barrage-gate.db`: the local (never roaming or
/// synced) data directory, since the journal and recents are per machine.
fn open_store(app: &tauri::App) -> Result<AppState, Box<dyn Error>> {
    let dir = app.path().app_local_data_dir()?;
    std::fs::create_dir_all(&dir)?;
    let store = Store::open(&dir.join("barrage-gate.db"))?;
    Ok(AppState::new(store))
}
