use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use barrage_process::{CommandSpec, ProcessError, redact, run};
use tokio_util::sync::CancellationToken;

fn helper() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_barrage-test-helper"))
}

fn cwd() -> PathBuf {
    std::env::current_dir().expect("cwd")
}

#[tokio::test]
async fn runs_git_version() {
    let out = run(
        CommandSpec::new("git", cwd()).arg("--version"),
        &CancellationToken::new(),
    )
    .await
    .expect("git runs");
    assert_eq!(out.code, 0);
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("git version"));
}

#[tokio::test]
async fn sets_prompt_free_environment() {
    for (name, expected) in [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GCM_INTERACTIVE", "never"),
        ("LC_ALL", "C"),
        ("SSH_ASKPASS_REQUIRE", "never"),
    ] {
        let out = run(
            CommandSpec::new(helper(), cwd()).args(["env", name]),
            &CancellationToken::new(),
        )
        .await
        .expect("helper runs");
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{name}");
    }
}

/// Repository-redirecting variables a parent may have exported (e.g. when
/// Barrage Gate is launched from a git hook or an IDE terminal).
const POISON_ENV: [(&str, &str); 16] = [
    ("GIT_NAMESPACE", "elsewhere"),
    ("GIT_ATTR_SOURCE", "elsewhere"),
    ("GIT_ALTERNATE_OBJECT_DIRECTORIES", "/elsewhere/objects"),
    ("GIT_COMMON_DIR", "/elsewhere/.git"),
    ("GIT_LITERAL_PATHSPECS", "1"),
    ("GIT_GLOB_PATHSPECS", "1"),
    ("GIT_NOGLOB_PATHSPECS", "1"),
    ("GIT_ICASE_PATHSPECS", "1"),
    ("GIT_DIR", "/elsewhere/.git"),
    ("GIT_WORK_TREE", "/elsewhere"),
    ("GIT_INDEX_FILE", "/elsewhere/index"),
    ("GIT_OBJECT_DIRECTORY", "/elsewhere/objects"),
    ("GIT_CONFIG_PARAMETERS", "'core.hookspath'='/evil'"),
    ("GIT_CONFIG_COUNT", "1"),
    ("GIT_CONFIG_KEY_0", "core.hooksPath"),
    ("GIT_CONFIG_VALUE_0", "/evil"),
];

const SCRUB_CHILD: &str = "BARRAGE_SCRUB_CHILD";

/// Runs the real assertions in a re-invocation of this test binary whose
/// environment carries [`POISON_ENV`], so the test never mutates its own
/// (multi-threaded) process environment.
#[test]
fn inherited_repository_env_is_removed_from_children() {
    if std::env::var_os(SCRUB_CHILD).is_some() {
        scrub_child_assertions();
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "inherited_repository_env_is_removed_from_children",
            "--nocapture",
            "--test-threads=1",
        ])
        .envs(POISON_ENV)
        .env(SCRUB_CHILD, "1")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("1 passed"),
        "child did not run the test: {text}"
    );
}

fn scrub_child_assertions() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        for (name, _) in POISON_ENV {
            assert!(std::env::var_os(name).is_some(), "{name} not inherited");
            let out = run(
                CommandSpec::new(helper(), cwd()).args(["env", name]),
                &CancellationToken::new(),
            )
            .await
            .expect("helper runs");
            assert_eq!(String::from_utf8_lossy(&out.stdout), "<unset>", "{name}");
        }
        // An explicit CommandSpec value still reaches the child.
        let out = run(
            CommandSpec::new(helper(), cwd())
                .env("GIT_INDEX_FILE", "explicit")
                .args(["env", "GIT_INDEX_FILE"]),
            &CancellationToken::new(),
        )
        .await
        .expect("helper runs");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "explicit");
    });
}

#[tokio::test]
async fn caller_cannot_override_prompt_free_environment() {
    let out = run(
        CommandSpec::new(helper(), cwd())
            .env("GIT_TERMINAL_PROMPT", "1")
            .env("BARRAGE_CUSTOM", "yes")
            .args(["env", "GIT_TERMINAL_PROMPT"]),
        &CancellationToken::new(),
    )
    .await
    .expect("helper runs");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "0");

    let out = run(
        CommandSpec::new(helper(), cwd())
            .env("BARRAGE_CUSTOM", "yes")
            .args(["env", "BARRAGE_CUSTOM"]),
        &CancellationToken::new(),
    )
    .await
    .expect("helper runs");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "yes");
}

