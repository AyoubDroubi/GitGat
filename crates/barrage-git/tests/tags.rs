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

/// Made without a branch, a commit may have nothing but its tag.
#[tokio::test]
async fn a_deleted_tag_and_its_commit_can_return() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    repo.git(&["checkout", "-q", "--detach"]);
    repo.write("alone.txt", b"alone");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "only a tag holds it"]);
    let id = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let cli = repo.cli().await;
    cli.create_tag("plain", &id, None, &cancel).await.unwrap();
    cli.create_tag("v1", &id, Some("First release"), &cancel)
        .await
        .unwrap();
    let object = repo.git(&["rev-parse", "refs/tags/v1"]);
    repo.git(&["checkout", "-q", "main"]);
    for name in ["plain", "v1"] {
        cli.delete_tag(name, &cancel).await.unwrap();
    }
    assert!(tags(&cli).await.is_empty());
    repo.git(&["reflog", "expire", "--expire=now", "--all"]);
    repo.git(&["gc", "-q", "--prune=now"]);

    let kept = cli.kept_commits(&cancel).await.unwrap();
    assert_eq!(kept.len(), 2);
    for kept in kept {
        assert_eq!(kept.commit, id);
        assert_eq!(kept.summary, "only a tag holds it");
        assert_eq!(kept.branch, None);
        let name = cli.get_commit_back(&kept.id, &cancel).await.unwrap();
        assert_eq!(Some(name), kept.tag);
    }
    assert_eq!(repo.git(&["rev-parse", "refs/tags/v1"]), object);
    assert_eq!(repo.git(&["rev-parse", "plain"]).trim(), id);
    assert!(cli.kept_commits(&cancel).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_tag_that_came_back_replaces_no_other() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let id = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let cli = repo.cli().await;
    cli.create_tag("v1", &id, Some("old"), &cancel)
        .await
        .unwrap();
    cli.delete_tag("v1", &cancel).await.unwrap();
    cli.create_tag("v1", &id, None, &cancel).await.unwrap();
    let kept = cli.kept_commits(&cancel).await.unwrap();
    assert_eq!(
        code(cli.get_commit_back(&kept[0].id, &cancel).await),
        "invalid_input"
    );
    assert_eq!(repo.git(&["rev-parse", "refs/tags/v1"]).trim(), id);
    assert_eq!(cli.kept_commits(&cancel).await.unwrap().len(), 1);
}
