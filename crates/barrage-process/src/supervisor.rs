//! Ends a command when this process dies, without touching what the command
//! left running in the background (gpg-agent, a program a hook started).
//!
//! Windows can kill a job when its last handle closes, but that also happens
//! after the command ended well, and then hits those programs. The limit can
//! only be lifted again through an `unsafe` call. So a copy of this program
//! stands in between: it runs the command in a job of its own and holds one end
//! of a pipe. When the pipe breaks, this process is gone, and the copy stops
//! the job. When the command ends by itself, the copy just ends as well.

use std::{
    ffi::{OsStr, OsString},
    io::Read as _,
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
};

use process_wrap::tokio::{CommandWrap, CreationFlags, JobObject};
use tokio::{io::AsyncWriteExt as _, sync::oneshot};

use crate::CREATE_NO_WINDOW;

/// Followed by the number of bytes meant for the command's stdin (`-` if it
/// has none), the command and its arguments.
const FLAG: &str = "--barrage-supervise";
const NO_STDIN: &str = "-";
const NOT_STARTED: i32 = 127;

/// This program, once it is known to understand [`FLAG`].
static SELF: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn program() -> Option<&'static Path> {
    SELF.get().map(PathBuf::as_path)
}

pub(crate) fn arguments(program: &Path, args: &[OsString], stdin: Option<usize>) -> Vec<OsString> {
    let stdin = stdin.map_or_else(|| NO_STDIN.to_owned(), |len| len.to_string());
    [FLAG.into(), stdin.into(), program.into()]
        .into_iter()
        .chain(args.iter().cloned())
        .collect()
}

pub(crate) fn run_if_asked() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(FLAG)) {
        if let Ok(exe) = std::env::current_exe() {
            let _ = SELF.set(exe);
        }
        return;
    }
    let stdin = args.next().and_then(|len| len.to_str()?.parse().ok());
    let code = match args.next() {
        Some(program) => supervise(&program, args.collect(), stdin),
        None => NOT_STARTED,
    };
    std::process::exit(code)
}

fn supervise(program: &OsStr, args: Vec<OsString>, stdin: Option<usize>) -> i32 {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => return not_started(program, &e),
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
        command.wrap(JobObject);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => return not_started(program, &e),
        };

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
        ended.unwrap_or_else(|| {
            let _ = child.start_kill();
            1
        })
    })
}

fn not_started(program: &OsStr, e: &std::io::Error) -> i32 {
    eprintln!("cannot start `{}`: {e}", program.display());
    NOT_STARTED
}
