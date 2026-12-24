//! Ends a command when this process dies, without touching what the command
//! left running in the background (gpg-agent, a program a hook started).
//!
//! Windows can kill a job when its last handle closes, but that also happens
//! after the command ended well, and then hits those programs. The limit can
//! only be lifted again through an `unsafe` call. So a second program stands in
//! between: it runs the command in a job of its own and holds one end of a
//! pipe. When the pipe breaks, this process is gone, and it stops the job.
//!
//! Killing by name can hit both at once if they have the same name. A copy of
//! this program therefore lets Windows kill the job together with it, and stays
//! until everything in the job has ended. A guard has a name of its own and
//! just ends with the command. If only the supervisor is killed, this process
//! stops the command (see [`crate::ProcessError::Unwatched`]).

use std::{
    ffi::{OsStr, OsString},
    io::{Read as _, Write as _},
    path::PathBuf,
    process::Stdio,
    sync::OnceLock,
};

use process_wrap::tokio::{CommandWrap, CreationFlags, JobObject, KillOnDrop};
use tokio::{io::AsyncWriteExt as _, sync::oneshot};

use crate::{
    CREATE_NO_WINDOW,
    supervision::{FLAG, LEAVE, STAY, Supervision, end_line},
};

const NOT_STARTED: i32 = 127;

/// The program that watches, which has to understand [`FLAG`], and its mode.
static WATCHER: OnceLock<(PathBuf, &'static str)> = OnceLock::new();

pub(crate) fn supervision() -> Option<Supervision> {
    let (program, mode) = WATCHER.get()?;
    Some(Supervision::new(program.clone(), mode))
}

pub(crate) fn use_guard(name: &str) {
    if let Some(guard) = guard(name) {
        let _ = WATCHER.set((guard, LEAVE));
    }
}

pub(crate) fn guard(name: &str) -> Option<PathBuf> {
    let guard = std::env::current_exe().ok()?.with_file_name(name);
    let guard = guard.with_extension("exe");
    guard.is_file().then_some(guard)
}

pub(crate) fn run_if_asked() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(FLAG)) {
        if let Ok(own) = std::env::current_exe() {
            let _ = WATCHER.set((own, STAY));
        }
        return;
    }
    let mut text = || args.next()?.into_string().ok();
    let (Some(mode), Some(word), Some(stdin)) = (text(), text(), text()) else {
        std::process::exit(NOT_STARTED)
    };
    let code = match args.next() {
        Some(program) => supervise(
            &program,
            args.collect(),
            stdin.parse().ok(),
            &word,
            mode != LEAVE,
        ),
        None => NOT_STARTED,
    };
    std::process::exit(code)
}

/// Tells the parent that the command has ended.
fn report(word: &str, code: i32) -> i32 {
    let line = end_line(word, code);
    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
    let _ = out.write_all(&line).and_then(|()| out.flush());
    let _ = err.write_all(&line).and_then(|()| err.flush());
    code
}

fn supervise(
    program: &OsStr,
    args: Vec<OsString>,
    stdin: Option<usize>,
    word: &str,
    stay: bool,
) -> i32 {
    let not_started = |e: &std::io::Error| {
        eprintln!("cannot start `{}`: {e}", program.display());
        report(word, NOT_STARTED)
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => return not_started(&e),
    };
    runtime.block_on(async {
        let mut command = CommandWrap::with_new(program, |command| {
            command.args(args).stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            });
        });
        command.wrap(CreationFlags(CREATE_NO_WINDOW));
        if stay {
            command.wrap(KillOnDrop);
        }
        command.wrap(JobObject);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => return not_started(&e),
        };
        // Whoever stays must not keep the folder from being removed.
        let _ = std::env::set_current_dir(std::env::temp_dir());

        let (send_input, input) = oneshot::channel();
        let (send_alone, alone) = oneshot::channel();
        std::thread::spawn(move || {
            let mut parent = std::io::stdin().lock();
            let mut bytes = vec![0; stdin.unwrap_or(0)];
            if parent.read_exact(&mut bytes).is_ok() {
                let _ = send_input.send(bytes);
                // Nothing more is ever written, so this ends with the pipe.
                let _ = parent.read(&mut [0]);
            }
            let _ = send_alone.send(());
        });
        if let Some(mut pipe) = child.stdin().take() {
            tokio::spawn(async move {
                if let Ok(bytes) = input.await {
                    // The command may end without reading everything.
                    let _ = pipe.write_all(&bytes).await;
                    let _ = pipe.shutdown().await;
                }
            });
        }
        // The command alone: what it leaves running is not waited for.
        let ended = tokio::select! {
            biased;
            status = child.inner_mut().wait() => status.ok().and_then(|s| s.code()),
            _ = alone => None,
        };
        let Some(code) = ended else {
            let _ = child.start_kill();
            return 1;
        };
        report(word, code);
        if stay {
            // This also waits for the rest of the job.
            let _ = child.wait().await;
        }
        code
    })
}
