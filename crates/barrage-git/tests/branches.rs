mod support;

use std::time::{Duration, Instant};

use barrage_git::{Branch, FileState, GitCli, GitError, GitErrorKind};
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

// ---- names that differ only in case ---------------------------------------

/// The stable name of the failure; panics if the call worked.
fn code<T: std::fmt::Debug>(result: Result<T, GitError>) -> &'static str {
    result.unwrap_err().kind().as_str()
}

fn local_branches(repo: &TestRepo) -> Vec<String> {
    repo.git(&["for-each-ref", "refs/heads", "--format=%(refname:lstrip=2)"])
        .lines()
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn delete_never_takes_a_branch_for_another_spelling() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    let other = tempfile::tempdir().unwrap();
    let other_path = other.path().join("w").to_str().unwrap().to_owned();
    repo.git(&["worktree", "add", "-b", "side", &other_path]);

    for name in ["MAIN", "Side"] {
        assert_eq!(
            code(cli.delete_branch(name, &cancel).await),
            "branch_case_mismatch",
            "{name}"
        );
    }
    assert_eq!(local_branches(&repo), ["main", "side"]);
    cli.delete_branch("nope", &cancel).await.unwrap_err();
}

/// Another tool may have put HEAD on another spelling; git then no longer
/// sees that the branch is checked out.
#[cfg(windows)]
#[tokio::test]
async fn delete_protects_a_checkout_under_another_spelling() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    let other = tempfile::tempdir().unwrap();
    let other_path = other.path().join("w").to_str().unwrap().to_owned();
    repo.git(&["worktree", "add", "-b", "side", &other_path]);
    repo.git(&["-C", &other_path, "symbolic-ref", "HEAD", "refs/heads/SIDE"]);
    assert_eq!(
        code(cli.delete_branch("side", &cancel).await),
        "branch_in_use"
    );
    assert_eq!(local_branches(&repo), ["main", "side"]);
}

/// A packed `feature` and a loose `FEATURE` share one file name: deleting one
/// deletes both.
#[cfg(windows)]
#[tokio::test]
async fn two_branches_that_share_a_file_name_are_left_alone() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    repo.git(&["branch", "feature"]);
    repo.git(&["pack-refs", "--all"]);
    repo.git(&["branch", "FEATURE"]);
    for name in ["feature", "FEATURE"] {
        assert_eq!(
            code(cli.delete_branch(name, &cancel).await),
            "branch_case_mismatch"
        );
        assert_eq!(
            code(cli.switch(name, &cancel).await),
            "branch_case_mismatch"
        );
    }
    assert_eq!(local_branches(&repo), ["FEATURE", "feature", "main"]);
}

#[tokio::test]
async fn switch_refuses_another_spelling() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    repo.git(&["push", "origin", "main:refs/heads/topic"]);
    repo.git(&["fetch"]);
    repo.git(&["switch", "-c", "work"]);
    // `topic` exists only on origin; git would create a local `TOPIC` for it.
    for name in ["MAIN", "TOPIC"] {
        let err = cli.switch(name, &cancel).await.unwrap_err();
        assert_eq!(err.kind().as_str(), "branch_case_mismatch", "{name}");
        assert!(err.to_string().contains(&name.to_lowercase()), "{err}");
    }
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/work\n");
    assert_eq!(local_branches(&repo), ["main", "work"]);
    cli.switch("topic", &cancel).await.unwrap();
    assert_eq!(
        code(cli.switch("absent", &cancel).await),
        "branch_not_found"
    );
}

#[tokio::test]
async fn push_refuses_another_spelling() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    repo.git(&["push", "origin", "main:refs/heads/topic"]);
    repo.git(&["fetch"]);
    repo.git(&["branch", "--no-track", "Topic"]);
    // `MAIN` is only here as `main`; `Topic` is on origin as `topic`.
    for name in ["MAIN", "Topic"] {
        assert_eq!(
            code(cli.push(name, false, &cancel).await),
            "branch_case_mismatch",
            "{name}"
        );
    }
    let heads = repo.git(&["ls-remote", "--heads", "origin"]);
    assert!(
        !heads.contains("MAIN") && !heads.contains("Topic"),
        "{heads}"
    );
    assert_eq!(
        code(cli.push("absent", false, &cancel).await),
        "branch_not_found"
    );
}

#[tokio::test]
async fn create_refuses_a_name_or_start_that_differs_only_in_case() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    for name in ["feature", "folder/a"] {
        repo.git(&["branch", name]);
    }
    repo.git(&["push", "origin", "main:refs/heads/topic"]);
    repo.git(&["fetch"]);
    repo.git(&["pack-refs", "--all"]);
    for name in ["FEATURE", "Folder/b", "Topic"] {
        // Two folders on a disk that tells upper and lower case apart.
        if name == "Folder/b" && !cfg!(windows) {
            continue;
        }
        assert_eq!(
            code(cli.create_branch(name, "HEAD", &cancel).await),
            "branch_case_mismatch",
            "{name}"
        );
    }
    repo.git(&["pack-refs", "--all"]);
    for start in ["MAIN", "MAIN~0", "Origin/main", "refs/heads/MAIN"] {
        assert_eq!(
            code(cli.create_branch("new", start, &cancel).await),
            "branch_case_mismatch",
            "{start}"
        );
    }
    assert_eq!(local_branches(&repo), ["feature", "folder/a", "main"]);
    // The same folder in its own spelling, and names git gives a meaning.
    for (name, start) in [
        ("folder/b", "HEAD"),
        ("one", "main~0"),
        ("two", "origin/main~0"),
        ("three", "refs/heads/main"),
        ("four", "@"),
    ] {
        cli.create_branch(name, start, &cancel).await.unwrap();
    }
}

