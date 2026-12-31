//! Safe async process runner. The only place in Barrage Gate that spawns processes.
//!
//! No shell is involved, the environment is prompt-free, every run has a
//! timeout and can be cancelled, and timeout/cancel kill the whole process
//! tree (job object on Windows, process group on Unix) because git spawns
//! helpers such as `git-remote-https` and `git-lfs`.

pub mod apart;
mod progress;
mod redact;
#[cfg_attr(not(windows), allow(dead_code))]
mod supervision;
#[cfg(windows)]
mod supervisor;

use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io,
    path::PathBuf,
    process::Stdio,
    time::Duration,
};

use process_wrap::tokio::{ChildWrapper, CommandWrap};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::ChildStdin,
};
use tokio_util::sync::CancellationToken;

pub use progress::{OnProgress, Progress, Step};
pub use redact::{mask_address, redact};
use supervision::{End, Supervision};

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
/// object store, change what a path means, or inject config (`git -c` / `GIT_CONFIG_COUNT` pairs).
/// They are removed from every child unless the caller sets them explicitly
/// on the [`CommandSpec`].
const SCRUBBED_ENV: [&str; 15] = [
    "GIT_NAMESPACE",
    "GIT_ATTR_SOURCE",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_REPLACE_REF_BASE",
    "GIT_DIR",
    "GIT_COMMON_DIR",
    "GIT_LITERAL_PATHSPECS",
    "GIT_GLOB_PATHSPECS",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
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
    /// See [`CommandSpec::stdout_file`].
    pub stdout_file: Option<PathBuf>,
    pub timeout: Duration,
    /// See [`CommandSpec::stop_with_parent`].
    pub stop_with_parent: bool,
    /// See [`CommandSpec::on_progress`].
    pub on_progress: Option<OnProgress>,
    /// See [`CommandSpec::may_sign_in`].
    pub may_sign_in: bool,
}

