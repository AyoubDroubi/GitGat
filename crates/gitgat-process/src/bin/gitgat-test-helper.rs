//! Tiny helper used only by the `gitgat-process` tests.
//!
//! Modes: `env <NAME>` prints the variable (empty if unset);
//! `spawn <ms> <pidfile>` starts a grandchild `sleep`;
//! `sleep <ms> [pidfile]` optionally writes its PID to `pidfile`, then sleeps.

use std::{env, fs, thread, time::Duration};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("env") => {
            let name = args.get(1).expect("env needs a NAME");
            print!("{}", env::var(name).unwrap_or_default());
        }
        Some("sleep") => {
            let ms: u64 = args
                .get(1)
                .and_then(|v| v.parse().ok())
                .expect("sleep needs <ms>");
            if let Some(pidfile) = args.get(2) {
                fs::write(pidfile, std::process::id().to_string()).expect("write pidfile");
            }
            thread::sleep(Duration::from_millis(ms));
        }
        Some("spawn") => {
            // `spawn <ms> <childpidfile>`: start a grandchild `sleep`, then sleep too.
            let ms = args.get(1).expect("spawn needs <ms>");
            let pidfile = args.get(2).expect("spawn needs <childpidfile>");
            let mut grandchild = std::process::Command::new(env::current_exe().expect("exe"))
                .args(["sleep", ms, pidfile])
                .spawn()
                .expect("spawn grandchild");
            grandchild.wait().expect("wait grandchild");
        }
        _ => {
            eprintln!("usage: gitgat-test-helper env <NAME> | sleep <ms> [pidfile]");
            std::process::exit(2);
        }
    }
}
