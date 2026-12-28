//! Staging, unstaging and discarding single lines.

mod support;

use barrage_core::RepoPath;
use barrage_git::{DiffKind, DiffLine, GitCli, LineAction, LineKind};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

const FILE: &str = "a.txt";

fn path() -> RepoPath {
    RepoPath::parse(FILE).unwrap()
}

async fn repo(committed: &str, now: &str) -> (TestRepo, GitCli) {
    let repo = TestRepo::new();
    repo.git(&["config", "core.autocrlf", "false"]);
    repo.write(FILE, committed.as_bytes());
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "base"]);
    repo.write(FILE, now.as_bytes());
    let cli = repo.cli().await;
    (repo, cli)
}

/// The changed lines that the window shows, as far as their text is in `texts`.
async fn lines(cli: &GitCli, staged: bool, texts: &[&str]) -> Vec<DiffLine> {
    let cancel = CancellationToken::new();
    let diff = cli.diff_file(&path(), staged, &cancel).await.unwrap();
    let DiffKind::Text { hunks, .. } = diff.kind else {
        panic!("no text")
    };
    hunks
        .into_iter()
        .flat_map(|h| h.lines)
        .filter(|l| matches!(l.kind, LineKind::Added | LineKind::Deleted))
        .filter(|l| texts.contains(&l.text.as_str()))
        .collect()
}

async fn act(cli: &GitCli, action: LineAction, texts: &[&str]) {
    let chosen = lines(cli, action == LineAction::Unstage, texts).await;
    assert!(!chosen.is_empty(), "{texts:?}");
    let (result, _) = cli
        .change_lines(&path(), action, &chosen, &CancellationToken::new())
        .await;
    result.unwrap();
}

fn index(repo: &TestRepo) -> String {
    repo.git(&["cat-file", "blob", ":a.txt"])
}

fn folder(repo: &TestRepo) -> String {
    std::fs::read_to_string(repo.work.path().join(FILE)).unwrap()
}

#[tokio::test]
async fn one_of_two_changes_is_staged_and_unstaged() {
    let (repo, cli) = repo("1\n2\n3\n", "one\n2\nthree\n").await;
    act(&cli, LineAction::Stage, &["1", "one"]).await;
    assert_eq!(index(&repo), "one\n2\n3\n");
    assert_eq!(folder(&repo), "one\n2\nthree\n");
    act(&cli, LineAction::Stage, &["3", "three"]).await;
    assert_eq!(index(&repo), "one\n2\nthree\n");
    act(&cli, LineAction::Unstage, &["1", "one"]).await;
    assert_eq!(index(&repo), "1\n2\nthree\n");
    assert_eq!(folder(&repo), "one\n2\nthree\n");
}

#[tokio::test]
async fn line_ends_and_arabic_stay_as_they_are() {
    let (repo, cli) = repo("باب\r\n2\r\n", "شباك\r\n2\r\nجديد\r\n").await;
    act(&cli, LineAction::Stage, &["جديد\r"]).await;
    assert_eq!(index(&repo), "باب\r\n2\r\nجديد\r\n");
}

/// Git keeps `\n`, the folder has `\r\n`.
#[tokio::test]
async fn a_discarded_line_gets_the_line_ends_of_the_folder() {
    let (repo, _) = repo("1\n2\n3\n", "1\n2\n3\n").await;
    repo.git(&["config", "core.autocrlf", "true"]);
    repo.write(FILE, b"one\r\n2\r\n3\r\nfour\r\n");
    let cli = repo.cli().await;
    act(&cli, LineAction::Discard, &["1", "one"]).await;
    assert_eq!(folder(&repo), "1\r\n2\r\n3\r\nfour\r\n");
    act(&cli, LineAction::Stage, &["four"]).await;
    assert_eq!(index(&repo), "1\n2\n3\nfour\n");
}

#[tokio::test]
async fn a_last_line_without_an_end_is_not_joined_with_the_next() {
    let (repo, cli) = repo("1\n2", "1\n2\n3\n4").await;
    act(&cli, LineAction::Stage, &["3"]).await;
    assert_eq!(index(&repo), "1\n2\n3\n");
    act(&cli, LineAction::Discard, &["4"]).await;
    assert_eq!(folder(&repo), "1\n2\n3\n");
}

#[tokio::test]
async fn a_discarded_line_comes_back() {
    let (repo, cli) = repo("1\n2\n", "one\n2\nnew\n").await;
    let chosen = lines(&cli, false, &["new"]).await;
    let (result, kept) = cli
        .change_lines(
            &path(),
            LineAction::Discard,
            &chosen,
            &CancellationToken::new(),
        )
        .await;
    result.unwrap();
    assert_eq!(folder(&repo), "one\n2\n");
    cli.undo_discard(&kept.unwrap().id).await.unwrap();
    assert_eq!(folder(&repo), "one\n2\nnew\n");
}

#[tokio::test]
async fn lines_that_are_not_there_any_more_change_nothing() {
    let (repo, cli) = repo("1\n2\n", "one\n2\n").await;
    let chosen = lines(&cli, false, &["1", "one"]).await;
    repo.write(FILE, b"other\n2\n");
    for action in [LineAction::Stage, LineAction::Discard] {
        let (result, _) = cli
            .change_lines(&path(), action, &chosen, &CancellationToken::new())
            .await;
        assert_eq!(result.unwrap_err().kind().as_str(), "diff_changed");
    }
    assert_eq!(index(&repo), "1\n2\n");
    assert_eq!(folder(&repo), "other\n2\n");
}

#[tokio::test]
async fn a_new_file_goes_as_a_whole() {
    let (repo, cli) = repo("1\n", "1\n").await;
    repo.git(&["rm", "-q", "--cached", FILE]);
    repo.git(&["commit", "-q", "-m", "gone"]);
    let chosen = lines(&cli, false, &["1"]).await;
    let (result, _) = cli
        .change_lines(
            &path(),
            LineAction::Stage,
            &chosen,
            &CancellationToken::new(),
        )
        .await;
    assert_eq!(result.unwrap_err().kind().as_str(), "invalid_input");
}