// ---- files another program holds open -------------------------------------

/// `side` changes `f.txt`, deletes `d/gone.txt` and adds `new.txt`.
fn with_side_branch() -> TestRepo {
    let repo = TestRepo::new();
    repo.write("f.txt", b"main\n");
    repo.write("d/gone.txt", b"main\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "base"]);
    repo.git(&["push"]);
    repo.git(&["switch", "-c", "side"]);
    repo.write("f.txt", b"side\n");
    repo.write("new.txt", b"side\n");
    repo.git(&["rm", "-q", "d/gone.txt"]);
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "side"]);
    repo.git(&["switch", "main"]);
    repo
}

/// Opens a file the way editors do that block replacing it.
#[cfg(windows)]
fn hold(repo: &TestRepo, path: &str) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    const FILE_SHARE_READ: u32 = 1;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(repo.work.path().join(path))
        .unwrap()
}

/// Found before git starts: nothing has moved, and there is nothing to put in
/// order.
#[cfg(windows)]
#[tokio::test]
async fn a_file_that_a_program_holds_stops_a_switch_or_pull_before_it_starts() {
    let cancel = CancellationToken::new();
    for path in ["f.txt", "d/gone.txt"] {
        let repo = with_side_branch();
        let cli = repo.cli().await;
        repo.git(&["push", "origin", "side:main"]);
        let before = repo.git(&["rev-parse", "HEAD"]);
        let held = hold(&repo, path);
        for err in [
            cli.switch("side", &cancel).await.unwrap_err(),
            cli.pull(&cancel).await.unwrap_err(),
        ] {
            assert_eq!(err.kind().as_str(), "files_in_use", "{err}");
            assert_eq!(left(&err), [(path, FileState::InUse, false)]);
            assert!(err.to_string().contains("nothing was changed"), "{err}");
            assert_eq!(repo.git(&["rev-parse", "HEAD"]), before);
            assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main\n");
            assert_eq!(repo.git(&["status", "--porcelain"]), "");
            assert!(!cli.git_dir().join("barrage-unfinished").exists());
        }
        drop(held);
        cli.pull(&cancel).await.unwrap();
    }
}

/// A program that lets others delete the file, and a file that stays as it is,
/// stop nothing.
#[cfg(windows)]
#[tokio::test]
async fn a_program_that_is_not_in_the_way_stops_nothing() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let repo = with_side_branch();
    let cli = repo.cli().await;
    let _other = hold(&repo, "README.md");
    let _shares = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(7)
        .open(repo.work.path().join("f.txt"))
        .unwrap();
    cli.switch("side", &CancellationToken::new()).await.unwrap();
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[cfg(windows)]
#[tokio::test]
async fn switch_reports_files_it_could_not_replace() {
    let cancel = CancellationToken::new();
    for (path, names) in [("f.txt", "`f.txt`"), ("d/gone.txt", "`d/gone.txt`")] {
        let repo = with_side_branch();
        let cli = repo.cli().await.without_look_at_open_files();
        let held = hold(&repo, path);
        let err = cli.switch("side", &cancel).await.unwrap_err();
        drop(held);
        assert_eq!(err.kind().as_str(), "files_in_use", "{err}");
        let text = err.to_string();
        assert!(text.contains(names) && text.contains("`side`"), "{text}");
        assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/side\n");
    }
}

/// Git for Windows makes no path over 260 characters unless it is told to, and
/// then nobody has a file open.
#[cfg(windows)]
#[tokio::test]
async fn a_path_that_is_too_long_is_named_as_the_reason() {
    let cancel = CancellationToken::new();
    let folder = vec!["x".repeat(60); 4].join("/");
    let long = format!("{folder}/file.txt");
    for changes_another_file in [true, false] {
        let repo = TestRepo::new();
        repo.write("a.txt", b"a\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-m", "base"]);
        repo.git(&["branch", "long"]);
        // Only in the index: the test itself cannot write such a file.
        let id = repo.git(&["rev-parse", "HEAD:a.txt"]);
        let entry = format!("100644,{},{long}", id.trim());
        repo.git(&["update-index", "--add", "--cacheinfo", &entry]);
        if changes_another_file {
            repo.write("a.txt", b"b\n");
            repo.git(&["update-index", "a.txt"]);
        }
        let tree = repo.git(&["write-tree"]);
        let commit = repo.git(&["commit-tree", tree.trim(), "-p", "HEAD", "-m", "long"]);
        repo.git(&["update-ref", "refs/heads/long", commit.trim()]);
        repo.git(&["reset", "-q", "--hard"]);

        let cli = repo.cli().await;
        let err = cli.switch("long", &cancel).await.unwrap_err();
        let expected = if changes_another_file {
            "partly_updated"
        } else {
            "path_too_long"
        };
        assert_eq!(err.kind().as_str(), expected, "{err}");
        let text = err.user_message();
        assert!(text.contains("core.longpaths"), "{text}");
        assert!(!text.contains("another program"), "{text}");

        repo.git(&["reset", "-q", "--hard"]);
        cli.set_local_config(barrage_git::LocalSetting::LongPaths, &cancel)
            .await
            .unwrap();
        cli.switch("long", &cancel).await.unwrap();
    }
}

