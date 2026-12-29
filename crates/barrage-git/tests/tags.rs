//! Making, sending and deleting tags.

mod support;

use barrage_git::{GitCli, GitError, Tag};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn code<T: std::fmt::Debug>(result: Result<T, GitError>) -> &'static str {
    result.unwrap_err().kind().as_str()
}

async fn tags(cli: &GitCli) -> Vec<Tag> {
    cli.tags(&CancellationToken::new()).await.unwrap()
}

#[tokio::test]
async fn a_tag_is_made_with_and_without_a_message() {
    let repo = TestRepo::new();
    let first = repo.commit_at("first", 1_700_000_000);
    let second = repo.commit_at("second", 1_700_000_100);
    // Would open an editor for a tag without a message.
    repo.git(&["config", "tag.gpgSign", "true"]);
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    cli.create_tag("v1", &first, None, &cancel).await.unwrap();
    repo.git(&["config", "tag.gpgSign", "false"]);
    let text = "First playable\n\n# not a comment\n";
    cli.create_tag("play/v2", &second, Some(text), &cancel)
        .await
        .unwrap();
    // A tag of a file is not listed.
    repo.git(&["tag", "file", "HEAD:README.md"]);

    let found = tags(&cli).await;
    let names: Vec<&str> = found.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["play/v2", "v1"]);
    assert_eq!(
        (&found[0].commit, found[0].summary.as_str()),
        (&second, "First playable")
    );
    assert_eq!(
        (&found[1].commit, found[1].summary.as_str()),
        (&first, "first")
    );
    assert_eq!(found[1].time, 1_700_000_000);
    let kept = repo.git(&["tag", "-l", "--format=%(contents)", "play/v2"]);
    assert!(kept.contains("# not a comment"), "{kept}");
}

#[tokio::test]
async fn a_name_is_never_taken_twice() {
    let repo = TestRepo::new();
    let old = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let new = repo.commit_at("next", 1_700_000_000);
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    cli.create_tag("v1", &old, None, &cancel).await.unwrap();
    for name in ["v1", "V1"] {
        let again = cli.create_tag(name, &new, None, &cancel).await;
        assert_eq!(code(again), "invalid_input", "{name}");
    }
    for name in ["", "-d", "a b", "a..b", "x.lock"] {
        let bad = cli.create_tag(name, &new, None, &cancel).await;
        assert_eq!(code(bad), "invalid_ref_name", "{name}");
    }
    let absent = cli.create_tag("v2", &"0".repeat(40), None, &cancel).await;
    assert_eq!(code(absent), "invalid_input");
    assert_eq!(repo.git(&["rev-parse", "v1"]).trim(), old);
    assert_eq!(tags(&cli).await.len(), 1);
}

#[tokio::test]
async fn a_tag_goes_to_the_server_after_its_commit() {
    let repo = TestRepo::new();
    let id = repo.commit_at("mine", 1_700_000_000);
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    cli.create_tag("v1", &id, Some("one"), &cancel)
        .await
        .unwrap();
    assert_eq!(code(cli.push_tag("v1", &cancel).await), "invalid_input");
    assert_eq!(repo.git(&["ls-remote", "--tags", "origin"]), "");
    repo.git(&["push", "-q", "origin", "main"]);
    cli.push_tag("v1", &cancel).await.unwrap();
    assert!(
        repo.git(&["ls-remote", "--tags", "origin"])
            .contains("refs/tags/v1")
    );
    assert_eq!(code(cli.push_tag("absent", &cancel).await), "invalid_input");
}

#[tokio::test]
async fn only_a_tag_of_this_computer_is_deleted() {
    let repo = TestRepo::new();
    let id = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    for name in ["here", "there"] {
        cli.create_tag(name, &id, None, &cancel).await.unwrap();
    }
    cli.push_tag("there", &cancel).await.unwrap();
    cli.delete_tag("here", &cancel).await.unwrap();
    assert_eq!(
        code(cli.delete_tag("there", &cancel).await),
        "invalid_input"
    );
    assert_eq!(code(cli.delete_tag("here", &cancel).await), "invalid_input");
    // Nobody can be asked: it stays.
    repo.git(&["tag", "local"]);
    repo.git(&["remote", "set-url", "origin", "no/such/folder"]);
    assert!(cli.delete_tag("local", &cancel).await.is_err());
    let names: Vec<String> = tags(&cli).await.into_iter().map(|t| t.name).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    repo.git(&["remote", "remove", "origin"]);
    cli.delete_tag("local", &cancel).await.unwrap();
}
