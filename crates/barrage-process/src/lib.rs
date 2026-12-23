//! Safe async process runner. The only place in Barrage Gate that spawns processes.
//!
//! No shell is involved, the environment is prompt-free, every run has a
//! timeout and can be cancelled, and timeout/cancel kill the whole process
//! tree (job object on Windows, process group on Unix) because git spawns
//! helpers such as `git-remote-https` and `git-lfs`.

mod redact;

use std::{
    ffi::{OsStr, OsString},
    io,
    path::PathBuf,
    process::Stdio,
    time::Duration,
};

use process_wrap::tokio::{ChildWrapper, CommandWrap};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

pub use redact::redact;

/// Environment forced on every child. Applied after caller-supplied variables
/// so a caller can never re-enable prompts.
const FORCED_ENV: [(&str, &str); 6] = [
    ("SSH_ASKPASS_REQUIRE", "never"),
    ("GIT_ASKPASS", ""),
    ("SSH_ASKPASS", ""),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GCM_INTERACTIVE", "never"),
    ("LC_ALL", "C"),
];

/// Inherited variables that redirect git to another repository, index or
/// object store, or inject config (`git -c` / `GIT_CONFIG_COUNT` pairs).
/// They are removed from every child unless the caller sets them explicitly
/// on the [`CommandSpec`].
const SCRUBBED_ENV: [&str; 6] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
];

/// Prefixes of the numbered `GIT_CONFIG_KEY_<n>` / `GIT_CONFIG_VALUE_<n>` pairs.
const SCRUBBED_ENV_PREFIXES: [&str; 2] = ["GIT_CONFIG_KEY_", "GIT_CONFIG_VALUE_"];

/// `true` if the inherited variable `key` must not reach a child. Compared
/// ASCII-case-insensitively (Windows environment names are; on Unix this
/// only additionally drops lower-case look-alikes git never reads).
fn is_scrubbed(key: &OsStr) -> bool {
    let Some(key) = key.to_str() else {
        return false;
    };
    SCRUBBED_ENV.iter().any(|s| key.eq_ignore_ascii_case(s))
        || SCRUBBED_ENV_PREFIXES.iter().any(|p| {
            key.get(..p.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(p))
        })
}

/// Windows `CREATE_NO_WINDOW` process creation flag.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);

/// Description of one process invocation.
#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    /// Bytes written to the child's stdin. `None` means stdin is null.
    pub stdin: Option<Vec<u8>>,
    pub timeout: Duration,
}

impl CommandSpec {
    pub fn new(program: impl Into<PathBuf>, cwd: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: cwd.into(),
            env: Vec::new(),
            stdin: None,
            timeout: DEFAULT_TIMEOUT,
        }
    }

    #[must_use]
    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_owned());
        self
    }

    #[must_use]
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args
            .extend(args.into_iter().map(|a| a.as_ref().to_owned()));
        self
    }

    #[must_use]
    pub fn env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((key.as_ref().to_owned(), value.as_ref().to_owned()));
        self
    }

    #[must_use]
    pub fn stdin(mut self, bytes: Vec<u8>) -> Self {
        self.stdin = Some(bytes);
        self
    }

    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// Captured result of a finished process. `stderr` is already redacted.
#[derive(Debug, Clone)]
pub struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: String,
    /// `true` if stdout or stderr was cut off because a surviving descendant held
    /// the pipe open after the child exited and the pipe then went idle. The data
    /// may be incomplete: callers parsing stdout must validate record completeness;
    /// treat as an error only if the parsed data is incomplete.
    pub truncated: bool,
}