#[cfg(windows)]
#[tokio::test]
async fn pull_reports_files_it_could_not_replace_and_what_it_left() {
    let cancel = CancellationToken::new();
    // git stops at a file it cannot replace: the branch stays, some files moved.
    let repo = with_side_branch();
    let cli = repo.cli().await.without_look_at_open_files();
    repo.git(&["push", "origin", "side:main"]);
    let before = repo.git(&["rev-parse", "HEAD"]);
    let held = hold(&repo, "f.txt");
    let err = cli.pull(&cancel).await.unwrap_err();
    drop(held);
    assert_eq!(err.kind().as_str(), "files_in_use", "{err}");
    let text = err.to_string();
    for name in ["`f.txt`", "`d/gone.txt`", "`new.txt`"] {
        assert!(text.contains(name), "{text}");
    }
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), before);

    // Again, now free: git refuses because of its own leftovers. They must
    // not be presented as the person's work.
    let err = cli.pull(&cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "partly_updated", "{err}");
    assert!(err.to_string().contains("`new.txt`"), "{err}");

    // git finishes although a deleted file stayed: the branch did move.
    let repo = with_side_branch();
    let cli = repo.cli().await.without_look_at_open_files();
    repo.git(&["push", "origin", "side:main"]);
    let held = hold(&repo, "d/gone.txt");
    let err = cli.pull(&cancel).await.unwrap_err();
    drop(held);
    assert_eq!(err.kind().as_str(), "files_in_use", "{err}");
    assert!(err.to_string().contains("`d/gone.txt`"), "{err}");
    assert_eq!(
        repo.git(&["rev-parse", "HEAD"]),
        repo.git(&["rev-parse", "side"])
    );
}

/// Files of the person's own that are in the way are not leftovers.
#[tokio::test]
async fn pull_keeps_calling_own_files_would_overwrite() {
    let repo = with_side_branch();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    repo.git(&["push", "origin", "side:main"]);
    repo.write("new.txt", b"mine\n");
    assert_eq!(code(cli.pull(&cancel).await), "would_overwrite");
    assert_eq!(
        std::fs::read(repo.work.path().join("new.txt")).unwrap(),
        b"mine\n"
    );
}

// ---- files git would lose silently ----------------------------------------

