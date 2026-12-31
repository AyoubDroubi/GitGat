//! `barrage`: the engine on the command line.

mod args;
mod codes;
mod commands;
mod compare;
mod describe;
mod doctor;
mod files;
mod link;
mod locks;
mod output;
mod skill;

use std::{
    ffi::OsString,
    panic::{AssertUnwindSafe, catch_unwind},
    process::ExitCode,
};

use clap::{Parser, error::ErrorKind};
use tokio_util::sync::CancellationToken;

use crate::{
    args::Cli,
    codes::{Code, Failure},
    output::{Finished, failed, finish, note, reply},
};

/// Belongs next to this program. See `guard.rs`.
const GUARD: &str = "barrage-guard";

/// The stack a command runs on.
const STACK: usize = 8 * 1024 * 1024;

fn main() -> ExitCode {
    barrage_process::supervise_with_guard(GUARD);
    std::panic::set_hook(Box::new(|info| {
        note(&format!("{}\n", barrage_process::redact(&info.to_string())));
    }));
    let args: Vec<OsString> = std::env::args_os().collect();
    let json = asks_for_json(&args);
    // Its own thread: the future of a command does not fit in the 1 MiB that
    // Windows gives the first one, and the command then dies before it starts.
    let running = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            catch_unwind(AssertUnwindSafe(|| run(args, json))).unwrap_or_else(|_| stopped(json))
        });
    let finished = match running {
        Ok(thread) => thread.join().unwrap_or_else(|_| stopped(json)),
        Err(e) => failed(
            &Failure::new(Code::Internal, format!("cannot start: {e}")),
            json,
        ),
    };
    ExitCode::from(finished.write())
}

fn stopped(json: bool) -> Finished {
    let failure = Failure::new(Code::Internal, "barrage stopped unexpectedly");
    failed(&failure, json)
}

/// `--json` as the raw arguments have it, for when they cannot be parsed.
fn asks_for_json(args: &[OsString]) -> bool {
    args.iter()
        .skip(1)
        .take_while(|a| *a != "--")
        .any(|a| a.to_string_lossy().split('=').next() == Some("--json"))
}

fn run(args: Vec<OsString>, json: bool) -> Finished {
    // Lets a test see that a panic keeps the promises above.
    #[cfg(debug_assertions)]
    if std::env::var_os("BARRAGE_TEST_PANIC").is_some() {
        panic!("requested by a test");
    }
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(e) => return not_parsed(&e, json),
    };
    let json = cli.json;
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            let failure = Failure::new(Code::Internal, format!("cannot start: {e}"));
            return failed(&failure, json);
        }
    };
    let result = runtime.block_on(async {
        // Children run in a job or group of their own and never see Ctrl+C;
        // cancelling is what stops them.
        let cancel = CancellationToken::new();
        let on_interrupt = cancel.clone();
        tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                on_interrupt.cancel();
            }
        });
        commands::run(cli, &cancel).await
    });
    // Not a plain drop: that waits for a thread that may still read a pipe
    // which git's fsmonitor daemon keeps open for as long as it lives.
    runtime.shutdown_background();
    finish(result, json)
}

/// `--help` and `--version` are answers; everything else is wrong usage.
fn not_parsed(e: &clap::Error, json: bool) -> Finished {
    match e.kind() {
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
            #[derive(serde::Serialize)]
            struct Text {
                text: String,
            }
            let text = e.to_string();
            finish(Ok(reply(Text { text }, |t| t.text.clone())), json)
        }
        _ => {
            let message = e.to_string();
            let message = message.strip_prefix("error: ").unwrap_or(&message);
            failed(&Failure::new(Code::Usage, message.trim_end()), json)
        }
    }
}
