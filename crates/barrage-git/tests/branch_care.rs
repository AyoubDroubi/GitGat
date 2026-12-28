//! Renaming a branch, and cleaning up the ones whose work is in the default branch.

mod support;

use barrage_git::{GitCli, GitError};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn commit(repo: &TestRepo, name: &str) -> String {
    repo.write(name, name.as_bytes());
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", name]);
    repo.git(&["rev-parse", "HEAD"]).trim().to_owned()
}

fn code<T: std::fmt::Debug>(result: Result<T, GitError>) -> &'static str {
    result.unwrap_err().kind().as_str()
}

async fn merged(cli: &GitCli) -> Vec<String> {
    let found = cli
        .merged_branches(&CancellationToken::new())
        .await
        .unwrap();
    found.into_iter().map(|b| b.name).collect()
}

/// `done` is in the server's main, `open` is not, and `here` is checked out.
async fn with_branches() -> (TestRepo, GitCli) {
    let repo = TestRepo::new();
    commit(&repo, "base");
    repo.git(&["branch", "done"]);
    commit(&repo, "more");
    repo.git(&["push"]);
    repo.git(&["checkout", "-q", "-b", "open"]);
    commit(&repo, "not on the server");
    repo.git(&["checkout", "-q", "-b", "here", "main"]);
    let cli = repo.cli().await;
    (repo, cli)
}

#[tokio::test]
async fn only_branches_that_the_default_branch_holds_are_merged() {
    let (_repo, cli) = with_branches().await;
    // Not `main` itself, and not the one that is checked out.
    assert_eq!(merged(&cli).await, ["done"]);
}

#[tokio::test]
async fn merged_branches_go_together_and_can_return() {
    let (repo, cli) = with_branches().await;
    let cancel = CancellationToken::new();
    repo.git(&["branch", "also/done", "done"]);
    repo.git(&["config", "branch.done.description", "old"]);
    let names = ["also/done".to_owned(), "done".to_owned()];
    cli.delete_merged(&names, &cancel).await.unwrap();
    assert!(merged(&cli).await.is_empty());
    let left = repo.git(&["for-each-ref", "refs/heads", "--format=%(refname:short)"]);
    assert_eq!(left, "here\nmain\nopen\n");
    assert!(!repo.git(&["config", "--list"]).contains("branch.done."));
    let mut kept: Vec<String> = cli
        .kept_commits(&cancel)
        .await
        .unwrap()
        .into_iter()
        .filter_map(|k| k.branch)
        .collect();
    kept.sort();
    assert_eq!(kept, names);
}

/// The list may be old by the time that somebody presses Delete.
#[tokio::test]
async fn a_branch_that_got_new_work_stops_the_clean_up() {
    let (repo, cli) = with_branches().await;
    for name in ["open", "main", "here", "nowhere"] {
        let names = ["done".to_owned(), name.to_owned()];
        let result = cli.delete_merged(&names, &CancellationToken::new()).await;
        assert_eq!(code(result), "invalid_input", "{name}");
    }
    assert_eq!(merged(&cli).await, ["done"]);
    assert!(repo.git(&["branch", "--list", "open"]).contains("open"));
}

#[tokio::test]
async fn a_renamed_branch_keeps_its_work_and_leaves_the_server_alone() {
    let (repo, cli) = with_branches().await;
    let cancel = CancellationToken::new();
    let tip = commit(&repo, "mine");
    repo.git(&["push", "-q", "-u", "origin", "here"]);
    cli.rename_branch("here", "fix/door", &cancel)
        .await
        .unwrap();
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "fix/door");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), tip);
    assert!(
        repo.git(&["ls-remote", "origin", "refs/heads/here"])
            .contains(&tip)
    );
    // The next push goes to the new name, not to the old one.
    let branches = cli.branches(&cancel).await.unwrap();
    let renamed = branches.iter().find(|b| b.name == "fix/door").unwrap();
    assert_eq!(renamed.upstream, None);
}

#[tokio::test]
async fn a_rename_never_takes_the_place_of_another_branch() {
    let (repo, cli) = with_branches().await;
    let cancel = CancellationToken::new();
    for (old, new) in [
        ("here", "open"),
        ("here", "-x"),
        ("here", "a b"),
        ("gone", "new"),
    ] {
        assert!(cli.rename_branch(old, new, &cancel).await.is_err(), "{new}");
    }
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "here");
}

#[tokio::test]
async fn the_branches_checked_out_last_come_first() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    assert!(cli.recent_branches(&cancel).await.unwrap().is_empty());
    repo.git(&["checkout", "-q", "-b", "one"]);
    repo.git(&["checkout", "-q", "-b", "two"]);
    repo.git(&["checkout", "-q", "main"]);
    assert_eq!(
        cli.recent_branches(&cancel).await.unwrap(),
        ["main", "two", "one"]
    );
}