#[tokio::test]
async fn times_out_and_returns_quickly() {
    let started = Instant::now();
    let result = run(
        CommandSpec::new(helper(), cwd())
            .args(["sleep", "60000"])
            .timeout(Duration::from_millis(200)),
        &CancellationToken::new(),
    )
    .await;
    assert!(
        matches!(result, Err(ProcessError::Timeout { .. })),
        "{result:?}"
    );
    // Generous for a loaded Windows box (Defender); still far below the
    // 60 s the child would sleep without the timeout.
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[cfg(windows)]
fn pid_exists(pid: u32) -> bool {
    // `tasklist` prints a CSV row containing the quoted PID when it exists, and an
    // informational "No tasks are running" message otherwise.
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .expect("tasklist");
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

#[cfg(unix)]
fn pid_exists(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

async fn wait_for_pid(pidfile: &Path) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(text) = std::fs::read_to_string(pidfile)
            && let Ok(pid) = text.trim().parse()
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "helper never wrote its pid");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn cancel_kills_the_process() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pidfile = dir.path().join("pid");
    let cancel = CancellationToken::new();
    let spec = CommandSpec::new(helper(), cwd())
        .arg("sleep")
        .arg("60000")
        .arg(&pidfile)
        .timeout(Duration::from_secs(30));
    let task = tokio::spawn({
        let cancel = cancel.clone();
        async move { run(spec, &cancel).await }
    });

    let pid = wait_for_pid(&pidfile).await;
    assert!(pid_exists(pid), "helper should be alive before cancel");
    tokio::time::sleep(Duration::from_millis(100)).await;

    let started = Instant::now();
    cancel.cancel();
    let result = task.await.expect("join");
    assert!(matches!(result, Err(ProcessError::Cancelled)), "{result:?}");
    // Generous for a loaded Windows box; far below the 30 s timeout and the
    // 60 s sleep, so a cancel that does not kill still fails.
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(!pid_exists(pid), "helper pid {pid} must be gone");
}

#[tokio::test]
async fn already_cancelled_token_returns_cancelled() {
    let cancel = CancellationToken::new();
    cancel.cancel();
    let result = run(
        CommandSpec::new(helper(), cwd()).args(["sleep", "10000"]),
        &cancel,
    )
    .await;
    assert!(matches!(result, Err(ProcessError::Cancelled)), "{result:?}");
}

#[tokio::test]
async fn feeds_stdin() {
    let out = run(
        CommandSpec::new("git", cwd())
            .args(["hash-object", "--stdin"])
            .stdin(b"hello\n".to_vec()),
        &CancellationToken::new(),
    )
    .await
    .expect("git runs");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "ce013625030ba8dba906f756967f9e9ca394464a"
    );
}

#[tokio::test]
async fn nonzero_exit_is_ok_until_ensure_success() {
    let out = run(
        CommandSpec::new("git", cwd()).args(["definitely-not-a-git-command"]),
        &CancellationToken::new(),
    )
    .await
    .expect("run returns Ok for any exit code");
    assert_ne!(out.code, 0);
    match out.ensure_success("git bogus") {
        Err(ProcessError::Failed { what, code, stderr }) => {
            assert_eq!(what, "git bogus");
            assert_ne!(code, 0);
            assert!(!stderr.is_empty());
        }
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[tokio::test]
async fn missing_program_is_a_spawn_error() {
    let result = run(
        CommandSpec::new("barrage-no-such-program-xyz", cwd()),
        &CancellationToken::new(),
    )
    .await;
    assert!(
        matches!(result, Err(ProcessError::Spawn { .. })),
        "{result:?}"
    );
}

#[test]
fn redact_masks_secrets() {
    let clean = redact("https://user:ghp_abc123@github.com x");
    assert!(!clean.contains("ghp_abc123"), "{clean}");
    let clean = redact("Authorization: Bearer eyJhbGciOi");
    assert!(!clean.contains("eyJhbGciOi"), "{clean}");
    assert!(clean.contains("Bearer ***"), "{clean}");
}

#[tokio::test]
async fn cancel_kills_grandchildren() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pidfile = dir.path().join("grandchild.pid");
    let cancel = CancellationToken::new();
    let spec = CommandSpec::new(helper(), cwd())
        .arg("spawn")
        .arg("10000")
        .arg(&pidfile)
        .timeout(Duration::from_secs(30));
    let task = tokio::spawn({
        let cancel = cancel.clone();
        async move { run(spec, &cancel).await }
    });

    let pid = wait_for_pid(&pidfile).await;
    assert!(pid_exists(pid), "grandchild should be alive before cancel");
    cancel.cancel();
    let result = task.await.expect("join");
    assert!(matches!(result, Err(ProcessError::Cancelled)), "{result:?}");
    // Job object / process group termination is immediate; allow a brief settle.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!pid_exists(pid), "grandchild pid {pid} must be gone");
}

#[tokio::test]
async fn askpass_variables_are_blanked_even_if_caller_sets_them() {
    for name in ["GIT_ASKPASS", "SSH_ASKPASS"] {
        let out = run(
            CommandSpec::new(helper(), cwd())
                .env(name, "/some/askpass")
                .args(["env", name]),
            &CancellationToken::new(),
        )
        .await
        .expect("helper runs");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "", "{name}");
    }
}

