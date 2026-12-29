//! A merge that stopped at conflicts: choosing, giving up, finishing.

mod support;

use barrage_core::RepoPath;
use barrage_git::{Running, Side};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

const MAP: &str = "Content/مستوى 1/L_Forest v2.umap";

fn rp(path: &str) -> RepoPath {
    RepoPath::parse(path).unwrap()
}

fn read(repo: &TestRepo, path: &str) -> Option<String> {
    let bytes = std::fs::read(repo.work.path().join(path)).ok()?;
    Some(String::from_utf8(bytes).unwrap().replace("\r\n", "\n"))
}

/// `side` is merged into `main`. In conflict: the map, changed on both;
/// `deleted there`, changed here; `deleted here`, changed there. `new` comes in.
fn stopped() -> TestRepo {
    let repo = TestRepo::new();
    for file in [MAP, "deleted there", "deleted here"] {
        repo.write(file, b"base\n");
    }
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "base"]);
    repo.git(&["switch", "-q", "-c", "side"]);
    repo.write(MAP, b"of the side\n");
    repo.write("deleted here", b"of the side\n");
    repo.write("new", b"of the side\n");
    repo.git(&["rm", "-q", "deleted there"]);
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "side"]);
    repo.git(&["switch", "-q", "main"]);
    repo.write(MAP, b"mine\n");
    repo.write("deleted there", b"mine\n");
    repo.git(&["rm", "-q", "deleted here"]);
    repo.git(&["commit", "-q", "-am", "main"]);
    let merge = std::process::Command::new("git")
        .args(["merge", "side"])
        .current_dir(repo.work.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.home().join("gitconfig"))
        .output()
        .unwrap();
    assert!(!merge.status.success());
    repo
}

#[tokio::test]
async fn it_is_named_with_its_message() {
    let repo = stopped();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let merging = cli.merging(&cancel).await.unwrap().unwrap();
    assert_eq!(merging.what, Running::Merge);
    assert_eq!(merging.theirs, "side");
    assert_eq!(merging.message, "Merge branch 'side'");
    assert!(merging.solved.is_empty());
    assert!(cli.merge_is_solved(&cancel).await.is_err());
    repo.git(&["merge", "--abort"]);
    assert_eq!(cli.merging(&cancel).await.unwrap(), None);
}

#[tokio::test]
async fn a_message_that_somebody_typed_belongs_to_this_merge_only() {
    let repo = stopped();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let typed = async || cli.merging(&cancel).await.unwrap().unwrap().typed;
    assert_eq!(typed().await, None);
    // A line with `#` is a line of the person, not a comment of git.
    let text = "دمج side\n\n#12 is done";
    cli.keep_merge_message(text, &cancel).await.unwrap();
    assert_eq!(typed().await.as_deref(), Some(text));
    cli.keep_merge_message(" ", &cancel).await.unwrap();
    assert_eq!(typed().await, None);
    cli.keep_merge_message("into main", &cancel).await.unwrap();
    let file = repo.work.path().join(".git/barrage-merge-message");
    assert!(!file.with_extension("new").exists());
    // Given up outside Gate, then the same branch comes into another one.
    repo.git(&["merge", "--abort"]);
    assert!(file.exists());
    repo.git(&["switch", "-q", "-c", "next"]);
    repo.git(&["commit", "-q", "--allow-empty", "-m", "next"]);
    repo.git(&["merge", "-q", "--no-commit", "-s", "ours", "side"]);
    assert_eq!(typed().await, None);
    repo.git(&["merge", "--abort"]);
    cli.keep_merge_message("late", &cancel).await.unwrap();
    assert!(!file.exists());
}

#[tokio::test]
async fn both_versions_are_told_apart() {
    let repo = stopped();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let map = cli.versions(&rp(MAP), &cancel).await.unwrap();
    assert_eq!(map.mine.size, Some(5));
    assert_eq!(map.theirs.size, Some(12));
    assert!(!map.theirs.author_name.is_empty());
    assert!(map.theirs.time > 0);
    let gone = cli.versions(&rp("deleted there"), &cancel).await.unwrap();
    assert_eq!((gone.mine.size, gone.theirs.size), (Some(5), None));
    // Not in conflict.
    assert!(cli.versions(&rp("new"), &cancel).await.is_err());
}

#[tokio::test]
async fn a_choice_can_be_changed_until_the_merge_is_finished() {
    let repo = stopped();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let take = async |path: &str, side| {
        cli.take_version(&rp(path), side, &cancel).await.0.unwrap();
    };
    take(MAP, Side::Theirs).await;
    assert_eq!(read(&repo, MAP).unwrap(), "of the side\n");
    take(MAP, Side::Mine).await;
    assert_eq!(read(&repo, MAP).unwrap(), "mine\n");
    take(MAP, Side::Theirs).await;
    take("deleted there", Side::Theirs).await;
    assert_eq!(read(&repo, "deleted there"), None);
    take("deleted there", Side::Mine).await;
    assert_eq!(read(&repo, "deleted there").unwrap(), "mine\n");
    take("deleted here", Side::Mine).await;
    assert_eq!(read(&repo, "deleted here"), None);

    cli.merge_is_solved(&cancel).await.unwrap();
    let merging = cli.merging(&cancel).await.unwrap().unwrap();
    assert_eq!(merging.solved.len(), 3);
    cli.commit(&merging.message, &cancel).await.unwrap();
    assert_eq!(cli.merging(&cancel).await.unwrap(), None);
    assert_eq!(
        repo.git(&["rev-list", "--parents", "-1", "HEAD"])
            .split(' ')
            .count(),
        3
    );
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
    assert_eq!(read(&repo, MAP).unwrap(), "of the side\n");
    assert_eq!(read(&repo, "new").unwrap(), "of the side\n");
}

