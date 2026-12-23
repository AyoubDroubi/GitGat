//! Safe async process runner. The only place in GitGat that spawns processes.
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
const FORCED_ENV: [(&str, &str); 3] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GCM_INTERACTIVE", "never"),
    ("LC_ALL", "C"),
];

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
    Finished(io::Result<std::process::ExitStatus>, Vec<u8>, Vec<u8>),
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
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (key, value) in &spec.env {
            command.env(key, value);
        }
        for (key, value) in FORCED_ENV {
            command.env(key, value);
        }
    });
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

async fn read_all<R: AsyncRead + Unpin>(pipe: Option<R>) -> Vec<u8> {
    let mut buf = Vec::new();
    if let Some(mut pipe) = pipe {
        // A read error just ends the capture; the exit status carries the result.
        let _ = pipe.read_to_end(&mut buf).await;
    }
    buf
}

async fn write_stdin(pipe: Option<tokio::process::ChildStdin>, bytes: Option<Vec<u8>>) {
    if let (Some(mut pipe), Some(bytes)) = (pipe, bytes) {
        // The child may exit without reading all input (broken pipe); that is fine.
        let _ = pipe.write_all(&bytes).await;
        let _ = pipe.shutdown().await;
    }
}

/// Runs `spec` to completion, timeout or cancellation.
///
/// Returns `Ok(Output)` for any exit code; use [`Output::ensure_success`] to
/// treat non-zero as an error. On timeout or cancellation the whole process
/// tree is killed before returning.
pub async fn run(spec: CommandSpec, cancel: &CancellationToken) -> Result<Output, ProcessError> {
    let mut child: Box<dyn ChildWrapper> =
        build_command(&spec)
            .spawn()
            .map_err(|source| ProcessError::Spawn {
                program: spec.program.display().to_string(),
                source,
            })?;

    let stdin_pipe = child.stdin().take();
    let stdout_pipe = child.stdout().take();
    let stderr_pipe = child.stderr().take();
    let stdin_bytes = spec.stdin.clone();

    let outcome = {
        let work = async {
            let (status, (), stdout, stderr) = tokio::join!(
                child.wait(),
                write_stdin(stdin_pipe, stdin_bytes),
                read_all(stdout_pipe),
                read_all(stderr_pipe),
            );
            (status, stdout, stderr)
        };
        tokio::select! {
            biased;
            () = cancel.cancelled() => Outcome::Cancelled,
            () = tokio::time::sleep(spec.timeout) => Outcome::TimedOut,
            (status, stdout, stderr) = work => Outcome::Finished(status, stdout, stderr),
        }
    };

    match outcome {
        Outcome::Finished(status, stdout, stderr) => {
            let status = status.map_err(|source| ProcessError::Spawn {
                program: spec.program.display().to_string(),
                source,
            })?;
            Ok(Output {
                code: status.code().unwrap_or(-1),
                stdout,
                stderr: redact(&String::from_utf8_lossy(&stderr)),
            })
        }
        Outcome::TimedOut => {
            kill_tree(child).await;
            Err(ProcessError::Timeout {
                after: spec.timeout,
            })
        }
        Outcome::Cancelled => {
            kill_tree(child).await;
            Err(ProcessError::Cancelled)
        }
    }
}

/// Kills the job object / process group and reaps the direct child.
async fn kill_tree(mut child: Box<dyn ChildWrapper>) {
    let _ = Box::into_pin(child.kill()).await;
}
