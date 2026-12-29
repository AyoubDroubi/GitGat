//! What helps with a commit message, and who commits.

mod support;

use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn commit(repo: &TestRepo, message: &str) {
    repo.git(&["commit", "-q", "--allow-empty", "-m", message]);
}

#[tokio::test]
async fn the_last_own_messages_come_once_and_whole() {
    let repo = TestRepo::new();
    commit(&repo, "one\n\nwith a body");
    commit(&repo, "two");
    commit(&repo, "one\n\nwith a body");
    repo.git(&[
        "-c",
        "user.email=other@example.invalid",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "not mine",
    ]);
    let cli = repo.cli().await;
    let messages = cli.last_messages(2, &CancellationToken::new()).await;
    assert_eq!(messages.unwrap(), ["one\n\nwith a body", "two"]);
}

#[tokio::test]
async fn the_template_comes_without_its_comments() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    assert_eq!(cli.commit_template(&cancel).await.unwrap(), None);
    repo.write(
        "words.txt",
        b"# a hint\r\nWhy:\r\n\r\nTicket:\r\n# more\r\n",
    );
    repo.git(&["config", "commit.template", "words.txt"]);
    assert_eq!(
        cli.commit_template(&cancel).await.unwrap().as_deref(),
        Some("Why:\n\nTicket:")
    );
    // A template that is gone is no reason to fail.
    repo.git(&["config", "commit.template", "gone.txt"]);
    assert_eq!(cli.commit_template(&cancel).await.unwrap(), None);
}

#[tokio::test]
async fn name_and_address_are_set_for_this_repository_only() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    cli.set_identity(" أيوب ", "a@example.invalid", &cancel)
        .await
        .unwrap();
    let who = cli.identity(&cancel).await.unwrap();
    assert_eq!(who.name.as_deref(), Some("أيوب"));
    assert_eq!(who.email.as_deref(), Some("a@example.invalid"));
    assert_eq!(repo.git(&["config", "--local", "user.name"]).trim(), "أيوب");
    for (name, email) in [("", "a@b"), ("a", ""), ("a", "no address"), ("<>", "a@b")] {
        let result = cli.set_identity(name, email, &cancel).await;
        assert_eq!(result.unwrap_err().kind().as_str(), "invalid_input");
    }
    repo.git(&["config", "--local", "user.name", ""]);
    assert_eq!(cli.identity(&cancel).await.unwrap().name, None);
}

#[tokio::test]
async fn a_config_that_git_cannot_read_is_not_a_person_without_a_name() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    repo.write(".git/config", b"[user\n");
    assert!(cli.identity(&CancellationToken::new()).await.is_err());
}
