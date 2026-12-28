//! What was deleted or taken back can return.

mod support;

use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn commit(repo: &TestRepo, name: &str) -> String {
    repo.write(name, name.as_bytes());
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", name]);
    repo.git(&["rev-parse", "HEAD"]).trim().to_owned()
}

#[tokio::test]
async fn a_deleted_branch_comes_back_with_its_name() {
    let repo = TestRepo::new();
    let tip = commit(&repo, "fog");
    repo.git(&["branch", "spike/fog"]);
    commit(&repo, "later");
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    cli.delete_branch("spike/fog", &cancel).await.unwrap();
    let kept = cli.kept_commits(&cancel).await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].branch.as_deref(), Some("spike/fog"));
    assert_eq!(
        (kept[0].commit.as_str(), kept[0].summary.as_str()),
        (tip.as_str(), "fog")
    );
    let name = cli.get_commit_back(&kept[0].id, &cancel).await.unwrap();
    assert_eq!(name, "spike/fog");
    assert_eq!(repo.git(&["rev-parse", "spike/fog"]).trim(), tip);
    assert!(cli.kept_commits(&cancel).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_branch_that_was_not_deleted_is_not_listed() {
    let repo = TestRepo::new();
    commit(&repo, "base");
    repo.git(&["checkout", "-q", "-b", "open"]);
    commit(&repo, "not merged");
    repo.git(&["checkout", "-q", "main"]);
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    assert!(cli.delete_branch("open", &cancel).await.is_err());
    assert!(cli.kept_commits(&cancel).await.unwrap().is_empty());
}

/// Its files are staged again after the undo, but somebody may throw those
/// away: the commit itself is still there.
#[tokio::test]
async fn a_commit_that_was_taken_back_returns_on_a_branch() {
    let repo = TestRepo::new();
    commit(&repo, "base");
    repo.git(&["push"]);
    let id = commit(&repo, "hero door");
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    cli.undo_commit(&id, &cancel).await.unwrap();
    repo.git(&["reset", "-q", "--hard"]);
    let kept = cli.kept_commits(&cancel).await.unwrap();
    assert_eq!(
        (kept[0].branch.as_ref(), kept[0].summary.as_str()),
        (None, "hero door")
    );
    let name = cli.get_commit_back(&kept[0].id, &cancel).await.unwrap();
    assert_eq!(name, format!("back/{}", &id[..7]));
    assert_eq!(repo.git(&["rev-parse", &name]).trim(), id);
}

#[tokio::test]
async fn only_what_is_kept_can_be_brought_back() {
    let repo = TestRepo::new();
    commit(&repo, "base");
    let cli = repo.cli().await;
    for id in ["", "../../heads/main", "1/commit"] {
        let err = cli
            .get_commit_back(id, &CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(err.kind().as_str(), "invalid_input", "{id}");
    }
}
