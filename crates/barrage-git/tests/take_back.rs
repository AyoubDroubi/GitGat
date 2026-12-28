//! Taking back the last commit, and undoing an older one with a new commit.

mod support;

use support::TestRepo;
use tokio_util::sync::CancellationToken;

const HERO: &str = "Content/مستوى 1/Hero v2.uasset";

fn read(repo: &TestRepo, path: &str) -> Option<String> {
    let bytes = std::fs::read(repo.work.path().join(path)).ok()?;
    Some(String::from_utf8(bytes).unwrap().replace("\r\n", "\n"))
}

fn commit(repo: &TestRepo, message: &str) -> String {
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", message]);
    repo.git(&["rev-parse", "HEAD"]).trim().to_owned()
}

/// Three commits: a hero and a text; the hero changed and `new` added; the text
/// changed. The first one is on the server.
fn three() -> (TestRepo, [String; 3]) {
    let repo = TestRepo::new();
    repo.write(HERO, b"\0one\n");
    repo.write("text", b"one\n");
    let first = commit(&repo, "first");
    repo.git(&["push", "-q"]);
    repo.write(HERO, b"\0two\n");
    repo.write("new", b"new\n");
    let second = commit(&repo, "feat: hero\n\nWhy it was done.");
    repo.write("text", b"two\n");
    let third = commit(&repo, "text");
    (repo, [first, second, third])
}

#[tokio::test]
async fn the_last_commit_becomes_staged_changes_again() {
    let (repo, [_, second, third]) = three();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    repo.write("text", b"three\n");
    let undone = cli.undo_commit(&third, &cancel).await.unwrap();
    assert_eq!(undone.message, "text");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), second);
    assert_eq!(repo.git(&["show", ":text"]).trim(), "two");
    assert_eq!(read(&repo, "text").unwrap(), "three\n");
    // Only the last one, and with the whole message.
    assert!(cli.undo_commit(&third, &cancel).await.is_err());
    let undone = cli.undo_commit(&second, &cancel).await.unwrap();
    assert_eq!(undone.message, "feat: hero\n\nWhy it was done.");
}

#[tokio::test]
async fn a_commit_that_the_server_has_is_not_taken_back() {
    let (repo, [_, _, third]) = three();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    cli.can_undo_commit(&third, &cancel).await.unwrap();
    repo.git(&["push", "-q"]);
    let err = cli.undo_commit(&third, &cancel).await.unwrap_err();
    assert!(err.to_string().contains("on the server"), "{err}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), third);
}

#[tokio::test]
async fn the_first_commit_stays() {
    let repo = TestRepo::new();
    repo.git(&["switch", "-q", "--orphan", "fresh"]);
    repo.write("a", b"one\n");
    let first = commit(&repo, "first");
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    assert!(cli.undo_commit(&first, &cancel).await.is_err());
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), first);
}

#[tokio::test]
async fn a_revert_is_a_new_commit_and_keeps_the_rest() {
    let (repo, [_, second, third]) = three();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    repo.write("own", b"not committed\n");
    let plan = cli.revert_plan(&second, &cancel).await.unwrap();
    assert_eq!(plan.files, [HERO, "new"]);
    assert_eq!(plan.head, third);
    assert!(plan.since.is_empty() && plan.in_the_way.is_empty());
    // Looking changes nothing.
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), third);

    let made = cli.revert(&second, &third, &cancel).await.unwrap();
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), made);
    assert_eq!(repo.git(&["rev-parse", "HEAD^"]).trim(), third);
    assert!(
        repo.git(&["log", "-1", "--format=%B"])
            .starts_with("Revert \"feat: hero\"")
    );
    assert_eq!(read(&repo, HERO).unwrap(), "\0one\n");
    assert_eq!(read(&repo, "new"), None);
    assert_eq!(read(&repo, "text").unwrap(), "two\n");
    assert_eq!(repo.git(&["status", "--porcelain"]).trim(), "?? own");
    // Nothing is left of it now.
    assert!(cli.revert(&second, &made, &cancel).await.is_err());
}

#[tokio::test]
async fn a_file_that_changed_since_stops_it_and_nothing_changes() {
    let (repo, [_, second, _]) = three();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    repo.write(HERO, b"\0three\n");
    let head = commit(&repo, "again");
    let plan = cli.revert_plan(&second, &cancel).await.unwrap();
    let since: Vec<&str> = plan.since.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(since, [HERO]);
    assert!(!plan.since[0].author_name.is_empty());
    let err = cli.revert(&second, &head, &cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "conflicts", "{err}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), head);
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[tokio::test]
async fn open_changes_in_the_same_file_are_never_overwritten() {
    let (repo, [_, second, third]) = three();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    repo.write(HERO, b"\0open work\n");
    let plan = cli.revert_plan(&second, &cancel).await.unwrap();
    assert_eq!(plan.in_the_way, [HERO]);
    let err = cli.revert(&second, &third, &cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "would_overwrite", "{err}");
    assert_eq!(read(&repo, HERO).unwrap(), "\0open work\n");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), third);
}
