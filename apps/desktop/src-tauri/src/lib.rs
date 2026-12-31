//! Barrage Gate desktop shell: Tauri application entry point.

pub mod api;
mod commands;
pub mod error;
mod place;
pub mod state;
pub mod watch;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::Duration;

use barrage_store::{Store, StoreError};
use tauri::{AppHandle, Emitter, Manager, WebviewWindowBuilder, Window, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

pub use state::AppState;

/// Event emitted when the person closes the window.
const WINDOW_CLOSING: &str = "window-closing";
/// So long the program stays after that, out of sight.
const LAST_WORDS: Duration = Duration::from_millis(500);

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
            // Not on this thread: the data may have to be copied and changed for a new
            // version, and Windows calls a program that answers nothing meanwhile hung.
            let app = app.handle().clone();
            std::thread::spawn(move || {
                if let Err(e) = start(&app) {
                    cannot_start(&e.to_string());
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let running = window
                    .try_state::<AppState>()
                    .and_then(|state| state.stops_half_way());
                match running {
                    Some(what) => ask_to_close(window, what),
                    None => close_soon(window.clone()),
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::open_repo,
            commands::startable,
            commands::start_repo,
            commands::clone_repo,
            commands::clone_progress,
            commands::cancel_clone,
            commands::start_warning,
            commands::recent_repos,
            commands::remove_recent,
            commands::put_back_recent,
            commands::get_status,
            commands::head,
            commands::stage_paths,
            commands::stage_all,
            commands::unstage_paths,
            commands::discard_paths,
            commands::undo_discard,
            commands::put_away,
            commands::commit_help,
            commands::set_identity,
            commands::change_lines,
            commands::search_history,
            commands::file_history,
            commands::kept,
            commands::undo_discard_over,
            commands::undo_stage,
            commands::merge_versions,
            commands::take_version,
            commands::put_old_version,
            commands::unresolve,
            commands::abort_merge,
            commands::keep_merge_message,
            commands::revert_preview,
            commands::revert,
            commands::undo_commit,
            commands::can_undo_commit,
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
            commands::recent_branches,
            commands::switch_with,
            commands::asides,
            commands::bring_aside,
            commands::rename_branch,
            commands::merged_branches,
            commands::delete_merged,
            commands::list_tags,
            commands::create_tag,
            commands::push_tag,
            commands::delete_tag,
            commands::kept_commits,
            commands::get_commit_back,
            commands::pull_choosing,
            commands::combine_preview,
            commands::update_preview,
            commands::update_from,
            commands::combine_versions,
            commands::combine,
            commands::push,
            commands::push_size,
            commands::network_progress,
            commands::cancel_network,
            commands::detect_default_branch,
            commands::history_page,
            commands::commit_files,
            commands::commit_description,
            commands::changed_elsewhere,
            commands::check_server,
            commands::read_picture,
            commands::fetch_picture,
            commands::compare_check,
            commands::compare_prepare,
            commands::compare_open,
            commands::cancel_compare,
            commands::unreal_engines,
            commands::add_engine_folder,
            commands::remove_engine_folder,
            commands::commit_file_diff,
            commands::load_assets,
            commands::assets_page,
            commands::lock_rules,
            commands::tool_versions,
            commands::lfs_ready,
            commands::set_up_lfs,
            commands::missing_assets,
            commands::download_missing,
            commands::allow_long_paths,
            commands::apply_large_repo_settings,
            commands::large_repo_settings,
            commands::remove_large_repo_settings,
            commands::get_setting,
            commands::set_setting,
            commands::repo_files,
            commands::suggest_repo_file,
            commands::create_repo_file,
            commands::undo_repo_file,
            commands::empty_folders,
            commands::keep_folders,
            commands::undo_keep_folders,
            commands::repair_repo_file,
            commands::undo_repair_repo_file,
            commands::missing_ignore,
            commands::can_undo_repo_file,
            commands::preview_rules,
            commands::why_ignored,
            commands::open_file,
            commands::show_in_explorer,
            commands::open_terminal,
            commands::licence_text,
            commands::add_rules,
            commands::undo_add_rules,
            commands::unprotected,
            commands::check_rules,
            commands::fresh_copy,
            commands::paths_like,
            commands::rules_to_copy,
            commands::copy_rules,
            commands::undo_copy_rules,
            commands::remove_rule,
            commands::undo_remove_rule,
            commands::ignored_files,
            commands::protect,
            commands::undo_protect,
            commands::ignore,
            commands::ignore_folders,
            commands::undo_ignore,
            commands::staged_secrets,
            commands::staged_warnings,
            commands::stop_tracking,
            commands::typed_message,
            commands::keep_message,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Barrage Gate");
}

/// Opens the data, and then the window: its page asks for the data at once.
fn start(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    let state = open_store(app)?;
    let store = state.store();
    app.manage(state);
    let config = app
        .config()
        .app
        .windows
        .first()
        .ok_or("no window is set up")?;
    let window = WebviewWindowBuilder::from_config(app, config)?.build()?;
    place::restore(&window, &store.lock().unwrap_or_else(|p| p.into_inner()));
    window.show()?;
    let _ = window.set_focus();
    Ok(())
}

/// Git ends together with the window. Escape and the corner keep it open.
fn ask_to_close(window: &Window, what: &str) {
    let closing = window.clone();
    window
        .dialog()
        .message(format!(
            "{what} is still running. If Gate closes now, it stops half way. Gate names what is left to do when you open it again."
        ))
        .title("Barrage Gate")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Close anyway".to_owned(),
            "Keep open".to_owned(),
        ))
        .parent(window)
        .show(move |close| {
            if close {
                close_soon(closing);
            }
        });
}

/// Lets the page write down what was typed last. It closes also when the page
/// does not answer.
fn close_soon(window: Window) {
    let place = place::of(&window);
    let _ = window.hide();
    let _ = window.emit(WINDOW_CLOSING, ());
    std::thread::spawn(move || {
        if let (Some((place, screens)), Some(state)) = (place, window.try_state::<AppState>()) {
            let store = state.store();
            place::keep(
                &store.lock().unwrap_or_else(|p| p.into_inner()),
                place,
                &screens,
            );
        }
        std::thread::sleep(LAST_WORDS);
        let _ = window.destroy();
    });
}

/// Opens `<app local data dir>/barrage-gate.db`: the local (never roaming or
/// synced) data directory, since the journal and recents are per machine.
fn open_store(app: &AppHandle) -> Result<AppState, Box<dyn Error>> {
    let dir = store_dir(app.path().app_local_data_dir()?, cfg!(debug_assertions));
    Ok(AppState::new(store_in(&dir)?))
}

/// The store in `dir`, which is made if it is not there, or what to tell the
/// person.
fn store_in(dir: &Path) -> Result<Store, String> {
    let file = dir.join("barrage-gate.db");
    std::fs::create_dir_all(dir)
        .map_err(StoreError::from)
        .and_then(|()| Store::open(&file))
        .map_err(|e| not_opened(&file, &e))
}

/// Says why the data of the app could not be opened, and what helps.
fn not_opened(file: &Path, e: &StoreError) -> String {
    let file = file.display();
    match e {
        StoreError::SchemaTooNew { .. } => format!(
            "A newer version of Barrage Gate has changed its recent repositories and settings, \
             and this version cannot read them.\n\n\
             Install the newest version. Your repositories are not affected.\n\n{file}"
        ),
        _ => format!(
            "Barrage Gate could not open its recent repositories and settings: {e}\n\n\
             Try again. If it stays, move the files whose names start with barrage-gate.db to \
             another folder: Gate then starts without them. \
             Your repositories are not affected.\n\n{file}"
        ),
    }
}

/// Without a message the program would end without a word: a release build has
/// no console.
fn cannot_start(why: &str) -> ! {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Barrage Gate cannot start")
        .set_description(why)
        .show();
    std::process::exit(1)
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
    fn data_that_cannot_be_opened_is_named_with_the_reason() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("barrage-gate.db");
        std::fs::write(&file, b"this is not a database, and it is long enough").unwrap();
        let text = store_in(dir.path()).err().unwrap();
        assert!(text.contains("not a database"), "{text}");
        assert!(text.contains(&file.display().to_string()), "{text}");

        // The folder cannot be made: a file has its name.
        let text = store_in(&file).err().unwrap();
        assert!(text.contains("could not open its recent"), "{text}");
        let wanted = file.join("barrage-gate.db").display().to_string();
        assert!(text.contains(&wanted), "{text}");

        let newer = StoreError::SchemaTooNew {
            found: 9,
            supported: 3,
        };
        let text = not_opened(&file, &newer);
        assert!(text.contains("Install the newest version"), "{text}");
    }

    #[test]
    fn a_development_build_leaves_the_store_of_the_installed_app_alone() {
        let app_data = PathBuf::from("data");
        assert_eq!(store_dir(app_data.clone(), false), app_data);
        assert_eq!(store_dir(app_data.clone(), true), app_data.join("dev"));
    }
}