impl CommandSpec {
    pub fn new(program: impl Into<PathBuf>, cwd: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: cwd.into(),
            env: Vec::new(),
            stdin: None,
            stdout_file: None,
            timeout: DEFAULT_TIMEOUT,
            stop_with_parent: false,
            on_progress: None,
            may_sign_in: false,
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

    /// The output goes into this new file, whatever its size, and
    /// [`Output::stdout`] stays empty. One that exists is not overwritten.
    /// Not together with [`CommandSpec::stop_with_parent`]: the program that
    /// watches needs the output.
    #[must_use]
    pub fn stdout_file(mut self, file: impl Into<PathBuf>) -> Self {
        self.stdout_file = Some(file.into());
        self
    }

    /// Ends the command when this process ends, however it ends. For commands
    /// that change something: whoever kills this process also frees its locks,
    /// and must not leave a command behind that goes on without them.
    ///
    /// What the command leaves running when it ends by itself is left alone.
    /// Windows: the whole process tree is killed. That needs
    /// [`supervise_if_asked`] or a guard; without one, programs the command left
    /// running are killed too, but only when this process ends. If only the
    /// supervisor ends, the command is killed and the result is
    /// [`ProcessError::Unwatched`]. Linux: the
    /// command itself gets `SIGTERM`; its helpers end with their pipes.
    /// Elsewhere this has no effect.
    #[must_use]
    pub fn stop_with_parent(mut self) -> Self {
        self.stop_with_parent = true;
        self
    }

    /// Lets Git Credential Manager open its window. Only for a command that a
    /// person started and waits for: everything else must fail instead.
    #[must_use]
    pub fn may_sign_in(mut self) -> Self {
        self.may_sign_in = true;
        self
    }

    /// Reports how far the command is. The lines that say so are then not part
    /// of [`Output::stderr`].
    #[must_use]
    pub fn on_progress(mut self, on_progress: OnProgress) -> Self {
        self.on_progress = Some(on_progress);
        self
    }

    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// Call this first in `main` of a program with a window that uses
/// [`CommandSpec::stop_with_parent`], and of a guard (see
/// [`supervise_with_guard`]). On Windows the program is started a second time
/// to watch over each such command. In that copy this function does the work
/// and never returns.
///
/// If the command leaves programs running, the copy stays with them until they
/// end. So does every pipe this program got as its own output: a program whose
/// output others read needs a guard.
pub fn supervise_if_asked() {
    #[cfg(windows)]
    supervisor::run_if_asked();
}

/// Call this first in `main` of a command-line program that uses
/// [`CommandSpec::stop_with_parent`]. On Windows the program `name` in the same
/// folder watches over each such command. It has a name of its own, so killing
/// this program by name does not hit it, and it does not outlast the command.
///
/// Without the guard, what a command leaves running is killed when this program
/// ends.
pub fn supervise_with_guard(name: &str) {
    #[cfg(windows)]
    supervisor::use_guard(name);
    #[cfg(not(windows))]
    let _ = name;
}

/// `false` if [`supervise_with_guard`] finds no guard of that name but needs it.
pub fn has_guard(name: &str) -> bool {
    #[cfg(windows)]
    return supervisor::guard(name).is_some();
    #[cfg(not(windows))]
    {
        let _ = name;
        true
    }
}

/// Captured result of a finished process. `stderr` is already redacted.
#[derive(Debug, Clone)]
pub struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: String,
    /// `true` if stdout or stderr was cut off because a surviving descendant held
    /// the pipe open after the child exited and the pipe then went idle, or
    /// because reading the pipe failed. The data
    /// may be incomplete: callers parsing stdout must validate record completeness;
    /// treat as an error only if the parsed data is incomplete.
    pub truncated: bool,
    /// `true` if `truncated` is because reading a pipe failed. Then the end is
    /// missing for certain, even where the data happens to end on a record.
    pub read_failed: bool,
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
    /// The supervisor ended before the command did. The command was killed;
    /// how far it got is not known.
    #[error("the program that watches over it was stopped")]
    Unwatched,
    #[error("{what} failed with exit code {code}: {}", .stderr.trim())]
    Failed {
        what: String,
        code: i32,
        stderr: String,
    },
}

enum Outcome {
    /// The exit code, or `None` if the supervisor ended without giving one.
    Finished(io::Result<Option<i32>>, Cut),
    TimedOut,
    Cancelled,
}

/// The program that watches over the command, if there is to be one.
fn supervisor_of(spec: &CommandSpec) -> Option<Supervision> {
    #[cfg(windows)]
    if spec.stop_with_parent {
        return supervisor::supervision();
    }
    let _ = spec;
    None
}

/// The file for the output, if there is to be one.
fn output_file(spec: &CommandSpec) -> Result<Option<File>, ProcessError> {
    let Some(path) = &spec.stdout_file else {
        return Ok(None);
    };
    let file = if spec.stop_with_parent {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    } else {
        File::create_new(path)
    };
    file.map(Some).map_err(|source| ProcessError::Io {
        what: format!("creating `{}`", path.display()),
        source,
    })
}

fn build_command(
    spec: &CommandSpec,
    supervisor: Option<&Supervision>,
    out: Option<File>,
) -> CommandWrap {
    let supervised = supervisor
        .map(|s| s.arguments(&spec.program, &spec.args, spec.stdin.as_ref().map(Vec::len)));
    let program = supervisor.map_or(&spec.program, |s| &s.program);
    let mut wrap = CommandWrap::with_new(program, |command| {
        command
            .args(supervised.as_ref().unwrap_or(&spec.args))
            .current_dir(&spec.cwd)
            .stdin(if spec.stdin.is_some() || supervised.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(out.map_or_else(Stdio::piped, Stdio::from))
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
            let value = match key {
                "GCM_INTERACTIVE" if spec.may_sign_in => "auto",
                _ => value,
            };
            command.env(key, value);
        }
    });
    // By default NOT using process-wrap's `KillOnDrop` wrapper (and no
    // kill-on-job-close): on normal completion we must leave background
    // daemons alone. `git status` with `core.fsmonitor=true` starts
    // `git fsmonitor--daemon`, which has to outlive the command. The job /
    // group is used only to kill the tree on timeout, cancellation or when
    // the `run` future is dropped (see `TreeGuard`).
    // `stop_with_parent` without a supervisor: with `KillOnDrop` the system
    // kills the job when its last handle closes, which includes our own end.
    #[cfg(windows)]
    {
        wrap.wrap(process_wrap::tokio::CreationFlags(CREATE_NO_WINDOW));
        if spec.stop_with_parent && supervisor.is_none() {
            wrap.wrap(process_wrap::tokio::KillOnDrop);
        }
        wrap.wrap(process_wrap::tokio::JobObject);
    }
    #[cfg(unix)]
    {
        wrap.wrap(process_wrap::tokio::ProcessGroup::leader());
        #[cfg(target_os = "linux")]
        if spec.stop_with_parent {
            wrap.wrap(process_wrap::tokio::PropagateThreadDeath::default());
        }
    }
    wrap
}

/// Owns the spawned child. If dropped while armed (the `run` future was
/// dropped mid-flight), kills the whole tree.
struct TreeGuard {
    /// `None` only while it is being dropped.
    child: Option<Box<dyn ChildWrapper>>,
    armed: bool,
}

impl TreeGuard {
    fn child(&mut self) -> &mut Box<dyn ChildWrapper> {
        self.child.as_mut().expect("present until dropped")
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TreeGuard {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        if self.armed {
            let _ = child.start_kill();
            return;
        }
        // The command has ended. With `KillOnDrop`, closing the job now would
        // kill what it left running, so the job stays open as long as we live.
        #[cfg(windows)]
        if !matches!(child.try_wait(), Ok(Some(_))) {
            drop(child.into_inner());
        }
    }
}

/// Once the direct child has exited, a pipe may only stay quiet this long
/// before we stop reading it. This is an idle timeout: every chunk of data
/// resets it, so a large tail is never cut. It only fires when a surviving
/// descendant still holds the pipe open (on Windows a detached grandchild can
/// inherit our pipe handles even with null stdio).
const POST_EXIT_IDLE: Duration = Duration::from_millis(500);

/// How long the end of a supervised command may take to arrive once the
/// supervisor is gone. Then the command counts as unwatched and is killed.
const END_WAIT: Duration = Duration::from_secs(1);

/// Why reading a pipe stopped before its end; the later ones are worse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Cut {
    No,
    /// The pipe stayed open and quiet after the child had exited. What the
    /// child itself wrote is complete.
    Idle,
    ReadFailed,
}

/// Reads `pipe` to EOF into `buf`, or up to the post-exit idle deadline or a
/// read error.
///
/// With `end` it stops where the supervisor says that the command ended; what
/// others still write after that is not part of the output.
///
/// Note: on Windows tokio reads child pipes with a blocking read on a worker
/// thread. When we stop at the idle deadline the in-flight read is abandoned
/// but its thread stays parked until the pipe-holding grandchild exits or
/// closes the pipe; it is harmless and bounded by that process's lifetime.
async fn drain<R: AsyncRead + Unpin>(
    pipe: &mut Option<R>,
    buf: &mut Vec<u8>,
    exited: &CancellationToken,
    mut end: Option<&mut End>,
    on_progress: Option<&OnProgress>,
) -> Cut {
    let Some(pipe) = pipe.as_mut() else {
        return Cut::No;
    };
    if end.as_ref().is_some_and(|end| end.code.is_some()) {
        return Cut::No;
    }
    let idle = tokio::time::sleep(POST_EXIT_IDLE);
    tokio::pin!(idle);
    let mut armed = false;
    let mut seen = buf.len();
    loop {
        tokio::select! {
            biased;
            read = pipe.read_buf(buf) => match read {
                Ok(0) => return Cut::No,
                Err(_) => return Cut::ReadFailed,
                Ok(read) => {
                    if let Some(on_progress) = on_progress {
                        seen = on_progress.look(buf, seen);
                    }
                    if let Some(end) = end.as_deref_mut() {
                        if end.take_from(buf, read) {
                            return Cut::No;
                        }
                        // What the supervisor wrote is here already, so more
                        // output only says that the command goes on.
                    } else if armed {
                        idle.as_mut().reset(tokio::time::Instant::now() + POST_EXIT_IDLE);
                    }
                }
            },
            () = exited.cancelled(), if !armed => {
                armed = true;
                let wait = if end.is_some() { END_WAIT } else { POST_EXIT_IDLE };
                idle.as_mut().reset(tokio::time::Instant::now() + wait);
            }
            () = &mut idle, if armed => return Cut::Idle,
        }
    }
}

/// Writes everything and closes the pipe, or gives it back to `keep_open`.
async fn write_stdin(
    pipe: Option<ChildStdin>,
    bytes: Option<Vec<u8>>,
    keep_open: bool,
) -> Option<ChildStdin> {
    let mut pipe = pipe?;
    // The child may exit without reading all input (broken pipe); that is fine.
    let _ = pipe.write_all(&bytes.unwrap_or_default()).await;
    if keep_open {
        let _ = pipe.flush().await;
        return Some(pipe);
    }
    let _ = pipe.shutdown().await;
    None
}

fn finish(code: i32, stdout: Vec<u8>, stderr: &[u8], cut: Cut, has_progress: bool) -> Output {
    let mut text = String::from_utf8_lossy(stderr).into_owned();
    if has_progress {
        text = progress::without(&text);
    }
    Output {
        truncated: cut != Cut::No,
        read_failed: cut == Cut::ReadFailed,
        code,
        stdout,
        stderr: redact(&text),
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
    // It takes the end of its stdin for the end of this process.
    let supervisor = supervisor_of(&spec);
    let out = output_file(&spec)?;
    let child = build_command(&spec, supervisor.as_ref(), out)
        .spawn()
        .map_err(|source| ProcessError::Spawn {
            program: spec.program.display().to_string(),
            source,
        })?;
    let mut guard = TreeGuard {
        child: Some(child),
        armed: true,
    };
    let supervised = supervisor.is_some();
    let mut end_out = supervisor.as_ref().map(Supervision::end);
    let mut end_err = end_out.clone();

    let stdin_pipe = guard.child().stdin().take();
    let mut stdout_pipe = guard.child().stdout().take();
    let mut stderr_pipe = guard.child().stderr().take();
    let stdin_bytes = spec.stdin.take();
    let on_progress = spec.on_progress.take();
    let has_progress = on_progress.is_some();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let exited = CancellationToken::new();

    let outcome = {
        let output = async {
            let (cut_out, cut_err) = tokio::join!(
                drain(
                    &mut stdout_pipe,
                    &mut stdout,
                    &exited,
                    end_out.as_mut(),
                    // The commands of Git LFS say it here, git on the other.
                    on_progress.as_ref()
                ),
                drain(
                    &mut stderr_pipe,
                    &mut stderr,
                    &exited,
                    end_err.as_mut(),
                    on_progress.as_ref()
                ),
            );
            cut_out.max(cut_err)
        };
        // Wait for the direct child only; the wrapper's own `wait` would
        // also wait for every descendant in the job / group.
        let exit = async {
            let status = guard.child().inner_mut().wait().await;
            exited.cancel();
            status
        };
        let input = write_stdin(stdin_pipe, stdin_bytes, supervised);
        let work = async {
            if !supervised {
                let (status, _, cut) = tokio::join!(exit, input, output);
                return (status.map(|s| Some(s.code().unwrap_or(-1))), cut);
            }
            // The output tells when the command has ended. The supervisor may
            // stay longer, for what the command left running.
            let watch = async {
                let _held = tokio::join!(exit, input);
                std::future::pending().await
            };
            let cut = tokio::select! {
                cut = output => cut,
                never = watch => never,
            };
            (Ok(None), cut)
        };
        tokio::select! {
            biased;
            () = cancel.cancelled() => Outcome::Cancelled,
            () = tokio::time::sleep(spec.timeout) => Outcome::TimedOut,
            (code, cut) = work => Outcome::Finished(code, cut),
        }
    };

    let failure = match outcome {
        Outcome::Finished(code, cut) => {
            let code = code.map_err(|source| {
                guard.disarm();
                ProcessError::Io {
                    what: "wait for process".to_owned(),
                    source,
                }
            })?;
            if let Some(code) = code.or_else(|| ended(&end_out, &end_err)) {
                guard.disarm();
                return Ok(finish(code, stdout, &stderr, cut, has_progress));
            }
            kill_tree(&mut guard).await;
            return Err(ProcessError::Unwatched);
        }
        Outcome::Cancelled => ProcessError::Cancelled,
        Outcome::TimedOut => ProcessError::Timeout {
            after: spec.timeout,
        },
    };
    // The command may have ended right as the cancel/timeout fired: report the
    // finished result instead of an error.
    let status = guard.child().inner_mut().try_wait().ok().flatten();
    if supervised || status.is_none() {
        kill_tree(&mut guard).await;
    }
    guard.disarm();
    exited.cancel();
    if !supervised && status.is_none() {
        return Err(failure);
    }
    // A supervisor may have said so in output that is not read yet.
    let (cut_out, cut_err) = tokio::join!(
        drain(
            &mut stdout_pipe,
            &mut stdout,
            &exited,
            end_out.as_mut(),
            None
        ),
        drain(
            &mut stderr_pipe,
            &mut stderr,
            &exited,
            end_err.as_mut(),
            on_progress.as_ref()
        ),
    );
    let code = if supervised {
        ended(&end_out, &end_err)
    } else {
        status.map(|s| s.code().unwrap_or(-1))
    };
    match code {
        Some(code) => Ok(finish(
            code,
            stdout,
            &stderr,
            cut_out.max(cut_err),
            has_progress,
        )),
        None => Err(failure),
    }
}

/// The exit code, if both pipes were read up to the end of the command.
fn ended(out: &Option<End>, err: &Option<End>) -> Option<i32> {
    err.as_ref()?.code.and(out.as_ref()?.code)
}

/// Kills the job object / process group and reaps the direct child.
async fn kill_tree(guard: &mut TreeGuard) {
    let _ = guard.child().start_kill();
    let _ = guard.child().inner_mut().wait().await;
    guard.disarm();
}

#[cfg(test)]
mod tests {
    use std::{
        pin::Pin,
        task::{Context, Poll},
    };

    use tokio::io::ReadBuf;

    use super::*;

    /// Gives some output, then fails.
    struct Broken(bool);

    impl AsyncRead for Broken {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            if self.0 {
                return Poll::Ready(Err(io::Error::other("broken")));
            }
            self.0 = true;
            buf.put_slice(b"some");
            Poll::Ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn a_pipe_that_cannot_be_read_is_not_the_whole_output() {
        let mut out = Vec::new();
        let cut = drain(
            &mut Some(Broken(false)),
            &mut out,
            &CancellationToken::new(),
            None,
            None,
        )
        .await;
        assert_eq!(out, b"some");
        assert_eq!(cut, Cut::ReadFailed);
        let out = finish(0, out, b"", cut, false);
        assert!(out.truncated && out.read_failed);
        let out = finish(0, Vec::new(), b"", Cut::Idle, false);
        assert!(out.truncated && !out.read_failed);
        assert!(!finish(0, Vec::new(), b"", Cut::No, false).truncated);
    }
}
