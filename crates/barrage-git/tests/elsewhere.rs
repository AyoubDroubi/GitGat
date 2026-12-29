//! Files that somebody changed on another branch.

mod support;

use barrage_git::Elsewhere;
use support::TestRepo;
use tokio_util::sync::CancellationToken;

async fn found(repo: &TestRepo) -> Vec<(String, String, bool)> {
    let found = repo
        .cli()
        .await
        .changed_elsewhere(&CancellationToken::new())
        .await
        .unwrap();
    let short = |e: Elsewhere| (e.path, e.branch, e.is_default);
    found.into_iter().map(short).collect()
}

fn newer(path: &str) -> (String, String, bool) {
    (path.to_owned(), "main".to_owned(), true)
}

/// Commits `files` in `mate` and pushes them to `branch`.
fn push(mate: &support::SecondClone, files: &[&str], branch: &str) {
    for file in files {
        mate.write(file, format!("by a teammate on {branch}").as_bytes());
    }
    mate.git(&["add", "-A"]);
    mate.git(&["commit", "-q", "-m", "a change"]);
    mate.git(&["push", "-q", "origin", &format!("HEAD:refs/heads/{branch}")]);
}

fn start() -> TestRepo {
    let repo = TestRepo::new();
    for file in ["Door.uasset", "Hero.uasset", "Map.umap"] {
        repo.write(file, b"first");
    }
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "first"]);
    repo.git(&["push", "-q", "-u", "origin", "main"]);
    repo.git(&["remote", "set-head", "origin", "main"]);
    repo
}

#[tokio::test]
async fn a_file_is_newer_on_main_until_the_change_is_here() {
    let repo = start();
    assert_eq!(found(&repo).await, []);
    push(&repo.clone_second(), &["Door.uasset"], "main");
    assert_eq!(found(&repo).await, [], "nothing is asked from the server");
    repo.git(&["fetch", "-q"]);
    assert_eq!(found(&repo).await, [newer("Door.uasset")]);

    // The same content in a commit of its own.
    repo.write("Door.uasset", b"by a teammate on main");
    repo.git(&["commit", "-q", "-am", "the same"]);
    assert_eq!(found(&repo).await, []);
}

#[tokio::test]
async fn work_on_another_branch_is_named_but_main_goes_first() {
    let repo = start();
    let mate = repo.clone_second();
    push(&mate, &["Door.uasset"], "main");
    push(&mate, &["Door.uasset", "Hero.uasset"], "feature/archer");
    repo.git(&["fetch", "-q"]);
    let archer = ("Hero.uasset".to_owned(), "feature/archer".to_owned(), false);
    assert_eq!(found(&repo).await, [newer("Door.uasset"), archer]);

    // On that branch itself, what it lacks comes with a pull.
    repo.git(&["switch", "-q", "-c", "feature/archer", "main"]);
    repo.git(&["branch", "-q", "-u", "origin/feature/archer"]);
    assert_eq!(found(&repo).await, [newer("Door.uasset")]);
}

#[tokio::test]
async fn work_that_came_here_in_another_commit_is_not_named() {
    let repo = start();
    let mate = repo.clone_second();
    push(&mate, &["Door.uasset", "Hero.uasset"], "feature/archer");
    repo.git(&["fetch", "-q"]);
    assert_eq!(found(&repo).await.len(), 2);
    // As a squash merge does it. The branch stays on the server.
    repo.write("Hero.uasset", b"by a teammate on feature/archer");
    repo.git(&["commit", "-q", "-am", "squashed"]);
    let door = ("Door.uasset".to_owned(), "feature/archer".to_owned(), false);
    assert_eq!(found(&repo).await, [door]);
}

#[tokio::test]
async fn old_work_on_another_branch_is_left_out() {
    let repo = start();
    repo.git(&["switch", "-q", "-c", "old"]);
    repo.write("Map.umap", b"long ago");
    let then = "2020-01-01T00:00:00Z";
    repo.git_env(
        &["commit", "-q", "-am", "old"],
        &[("GIT_COMMITTER_DATE", then), ("GIT_AUTHOR_DATE", then)],
    );
    repo.git(&["push", "-q", "origin", "old"]);
    repo.git(&["switch", "-q", "main"]);
    assert_eq!(found(&repo).await, []);
}
