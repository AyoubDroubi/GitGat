//! Switching with open changes: they come along, or wait on their branch.

mod support;

use barrage_git::{GitCli, GitError, OpenWork};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn code<T: std::fmt::Debug>(result: Result<T, GitError>) -> &'static str {
    result.unwrap_err().kind().as_str()
}

fn read(repo: &TestRepo, path: &str) -> String {
    let text = std::fs::read_to_string(repo.work.path().join(path)).unwrap();
    text.replace("\r\n", "\n")
}

fn status(repo: &TestRepo) -> String {
    repo.git(&["status", "--porcelain"])
}

fn on(repo: &TestRepo) -> String {
    repo.git(&["branch", "--show-current"]).trim().to_owned()
}

/// On `main`; `other` has another `both.txt`. Open: a change to `mine.txt`, and
/// with `both` one to `both.txt` too.
async fn open_work(both: bool) -> (TestRepo, GitCli) {
    let repo = TestRepo::new();
    repo.write("both.txt", b"base\n");
    repo.write("mine.txt", b"base\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "base"]);
    repo.git(&["checkout", "-q", "-b", "other"]);
    repo.write("both.txt", b"other\n");
    repo.git(&["commit", "-qam", "other"]);
    repo.git(&["checkout", "-q", "main"]);
    repo.write("mine.txt", b"my work\n");
    if both {
        repo.write("both.txt", b"my work\n");
    }
    let cli = repo.cli().await;
    (repo, cli)
}

#[tokio::test]
async fn open_changes_come_along_where_the_branches_agree() {
    let (repo, cli) = open_work(false).await;
    let cancel = CancellationToken::new();
    assert_eq!(code(cli.switch("other", &cancel).await), "dirty_worktree");
    cli.switch_with("other", OpenWork::Bring, &cancel)
        .await
        .unwrap();
    assert_eq!(on(&repo), "other");
    assert_eq!(read(&repo, "mine.txt"), "my work\n");
    assert_eq!(read(&repo, "both.txt"), "other\n");
    assert_eq!(status(&repo), " M mine.txt\n");
}

#[tokio::test]
async fn a_file_that_the_other_branch_changed_can_not_come_along() {
    let (repo, cli) = open_work(true).await;
    let result = cli
        .switch_with("other", OpenWork::Bring, &CancellationToken::new())
        .await;
    assert_eq!(code(result), "would_overwrite");
    assert_eq!(on(&repo), "main");
    assert_eq!(status(&repo), " M both.txt\n M mine.txt\n");
}

#[tokio::test]
async fn work_that_is_put_aside_waits_on_its_branch() {
    let (repo, cli) = open_work(true).await;
    let cancel = CancellationToken::new();
    repo.write("new.txt", b"new\n");
    repo.write("loose.txt", b"loose\n");
    repo.git(&["add", "mine.txt", "new.txt"]);
    let before = status(&repo);
    cli.switch_with("other", OpenWork::Aside, &cancel)
        .await
        .unwrap();
    assert_eq!(on(&repo), "other");
    // A file that Git does not know stays, as with every switch.
    assert_eq!(status(&repo), "?? loose.txt\n");
    assert_eq!(read(&repo, "both.txt"), "other\n");

    let waiting = cli.asides(&cancel).await.unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].branch.as_deref(), Some("main"));
    assert_eq!(waiting[0].files, ["both.txt", "mine.txt", "new.txt"]);

    cli.switch("main", &cancel).await.unwrap();
    cli.bring_aside(&waiting[0].id, &cancel).await.unwrap();
    assert_eq!(status(&repo), before);
    assert_eq!(read(&repo, "both.txt"), "my work\n");
    assert!(cli.asides(&cancel).await.unwrap().is_empty());
}

/// An untracked file is where the other branch has one of its own.
#[tokio::test]
async fn a_switch_that_is_refused_leaves_everything_as_it_was() {
    let (repo, cli) = open_work(true).await;
    let cancel = CancellationToken::new();
    repo.git(&["stash", "-q"]);
    repo.git(&["checkout", "-q", "other"]);
    repo.write("way.txt", b"theirs\n");
    repo.git(&["add", "way.txt"]);
    repo.git(&["commit", "-q", "-m", "way"]);
    repo.git(&["checkout", "-q", "main"]);
    repo.git(&["stash", "pop", "-q"]);
    repo.write("way.txt", b"mine\n");
    repo.git(&["add", "mine.txt"]);
    let before = status(&repo);
    let result = cli.switch_with("other", OpenWork::Aside, &cancel).await;
    assert_eq!(code(result), "would_overwrite");
    assert_eq!(on(&repo), "main");
    assert_eq!(status(&repo), before);
    assert_eq!(read(&repo, "way.txt"), "mine\n");
    assert_eq!(read(&repo, "both.txt"), "my work\n");
    assert!(cli.asides(&cancel).await.unwrap().is_empty());
}

