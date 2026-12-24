//! Tiny helper used only by the `barrage-process` tests.
//!
//! Modes: `env <NAME>` prints the variable (`<unset>` if missing);
//! `spawn <ms> <pidfile>` starts a grandchild `sleep` and waits for it;
//! `detach <ms> <pidfile>` starts a null-stdio grandchild `sleep` and exits at once;
//! `flood <bytes> <holdms>` writes a known pattern, optionally while a grandchild holds stdout;
//! `watched <program> <args…>` runs that command as an app does, then says so;
//! `sleep <ms> [pidfile]` optionally writes its PID to `pidfile`, then sleeps.

use std::{env, fs, io::Write, thread, time::Duration};

use barrage_process::{CommandSpec, run};
use tokio_util::sync::CancellationToken;

// `detach` intentionally never waits on its grandchild: it simulates a daemon.
#[allow(clippy::zombie_processes)]
fn main() {
    barrage_process::supervise_if_asked();
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("env") => {
            let name = args.get(1).expect("env needs a NAME");
            print!(
                "{}",
                env::var(name).unwrap_or_else(|_| "<unset>".to_owned())
            );
        }
        Some("watched") => {
            let spec = CommandSpec::new(&args[1], env::current_dir().expect("cwd"))
                .args(&args[2..])
                .stop_with_parent();
            let runtime = tokio::runtime::Runtime::new().expect("runtime");
            let out = runtime.block_on(run(spec, &CancellationToken::new()));
            println!("ended: {:?}", out.map(|o| (o.code, o.truncated)));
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
        Some("detach") => {
            // `detach <ms> <pidfile>`: start a grandchild `sleep` with null stdio and
            // exit at once without waiting, like a daemon that closes its stdio.
            let ms = args.get(1).expect("detach needs <ms>");
            let pidfile = args.get(2).expect("detach needs <pidfile>");
            std::process::Command::new(env::current_exe().expect("exe"))
                .args(["sleep", ms, pidfile])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("spawn detached");
        }
        Some("flood") => {
            // `flood <bytes> <holdms>`: if holdms > 0, start a grandchild that inherits
            // stdout and sleeps (keeping the pipe open); then write <bytes> bytes of the
            // pattern `i % 251` to stdout and exit immediately.
            let total: usize = args
                .get(1)
                .and_then(|v| v.parse().ok())
                .expect("flood <bytes>");
            let hold: u64 = args
                .get(2)
                .and_then(|v| v.parse().ok())
                .expect("flood <holdms>");
            if hold > 0 {
                std::process::Command::new(env::current_exe().expect("exe"))
                    .args(["sleep", &hold.to_string()])
                    .stdin(std::process::Stdio::null())
                    .spawn()
                    .expect("spawn holder");
            }
            let mut out = std::io::stdout().lock();
            let mut written = 0usize;
            while written < total {
                let n = (total - written).min(65_536);
                // chunk length is not a multiple of 251: write the pattern by global offset.
                let part: Vec<u8> = (written..written + n).map(|i| (i % 251) as u8).collect();
                out.write_all(&part).expect("write");
                written += n;
            }
            out.flush().expect("flush");
        }
        _ => {
            eprintln!("usage: barrage-test-helper env <NAME> | sleep <ms> [pidfile]");
            std::process::exit(2);
        }
    }
}
