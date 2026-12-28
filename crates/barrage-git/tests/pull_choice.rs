//! A pull that brings a file with open changes: the person says which version
//! stays, and the other one is never lost.

mod support;

use barrage_core::RepoPath;
use barrage_git::{GitCli, Side};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

/// The server changed `base.txt` and added `new.txt`; here both hold open work.
async fn behind() -> (TestRepo, GitCli, Vec<RepoPath>) {
    let repo = TestRepo::new();
    repo.write("base.txt", b"base\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "base"]);
    repo.git(&["push"]);
    let other = repo.clone_second();
    other.write("base.txt", b"theirs\n");
    other.write("new.txt", b"theirs\n");
    other.git(&["add", "-A"]);
    other.git(&["commit", "-m", "from the server"]);
    other.git(&["push", "origin", "main"]);
    repo.write("base.txt", b"my work\n");
    repo.write("new.txt", b"my new\n");
    let cli = repo.cli().await;
    let paths = ["base.txt", "new.txt"].map(|p| RepoPath::parse(p).unwrap());
    (repo, cli, paths.to_vec())
}

fn read(repo: &TestRepo, path: &str) -> String {
    let text = std::fs::read_to_string(repo.work.path().join(path)).unwrap();
    text.replace("\r\n", "\n")
}

fn head(repo: &TestRepo) -> String {
    repo.git(&["log", "-1", "--format=%s"]).trim().to_owned()
}

#[tokio::test]
async fn the_servers_version_can_be_taken_and_mine_is_kept() {
    let (repo, cli, paths) = behind().await;
    let cancel = CancellationToken::new();
    assert!(cli.pull(&cancel).await.is_err());
    let (result, not_back) = cli.pull_choosing(&paths, Side::Theirs, &cancel).await;
    result.unwrap();
    assert!(not_back.is_empty());
    assert_eq!(head(&repo), "from the server");
    assert_eq!(read(&repo, "base.txt"), "theirs\n");
    assert_eq!(read(&repo, "new.txt"), "theirs\n");
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
    let mut kept: Vec<String> = cli
        .kept()
        .await
        .unwrap()
        .into_iter()
        .flat_map(|k| k.files)
        .collect();
    kept.sort();
    assert_eq!(kept, ["base.txt", "new.txt"]);
}

#[tokio::test]
async fn mine_can_stay_as_an_open_change_on_top() {
    let (repo, cli, paths) = behind().await;
    // Staged or not makes no difference.
    repo.git(&["add", "-A"]);
    let (result, not_back) = cli
        .pull_choosing(&paths, Side::Mine, &CancellationToken::new())
        .await;
    result.unwrap();
    assert!(not_back.is_empty());
    assert_eq!(head(&repo), "from the server");
    assert_eq!(read(&repo, "base.txt"), "my work\n");
    assert_eq!(read(&repo, "new.txt"), "my new\n");
    assert_eq!(
        repo.git(&["status", "--porcelain"]),
        " M base.txt\n M new.txt\n"
    );
}

/// Another file is in the way that nobody was asked about.
#[tokio::test]
async fn a_pull_that_fails_puts_everything_back() {
    let (repo, cli, paths) = behind().await;
    let (result, not_back) = cli
        .pull_choosing(&paths[..1], Side::Theirs, &CancellationToken::new())
        .await;
    assert!(result.is_err());
    assert!(not_back.is_empty());
    assert_eq!(head(&repo), "base");
    assert_eq!(read(&repo, "base.txt"), "my work\n");
    assert_eq!(read(&repo, "new.txt"), "my new\n");
    assert!(cli.kept().await.unwrap().is_empty());
}

/// Only one of the two could be kept.
#[tokio::test]
async fn a_file_with_a_staged_version_of_its_own_is_left_alone() {
    let (repo, cli, paths) = behind().await;
    repo.git(&["add", "base.txt"]);
    repo.write("base.txt", b"more work\n");
    let err = cli
        .pull_choosing(&paths, Side::Theirs, &CancellationToken::new())
        .await
        .0
        .unwrap_err();
    assert_eq!(err.kind().as_str(), "invalid_input");
    assert_eq!(read(&repo, "base.txt"), "more work\n");
    assert!(repo.git(&["status", "--porcelain"]).contains("MM base.txt"));
}

/// The pull is done; one place is taken, so only the other file comes back.
#[tokio::test]
async fn a_version_that_can_not_come_back_is_named_and_kept() {
    let (repo, cli, paths) = behind().await;
    let hook = repo.work.path().join(".git/hooks/post-merge");
    // Something new in the place of one file, right after the pull: a folder
    // with a file in it cannot be replaced.
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        &hook,
        "#!/bin/sh\nrm base.txt && mkdir base.txt && echo x > base.txt/x\n",
    )
    .unwrap();
    let (result, not_back) = cli
        .pull_choosing(&paths, Side::Mine, &CancellationToken::new())
        .await;
    result.unwrap();
    assert_eq!(not_back, ["base.txt"]);
    assert_eq!(read(&repo, "new.txt"), "my new\n");
    assert_eq!(cli.kept().await.unwrap()[0].files, ["base.txt"]);
}
