//! Staging a file again, and getting the staged version back.

mod support;

use barrage_core::RepoPath;
use support::TestRepo;
use tokio_util::sync::CancellationToken;

const HERO: &str = "Content/مستوى 1/Hero v2.uasset";

fn rp(path: &str) -> RepoPath {
    RepoPath::parse(path).unwrap()
}

/// Staged: "second" and a new file. Then both are changed again.
fn staged_and_changed() -> TestRepo {
    let repo = TestRepo::new();
    repo.write(HERO, b"first");
    repo.write("same", b"first");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-q", "-m", "files"]);
    repo.write(HERO, b"second");
    repo.write("[a]", b"new");
    repo.git(&["add", "."]);
    repo.write(HERO, b"third");
    repo.write("[a]", b"newer");
    repo.write("same", b"changed only once");
    repo
}

fn staged(repo: &TestRepo, path: &str) -> String {
    repo.git(&["show", &format!(":{path}")])
}

#[tokio::test]
async fn the_replaced_version_comes_back_and_the_folder_stays() {
    let repo = staged_and_changed();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let all = [rp(HERO), rp("[a]"), rp("same")];
    let (_, replaced) = cli.stage_again(&all, &cancel).await.unwrap();
    // `same` had no staged version of its own.
    let names: Vec<&str> = replaced.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(names, [HERO, "[a]"]);
    assert_eq!(staged(&repo, HERO).trim(), "third");
    assert!(cli.undo_stage(&replaced, &cancel).await.unwrap().is_empty());
    assert_eq!(staged(&repo, HERO).trim(), "second");
    assert_eq!(staged(&repo, "[a]").trim(), "new");
    assert_eq!(staged(&repo, "same").trim(), "changed only once");
    let file = repo.work.path().join(HERO);
    assert_eq!(std::fs::read(file).unwrap(), b"third");
}

#[tokio::test]
async fn a_staged_deletion_gives_the_version_back() {
    let repo = staged_and_changed();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    std::fs::remove_file(repo.work.path().join(HERO)).unwrap();
    let (_, replaced) = cli.stage_again(&[rp(HERO)], &cancel).await.unwrap();
    assert_eq!(replaced.len(), 1);
    assert_eq!(replaced[0].now, None);
    assert!(cli.undo_stage(&replaced, &cancel).await.unwrap().is_empty());
    assert_eq!(staged(&repo, HERO).trim(), "second");
}

#[tokio::test]
async fn a_version_staged_since_is_left_alone() {
    let repo = staged_and_changed();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let (_, replaced) = cli.stage_again(&[rp(HERO)], &cancel).await.unwrap();
    repo.write(HERO, b"fourth");
    repo.git(&["add", HERO]);
    let left = cli.undo_stage(&replaced, &cancel).await.unwrap();
    assert_eq!(left, [rp(HERO)]);
    assert_eq!(staged(&repo, HERO).trim(), "fourth");
}

#[tokio::test]
async fn what_is_no_entry_is_refused() {
    let repo = staged_and_changed();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let (_, mut replaced) = cli.stage_again(&[rp(HERO)], &cancel).await.unwrap();
    replaced[0].before.push_str("\tother");
    let err = cli.undo_stage(&replaced, &cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "invalid_input", "{err}");
}

#[tokio::test]
async fn an_unstaged_version_that_the_folder_lacks_comes_back() {
    let repo = staged_and_changed();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    repo.write("only staged", b"the folder has it too");
    repo.git(&["add", "only staged"]);
    let all = [rp(HERO), rp("[a]"), rp("only staged")];
    let (_, replaced) = cli.unstage_again(&all, &cancel).await.unwrap();
    let names: Vec<&str> = replaced.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(names, [HERO, "[a]"]);
    assert_eq!(staged(&repo, HERO).trim(), "first");
    assert!(cli.undo_stage(&replaced, &cancel).await.unwrap().is_empty());
    assert_eq!(staged(&repo, HERO).trim(), "second");
    assert_eq!(staged(&repo, "[a]").trim(), "new");
    let file = repo.work.path().join(HERO);
    assert_eq!(std::fs::read(file).unwrap(), b"third");
}