/// `side` tracks `local.ini`, which is ignored on `main`.
fn with_ignored_file_in_the_way() -> TestRepo {
    let repo = TestRepo::new();
    repo.write(".gitignore", b"*.ini\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "ignore"]);
    repo.git(&["push"]);
    repo.git(&["switch", "-c", "side"]);
    repo.write("local.ini", b"theirs\n");
    repo.git(&["add", "-f", "local.ini"]);
    repo.git(&["commit", "-m", "side"]);
    repo.git(&["push", "origin", "side:main"]);
    repo.git(&["switch", "main"]);
    repo.write("local.ini", b"mine\n");
    repo
}

#[tokio::test]
async fn an_ignored_file_is_never_overwritten() {
    let repo = with_ignored_file_in_the_way();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    let mine = || std::fs::read(repo.work.path().join("local.ini")).unwrap();
    assert_eq!(code(cli.switch("side", &cancel).await), "would_overwrite");
    assert_eq!(mine(), b"mine\n");
    assert_eq!(code(cli.pull(&cancel).await), "would_overwrite");
    assert_eq!(mine(), b"mine\n");
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main\n");
}

#[tokio::test]
async fn pull_never_stashes_by_itself() {
    let repo = with_side_branch();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    repo.git(&["push", "origin", "side:main"]);
    for key in ["merge.autostash", "rebase.autostash", "pull.rebase"] {
        repo.git(&["config", key, "true"]);
    }
    repo.write("f.txt", b"mine\n");
    assert_eq!(code(cli.pull(&cancel).await), "would_overwrite");
    assert_eq!(
        std::fs::read(repo.work.path().join("f.txt")).unwrap(),
        b"mine\n"
    );
    // A change elsewhere is kept, as with `git pull`.
    repo.git(&["checkout", "f.txt"]);
    repo.write("README.md", b"mine\n");
    cli.pull(&cancel).await.unwrap();
    assert_eq!(repo.git(&["status", "--porcelain"]), " M README.md\n");
    assert_eq!(repo.git(&["stash", "list"]), "");
}

#[tokio::test]
async fn pull_keeps_its_other_behaviour() {
    let repo = with_side_branch();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    let hook = repo.work.path().join(".git/hooks/post-merge");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho ran > .git/hook-ran\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    // An upstream that is a local branch.
    repo.git(&["switch", "-c", "follower", "--track", "main"]);
    repo.git(&["branch", "-f", "main", "side"]);
    cli.pull(&cancel).await.unwrap();
    assert_eq!(
        repo.git(&["rev-parse", "follower"]),
        repo.git(&["rev-parse", "side"])
    );
    assert!(repo.work.path().join(".git/hook-ran").exists());
    assert!(repo.git(&["reflog", "-1"]).contains("pull --ff-only"));
    cli.pull(&cancel).await.unwrap(); // up to date

    // Diverged, gone, none, detached.
    repo.git(&["reset", "--hard", "HEAD~1"]);
    repo.commit_at("own", 1_700_000_000);
    assert_eq!(code(cli.pull(&cancel).await), "diverged");
    repo.git(&["config", "branch.follower.merge", "refs/heads/gone"]);
    repo.git(&["config", "branch.follower.remote", "origin"]);
    assert_eq!(code(cli.pull(&cancel).await), "no_upstream");
    repo.git(&["branch", "--unset-upstream"]);
    assert_eq!(code(cli.pull(&cancel).await), "no_upstream");
    repo.git(&["switch", "--detach"]);
    assert_eq!(code(cli.pull(&cancel).await), "detached_head");
}

#[tokio::test]
async fn switch_refuses_to_abandon_commits_no_ref_holds() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    repo.git(&["switch", "--detach"]);
    // Nothing is lost here: `main` holds the commit.
    cli.switch("main", &cancel).await.unwrap();

    repo.git(&["switch", "--detach"]);
    let id = repo.commit_at("lost", 1_700_000_000);
    // A stash does not keep a commit for long.
    repo.write("README.md", b"stashed\n");
    repo.git(&["stash"]);
    let err = cli.switch("main", &cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "unreferenced_commits");
    assert!(err.to_string().contains(&id), "{err}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), id);

    cli.create_branch("kept", "HEAD", &cancel).await.unwrap();
    cli.switch("main", &cancel).await.unwrap();
}

/// A server that accepts a connection and never answers. The real limit takes
/// a minute, so this only looks at what git was told; the ignored test below
/// waits for it.
async fn fetch_from_silence(repo: &TestRepo, wait: Option<Duration>) -> (GitError, String) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let _open: Vec<_> = listener.incoming().collect();
    });
    let url = format!("http://127.0.0.1:{port}/r.git");
    repo.git(&["remote", "set-url", "origin", &url]);
    let trace = repo.home().join("trace.txt");
    let cli = repo.cli().await.with_env("GIT_TRACE2_EVENT", &trace);
    let cancel = CancellationToken::new();
    if let Some(wait) = wait {
        let stop = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            stop.cancel();
        });
    }
    let err = cli.fetch(&cancel).await.unwrap_err();
    (err, std::fs::read_to_string(trace).unwrap())
}

#[tokio::test]
async fn a_transfer_has_a_no_progress_limit_unless_the_person_set_one() {
    let wait = Some(Duration::from_secs(2));
    let repo = TestRepo::new();
    let (_, trace) = fetch_from_silence(&repo, wait).await;
    assert!(trace.contains("http.lowSpeedTime=60"), "{trace}");
    assert!(trace.contains("http.lowSpeedLimit=1"), "{trace}");

    let repo = TestRepo::new();
    repo.git(&["config", "http.lowSpeedLimit", "1000"]);
    repo.git(&["config", "http.lowSpeedTime", "1"]);
    let start = Instant::now();
    let (err, trace) = fetch_from_silence(&repo, None).await;
    assert!(!trace.contains("http.lowSpeedTime=60"), "{trace}");
    assert_eq!(err.kind().as_str(), "remote_unavailable", "{err}");
    assert!(start.elapsed() < Duration::from_secs(30));
}

#[tokio::test]
#[ignore = "takes a minute; run by hand"]
async fn a_silent_server_is_given_up_after_a_minute() {
    let repo = TestRepo::new();
    let start = Instant::now();
    let (err, _) = fetch_from_silence(&repo, None).await;
    assert_eq!(err.kind().as_str(), "remote_unavailable", "{err}");
    let took = start.elapsed();
    println!("{took:?}: {err}");
    assert!(took > Duration::from_secs(55) && took < Duration::from_secs(90));
}

// ---- names on the server ---------------------------------------------------

/// Gives the server branches directly in `packed-refs`: a server that tells
/// upper and lower case apart can hold names that this disk cannot.
fn on_server(repo: &TestRepo, branches: &[&str]) {
    let oid = repo.git(&["rev-parse", "origin/main"]);
    let mut names: Vec<String> = branches.iter().map(|b| format!("refs/heads/{b}")).collect();
    names.push("refs/heads/main".to_owned());
    names.sort();
    let mut text = "# pack-refs with: peeled fully-peeled sorted \n".to_owned();
    for name in names {
        text.push_str(&format!("{} {name}\n", oid.trim()));
    }
    std::fs::write(repo.remote.path().join("packed-refs"), text).unwrap();
}

