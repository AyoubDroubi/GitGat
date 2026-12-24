// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // First of all: a copy of this program started to watch over a git command
    // does only that, and ends here. It never opens a window or the database.
    barrage_process::supervise_if_asked();
    barrage_gate_lib::run();
}
