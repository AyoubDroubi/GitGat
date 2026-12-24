//! The real program, started the way `barrage-process` starts it to watch over
//! a git command: it must run that command, and never become the app.
#![cfg(windows)]

use std::{
    path::Path,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

fn supervised(args: &[&str], cwd: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_barrage-gate"));
    command
        .args(["--barrage-supervise", "stay", "WORD", "-"])
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// The app itself never ends on its own, so an answer means it did not start.
fn finish(mut command: Command) -> Output {
    let mut child = command.spawn().unwrap();
    let pipe = child.stdin.take();
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > Duration::from_secs(30) {
            child.kill().unwrap();
            panic!("still running: the app started instead of the command");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(pipe);
    child.wait_with_output().unwrap()
}

#[test]
fn it_runs_the_command_and_passes_on_output_and_exit_code() {
    let dir = tempfile::tempdir().unwrap();
    let out = finish(supervised(&["git", "--version"], dir.path()));
    assert!(out.status.success());
    assert!(out.stdout.starts_with(b"git version"));
    let out = finish(supervised(&["git", "rev-parse", "HEAD"], dir.path()));
    assert_eq!(out.status.code(), Some(128));
    assert!(out.stderr.starts_with(b"fatal: "));
    // So the app knows the end and the exit code while the supervisor stays.
    for output in [&out.stdout, &out.stderr] {
        assert!(output.ends_with(b"\0barrage-end WORD 128\n"));
    }
}

#[test]
fn the_command_ends_when_the_app_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let beat = dir.path().join("beat");
    let read = || std::fs::read(&beat).unwrap_or_default();
    let alias = "alias.beat=!while :; do echo x >> beat; sleep 0.1; done";
    let mut child = supervised(&["git", "-c", alias, "beat"], dir.path())
        .spawn()
        .unwrap();
    // The app holds the other end; the system closes it when the app ends.
    let pipe = child.stdin.take();
    let started = Instant::now();
    while read().len() < 6 {
        assert!(started.elapsed() < Duration::from_secs(30), "never started");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(child.try_wait().unwrap().is_none());
    drop(pipe);
    child.wait().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let before = read();
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(read(), before, "the command goes on");
}