fn server_branches(repo: &TestRepo) -> Vec<String> {
    let remote = repo.remote.path().to_str().unwrap();
    repo.git(&[
        "-C",
        remote,
        "for-each-ref",
        "refs/heads",
        "--format=%(refname:lstrip=2)",
    ])
    .lines()
    .map(str::to_owned)
    .collect()
}

#[tokio::test]
async fn a_first_push_is_checked_also_with_another_upstream() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    cli.create_branch("Login", "origin/main", &cancel)
        .await
        .unwrap();
    // Created by a colleague, not fetched here.
    on_server(&repo, &["login"]);
    let err = cli.push("Login", false, &cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "branch_case_mismatch", "{err}");
    assert!(err.to_string().contains("`login`"), "{err}");
    assert_eq!(server_branches(&repo), ["login", "main"]);
}

#[tokio::test]
async fn folders_in_two_spellings_on_the_server_are_usable() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    on_server(&repo, &["Feature/login", "feature/signup"]);
    cli.fetch(&cancel).await.unwrap();

    // A new branch, on both sides.
    cli.create_branch("feature/new", "HEAD", &cancel)
        .await
        .unwrap();
    cli.push("feature/new", true, &cancel).await.unwrap();
    cli.delete_branch("feature/new", &cancel).await.unwrap();
    assert_eq!(
        server_branches(&repo),
        ["Feature/login", "feature/new", "feature/signup", "main"]
    );

    // An existing one, under the name the server has. This disk may show it
    // as `Feature/signup`, which must not become a second branch.
    let wrong = cli.switch("Feature/signup", &cancel).await.unwrap_err();
    assert_eq!(wrong.kind().as_str(), "branch_case_mismatch", "{wrong}");
    assert!(wrong.to_string().contains("`feature/signup`"), "{wrong}");
    cli.switch("feature/signup", &cancel).await.unwrap();
    assert_eq!(
        repo.git(&["config", "branch.feature/signup.merge"]),
        "refs/heads/feature/signup\n"
    );
    repo.commit_at("work", 1_700_000_000);
    cli.push("feature/signup", false, &cancel).await.unwrap();
    assert_eq!(
        server_branches(&repo),
        ["Feature/login", "feature/new", "feature/signup", "main"]
    );
}

/// The folder of a local branch is a folder on this disk.
#[cfg(windows)]
#[tokio::test]
async fn a_local_folder_in_another_spelling_still_blocks() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    cli.create_branch("Feature/a", "HEAD", &cancel)
        .await
        .unwrap();
    let err = cli.create_branch("feature/b", "HEAD", &cancel).await;
    assert_eq!(code(err), "branch_case_mismatch");
    // Also packed: the first commit on one of them would move the other.
    repo.git(&["pack-refs", "--all"]);
    let err = cli.create_branch("feature/b", "HEAD", &cancel).await;
    assert_eq!(code(err), "branch_case_mismatch");
    cli.create_branch("Feature/b", "HEAD", &cancel)
        .await
        .unwrap();
    assert_eq!(local_branches(&repo), ["Feature/a", "Feature/b", "main"]);
}

#[tokio::test]
async fn a_tracking_start_point_uses_the_servers_spelling() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    let oid = repo.git(&["rev-parse", "HEAD"]);
    // What a disk that ignores case makes of `feature/signup`.
    repo.git(&[
        "update-ref",
        "refs/remotes/origin/Feature/signup",
        oid.trim(),
    ]);
    on_server(&repo, &["feature/signup"]);
    let err = cli
        .create_branch("mine", "origin/Feature/signup", &cancel)
        .await
        .unwrap_err();
    assert_eq!(err.kind().as_str(), "branch_case_mismatch", "{err}");
    assert_eq!(local_branches(&repo), ["main"]);
}

#[tokio::test]
async fn other_remotes_do_not_block_names() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    let oid = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["update-ref", "refs/remotes/fork/LOGIN", oid.trim()]);
    cli.create_branch("login", "HEAD", &cancel).await.unwrap();
    cli.push("login", true, &cancel).await.unwrap();
}

#[tokio::test]
async fn branches_can_be_made_and_opened_without_the_server() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    repo.git(&["push", "origin", "main:side"]);
    repo.git(&["fetch"]);
    let gone = repo.home().join("nowhere.git");
    repo.git(&["remote", "set-url", "origin", gone.to_str().unwrap()]);
    cli.create_branch("a", "HEAD", &cancel).await.unwrap();
    cli.create_branch("b", "origin/main", &cancel)
        .await
        .unwrap();
    cli.switch("side", &cancel).await.unwrap();
}

/// Where file names ignore case, git opens a branch under any spelling and no
/// longer sees that another worktree has it.
#[cfg(windows)]
#[tokio::test]
async fn switch_sees_another_worktree_under_another_spelling() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    repo.git(&["branch", "side"]);
    let other = tempfile::tempdir().unwrap();
    let path = other.path().join("wt");
    repo.git(&["worktree", "add", path.to_str().unwrap(), "side"]);
    let path = path.to_str().unwrap();
    repo.git(&["-C", path, "symbolic-ref", "HEAD", "refs/heads/SIDE"]);
    assert_eq!(code(cli.switch("side", &cancel).await), "branch_in_use");
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main\n");
    // Our own HEAD in another spelling is no reason: this puts it right.
    repo.git(&["symbolic-ref", "HEAD", "refs/heads/MAIN"]);
    cli.switch("main", &cancel).await.unwrap();
    assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main\n");
}

