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

/// git deletes first and ends later. One that is stopped in between answers
/// with an error, and what it deleted is gone all the same.
async fn stopped_after_it_was_done<T: std::fmt::Debug>(
    repo: &TestRepo,
    what: &str,
    work: impl AsyncFnOnce(&CancellationToken) -> Result<T, barrage_git::GitError>,
) {
    let mark = repo.work.path().join(".git/barrage-test-done");
    let path = mark.to_str().unwrap().replace('\\', "/");
    let name = ".git/hooks/reference-transaction";
    let hook = format!(
        "#!/bin/sh\nchanged=$(cat)\n[ \"$1\" = committed ] || exit 0\ncase \"$changed\" in *refs/barrage/*) exit 0;; esac\n: > '{path}'\nsleep 30\n"
    );
    repo.write(name, hook.as_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let hook = repo.work.path().join(name);
        std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let cancel = CancellationToken::new();
    let seen = async {
        while !mark.exists() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    };
    let mut work = std::pin::pin!(work(&cancel));
    tokio::select! {
        done = &mut work => panic!("{what} ended before the hook ran: {done:?}"),
        () = seen => {}
        () = tokio::time::sleep(std::time::Duration::from_secs(60)) => {
            panic!("{what}: the hook did not run within a minute")
        }
    }
    cancel.cancel();
    work.await.unwrap_err();
    std::fs::remove_file(repo.work.path().join(name)).unwrap();
    std::fs::remove_file(mark).unwrap();
}

#[tokio::test]
async fn what_a_stopped_deletion_took_is_still_kept() {
    let repo = TestRepo::new();
    let base = commit(&repo, "base");
    repo.git(&["push"]);
    repo.git(&["branch", "old"]);
    repo.git(&["branch", "older"]);
    repo.git(&["tag", "v1"]);
    let last = commit(&repo, "last");
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();

    stopped_after_it_was_done(&repo, "delete_tag", async |c| cli.delete_tag("v1", c).await).await;
    stopped_after_it_was_done(&repo, "delete_branch", async |c| {
        cli.delete_branch("old", c).await
    })
    .await;
    let older = ["older".to_owned()];
    stopped_after_it_was_done(&repo, "delete_merged", async |c| {
        cli.delete_merged(&older, c).await
    })
    .await;
    stopped_after_it_was_done(&repo, "undo_commit", async |c| {
        cli.undo_commit(&last, c).await
    })
    .await;

    assert_eq!(repo.git(&["tag"]), "");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), base);
    let kept = cli.kept_commits(&cancel).await.unwrap();
    let of = |f: fn(&barrage_git::KeptCommit) -> Option<&String>| {
        let mut names: Vec<_> = kept.iter().filter_map(f).cloned().collect();
        names.sort();
        names
    };
    assert_eq!(of(|k| k.tag.as_ref()), ["v1"]);
    assert_eq!(of(|k| k.branch.as_ref()), ["old", "older"]);
    assert!(kept.iter().any(|k| k.commit == last));
}

#[tokio::test]
async fn a_lock_that_git_left_is_named() {
    let repo = TestRepo::new();
    commit(&repo, "base");
    repo.git(&["tag", "v1"]);
    repo.write(".git/packed-refs.lock", b"");
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let error = cli.delete_tag("v1", &cancel).await.unwrap_err();
    assert_eq!(error.kind().as_str(), "ref_locked");
    assert!(error.to_string().contains("packed-refs.lock"), "{error}");
}