fn kill_pid(pid: u32) {
    #[cfg(windows)]
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .output();
    #[cfg(unix)]
    let _ = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .output();
}

#[tokio::test]
async fn background_daemon_does_not_block_or_get_killed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pidfile = dir.path().join("daemon.pid");
    let started = Instant::now();
    let result = run(
        CommandSpec::new(helper(), cwd())
            .arg("detach")
            .arg("30000")
            .arg(&pidfile)
            .timeout(Duration::from_secs(60)),
        &CancellationToken::new(),
    )
    .await;
    assert!(result.is_ok(), "{result:?}");
    // The daemon lives 30 s; 10 s is generous for a loaded Windows box and
    // still proves run did not wait for it.
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "run waited for the daemon"
    );

    let pid = wait_for_pid(&pidfile).await;
    let alive = pid_exists(pid);
    kill_pid(pid);
    assert!(
        alive,
        "detached grandchild must survive a normal completion"
    );
}

#[tokio::test]
async fn dropping_the_future_kills_the_tree() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pidfile = dir.path().join("drop.pid");
    let spec = CommandSpec::new(helper(), cwd())
        .arg("sleep")
        .arg("10000")
        .arg(&pidfile)
        .timeout(Duration::from_secs(30));
    let cancel = CancellationToken::new();
    let task = tokio::spawn(async move { run(spec, &cancel).await });
    let pid = wait_for_pid(&pidfile).await;
    task.abort();
    let _ = task.await;
    // Poll until the tree is gone (up to ~5 s): a single sample after a fixed
    // delay is flaky when the machine is loaded.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut alive = pid_exists(pid);
    while alive && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
        alive = pid_exists(pid);
    }
    if alive {
        kill_pid(pid);
    }
    assert!(
        !alive,
        "pid {pid} must be killed when the run future is dropped"
    );
}

fn assert_pattern(data: &[u8], len: usize) {
    assert_eq!(data.len(), len, "output length");
    assert!(
        data.iter().enumerate().all(|(i, b)| *b == (i % 251) as u8),
        "output pattern corrupted"
    );
}

#[tokio::test]
async fn large_output_is_complete_and_not_truncated_at_eof() {
    const LEN: usize = 8 * 1024 * 1024;
    let out = run(
        CommandSpec::new(helper(), cwd())
            .args(["flood", &LEN.to_string(), "0"])
            .timeout(Duration::from_secs(30)),
        &CancellationToken::new(),
    )
    .await
    .expect("helper runs");
    assert_pattern(&out.stdout, LEN);
    assert!(!out.truncated);
}

#[tokio::test]
async fn large_tail_survives_a_pipe_holding_grandchild_and_is_flagged() {
    // The grandchild keeps stdout open for 15 s, so EOF never arrives and the
    // post-exit idle timeout ends the capture. All 8 MiB must still be read
    // (the idle timer resets on every chunk) and `truncated` must say that EOF
    // was not seen. Finishing well before the holder exits proves the idle
    // timeout (not EOF) ended the read; 10 s is generous for a loaded box.
    const LEN: usize = 8 * 1024 * 1024;
    let started = Instant::now();
    let out = run(
        CommandSpec::new(helper(), cwd())
            .args(["flood", &LEN.to_string(), "15000"])
            .timeout(Duration::from_secs(30)),
        &CancellationToken::new(),
    )
    .await
    .expect("helper runs");
    assert_pattern(&out.stdout, LEN);
    assert!(out.truncated, "pipe was held open; EOF was not observed");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "idle timeout did not fire"
    );
}

/// A command that must end with this process still leaves alone what it
/// started in the background, once it has ended well itself.
#[tokio::test]
async fn a_background_program_outlives_a_command_that_ends_with_its_parent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pidfile = dir.path().join("background.pid");
    run(
        CommandSpec::new(helper(), cwd())
            .args(["detach", "30000"])
            .arg(&pidfile)
            .stop_with_parent(),
        &CancellationToken::new(),
    )
    .await
    .expect("helper runs");
    let pid = wait_for_pid(&pidfile).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let alive = pid_exists(pid);
    kill_pid(pid);
    assert!(alive, "background program was killed");
}
