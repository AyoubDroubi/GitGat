//! Searching the history, and the history of one file.

mod support;

use barrage_core::RepoPath;
use barrage_git::{GitCli, Search, search_history};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn commit(repo: &TestRepo, file: &str, content: &str, message: &str) {
    repo.write(file, content.as_bytes());
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", message]);
}

fn search(repo: &TestRepo, text: &str, skip: usize, look: usize) -> Search {
    let head = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let cancel = CancellationToken::new();
    search_history(repo.work.path(), &[head], text, skip, look, &cancel).unwrap()
}

fn titles(found: &Search) -> Vec<&str> {
    found.commits.iter().map(|c| c.summary.as_str()).collect()
}

#[test]
fn every_word_has_to_be_in_the_message_or_the_author() {
    let repo = TestRepo::new();
    commit(&repo, "a", "1", "Hero DOOR\n\nopens with a key");
    commit(&repo, "a", "2", "Hero window");
    let author = repo.git(&["log", "-1", "--format=%an"]).trim().to_owned();
    for (text, expected) in [
        ("door hero", vec!["Hero DOOR"]),
        ("KEY", vec!["Hero DOOR"]),
        ("hero", vec!["Hero window", "Hero DOOR"]),
        ("hero gate", vec![]),
    ] {
        assert_eq!(titles(&search(&repo, text, 0, 100)), expected, "{text}");
    }
    let by_author = search(&repo, &format!("{author} window"), 0, 100);
    assert_eq!(titles(&by_author), ["Hero window"]);
}

#[test]
fn arabic_vowel_marks_do_not_matter() {
    let repo = TestRepo::new();
    commit(&repo, "a", "1", "بابُ القَلعة");
    assert_eq!(search(&repo, "القلعة", 0, 100).commits.len(), 1);
    assert_eq!(search(&repo, "بَاب", 0, 100).commits.len(), 1);
}

#[test]
fn the_first_characters_of_an_id_find_the_commit() {
    let repo = TestRepo::new();
    commit(&repo, "a", "1", "one");
    let id = repo.git(&["rev-parse", "HEAD"]);
    let found = search(&repo, &id[..10], 0, 100);
    assert_eq!(titles(&found), ["one"]);
}

#[test]
fn it_says_how_far_it_looked() {
    let repo = TestRepo::new();
    for n in 1..=4 {
        commit(&repo, "a", &n.to_string(), &format!("door {n}"));
    }
    // With the first commit of every test repository there are five.
    let first = search(&repo, "door", 0, 2);
    assert_eq!(titles(&first), ["door 4", "door 3"]);
    assert_eq!((first.looked, first.done), (2, false));
    let rest = search(&repo, "door", 2, 100);
    assert_eq!(titles(&rest), ["door 2", "door 1"]);
    assert_eq!((rest.looked, rest.done), (3, true));
}

#[test]
fn a_search_can_be_stopped() {
    let repo = TestRepo::new();
    let head = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let cancel = CancellationToken::new();
    cancel.cancel();
    let result = search_history(repo.work.path(), &[head], "x", 0, 100, &cancel);
    assert_eq!(result.unwrap_err().kind().as_str(), "cancelled");
}

async fn file_history(
    cli: &GitCli,
    path: &str,
    skip: usize,
    limit: usize,
) -> Vec<(String, String)> {
    let path = RepoPath::parse(path).unwrap();
    let cancel = CancellationToken::new();
    let found = cli.file_history(&path, skip, limit, &cancel).await.unwrap();
    found
        .into_iter()
        .map(|f| (f.commit.summary, f.path))
        .collect()
}

#[tokio::test]
async fn the_history_of_a_file_goes_on_under_its_old_name() {
    let repo = TestRepo::new();
    let content = "one\ntwo\nthree\nfour\nfive\n";
    commit(&repo, "old باب.txt", content, "made");
    commit(&repo, "other.txt", "x", "other");
    repo.git(&["mv", "old باب.txt", "new.txt"]);
    repo.git(&["commit", "-q", "-m", "renamed"]);
    commit(&repo, "new.txt", &format!("{content}six\n"), "changed");
    let cli = repo.cli().await;
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    assert_eq!(
        file_history(&cli, "new.txt", 0, 10).await,
        [
            pair("changed", "new.txt"),
            pair("renamed", "new.txt"),
            pair("made", "old باب.txt"),
        ]
    );
    assert_eq!(
        file_history(&cli, "new.txt", 1, 1).await,
        [pair("renamed", "new.txt")]
    );
}