/// A push checks the names first and then has a limit of its own.
#[tokio::test]
async fn a_push_may_be_silent_for_longer_than_a_fetch() {
    let repo = TestRepo::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let _open: Vec<_> = listener.incoming().collect();
    });
    let url = format!("http://127.0.0.1:{port}/r.git");
    repo.git(&["remote", "set-url", "--push", "origin", &url]);
    let trace = repo.home().join("trace.txt");
    let cli = repo.cli().await.with_env("GIT_TRACE2_EVENT", &trace);
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let started = || {
        let trace = std::fs::read_to_string(&trace).unwrap_or_default();
        let mut lines = trace.lines();
        lines
            .find(|l| l.contains(r#""event":"start""#) && l.contains(r#""push""#))
            .map(str::to_owned)
    };
    let watch = async {
        // However long the machine takes to get there.
        while started().is_none() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        stop.cancel();
    };
    let limit = Duration::from_secs(90);
    let work = async { tokio::join!(cli.push("main", false, &cancel), watch) };
    let (result, ()) = tokio::time::timeout(limit, work).await.unwrap();
    result.unwrap_err();
    let push = started().unwrap();
    assert!(push.contains("http.lowSpeedTime=300"), "{push}");
    assert!(push.contains("http.lowSpeedLimit=1"), "{push}");
}

// ---- what a stopped switch or pull leaves ---------------------------------

fn left(err: &GitError) -> Vec<(&str, FileState, bool)> {
    let mut files: Vec<_> = err
        .files()
        .iter()
        .map(|f| (f.path.as_str(), f.state, f.is_new))
        .collect();
    files.sort_by_key(|f| f.0);
    files
}

/// Like [`with_side_branch`], but one more file on `side` cannot be written:
/// its filter fails, as git-lfs does when a download fails.
fn with_failing_filter() -> TestRepo {
    let repo = with_side_branch();
    repo.git(&["switch", "side"]);
    repo.write(".gitattributes", b"*.bin filter=broken\n");
    repo.write("p.bin", b"big\n");
    repo.write("z.txt", b"never written\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "filtered"]);
    repo.git(&["switch", "main"]);
    repo.git(&["push", "origin", "side:main"]);
    repo.git(&["config", "filter.broken.smudge", "false"]);
    repo.git(&["config", "filter.broken.required", "true"]);
    repo
}

#[tokio::test]
async fn a_failed_filter_is_reported_with_the_files_it_left() {
    let cancel = CancellationToken::new();
    for pull in [false, true] {
        let repo = with_failing_filter();
        let cli = repo.cli().await;
        repo.write("mine.txt", b"mine\n");
        let before = repo.git(&["rev-parse", "HEAD"]);
        let err = if pull {
            cli.pull(&cancel).await.unwrap_err()
        } else {
            cli.switch("side", &cancel).await.unwrap_err()
        };
        assert_eq!(err.kind().as_str(), "partly_updated", "{err}");
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), before);
        assert_eq!(repo.git(&["symbolic-ref", "HEAD"]), "refs/heads/main\n");
        assert!(err.to_string().contains("half way"), "{err}");
        assert!(err.to_string().contains("p.bin"), "{err}");
        let files = left(&err);
        println!("{files:?}\n{err}");
        assert!(files.contains(&("f.txt", FileState::Incoming, false)));
        assert!(files.contains(&(".gitattributes", FileState::Incoming, true)));
        assert!(files.contains(&("d/gone.txt", FileState::Missing, false)));
        assert!(!files.iter().any(|f| f.0 == "mine.txt" || f.0 == "z.txt"));

        // The next command says the same, and not "commit your changes".
        let err = cli.switch("side", &cancel).await.unwrap_err();
        assert_eq!(err.kind().as_str(), "partly_updated", "{err}");
        assert!(left(&err).contains(&("f.txt", FileState::Incoming, false)));

        // An edited file is the person's own from then on.
        repo.write("f.txt", b"my own edit\n");
        repo.git(&["restore", "d/gone.txt"]);
        assert_eq!(code(cli.switch("side", &cancel).await), "dirty_worktree");
        let changes = cli.status(&cancel).await.unwrap();
        let rest = cli.unfinished(&changes, &cancel).await.unwrap();
        assert!(!rest.unwrap().files.iter().any(|f| f.path == "f.txt"));

        // Put in order, the record is gone.
        repo.git(&["restore", "f.txt"]);
        for change in cli.status(&cancel).await.unwrap() {
            if change.path.as_str() != "mine.txt" {
                std::fs::remove_file(repo.work.path().join(change.path.as_str())).unwrap();
            }
        }
        repo.git(&["config", "filter.broken.smudge", "cat"]);
        cli.switch("side", &cancel).await.unwrap();
        assert!(!cli.git_dir().join("barrage-unfinished").exists());
    }
}

