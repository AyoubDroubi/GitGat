mod support;

use std::time::{Duration, Instant};

use gitgat_git::{Branch, GitCli, GitError};
use gitgat_process::ProcessError;
use support::TestRepo;
use tokio_util::sync::CancellationToken;

async fn open(path: &std::path::Path) -> GitCli {
    GitCli::open(path, &CancellationToken::new()).await.unwrap()
}

async fn branch(cli: &GitCli, name: &str) -> Branch {
    cli.branches(&CancellationToken::new())
        .await
        .unwrap()
        .into_iter()
        .find(|b| b.name == name)
        .unwrap_or_else(|| panic!("branch `{name}` not found"))
}

#[tokio::test]
async fn create_branch_does_not_switch() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = open(repo.work.path()).await;
    cli.create_branch("feature/hero", "main", &cancel)
        .await
        .unwrap();
    let hero = branch(&cli, "feature/hero").await;
    assert!(!hero.is_head);
    assert!(hero.upstream.is_none());
    let main = branch(&cli, "main").await;
    assert!(main.is_head);
    assert_eq!(main.upstream.as_deref(), Some("origin/main"));
    assert_eq!((main.ahead, main.behind), (0, 0));
}

#[tokio::test]
async fn create_branch_rejects_bad_names_and_starts() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = open(repo.work.path()).await;
    for bad in ["bad..name", "-x", "", "a b", "@{-1}"] {
        match cli.create_branch(bad, "main", &cancel).await {
            Err(GitError::InvalidRefName(n)) => assert_eq!(n, bad),
            other => panic!("`{bad}`: unexpected {other:?}"),
        }
    }
    for bad_start in ["no-such-ref", "--all"] {
        match cli.create_branch("ok", bad_start, &cancel).await {
            Err(GitError::InvalidRefName(n)) => assert_eq!(n, bad_start),
            other => panic!("`{bad_start}`: unexpected {other:?}"),
        }
    }
    assert_eq!(cli.branches(&cancel).await.unwrap().len(), 1);
}

#[tokio::test]
async fn switch_blocked_by_tracked_changes_but_not_untracked() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = open(repo.work.path()).await;
    cli.create_branch("feature/hero", "main", &cancel)
        .await
        .unwrap();

    repo.write("README.md", b"# modified\n");
    assert!(matches!(
        cli.switch("feature/hero", &cancel).await,
        Err(GitError::DirtyWorktree)
    ));
    // a staged-only change is dirty too
    repo.git(&["add", "--", "README.md"]);
    assert!(matches!(
        cli.switch("feature/hero", &cancel).await,
        Err(GitError::DirtyWorktree)
    ));
    repo.git(&["restore", "--staged", "--worktree", "--", "README.md"]);

    repo.write("new-untracked.txt", b"x");
    cli.switch("feature/hero", &cancel).await.unwrap();
    assert!(branch(&cli, "feature/hero").await.is_head);
}

#[tokio::test]
async fn delete_unmerged_branch_is_refused() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = open(repo.work.path()).await;
    cli.create_branch("wip", "main", &cancel).await.unwrap();
    repo.git(&["switch", "wip"]);
    repo.write("wip.txt", b"w");
    repo.git(&["add", "--", "wip.txt"]);
    repo.git(&["commit", "-m", "wip"]);
    repo.git(&["switch", "main"]);

    match cli.delete_branch("wip", &cancel).await {
        Err(GitError::Process(ProcessError::Failed { .. })) => {}
        other => panic!("unexpected {other:?}"),
    }
    branch(&cli, "wip").await;

    // a merged branch deletes fine
    cli.create_branch("merged", "main", &cancel).await.unwrap();
    cli.delete_branch("merged", &cancel).await.unwrap();
    let branches = cli.branches(&cancel).await.unwrap();
    assert!(!branches.iter().any(|b| b.name == "merged"));
}

#[tokio::test]
async fn two_clones_fetch_behind_and_ff_pull() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let a = open(repo.work.path()).await;
    let second = repo.clone_second();
    let b = open(second.work.path()).await;

    repo.write("a.txt", b"from a");
    repo.git(&["add", "--", "a.txt"]);
    repo.git(&["commit", "-m", "from a"]);
    a.push("main", false, &cancel).await.unwrap();

    b.fetch(&cancel).await.unwrap();
    let main = branch(&b, "main").await;
    assert_eq!((main.ahead, main.behind), (0, 1));

    b.pull(&cancel).await.unwrap();
    assert!(second.work.path().join("a.txt").exists());
    let main = branch(&b, "main").await;
    assert_eq!((main.ahead, main.behind), (0, 0));
}

#[tokio::test]
async fn divergent_pull_fails_and_head_is_unchanged() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let a = open(repo.work.path()).await;
    let second = repo.clone_second();
    let b = open(second.work.path()).await;

    repo.write("a.txt", b"from a");
    repo.git(&["add", "--", "a.txt"]);
    repo.git(&["commit", "-m", "from a"]);
    a.push("main", false, &cancel).await.unwrap();

    second.write("b.txt", b"from b");
    second.git(&["add", "--", "b.txt"]);
    second.git(&["commit", "-m", "from b"]);
    let before = second.git(&["rev-parse", "HEAD"]);

    b.fetch(&cancel).await.unwrap();
    let main = branch(&b, "main").await;
    assert_eq!((main.ahead, main.behind), (1, 1));

    match b.pull(&cancel).await {
        Err(GitError::Process(ProcessError::Failed { .. })) => {}
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(second.git(&["rev-parse", "HEAD"]), before);
    assert!(!second.work.path().join("a.txt").exists());
}

#[tokio::test]
async fn push_sets_upstream_and_gone_upstream_is_reported() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = open(repo.work.path()).await;
    cli.create_branch("topic", "main", &cancel).await.unwrap();
    cli.push("topic", true, &cancel).await.unwrap();
    let topic = branch(&cli, "topic").await;
    assert_eq!(topic.upstream.as_deref(), Some("origin/topic"));

    // delete it remotely (test setup, via git directly), then fetch --prune
    repo.git(&["push", "origin", "--delete", "topic"]);
    cli.fetch(&cancel).await.unwrap();
    let topic = branch(&cli, "topic").await;
    assert_eq!(topic.upstream.as_deref(), Some("origin/topic"));
    assert_eq!((topic.ahead, topic.behind), (0, 0));
}

#[tokio::test]
async fn push_to_unreachable_remote_errors_quickly() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = open(repo.work.path()).await;
    repo.git(&[
        "remote",
        "set-url",
        "--push",
        "origin",
        "https://127.0.0.1:9/x.git",
    ]);
    let start = Instant::now();
    let result = cli.push("main", false, &cancel).await;
    assert!(result.is_err(), "{result:?}");
    assert!(
        start.elapsed() < Duration::from_secs(30),
        "took {:?}",
        start.elapsed()
    );
}
