//! What moves file contents is not stopped by the limit for questions.

mod support;

use std::time::Duration;

use barrage_core::RepoPath;
use barrage_git::GitCli;
use support::TestRepo;
use tokio_util::sync::CancellationToken;

const READ: Duration = Duration::from_secs(5);
/// Longer than `READ`, in shell.
const SLOW: &str = "sleep 8";

fn never() -> CancellationToken {
    CancellationToken::new()
}

async fn cli(repo: &TestRepo) -> GitCli {
    repo.cli().await.with_limits(READ, Duration::from_secs(120))
}

fn hook(repo: &TestRepo, name: &str) {
    repo.write(
        &format!(".git/hooks/{name}"),
        format!("#!/bin/sh\n{SLOW}\n").as_bytes(),
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = repo.work.path().join(".git/hooks").join(name);
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// Files named `*.big` take long to stage (`clean`) or to write (`smudge`).
fn slow_filter(repo: &TestRepo, which: &str) {
    repo.git(&[
        "config",
        &format!("filter.slow.{which}"),
        &format!("{SLOW}; cat"),
    ]);
    repo.write(".git/info/attributes", b"*.big filter=slow\n");
}

fn slow_server(repo: &TestRepo) {
    let command = format!("{SLOW}; git-upload-pack");
    repo.git(&["config", "remote.origin.uploadpack", &command]);
}

fn big() -> Vec<RepoPath> {
    vec![RepoPath::parse("a.big").unwrap()]
}

#[tokio::test]
async fn a_slow_fetch_and_pull_arrive() {
    let repo = TestRepo::new();
    slow_server(&repo);
    let cli = cli(&repo).await;
    cli.fetch(&never()).await.unwrap();
    cli.pull(&never()).await.unwrap();
}

#[tokio::test]
async fn a_slow_push_arrives() {
    let repo = TestRepo::new();
    repo.git(&["commit", "--allow-empty", "-m", "more"]);
    hook(&repo, "pre-push");
    cli(&repo)
        .await
        .push("main", false, &never())
        .await
        .unwrap();
    assert_eq!(
        repo.git(&["rev-parse", "main"]),
        repo.git(&["rev-parse", "origin/main"])
    );
}

#[tokio::test]
async fn a_big_file_is_staged_and_committed() {
    let repo = TestRepo::new();
    slow_filter(&repo, "clean");
    hook(&repo, "pre-commit");
    repo.write("a.big", b"asset");
    let cli = cli(&repo).await;
    cli.stage(&big(), &never()).await.unwrap();
    cli.commit("asset", &never()).await.unwrap();
    assert_eq!(repo.git(&["show", "HEAD:a.big"]), "asset");
}

#[tokio::test]
async fn a_big_file_is_written_by_switch_and_discard() {
    let repo = TestRepo::new();
    repo.git(&["switch", "-c", "art"]);
    repo.write("a.big", b"asset");
    repo.git(&["add", "a.big"]);
    repo.git(&["commit", "-m", "asset"]);
    repo.git(&["switch", "main"]);
    slow_filter(&repo, "smudge");
    let cli = cli(&repo).await;
    cli.switch("art", &never()).await.unwrap();
    repo.write("a.big", b"edited");
    cli.discard(&big(), &never()).await.unwrap();
    let text = std::fs::read(repo.work.path().join("a.big")).unwrap();
    assert_eq!(text, b"asset");
}

#[tokio::test]
async fn what_never_ends_is_still_stopped() {
    let repo = TestRepo::new();
    slow_server(&repo);
    let cli = repo.cli().await.with_limits(READ, Duration::from_secs(1));
    let err = cli.fetch(&never()).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "timeout", "{err}");
}
