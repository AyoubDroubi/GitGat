//! Combine: a branch and its upstream that both have new commits. Nothing may
//! change before somebody saw what will, and a combine that cannot be done
//! leaves everything as it was.

mod support;

use std::collections::BTreeMap;

use barrage_core::RepoPath;
use barrage_git::{Combine, GitCli, GitError, Side};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn code<T: std::fmt::Debug>(result: Result<T, GitError>) -> &'static str {
    result.unwrap_err().kind().as_str()
}

/// `main` with one commit here that writes `mine`, and one on the server that
/// writes `theirs`. Both know `base.txt` and `gone.txt`.
async fn diverged(mine: &str, theirs: &str) -> (TestRepo, GitCli) {
    let repo = TestRepo::new();
    repo.write("base.txt", b"base\n");
    repo.write("gone.txt", b"base\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "base"]);
    repo.git(&["push"]);
    let other = repo.clone_second();
    other.write(theirs, b"theirs\n");
    other.git(&["add", "-A"]);
    other.git(&["commit", "-m", "from the server"]);
    other.git(&["push", "origin", "main"]);
    repo.write(mine, b"mine\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "from here"]);
    let cli = repo.cli().await;
    cli.fetch(&CancellationToken::new()).await.unwrap();
    (repo, cli)
}

/// Everything a combine could change.
fn picture(repo: &TestRepo) -> [String; 4] {
    [
        repo.git(&["for-each-ref"]),
        repo.git(&["rev-parse", "HEAD"]),
        repo.git(&["status", "--porcelain", "--untracked-files=all"]),
        repo.git(&["ls-files", "-s"]),
    ]
}

async fn look(cli: &GitCli) -> Combine {
    cli.combine_preview(&CancellationToken::new())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_preview_says_what_will_happen_and_changes_nothing() {
    let (repo, cli) = diverged("mine.txt", "theirs.txt").await;
    let before = picture(&repo);
    let plan = look(&cli).await;
    assert_eq!(picture(&repo), before);
    assert_eq!(
        (plan.branch.as_str(), plan.upstream.as_str()),
        ("main", "origin/main")
    );
    assert_eq!((plan.ours_count, plan.theirs_count), (1, 1));
    assert_eq!(plan.commits[0].summary, "from the server");
    assert_eq!(plan.files, ["theirs.txt"]);
    assert!(plan.both.is_empty() && plan.in_the_way.is_empty());
}

#[tokio::test]
async fn a_combine_joins_both_in_one_commit_and_pushes_nothing() {
    let (repo, cli) = diverged("mine.txt", "theirs.txt").await;
    let cancel = CancellationToken::new();
    let plan = look(&cli).await;
    // Work that is not in the way stays as it is.
    repo.write("base.txt", b"open work\n");
    repo.write("note.txt", b"new\n");
    let id = cli
        .combine(&plan.ours, &plan.theirs, &cancel)
        .await
        .unwrap();
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), id);
    let parents = repo.git(&["log", "-1", "--format=%P"]);
    assert_eq!(parents.trim(), format!("{} {}", plan.ours, plan.theirs));
    assert_eq!(
        repo.git(&["log", "-1", "--format=%s"]).trim(),
        "Merge remote-tracking branch 'origin/main' into main"
    );
    assert_eq!(
        repo.git(&["status", "--porcelain"]),
        " M base.txt\n?? note.txt\n"
    );
    for (file, text) in [("mine.txt", "mine\n"), ("theirs.txt", "theirs\n")] {
        assert_eq!(repo.git(&["show", &format!("HEAD:{file}")]), text);
        assert!(repo.work.path().join(file).exists());
    }
    assert_eq!(
        repo.git(&["rev-parse", "origin/main"]).trim(),
        plan.theirs,
        "nothing is pushed"
    );
}

#[tokio::test]
async fn a_file_changed_on_both_sides_stops_it() {
    let (repo, cli) = diverged("base.txt", "base.txt").await;
    let plan = look(&cli).await;
    assert_eq!(plan.both.len(), 1);
    assert_eq!(plan.both[0].path, "base.txt");
    assert_eq!(plan.both[0].author_name, "Barrage Test B");
    assert!(plan.both[0].time > 0);
    let before = picture(&repo);
    let result = cli
        .combine(&plan.ours, &plan.theirs, &CancellationToken::new())
        .await;
    assert_eq!(code(result), "conflicts");
    assert_eq!(picture(&repo), before);
    assert!(!repo.work.path().join(".git/MERGE_HEAD").exists());
}

#[tokio::test]
async fn the_same_change_on_both_sides_is_no_conflict() {
    let (repo, cli) = diverged("mine.txt", "same.txt").await;
    repo.write("same.txt", b"theirs\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "the same"]);
    let plan = look(&cli).await;
    assert!(plan.both.is_empty(), "{:?}", plan.both);
    assert!(plan.files.is_empty(), "{:?}", plan.files);
    cli.combine(&plan.ours, &plan.theirs, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

/// A file here and a folder of that name there: no file is changed twice, but
/// git cannot have both.
#[tokio::test]
async fn a_file_where_the_server_has_a_folder_stops_it() {
    let (repo, cli) = diverged("thing", "thing/inside.txt").await;
    let before = picture(&repo);
    let plan = look(&cli).await;
    assert!(!plan.both.is_empty());
    let result = cli
        .combine(&plan.ours, &plan.theirs, &CancellationToken::new())
        .await;
    assert_eq!(code(result), "conflicts");
    assert_eq!(picture(&repo), before);
}

/// Windows takes both names for one file, git for two: joined, the folder would
/// hold only one of them.
#[tokio::test]
async fn names_that_are_one_file_on_windows_stop_it() {
    for (mine, theirs) in [
        ("Hero.txt", "hero.txt"),
        ("Art/Hero.txt", "art/hero.txt"),
        ("Thing", "thing/inside.txt"),
        ("Thing/inside.txt", "thing"),
    ] {
        let (repo, cli) = diverged(mine, theirs).await;
        let before = picture(&repo);
        let plan = look(&cli).await;
        assert_eq!(plan.both.len(), 1, "{mine} and {theirs}");
        assert_eq!(plan.both[0].path, theirs);
        assert_eq!(plan.both[0].author_name, "Barrage Test B");
        assert!(format!("{:?}", plan.both[0]).contains(mine));
        assert!(plan.files.is_empty());
        let result = cli
            .combine(&plan.ours, &plan.theirs, &CancellationToken::new())
            .await;
        assert_eq!(code(result), "conflicts");
        assert_eq!(picture(&repo), before);
        assert_eq!(
            std::fs::read(repo.work.path().join(mine)).unwrap(),
            b"mine\n"
        );
    }
}

/// The file here is as old as the last common commit: it counts as well.
#[tokio::test]
async fn an_old_file_here_counts_for_names_too() {
    let (repo, cli) = diverged("mine.txt", "theirs.txt").await;
    let other = repo.clone_second();
    other.write("BASE.txt", b"theirs\n");
    // As from a computer where the two are two files: this disk holds one of them.
    let id = other.git(&["hash-object", "-w", "BASE.txt"]);
    let entry = format!("100644,{},BASE.txt", id.trim());
    other.git(&["update-index", "--add", "--cacheinfo", &entry]);
    other.git(&["commit", "-m", "the same name in capitals"]);
    other.git(&["push", "origin", "main"]);
    cli.fetch(&CancellationToken::new()).await.unwrap();
    let plan = look(&cli).await;
    assert_eq!(plan.both.len(), 1, "{plan:?}");
    assert_eq!(plan.both[0].path, "BASE.txt");
    assert!(format!("{:?}", plan.both[0]).contains("base.txt"));
}

/// The server changed only the case of a name: nothing of here is lost.
#[tokio::test]
async fn a_name_that_changed_its_case_on_the_server_is_no_conflict() {
    let (repo, cli) = diverged("mine.txt", "theirs.txt").await;
    let other = repo.clone_second();
    other.git(&["mv", "base.txt", "Base.txt"]);
    other.git(&["commit", "-m", "another case"]);
    other.git(&["push", "origin", "main"]);
    cli.fetch(&CancellationToken::new()).await.unwrap();
    let plan = look(&cli).await;
    assert!(plan.both.is_empty(), "{:?}", plan.both);
    assert!(plan.files.contains(&"Base.txt".to_owned()));
}

#[tokio::test]
async fn open_changes_in_a_file_that_comes_stop_it() {
    for staged in [false, true] {
        let (repo, cli) = diverged("mine.txt", "base.txt").await;
        repo.write("base.txt", b"open work\n");
        if staged {
            repo.git(&["add", "base.txt"]);
        }
        let plan = look(&cli).await;
        assert_eq!(plan.in_the_way.len(), 1);
        assert_eq!(plan.in_the_way[0].path, "base.txt");
        assert_eq!(plan.in_the_way[0].author_name, "Barrage Test B");
        let before = picture(&repo);
        let result = cli
            .combine(&plan.ours, &plan.theirs, &CancellationToken::new())
            .await;
        assert_eq!(code(result), "would_overwrite");
        assert_eq!(picture(&repo), before);
        assert_eq!(
            std::fs::read(repo.work.path().join("base.txt")).unwrap(),
            b"open work\n"
        );
    }
}

#[tokio::test]
async fn an_ignored_file_in_the_way_is_not_overwritten() {
    let (repo, cli) = diverged(".gitignore", "local.ini").await;
    repo.write(".gitignore", b"*.ini\n");
    repo.git(&["commit", "-am", "ignore"]);
    repo.write("local.ini", b"mine\n");
    let plan = look(&cli).await;
    let before = picture(&repo);
    let result = cli
        .combine(&plan.ours, &plan.theirs, &CancellationToken::new())
        .await;
    assert_eq!(code(result), "would_overwrite");
    assert_eq!(picture(&repo), before);
    assert_eq!(
        std::fs::read(repo.work.path().join("local.ini")).unwrap(),
        b"mine\n"
    );
}

/// What was agreed to is what was shown.
#[tokio::test]
async fn it_does_nothing_when_a_side_moved_since_it_was_shown() {
    let (repo, cli) = diverged("mine.txt", "theirs.txt").await;
    let plan = look(&cli).await;
    repo.commit_at("one more", 1_700_000_000);
    let before = picture(&repo);
    let result = cli
        .combine(&plan.ours, &plan.theirs, &CancellationToken::new())
        .await;
    assert_eq!(code(result), "invalid_input");
    assert_eq!(picture(&repo), before);
}

/// The pull refuses then, and only this can say whose change it is.
#[tokio::test]
async fn open_changes_are_named_too_when_only_the_server_has_commits() {
    for file in ["base.txt", "Content/L_Hero.umap"] {
        let (repo, cli) = diverged("mine.txt", file).await;
        repo.git(&["reset", "-q", "--hard", "HEAD~1"]);
        repo.write(file, b"open work\n");
        let cancel = CancellationToken::new();
        assert_eq!(code(cli.pull(&cancel).await), "would_overwrite");
        let plan = look(&cli).await;
        assert_eq!((plan.ours_count, plan.theirs_count), (0, 1));
        assert!(plan.both.is_empty());
        assert_eq!(plan.in_the_way.len(), 1);
        assert_eq!(plan.in_the_way[0].path, file);
        assert_eq!(plan.in_the_way[0].author_name, "Barrage Test B");
        let before = picture(&repo);
        let result = cli.combine(&plan.ours, &plan.theirs, &cancel).await;
        assert_eq!(code(result), "invalid_input");
        assert_eq!(picture(&repo), before);
    }
}

#[tokio::test]
async fn there_is_nothing_to_combine_when_one_side_is_ahead() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    assert_eq!(code(cli.combine_preview(&cancel).await), "invalid_input");
    repo.commit_at("mine", 1_700_000_000);
    assert_eq!(code(cli.combine_preview(&cancel).await), "invalid_input");
    repo.git(&["branch", "--unset-upstream"]);
    assert_eq!(code(cli.combine_preview(&cancel).await), "no_upstream");
    repo.git(&["checkout", "-q", "--detach"]);
    assert_eq!(code(cli.combine_preview(&cancel).await), "detached_head");
}

/// Without a name git makes no commit; that must show before a file changes.
#[tokio::test]
async fn an_unknown_identity_stops_it_before_anything_changed() {
    let (repo, cli) = diverged("mine.txt", "theirs.txt").await;
    repo.git(&["config", "--unset", "user.name"]);
    repo.git(&["config", "--unset", "user.email"]);
    repo.git(&["config", "user.useConfigOnly", "true"]);
    let plan = look(&cli).await;
    let before = picture(&repo);
    let result = cli
        .combine(&plan.ours, &plan.theirs, &CancellationToken::new())
        .await;
    assert_eq!(code(result), "identity_unknown");
    assert_eq!(picture(&repo), before);
}

/// A program that holds a file open: told like after a pull, with the files.
#[cfg(windows)]
#[tokio::test]
async fn a_file_that_is_open_elsewhere_is_named() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let (repo, cli) = diverged("mine.txt", "base.txt").await;
    let plan = look(&cli).await;
    let before = picture(&repo);
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(repo.work.path().join("base.txt"))
        .unwrap();
    let error = cli
        .combine(&plan.ours, &plan.theirs, &CancellationToken::new())
        .await
        .unwrap_err();
    drop(held);
    assert_eq!(error.kind().as_str(), "files_in_use", "{error}");
    assert!(error.to_string().contains("`base.txt`"), "{error}");
    assert!(error.to_string().contains("nothing was changed"), "{error}");
    assert_eq!(picture(&repo), before);
    // Closed: it goes through.
    let plan = look(&cli).await;
    cli.combine(&plan.ours, &plan.theirs, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

fn choice(path: &str, side: Side) -> BTreeMap<String, Side> {
    BTreeMap::from([(path.to_owned(), side)])
}

/// The person chooses which version of a file stays; the rest is joined as
/// always, and both versions stay in the history.
#[tokio::test]
async fn a_version_can_be_chosen_for_a_file_changed_on_both_sides() {
    for (side, wanted) in [(Side::Mine, "mine\n"), (Side::Theirs, "theirs\n")] {
        let (repo, cli) = diverged("base.txt", "base.txt").await;
        let cancel = CancellationToken::new();
        let plan = look(&cli).await;
        assert!(plan.choosable);
        let before = picture(&repo);
        let none = BTreeMap::new();
        let result = cli
            .combine_choosing(&plan.ours, &plan.theirs, &none, &cancel)
            .await;
        assert_eq!(code(result), "conflicts");
        assert_eq!(picture(&repo), before);
        cli.combine_choosing(&plan.ours, &plan.theirs, &choice("base.txt", side), &cancel)
            .await
            .unwrap();
        let text = std::fs::read_to_string(repo.work.path().join("base.txt")).unwrap();
        assert_eq!(text.replace("\r\n", "\n"), wanted);
        let parents = repo.git(&["log", "-1", "--format=%P"]);
        assert_eq!(parents.trim(), format!("{} {}", plan.ours, plan.theirs));
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
    }
}

/// What only one side changed comes along, deleted files too.
#[tokio::test]
async fn a_choice_does_not_stop_the_other_files() {
    let (repo, cli) = diverged("base.txt", "base.txt").await;
    let cancel = CancellationToken::new();
    let other = repo.clone_second();
    other.write("new.txt", b"new\n");
    other.git(&["rm", "-q", "gone.txt"]);
    other.git(&["add", "-A"]);
    other.git(&["commit", "-m", "more from the server"]);
    other.git(&["push", "origin", "main"]);
    repo.write("own.txt", b"own\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "more from here"]);
    cli.fetch(&cancel).await.unwrap();
    let plan = look(&cli).await;
    cli.combine_choosing(
        &plan.ours,
        &plan.theirs,
        &choice("base.txt", Side::Mine),
        &cancel,
    )
    .await
    .unwrap();
    let files = repo.git(&["ls-files"]);
    assert_eq!(
        files.lines().collect::<Vec<_>>(),
        ["README.md", "base.txt", "new.txt", "own.txt"]
    );
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
    assert!(!repo.work.path().join(".git/barrage-combine-index").exists());
}

/// Open work in the chosen file would be overwritten.
#[tokio::test]
async fn a_choice_never_overwrites_open_changes() {
    let (repo, cli) = diverged("base.txt", "base.txt").await;
    let plan = look(&cli).await;
    repo.write("base.txt", b"open work\n");
    let before = picture(&repo);
    let result = cli
        .combine_choosing(
            &plan.ours,
            &plan.theirs,
            &choice("base.txt", Side::Theirs),
            &CancellationToken::new(),
        )
        .await;
    assert_eq!(code(result), "would_overwrite");
    assert_eq!(picture(&repo), before);
}

/// A choice about one file must not lose another one without a word.
#[tokio::test]
async fn a_choice_does_not_drop_a_file_where_the_server_has_a_folder() {
    let (repo, cli) = diverged("thing", "thing/inside.txt").await;
    let cancel = CancellationToken::new();
    let other = repo.clone_second();
    other.write("base.txt", b"theirs\n");
    other.git(&["commit", "-a", "-m", "both"]);
    other.git(&["push", "origin", "main"]);
    repo.write("base.txt", b"mine\n");
    repo.git(&["commit", "-a", "-m", "both"]);
    cli.fetch(&cancel).await.unwrap();
    let plan = look(&cli).await;
    let before = picture(&repo);
    let result = cli
        .combine_choosing(
            &plan.ours,
            &plan.theirs,
            &choice("base.txt", Side::Theirs),
            &cancel,
        )
        .await;
    assert_eq!(code(result), "conflicts");
    assert_eq!(picture(&repo), before);
}

#[tokio::test]
async fn the_two_versions_are_told_apart() {
    let (_repo, cli) = diverged("base.txt", "base.txt").await;
    let cancel = CancellationToken::new();
    let plan = look(&cli).await;
    let path = RepoPath::parse("base.txt").unwrap();
    let two = cli
        .versions_in(&plan.ours, &plan.theirs, &path, &cancel)
        .await
        .unwrap();
    assert_eq!((two.mine.size, two.theirs.size), (Some(5), Some(7)));
    assert_eq!(two.theirs.author_name, "Barrage Test B");
    let bad = cli
        .versions_in("--output=x", &plan.theirs, &path, &cancel)
        .await;
    assert_eq!(code(bad), "invalid_input");
}

/// A branch with a commit of its own, while `main` went on.
async fn on_a_branch(own_commit: bool) -> (TestRepo, GitCli) {
    let repo = TestRepo::new();
    repo.write("base.txt", b"base\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "base"]);
    repo.git(&["push"]);
    repo.git(&["checkout", "-q", "-b", "hero"]);
    if own_commit {
        repo.write("hero.txt", b"mine\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-m", "hero"]);
    }
    let other = repo.clone_second();
    other.write("main.txt", b"theirs\n");
    other.git(&["add", "-A"]);
    other.git(&["commit", "-m", "main goes on"]);
    other.git(&["push", "origin", "main"]);
    let cli = repo.cli().await;
    cli.fetch(&CancellationToken::new()).await.unwrap();
    (repo, cli)
}

#[tokio::test]
async fn a_branch_can_be_brought_up_to_another_one() {
    let (repo, cli) = on_a_branch(true).await;
    let cancel = CancellationToken::new();
    let plan = cli.update_preview("origin/main", &cancel).await.unwrap();
    assert_eq!(
        (plan.branch.as_str(), plan.upstream.as_str()),
        ("hero", "origin/main")
    );
    assert_eq!((plan.ours_count, plan.theirs_count), (1, 1));
    assert_eq!(plan.files, ["main.txt"]);
    cli.update_from(
        "origin/main",
        &plan.ours,
        &plan.theirs,
        &BTreeMap::new(),
        &cancel,
    )
    .await
    .unwrap();
    assert_eq!(
        repo.git(&["log", "-1", "--format=%s"]).trim(),
        "Merge remote-tracking branch 'origin/main' into hero"
    );
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
    // Nothing is left to bring.
    let result = cli.update_preview("origin/main", &cancel).await;
    assert_eq!(code(result), "invalid_input");
}

/// Without commits of its own the branch only moves on.
#[tokio::test]
async fn a_branch_that_is_only_behind_gets_no_new_commit() {
    let (repo, cli) = on_a_branch(false).await;
    let cancel = CancellationToken::new();
    let plan = cli.update_preview("origin/main", &cancel).await.unwrap();
    assert_eq!(plan.ours_count, 0);
    let id = cli
        .update_from(
            "origin/main",
            &plan.ours,
            &plan.theirs,
            &BTreeMap::new(),
            &cancel,
        )
        .await
        .unwrap();
    assert_eq!(id, plan.theirs);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), plan.theirs);
    assert!(repo.work.path().join("main.txt").exists());
}

#[tokio::test]
async fn an_update_takes_only_the_name_of_a_branch() {
    let (_repo, cli) = on_a_branch(true).await;
    for name in ["", "--output=x", "HEAD~1", "origin/nowhere", "hero"] {
        let result = cli.update_preview(name, &CancellationToken::new()).await;
        assert!(result.is_err(), "{name}");
    }
}