#[tokio::test]
async fn work_does_not_come_back_over_other_work() {
    let (repo, cli) = open_work(true).await;
    let cancel = CancellationToken::new();
    cli.switch_with("other", OpenWork::Aside, &cancel)
        .await
        .unwrap();
    let id = cli.asides(&cancel).await.unwrap()[0].id.clone();
    // `both.txt` is another one here.
    assert_eq!(code(cli.bring_aside(&id, &cancel).await), "conflicts");
    assert_eq!(status(&repo), "");
    cli.switch("main", &cancel).await.unwrap();
    repo.write("both.txt", b"newer work\n");
    assert_eq!(code(cli.bring_aside(&id, &cancel).await), "would_overwrite");
    assert_eq!(read(&repo, "both.txt"), "newer work\n");
    assert_eq!(cli.asides(&cancel).await.unwrap().len(), 1);
}

#[tokio::test]
async fn what_a_terminal_put_aside_is_listed_too() {
    let (repo, cli) = open_work(false).await;
    let cancel = CancellationToken::new();
    repo.git(&["stash", "push", "-q", "-m", "before lunch"]);
    let waiting = cli.asides(&cancel).await.unwrap();
    assert_eq!(waiting[0].branch.as_deref(), Some("main"));
    assert_eq!(waiting[0].message, "before lunch");
    assert_eq!(
        code(cli.bring_aside("stash@{0}", &cancel).await),
        "invalid_input"
    );
    cli.bring_aside(&waiting[0].id, &cancel).await.unwrap();
    assert_eq!(read(&repo, "mine.txt"), "my work\n");
}

#[tokio::test]
async fn a_staged_version_that_does_not_fit_any_more_stays_in_the_stash() {
    let repo = TestRepo::new();
    let text = |first: &str, last: &str| format!("{first}\n2\n3\n4\n5\n6\n7\n8\n{last}\n");
    repo.write("file.txt", text("1", "9").as_bytes());
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "base"]);
    repo.git(&["checkout", "-q", "-b", "other"]);
    repo.write("file.txt", text("other", "9").as_bytes());
    repo.git(&["commit", "-qam", "other"]);
    repo.git(&["checkout", "-q", "main"]);
    repo.write("file.txt", text("staged", "9").as_bytes());
    repo.git(&["add", "file.txt"]);
    repo.write("file.txt", text("1", "mine").as_bytes());
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    cli.switch_with("other", OpenWork::Aside, &cancel)
        .await
        .unwrap();

    let id = cli.asides(&cancel).await.unwrap()[0].id.clone();
    let left = cli.bring_aside(&id, &cancel).await.unwrap();
    assert_eq!(left, ["file.txt"]);
    assert_eq!(read(&repo, "file.txt"), text("other", "mine"));
    assert_eq!(cli.asides(&cancel).await.unwrap()[0].id, id);
    let staged = repo.git(&["show", &format!("{id}^2:file.txt")]);
    assert_eq!(staged.replace("\r\n", "\n"), text("staged", "9"));
}

#[tokio::test]
async fn a_new_file_in_the_way_stops_it_before_anything_changes() {
    let (repo, cli) = open_work(false).await;
    let cancel = CancellationToken::new();
    repo.write("new.txt", b"new\n");
    repo.git(&["stash", "push", "-q", "-u"]);
    let waiting = cli.asides(&cancel).await.unwrap();
    assert_eq!(waiting[0].files, ["mine.txt", "new.txt"]);
    // Ignored, so the status does not show it.
    repo.write(".git/info/exclude", b"new.txt\n");
    repo.write("new.txt", b"another\n");
    let result = cli.bring_aside(&waiting[0].id, &cancel).await;
    assert_eq!(code(result), "would_overwrite");
    assert_eq!(read(&repo, "mine.txt"), "base\n");
    assert_eq!(read(&repo, "new.txt"), "another\n");
}

#[tokio::test]
async fn a_file_with_only_a_staged_version_is_listed() {
    let (repo, cli) = open_work(false).await;
    let cancel = CancellationToken::new();
    repo.write("both.txt", b"staged\n");
    repo.git(&["add", "both.txt"]);
    repo.write("both.txt", b"base\n");
    repo.git(&["stash", "push", "-q"]);
    let waiting = cli.asides(&cancel).await.unwrap();
    assert_eq!(waiting[0].files, ["both.txt", "mine.txt"]);
}
