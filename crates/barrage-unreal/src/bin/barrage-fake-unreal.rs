//! Stands in for Unreal Editor in the tests: writes what it was given to
//! `seen.json` in its folder and stays until a file `close` is there.

use std::{env, fs, thread, time::Duration};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let read = |at: usize| args.get(at).and_then(|file| fs::read_to_string(file).ok());
    let seen = serde_json::json!({
        "args": args,
        "before": read(2),
        "after": read(3),
        "gitDir": env::var("GIT_DIR").ok(),
    });
    // Whole at once: the test reads it as soon as it is there.
    fs::write("seen.part", seen.to_string()).expect("write what was seen");
    fs::rename("seen.part", "seen.json").expect("name what was seen");
    for _ in 0..600 {
        if fs::exists("close").unwrap_or(false) {
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}