#[cfg(windows)]
#[tokio::test]
async fn after_a_switch_with_a_held_file_nobody_is_told_to_commit_it() {
    let repo = with_side_branch();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await.without_look_at_open_files();
    let held = hold(&repo, "f.txt");
    let err = cli.switch("side", &cancel).await.unwrap_err();
    drop(held);
    assert_eq!(left(&err), [("f.txt", FileState::Previous, false)]);
    let err = cli.switch("main", &cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "partly_updated", "{err}");
    assert_eq!(left(&err), [("f.txt", FileState::Previous, false)]);
    // A change of the person's own is listed, but not as left over.
    repo.write("README.md", b"mine\n");
    let err = cli.switch("main", &cancel).await.unwrap_err();
    assert_eq!(
        left(&err),
        [
            ("README.md", FileState::Unknown, false),
            ("f.txt", FileState::Previous, false)
        ]
    );
    cli.discard(&[barrage_core::RepoPath::parse("f.txt").unwrap()], &cancel)
        .await
        .unwrap();
    assert!(!cli.git_dir().join("barrage-unfinished").exists());
    assert_eq!(code(cli.switch("main", &cancel).await), "dirty_worktree");
}

/// A person's own deletion of a file that the pull would change is no leftover.
#[tokio::test]
async fn an_own_deletion_is_not_called_a_leftover() {
    let repo = with_side_branch();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    repo.git(&["push", "origin", "side:main"]);
    repo.git(&["rm", "f.txt"]);
    let err = cli.pull(&cancel).await.unwrap_err();
    assert_ne!(err.kind().as_str(), "partly_updated", "{err}");
    assert!(err.files().is_empty());
}

/// What a pull that was killed after it wrote the files leaves, all of it
/// staged since. The server has `side` as `main`.
async fn with_staged_rest_of_a_pull() -> (TestRepo, GitCli) {
    let repo = with_side_branch();
    let cli = repo.cli().await;
    let (from, to) = (
        repo.git(&["rev-parse", "main"]),
        repo.git(&["rev-parse", "side"]),
    );
    repo.git(&["push", "origin", "side:main"]);
    repo.write("f.txt", b"side\n");
    repo.write("new.txt", b"side\n");
    std::fs::remove_file(repo.work.path().join("d/gone.txt")).unwrap();
    let record = format!("barrage unfinished 1\0pull\0{}\0{}", from.trim(), to.trim());
    std::fs::write(cli.git_dir().join("barrage-unfinished"), record).unwrap();
    repo.git(&["add", "-A"]);
    (repo, cli)
}

/// git takes a staged file for its own result and does not look at the disk.
/// The pull would succeed, and what is wrong there look like a person's change:
/// the next commit would delete or undo it for everybody.
#[tokio::test]
async fn pull_does_not_go_on_over_the_rest_of_an_earlier_one() {
    let cancel = CancellationToken::new();
    for (path, disk, state) in [
        ("new.txt", None, FileState::Missing),
        ("new.txt", Some("si"), FileState::Unknown),
        ("f.txt", Some("main\n"), FileState::Previous),
    ] {
        let (repo, cli) = with_staged_rest_of_a_pull().await;
        match disk {
            Some(content) => repo.write(path, content.as_bytes()),
            None => std::fs::remove_file(repo.work.path().join(path)).unwrap(),
        }
        let before = (
            repo.git(&["rev-parse", "HEAD"]),
            repo.git(&["status", "--porcelain"]),
        );
        // It says so every time, not only at first.
        for _ in 0..2 {
            let err = cli.pull(&cancel).await.unwrap_err();
            assert_eq!(err.kind().as_str(), "partly_updated", "{path}: {err}");
            assert!(err.to_string().contains("an earlier pull"), "{err}");
            let files = left(&err);
            assert!(
                files.contains(&(path, state, path == "new.txt")),
                "{files:?}"
            );
            let after = (
                repo.git(&["rev-parse", "HEAD"]),
                repo.git(&["status", "--porcelain"]),
            );
            assert_eq!(after, before);
        }

        // Put in order as the advice says, it goes through.
        repo.git(&["restore", "--staged", "."]);
        repo.git(&["restore", "."]);
        repo.git(&["clean", "-fdq"]);
        cli.pull(&cancel).await.unwrap();
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
        assert_eq!(
            std::fs::read(repo.work.path().join("new.txt")).unwrap(),
            b"side\n"
        );
        assert!(!cli.git_dir().join("barrage-unfinished").exists());
    }
}