#[tokio::test]
async fn a_conflict_marked_as_resolved_opens_again() {
    let repo = stopped();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let open = || repo.git(&["ls-files", "--unmerged"]);
    let before = open();
    repo.write(MAP, b"joined by hand\n");
    for path in [MAP, "deleted there"] {
        cli.stage(&[rp(path)], &cancel).await.unwrap();
        assert_ne!(open(), before);
        cli.unresolve(&rp(path), &cancel).await.unwrap();
        assert_eq!(open(), before);
    }
    assert_eq!(read(&repo, MAP).unwrap(), "joined by hand\n");
    // Not in conflict, and later no merge at all: git itself would open it.
    assert!(cli.unresolve(&rp("new"), &cancel).await.is_err());
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "merged"]);
    assert!(cli.unresolve(&rp(MAP), &cancel).await.is_err());
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[tokio::test]
async fn what_was_written_by_hand_is_kept() {
    let repo = stopped();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    repo.write(MAP, b"joined by hand\n");
    let (result, kept) = cli.take_version(&rp(MAP), Side::Mine, &cancel).await;
    result.unwrap();
    assert!(
        cli.undo_discard(&kept.unwrap().id)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(read(&repo, MAP).unwrap(), "joined by hand\n");
}

#[tokio::test]
async fn aborting_puts_everything_back() {
    let repo = stopped();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    repo.write("not staged", b"own\n");
    let (result, _) = cli.take_version(&rp(MAP), Side::Theirs, &cancel).await;
    result.unwrap();
    cli.abort_merge(&cancel).await.0.unwrap();
    assert_eq!(read(&repo, MAP).unwrap(), "mine\n");
    assert_eq!(read(&repo, "new"), None);
    assert_eq!(read(&repo, "not staged").unwrap(), "own\n");
    assert_eq!(
        repo.git(&["status", "--porcelain"]).trim(),
        "?? \"not staged\""
    );
    assert!(cli.abort_merge(&cancel).await.0.is_err());
}

#[tokio::test]
async fn aborting_never_deletes_a_file_that_was_staged_meanwhile() {
    let repo = stopped();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    repo.write("own", b"own work\n");
    repo.git(&["add", "own"]);
    let err = cli.abort_merge(&cancel).await.0.unwrap_err();
    assert_eq!(err.kind().as_str(), "would_overwrite", "{err}");
    assert!(err.to_string().contains("own"), "{err}");
    assert_eq!(read(&repo, "own").unwrap(), "own work\n");
    repo.git(&["rm", "-q", "--cached", "own"]);
    cli.abort_merge(&cancel).await.0.unwrap();
    assert_eq!(read(&repo, "own").unwrap(), "own work\n");
}

#[tokio::test]
async fn in_a_rebase_there_is_nothing_to_choose() {
    let repo = stopped();
    repo.git(&["merge", "--abort"]);
    let rebase = std::process::Command::new("git")
        .args(["rebase", "side"])
        .current_dir(repo.work.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.home().join("gitconfig"))
        .output()
        .unwrap();
    assert!(!rebase.status.success());
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let merging = cli.merging(&cancel).await.unwrap().unwrap();
    assert_eq!(merging.what, Running::Rebase);
    let (result, kept) = cli.take_version(&rp(MAP), Side::Mine, &cancel).await;
    assert!(result.is_err() && kept.is_none());
    assert!(cli.abort_merge(&cancel).await.0.is_err());
}

/// `mine` differs between the two sides, but the merge does not touch it.
#[tokio::test]
async fn aborting_keeps_a_staged_edit_in_a_file_that_only_this_branch_changed() {
    let repo = TestRepo::new();
    for path in ["both", "mine"] {
        repo.write(path, b"base\n");
    }
    repo.git(&["add", "."]);
    repo.git(&["commit", "-q", "-m", "base"]);
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.write("both", b"side\n");
    repo.git(&["commit", "-qam", "side"]);
    repo.git(&["checkout", "-q", "main"]);
    for path in ["both", "mine"] {
        repo.write(path, b"main\n");
    }
    repo.git(&["commit", "-qam", "main"]);
    // The merge stops, so the command fails.
    let merge = std::process::Command::new("git")
        .args(["merge", "-q", "side"])
        .current_dir(repo.work.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.home().join("gitconfig"))
        .output()
        .unwrap();
    assert!(!merge.status.success());
    repo.write("mine", b"my edit\n");
    repo.git(&["add", "mine"]);

    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    let err = cli.abort_merge(&cancel).await.0.unwrap_err();
    assert_eq!(err.kind().as_str(), "would_overwrite", "{err}");
    assert!(err.to_string().contains("mine"), "{err}");
    assert_eq!(read(&repo, "mine").unwrap(), "my edit\n");
}

#[tokio::test]
async fn aborting_keeps_what_was_written_into_a_conflict() {
    let repo = stopped();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    repo.write(MAP, b"joined by hand\n");
    let (result, kept) = cli.abort_merge(&cancel).await;
    result.unwrap();
    assert_eq!(read(&repo, MAP).unwrap(), "mine\n");
    let left = cli.undo_discard(&kept.unwrap().id).await.unwrap();
    assert!(left.is_empty());
    assert_eq!(read(&repo, MAP).unwrap(), "joined by hand\n");
}