impl Output {
    /// Turns a non-zero exit code into [`ProcessError::Failed`].
    pub fn ensure_success(self, what: &str) -> Result<Output, ProcessError> {
        if self.code == 0 {
            Ok(self)
        } else {
            Err(ProcessError::Failed {
                what: what.to_owned(),
                code: self.code,
                stderr: self.stderr,
            })
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProcessError {
    #[error("failed to start `{program}`: {source}")]
    Spawn {
        program: String,
        #[source]
        source: io::Error,
    },
    #[error("I/O error during {what}: {source}")]
    Io {
        what: String,
        #[source]
        source: io::Error,
    },
    #[error("process timed out after {after:?}")]
    Timeout { after: Duration },
    #[error("process was cancelled")]
    Cancelled,
    #[error("{what} failed with exit code {code}: {}", .stderr.trim())]
    Failed {
        what: String,
        code: i32,
        stderr: String,
    },
}

enum Outcome {
    Finished(io::Result<std::process::ExitStatus>, bool),
    TimedOut,
    Cancelled,
}

fn build_command(spec: &CommandSpec) -> CommandWrap {
    let mut wrap = CommandWrap::with_new(&spec.program, |command| {
        command
            .args(&spec.args)
            .current_dir(&spec.cwd)
            .stdin(if spec.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // Removed first, so an explicit `spec.env` entry below still wins.
        for (key, _) in std::env::vars_os() {
            if is_scrubbed(&key) {
                command.env_remove(&key);
            }
        }
        for (key, value) in &spec.env {
            command.env(key, value);
        }
        for (key, value) in FORCED_ENV {
            command.env(key, value);
        }
    });
    // Deliberately NOT using process-wrap's `KillOnDrop` wrapper (and no
    // kill-on-job-close): on normal completion we must leave background
    // daemons alone. `git status` with `core.fsmonitor=true` starts
    // `git fsmonitor--daemon`, which has to outlive the command. The job /
    // group is used only to kill the tree on timeout, cancellation or when
    // the `run` future is dropped (see `TreeGuard`).
    #[cfg(windows)]
    {
        wrap.wrap(process_wrap::tokio::CreationFlags(CREATE_NO_WINDOW));
        wrap.wrap(process_wrap::tokio::JobObject);
    }
    #[cfg(unix)]
    {
        wrap.wrap(process_wrap::tokio::ProcessGroup::leader());
    }
    wrap
}

/// Owns the spawned child. If dropped while armed (the `run` future was
/// dropped mid-flight), kills the whole tree.
struct TreeGuard {
    child: Box<dyn ChildWrapper>,
    armed: bool,
}

impl TreeGuard {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TreeGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.child.start_kill();
        }
    }
}

/// Once the direct child has exited, a pipe may only stay quiet this long
/// before we stop reading it. This is an idle timeout: every chunk of data
/// resets it, so a large tail is never cut. It only fires when a surviving
/// descendant still holds the pipe open (on Windows a detached grandchild can
/// inherit our pipe handles even with null stdio).
const POST_EXIT_IDLE: Duration = Duration::from_millis(500);

/// Reads `pipe` to EOF into `buf`. Returns `true` if it stopped at the
/// post-exit idle deadline instead of EOF (the capture may be incomplete).
///
/// Note: on Windows tokio reads child pipes with a blocking read on a worker
/// thread. When we stop at the idle deadline the in-flight read is abandoned
/// but its thread stays parked until the pipe-holding grandchild exits or
/// closes the pipe; it is harmless and bounded by that process's lifetime.
async fn drain<R: AsyncRead + Unpin>(
    pipe: &mut Option<R>,
    buf: &mut Vec<u8>,
    exited: &CancellationToken,
) -> bool {
    let Some(pipe) = pipe.as_mut() else {
        return false;
    };
    let idle = tokio::time::sleep(POST_EXIT_IDLE);
    tokio::pin!(idle);
    let mut armed = false;
    loop {
        tokio::select! {
            biased;
            read = pipe.read_buf(buf) => match read {
                // EOF or a read error just ends the capture; the exit status carries the result.
                Ok(0) | Err(_) => return false,
                Ok(_) => {
                    if armed {
                        idle.as_mut().reset(tokio::time::Instant::now() + POST_EXIT_IDLE);
                    }
                }
            },
            () = exited.cancelled(), if !armed => {
                armed = true;
                idle.as_mut().reset(tokio::time::Instant::now() + POST_EXIT_IDLE);
            }
            () = &mut idle, if armed => return true,
        }
    }
}

async fn write_stdin(pipe: Option<tokio::process::ChildStdin>, bytes: Option<Vec<u8>>) {
    if let (Some(mut pipe), Some(bytes)) = (pipe, bytes) {
        // The child may exit without reading all input (broken pipe); that is fine.
        let _ = pipe.write_all(&bytes).await;
        let _ = pipe.shutdown().await;
    }
}

fn finish(
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    stderr: &[u8],
    truncated: bool,
) -> Output {
    Output {
        truncated,
        code: status.code().unwrap_or(-1),
        stdout,
        stderr: redact(&String::from_utf8_lossy(stderr)),
    }
}

/// Runs `spec` to completion, timeout or cancellation.
///
/// Returns `Ok(Output)` for any exit code; use [`Output::ensure_success`] to
/// treat non-zero as an error. On timeout or cancellation the whole process
/// tree is killed before returning; dropping the future kills it too.
///
/// Completion is defined by the *direct* child exiting plus its stdout/stderr
/// reaching EOF. Background daemons that the child leaves behind (for example
/// the git fsmonitor daemon) are left running; they close their stdio, so they
/// do not block EOF.
pub async fn run(
    mut spec: CommandSpec,
    cancel: &CancellationToken,
) -> Result<Output, ProcessError> {
    let child = build_command(&spec)
        .spawn()
        .map_err(|source| ProcessError::Spawn {
            program: spec.program.display().to_string(),
            source,
        })?;
    let mut guard = TreeGuard { child, armed: true };

    let stdin_pipe = guard.child.stdin().take();
    let mut stdout_pipe = guard.child.stdout().take();
    let mut stderr_pipe = guard.child.stderr().take();
    let stdin_bytes = spec.stdin.take();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let exited = CancellationToken::new();

    let outcome = {
        let work = async {
            // Wait for the direct child only; the wrapper's own `wait` would
            // also wait for every descendant in the job / group.
            let (status, (), cut_out, cut_err) = tokio::join!(
                async {
                    let status = guard.child.inner_mut().wait().await;
                    exited.cancel();
                    status
                },
                write_stdin(stdin_pipe, stdin_bytes),
                drain(&mut stdout_pipe, &mut stdout, &exited),
                drain(&mut stderr_pipe, &mut stderr, &exited),
            );
            (status, cut_out || cut_err)
        };
        tokio::select! {
            biased;
            () = cancel.cancelled() => Outcome::Cancelled,
            () = tokio::time::sleep(spec.timeout) => Outcome::TimedOut,
            (status, cut) = work => Outcome::Finished(status, cut),
        }
    };

    let was_cancelled = matches!(outcome, Outcome::Cancelled);
    match outcome {
        Outcome::Finished(status, cut) => {
            guard.disarm();
            let status = status.map_err(|source| ProcessError::Io {
                what: "wait for process".to_owned(),
                source,
            })?;
            Ok(finish(status, stdout, &stderr, cut))
        }
        Outcome::Cancelled | Outcome::TimedOut => {
            // The child may have exited right as the cancel/timeout fired:
            // report the finished result instead of an error.
            if let Ok(Some(status)) = guard.child.inner_mut().try_wait() {
                guard.disarm();
                exited.cancel();
                let (cut_out, cut_err) = tokio::join!(
                    drain(&mut stdout_pipe, &mut stdout, &exited),
                    drain(&mut stderr_pipe, &mut stderr, &exited),
                );
                return Ok(finish(status, stdout, &stderr, cut_out || cut_err));
            }
            kill_tree(&mut guard).await;
            Err(if was_cancelled {
                ProcessError::Cancelled
            } else {
                ProcessError::Timeout {
                    after: spec.timeout,
                }
            })
        }
    }
}

/// Kills the job object / process group and reaps the direct child.
async fn kill_tree(guard: &mut TreeGuard) {
    let _ = guard.child.start_kill();
    let _ = guard.child.inner_mut().wait().await;
    guard.disarm();
}
