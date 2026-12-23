mod support;

use std::time::{Duration, Instant};

use barrage_git::{Branch, GitCli, GitError};
use barrage_process::ProcessError;
use support::TestRepo;
use tokio_util::sync::CancellationToken;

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
    let cli = repo.cli().await;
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
    let cli = repo.cli().await;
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
    let cli = repo.cli().await;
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
    let cli = repo.cli().await;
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
    let a = repo.cli().await;
    let second = repo.clone_second();
    let b = repo.cli_at(second.work.path()).await;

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
    let a = repo.cli().await;
    let second = repo.clone_second();
    let b = repo.cli_at(second.work.path()).await;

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
    let cli = repo.cli().await;
    cli.create_branch("topic", "main", &cancel).await.unwrap();
    cli.push("topic", true, &cancel).await.unwrap();
    let topic = branch(&cli, "topic").await;
    assert_eq!(topic.upstream.as_deref(), Some("origin/topic"));
    assert!(!topic.gone);

    // delete it remotely (test setup, via git directly), then fetch --prune
    repo.git(&["push", "origin", "--delete", "topic"]);
    cli.fetch(&cancel).await.unwrap();
    let topic = branch(&cli, "topic").await;
    assert_eq!(topic.upstream.as_deref(), Some("origin/topic"));
    assert_eq!((topic.ahead, topic.behind), (0, 0));
    assert!(topic.gone);
    assert!(!branch(&cli, "main").await.gone);
}

#[tokio::test]
async fn push_to_unreachable_remote_errors_quickly() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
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

#[tokio::test]
async fn branch_names_are_exact_when_a_tag_shares_the_name() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    repo.git(&["tag", "main"]);

    let names: Vec<String> = cli
        .branches(&cancel)
        .await
        .unwrap()
        .into_iter()
        .map(|b| b.name)
        .collect();
    assert_eq!(names, ["main"]);
    assert_eq!(
        branch(&cli, "main").await.upstream.as_deref(),
        Some("origin/main")
    );

    cli.create_branch("feature/x", "main", &cancel)
        .await
        .unwrap();
    cli.switch("feature/x", &cancel).await.unwrap();
    cli.switch("main", &cancel).await.unwrap();
    cli.delete_branch("feature/x", &cancel).await.unwrap();
}

#[tokio::test]
async fn switch_and_delete_validate_names() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    for bad in ["@{-1}", "bad..name", "-x", ""] {
        assert!(
            matches!(cli.delete_branch(bad, &cancel).await, Err(GitError::InvalidRefName(ref n)) if n == bad),
            "delete `{bad}`"
        );
        assert!(
            matches!(cli.switch(bad, &cancel).await, Err(GitError::InvalidRefName(ref n)) if n == bad),
            "switch `{bad}`"
        );
    }
}

#[tokio::test]
async fn pull_without_upstream_errors_and_head_is_unchanged() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    cli.create_branch("local-only", "main", &cancel)
        .await
        .unwrap();
    repo.git(&["switch", "local-only"]);
    let before = repo.git(&["rev-parse", "HEAD"]);
    assert!(cli.pull(&cancel).await.is_err());
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), before);
}

#[tokio::test]
async fn delete_checked_out_branch_is_refused() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    assert!(cli.delete_branch("main", &cancel).await.is_err());
    assert!(branch(&cli, "main").await.is_head);
}

#[tokio::test]
async fn start_point_prefers_branch_over_same_named_tag() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    repo.write("c2.txt", b"2");
    repo.git(&["add", "--", "c2.txt"]);
    repo.git(&["commit", "-m", "c2"]);
    repo.git(&["tag", "main"]);
    repo.write("c3.txt", b"3");
    repo.git(&["add", "--", "c3.txt"]);
    repo.git(&["commit", "-m", "c3"]);

    cli.create_branch("x", "main", &cancel).await.unwrap();
    assert_eq!(
        repo.git(&["rev-parse", "refs/heads/x"]),
        repo.git(&["rev-parse", "refs/heads/main"])
    );
    assert_ne!(
        repo.git(&["rev-parse", "refs/heads/x"]),
        repo.git(&["rev-parse", "refs/tags/main"])
    );
}

#[tokio::test]
async fn start_point_from_remote_branch_tracks_it() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    cli.create_branch("x", "origin/main", &cancel)
        .await
        .unwrap();
    let x = branch(&cli, "x").await;
    assert_eq!(x.upstream.as_deref(), Some("origin/main"));
    // plain local start does not track
    cli.create_branch("y", "main", &cancel).await.unwrap();
    assert!(branch(&cli, "y").await.upstream.is_none());
}

#[tokio::test]
async fn non_exact_remote_start_creates_untracked_branch_atomically() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    repo.write("c2.txt", b"2");
    repo.git(&["add", "--", "c2.txt"]);
    repo.git(&["commit", "-m", "c2"]);
    repo.git(&["push", "origin", "main"]);

    cli.create_branch("y", "origin/main~1", &cancel)
        .await
        .unwrap();
    assert_eq!(
        repo.git(&["rev-parse", "refs/heads/y"]),
        repo.git(&["rev-parse", "origin/main~1"])
    );
    assert!(branch(&cli, "y").await.upstream.is_none());
}

#[tokio::test]
async fn exact_remote_start_tracks_even_with_same_named_tag() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    repo.git(&["tag", "origin/main"]);
    cli.create_branch("z", "origin/main", &cancel)
        .await
        .unwrap();
    assert_eq!(
        branch(&cli, "z").await.upstream.as_deref(),
        Some("origin/main")
    );
}

#[tokio::test]
async fn refs_lists_branches_remotes_and_peeled_tags() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    let head = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    repo.git(&["tag", "light"]);
    repo.git(&["tag", "-a", "annotated", "-m", "release"]);
    repo.git(&["branch", "other"]);

    let refs = cli.refs(&cancel).await.unwrap();
    let find = |name: &str| {
        refs.iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("no ref {name}: {refs:?}"))
    };
    assert_eq!(find("refs/heads/main").target, head);
    assert!(find("refs/heads/main").is_head);
    assert!(!find("refs/heads/other").is_head);
    assert_eq!(find("refs/remotes/origin/main").target, head);
    assert_eq!(find("refs/tags/light").target, head);
    assert_eq!(
        find("refs/tags/annotated").target,
        head,
        "annotated tags are peeled to the commit"
    );
    assert!(
        refs.iter().all(|r| !r.name.ends_with("/HEAD")),
        "the origin/HEAD symref is not a label: {refs:?}"
    );
}