/// Not being able to tell what an earlier pull left is not the same as nothing.
#[tokio::test]
async fn pull_refuses_when_it_cannot_tell_what_an_earlier_one_left() {
    let (repo, cli) = with_staged_rest_of_a_pull().await;
    let cancel = CancellationToken::new();
    std::fs::remove_file(repo.work.path().join("new.txt")).unwrap();
    // The commit is there but its tree is not: comparing the two fails.
    let commit = cli.git_dir().join("no-tree");
    let person = "a <a@example.com> 0 +0000";
    std::fs::write(
        &commit,
        format!(
            "tree {}\nauthor {person}\ncommitter {person}\n\nx\n",
            "1".repeat(40)
        ),
    )
    .unwrap();
    let broken = repo.git(&[
        "hash-object",
        "-w",
        "-t",
        "commit",
        commit.to_str().unwrap(),
    ]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    let record = format!(
        "barrage unfinished 1\0pull\0{}\0{}",
        head.trim(),
        broken.trim()
    );
    std::fs::write(cli.git_dir().join("barrage-unfinished"), record).unwrap();

    let before = repo.git(&["status", "--porcelain"]);
    for _ in 0..2 {
        let err = cli.pull(&cancel).await.unwrap_err();
        assert_eq!(err.kind().as_str(), "partly_updated", "{err}");
        assert!(err.to_string().contains("an earlier pull"), "{err}");
        assert!(err.files().is_empty());
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
        assert_eq!(repo.git(&["status", "--porcelain"]), before);
    }

    // Without a changed file nothing can be left over.
    repo.git(&["restore", "--staged", "."]);
    repo.git(&["restore", "."]);
    repo.git(&["clean", "-fdq"]);
    cli.pull(&cancel).await.unwrap();
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

/// Only the rest of the earlier pull stops the next one, and a file of it that
/// git does not track is left to git, as in a switch.
#[tokio::test]
async fn pull_goes_on_when_nothing_tracked_is_left_over() {
    let (repo, cli) = with_staged_rest_of_a_pull().await;
    let cancel = CancellationToken::new();
    repo.git(&["restore", "--staged", "."]);
    repo.git(&["restore", "."]);
    repo.write("README.md", b"mine\n");
    // In the way of the pull: refused, and by its name.
    let err = cli.pull(&cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "partly_updated", "{err}");
    assert_eq!(left(&err), [("new.txt", FileState::Incoming, true)]);
    std::fs::remove_file(repo.work.path().join("new.txt")).unwrap();
    cli.pull(&cancel).await.unwrap();
    assert_eq!(repo.git(&["status", "--porcelain"]), " M README.md\n");
}

/// Cancelled (a timeout takes the same way), git leaves half of a file.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_switch_or_pull_leaves_no_file_unnamed() {
    for pull in [false, true] {
        let repo = with_failing_filter();
        repo.git(&[
            "config",
            "filter.broken.smudge",
            "sh -c 'echo > .git/started; sleep 20; cat'",
        ]);
        let cli = repo.cli().await;
        let cancel = CancellationToken::new();
        let (stop, started) = (cancel.clone(), repo.work.path().join(".git/started"));
        tokio::spawn(async move {
            while !started.exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            stop.cancel();
        });
        let result = if pull {
            cli.pull(&cancel).await
        } else {
            cli.switch("side", &cancel).await
        };
        assert_eq!(code(result), "interrupted");
        let _ = std::fs::remove_file(repo.work.path().join(".git/index.lock"));
        repo.write("f.txt", b"si");
        repo.write("new.txt", b"s");
        let cancel = CancellationToken::new();
        let changes = cli.status(&cancel).await.unwrap();
        let found = cli.unfinished(&changes, &cancel).await.unwrap().unwrap();
        for (path, is_new) in [("f.txt", false), ("new.txt", true)] {
            let file = found.files.iter().find(|f| f.path == path).unwrap();
            assert_eq!((file.state, file.is_new), (FileState::Unknown, is_new));
        }
    }
}

/// As a clone of a repository that was empty then: a branch without commits,
/// with an upstream that has some.
fn without_commits() -> TestRepo {
    let repo = TestRepo::new();
    repo.git(&["update-ref", "-d", "refs/heads/main"]);
    repo.git(&["rm", "-rq", "--cached", "."]);
    std::fs::remove_file(repo.work.path().join("README.md")).unwrap();
    repo
}

#[tokio::test]
async fn a_pull_fills_a_branch_without_commits() {
    let repo = without_commits();
    repo.write("own.txt", b"mine\n");
    let cli = repo.cli().await;
    cli.pull(&CancellationToken::new()).await.unwrap();
    assert_eq!(
        repo.git(&["rev-parse", "HEAD"]),
        repo.git(&["rev-parse", "origin/main"])
    );
    assert_eq!(repo.git(&["status", "--porcelain"]).trim(), "?? own.txt");
}

#[tokio::test]
async fn a_pull_into_a_branch_without_commits_overwrites_nothing() {
    for way in ["untracked", "ignored", "staged"] {
        let repo = without_commits();
        repo.write("README.md", b"mine\n");
        match way {
            "ignored" => repo.write(".git/info/exclude", b"README.md\n"),
            "staged" => drop(repo.git(&["add", "-A"])),
            _ => {}
        }
        let cli = repo.cli().await;
        let error = cli.pull(&CancellationToken::new()).await.unwrap_err();
        assert_eq!(error.kind(), GitErrorKind::WouldOverwrite, "{way}: {error}");
        let kept = std::fs::read(repo.work.path().join("README.md")).unwrap();
        assert_eq!(kept, b"mine\n", "{way}");
    }
}
