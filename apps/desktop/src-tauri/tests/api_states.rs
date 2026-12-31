//! States in which an operation fails but changed something, or in which no
//! branch is checked out: what the app is told, and what it reads afterwards.

#[path = "../../../../crates/barrage-git/tests/support/mod.rs"]
mod support;

use std::{ffi::OsString, path::Path, process::Command};

use barrage_gate_lib::{
    AppState,
    api::{branches, changes, history, repo},
    error::ApiError,
};
use barrage_git::FileState;
use barrage_store::Store;
use serde_json::json;
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn hermetic_env(home: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), home.join("gitconfig").into()),
        ("HOME".into(), home.into()),
        ("USERPROFILE".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.into()),
    ]
}

fn path_str(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

async fn open(repo: &TestRepo) -> (AppState, repo::RepoSummary) {
    let state =
        AppState::new(Store::open_in_memory().unwrap()).with_git_env(hermetic_env(repo.home()));
    let summary = repo::open(&state, &path_str(repo.work.path()))
        .await
        .unwrap();
    (state, summary)
}

async fn letters(state: &AppState) -> Vec<(String, String)> {
    let view = changes::status(state, state.current_generation())
        .await
        .unwrap();
    let mut out: Vec<_> = view
        .entries
        .into_iter()
        .map(|e| (e.path, e.unstaged.or(e.staged).unwrap_or_default()))
        .collect();
    out.sort();
    out
}

fn owned(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

/// `main` and `side` differ: a changed, a removed and a new file.
fn with_side_branch() -> TestRepo {
    let repo = TestRepo::new();
    repo.write("f.txt", b"main\n");
    repo.write("d/gone.txt", b"main\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "base"]);
    repo.git(&["push"]);
    repo.git(&["switch", "-c", "side"]);
    repo.write("f.txt", b"side\n");
    repo.write("new.txt", b"side\n");
    repo.git(&["rm", "-q", "d/gone.txt"]);
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "side"]);
    repo.git(&["switch", "main"]);
    repo
}

/// `c.txt` is in conflict and `ok.txt` is changed.
fn with_conflict() -> TestRepo {
    let repo = TestRepo::new();
    for name in ["c.txt", "ok.txt"] {
        repo.write(name, b"base\n");
    }
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "base"]);
    repo.git(&["switch", "-c", "side"]);
    repo.write("c.txt", b"side\n");
    repo.git(&["commit", "-am", "side"]);
    repo.git(&["switch", "main"]);
    repo.write("c.txt", b"main\n");
    repo.git(&["commit", "-am", "main"]);
    let merge = Command::new("git")
        .args(["merge", "side"])
        .current_dir(repo.work.path())
        .envs(hermetic_env(repo.home()))
        .output()
        .unwrap();
    assert!(!merge.status.success());
    repo.write("ok.txt", b"edited\n");
    repo
}

/// Opens a file the way editors do that block replacing it.
#[cfg(windows)]
fn hold(repo: &TestRepo, path: &str) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    const FILE_SHARE_READ: u32 = 1;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(repo.work.path().join(path))
        .unwrap()
}

/// A program opened `file` only after Gate had looked: git stops half way.
#[cfg(windows)]
async fn stopped_half_way(repo: &TestRepo, file: &str, pull: bool) {
    let cli = repo.cli().await.without_look_at_open_files();
    let cancel = CancellationToken::new();
    let held = hold(repo, file);
    if pull {
        cli.pull(&cancel).await.unwrap_err();
    } else {
        cli.switch("side", &cancel).await.unwrap_err();
    }
    drop(held);
}

#[cfg(windows)]
#[tokio::test]
async fn a_file_in_use_stops_a_switch_before_anything_moves() {
    let repo = with_side_branch();
    let (state, _) = open(&repo).await;
    let held = hold(&repo, "f.txt");
    let err = branches::switch(&state, state.current_generation(), "side")
        .await
        .unwrap_err();
    drop(held);
    assert_eq!(err.kind, "files_in_use");
    assert!(err.message.contains("`f.txt`"), "{}", err.message);
    let head = repo::head(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(head.branch.as_deref(), Some("main"));
    assert_eq!(letters(&state).await, []);
}

#[cfg(windows)]
#[tokio::test]
async fn after_a_switch_that_stopped_half_way_the_app_reads_the_new_branch() {
    let repo = with_side_branch();
    let (state, _) = open(&repo).await;
    let before = history::page(&state, state.current_generation(), 0, 10)
        .await
        .unwrap()
        .tips_signature;
    stopped_half_way(&repo, "f.txt", false).await;

    let head = repo::head(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(head.branch.as_deref(), Some("side"));
    let listed = branches::list(&state, state.current_generation())
        .await
        .unwrap();
    assert!(listed.iter().any(|b| b.name == "side" && b.is_head));
    assert_ne!(
        history::page(&state, state.current_generation(), 0, 10)
            .await
            .unwrap()
            .tips_signature,
        before
    );
    assert_eq!(letters(&state).await, owned(&[("f.txt", "M")]));

    // The status names it: the old content, in a file that is not new.
    let file = json!({"path": "f.txt", "state": "previous", "isNew": false, "staged": false});
    let view = serde_json::to_value(
        changes::status(&state, state.current_generation())
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        view["unfinished"],
        json!({"operation": "switch", "files": [file], "indexLockLeft": false})
    );

    // What the app offers: restore the file, and the switch is complete.
    let kept = changes::restore_left_over(&state, state.current_generation(), vec!["f.txt".into()])
        .await
        .unwrap();
    assert!(kept.is_empty());
    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!((view.unfinished, view.unfinished_error), (None, None));
    assert_eq!(letters(&state).await, []);
    assert_eq!(
        std::fs::read(repo.work.path().join("f.txt")).unwrap(),
        b"side\n"
    );
}

#[cfg(windows)]
#[tokio::test]
async fn a_pull_that_stopped_half_way_can_be_finished_as_advised() {
    let repo = with_side_branch();
    repo.git(&["push", "origin", "side:main"]);
    let (state, _) = open(&repo).await;
    stopped_half_way(&repo, "f.txt", true).await;
    // The branch stayed, the files did not: the app must read them again.
    let left = owned(&[("d/gone.txt", "D"), ("new.txt", "?")]);
    assert_eq!(letters(&state).await, left);
    let listed = branches::list(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(listed.iter().find(|b| b.is_head).unwrap().behind, 1);

    let err = branches::pull(&state, state.current_generation())
        .await
        .unwrap_err();
    assert_eq!(err.kind, "partly_updated");
    assert!(err.message.contains("`new.txt`"), "{}", err.message);
    assert_eq!(letters(&state).await, left);

    // The new file is the person's to delete: it stays, and is named.
    let both = vec!["d/gone.txt".into(), "new.txt".into()];
    let kept = changes::restore_left_over(&state, state.current_generation(), both)
        .await
        .unwrap();
    assert_eq!(kept, ["new.txt"]);
    assert_eq!(letters(&state).await, owned(&[("new.txt", "?")]));
    std::fs::remove_file(repo.work.path().join("new.txt")).unwrap();
    branches::pull(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(letters(&state).await, []);
}

/// Another program has the file open: nothing is lost, the message names it, and
/// the same step works once the program is closed.
#[cfg(windows)]
#[tokio::test]
async fn restoring_a_file_in_use_keeps_it_and_works_afterwards() {
    let repo = with_side_branch();
    let (state, _) = open(&repo).await;
    repo.write("f.txt", b"mine\n");
    let paths = || vec!["f.txt".to_owned()];
    let held = hold(&repo, "f.txt");
    let err = changes::discard(&state, state.current_generation(), paths())
        .await
        .unwrap_err();
    assert_eq!(err.kind, "files_in_use", "{}", err.message);
    assert!(err.message.contains("`f.txt`"), "{}", err.message);
    drop(held);
    let on_disk = || std::fs::read(repo.work.path().join("f.txt")).unwrap();
    assert_eq!(on_disk(), b"mine\n");
    changes::discard(&state, state.current_generation(), paths())
        .await
        .unwrap();
    assert_eq!(on_disk(), b"main\n");
}

#[cfg(windows)]
#[tokio::test]
async fn what_a_switch_left_is_restored_once_the_program_is_closed() {
    let (repo, state) = with_left_over().await;
    let paths = || vec!["f.txt".to_owned()];
    let held = hold(&repo, "f.txt");
    let err = changes::restore_left_over(&state, state.current_generation(), paths())
        .await
        .unwrap_err();
    assert_eq!(err.kind, "files_in_use", "{}", err.message);
    drop(held);
    let kept = changes::restore_left_over(&state, state.current_generation(), paths())
        .await
        .unwrap();
    assert!(kept.is_empty());
    assert_eq!(letters(&state).await, []);
}

/// A switch to `side` that left `f.txt` as it was.
#[cfg(windows)]
async fn with_left_over() -> (TestRepo, AppState) {
    let repo = with_side_branch();
    let (state, _) = open(&repo).await;
    stopped_half_way(&repo, "f.txt", false).await;
    (repo, state)
}

#[cfg(windows)]
#[tokio::test]
async fn left_over_files_are_committed_only_in_a_second_step() {
    let (repo, state) = with_left_over().await;
    repo.write("own.txt", b"mine\n");
    let all = vec!["f.txt".into(), "own.txt".into()];
    let left = changes::stage_all(&state, state.current_generation(), all)
        .await
        .unwrap();
    assert_eq!(left.left_over, ["f.txt"]);
    let staged = owned(&[("f.txt", "M"), ("own.txt", "A")]);
    assert_eq!(letters(&state).await, staged);
    // Without it a commit goes through at once, and leaves the notice alone.
    changes::commit(&state, state.current_generation(), "own work")
        .await
        .unwrap();
    assert!(
        changes::status(&state, state.current_generation())
            .await
            .unwrap()
            .unfinished
            .is_some()
    );

    changes::stage(&state, state.current_generation(), vec!["f.txt".into()])
        .await
        .unwrap();
    // Staged, it is not restored behind the person's back.
    let kept = changes::restore_left_over(&state, state.current_generation(), vec!["f.txt".into()])
        .await
        .unwrap();
    assert_eq!(kept, ["f.txt"]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    let err = changes::commit(&state, state.current_generation(), "undo")
        .await
        .unwrap_err();
    assert_eq!(err.kind, "left_over_staged");
    assert_eq!(err.files.len(), 1);
    assert_eq!(err.files[0].path, "f.txt");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);

    changes::commit_with_left_over(&state, state.current_generation(), "undo on purpose")
        .await
        .unwrap();
    assert_ne!(repo.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(letters(&state).await, []);
}

/// What a commit takes is the staged content, whatever the disk holds.
#[cfg(windows)]
#[tokio::test]
async fn a_staged_left_over_file_is_named_under_a_later_edit() {
    let (repo, state) = with_left_over().await;
    changes::stage(&state, state.current_generation(), vec!["f.txt".into()])
        .await
        .unwrap();
    repo.write("f.txt", b"my own edit\n");
    let err = changes::commit(&state, state.current_generation(), "x")
        .await
        .unwrap_err();
    assert_eq!(err.kind, "left_over_staged");
    assert_eq!(err.files[0].state, FileState::Unknown);
    changes::stage(&state, state.current_generation(), vec!["f.txt".into()])
        .await
        .unwrap();
    changes::commit(&state, state.current_generation(), "x")
        .await
        .unwrap();
}

#[cfg(windows)]
#[tokio::test]
async fn a_left_over_file_that_somebody_edited_is_theirs() {
    let (repo, state) = with_left_over().await;
    repo.write("f.txt", b"my own edit\n");
    assert_eq!(
        changes::status(&state, state.current_generation())
            .await
            .unwrap()
            .unfinished,
        None
    );
    let kept = changes::restore_left_over(&state, state.current_generation(), vec!["f.txt".into()])
        .await
        .unwrap();
    assert_eq!(kept, ["f.txt"]);
    let on_disk = std::fs::read(repo.work.path().join("f.txt")).unwrap();
    assert_eq!(on_disk, b"my own edit\n");
    let left = changes::stage_all(&state, state.current_generation(), vec!["f.txt".into()])
        .await
        .unwrap();
    assert_eq!(left, changes::LeftOut::default());
}

/// Work of the person beside the left-over file: another switch says
/// `partly_updated`, and calls only the left-over file a leftover.
#[cfg(windows)]
#[tokio::test]
async fn a_second_switch_tells_left_over_files_from_own_work() {
    let (repo, state) = with_left_over().await;
    repo.write("new.txt", b"my own edit\n");
    let err = branches::switch(&state, state.current_generation(), "main")
        .await
        .unwrap_err();
    assert_eq!(err.kind, "partly_updated");
    let mut files: Vec<_> = err.files.iter().map(|f| (&*f.path, f.state)).collect();
    files.sort_by_key(|(path, _)| *path);
    let expected = [
        ("f.txt", FileState::Previous),
        ("new.txt", FileState::Unknown),
    ];
    assert_eq!(files, expected);
}

/// A record that cannot be compared (these are no commits) must not hide the
/// list.
#[tokio::test]
async fn the_status_loads_when_left_over_files_cannot_be_told() {
    let repo = TestRepo::new();
    repo.write("a.txt", b"a\n");
    repo.git(&["add", "-A"]);
    let blob = repo.git(&["rev-parse", ":a.txt"]);
    repo.git(&["commit", "-m", "a"]);
    let record = format!("barrage unfinished 1\0switch\0{0}\0{0}", blob.trim());
    std::fs::write(repo.work.path().join(".git/barrage-unfinished"), record).unwrap();
    repo.write("own.txt", b"mine\n");
    let (state, _) = open(&repo).await;
    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(view.entries.len(), 1);
    assert_eq!(view.unfinished, None);
    assert!(view.unfinished_error.is_some());
    // Work goes on.
    let all = vec!["own.txt".into()];
    let left = changes::stage_all(&state, state.current_generation(), all)
        .await
        .unwrap();
    assert_eq!(left, changes::LeftOut::default());
    changes::commit(&state, state.current_generation(), "own work")
        .await
        .unwrap();
}

#[tokio::test]
async fn unstaging_does_not_end_a_conflict() {
    let repo = with_conflict();
    let (state, _) = open(&repo).await;
    let err = changes::unstage(&state, state.current_generation(), vec!["c.txt".into()])
        .await
        .unwrap_err();
    assert_eq!(err.kind, "conflicts");
    assert_eq!(err.files[0].path, "c.txt");
    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert!(view.entries.iter().any(|e| e.conflicted));
}

#[tokio::test]
async fn stage_all_leaves_conflicts_out_and_names_them() {
    let repo = with_conflict();
    let (state, _) = open(&repo).await;
    let left = changes::stage_all(
        &state,
        state.current_generation(),
        vec!["C.txt".into(), "ok.txt".into()],
    )
    .await
    .unwrap();
    assert_eq!(
        left.conflicts,
        ["C.txt"],
        "compared without case, like every path"
    );
    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    let of = |p: &str| view.entries.iter().find(|e| e.path == p).unwrap().clone();
    assert!(of("c.txt").conflicted);
    assert_eq!(of("ok.txt").staged.as_deref(), Some("M"));

    // Only conflicts: nothing to stage is not an error.
    let left = changes::stage_all(&state, state.current_generation(), vec!["c.txt".into()])
        .await
        .unwrap();
    assert_eq!(left.conflicts, ["c.txt"]);

    // Naming one on purpose still marks it as resolved.
    changes::stage(&state, state.current_generation(), vec!["c.txt".into()])
        .await
        .unwrap();
    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert!(view.entries.iter().all(|e| !e.conflicted));
}

#[tokio::test]
async fn a_detached_head_is_reported_and_its_commits_are_kept() {
    let repo = TestRepo::new();
    repo.git(&["branch", "other"]);
    repo.git(&["checkout", "--detach"]);
    let at = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let (state, summary) = open(&repo).await;
    assert_eq!(summary.branch, None);
    assert_eq!(summary.detached_at.as_deref(), Some(at.as_str()));
    assert_eq!(
        serde_json::to_value(
            repo::head(&state, state.current_generation())
                .await
                .unwrap()
        )
        .unwrap(),
        json!({"branch": null, "detachedAt": at})
    );
    assert_eq!(
        branches::pull(&state, state.current_generation())
            .await
            .unwrap_err()
            .kind,
        "detached_head"
    );

    repo.write("lone.txt", b"x\n");
    changes::stage(&state, state.current_generation(), vec!["lone.txt".into()])
        .await
        .unwrap();
    let sha = changes::commit(&state, state.current_generation(), "lone")
        .await
        .unwrap();
    let head = repo::head(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(head.detached_at.as_deref(), Some(sha.as_str()));

    let err = branches::switch(&state, state.current_generation(), "other")
        .await
        .unwrap_err();
    assert_eq!(err.kind, "unreferenced_commits");
    assert!(err.message.contains(&sha), "{}", err.message);
    assert_eq!(
        repo::head(&state, state.current_generation())
            .await
            .unwrap(),
        head
    );

    // What the app offers: a branch here, then the switch goes through.
    branches::create(&state, state.current_generation(), "keep", "HEAD")
        .await
        .unwrap();
    branches::switch(&state, state.current_generation(), "other")
        .await
        .unwrap();
    let head = repo::head(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(head.branch.as_deref(), Some("other"));
    assert_eq!(head.detached_at, None);
    assert_eq!(repo.git(&["rev-parse", "keep"]).trim(), sha);
}

#[tokio::test]
async fn a_new_repository_has_a_branch_and_is_not_detached() {
    let repo = TestRepo::new();
    repo.git(&["switch", "--orphan", "fresh"]);
    let (_state, summary) = open(&repo).await;
    assert_eq!(summary.branch.as_deref(), Some("fresh"));
    assert_eq!(summary.detached_at, None);
}

#[tokio::test]
async fn names_upstreams_and_foreign_repositories_have_their_own_kinds() {
    let repo = TestRepo::new();
    let (state, _) = open(&repo).await;
    let kind = |r: Result<(), ApiError>| r.unwrap_err().kind;

    assert_eq!(
        kind(branches::create(&state, state.current_generation(), "MAIN", "HEAD").await),
        "branch_case_mismatch"
    );
    assert_eq!(
        kind(branches::switch(&state, state.current_generation(), "Main").await),
        "branch_case_mismatch"
    );
    assert_eq!(
        repo::head(&state, state.current_generation())
            .await
            .unwrap()
            .branch
            .as_deref(),
        Some("main")
    );

    branches::create(&state, state.current_generation(), "local", "HEAD")
        .await
        .unwrap();
    branches::switch(&state, state.current_generation(), "local")
        .await
        .unwrap();
    assert_eq!(
        kind(branches::pull(&state, state.current_generation()).await),
        "no_upstream"
    );

    // A repository inside this one: refused by name, left out of "Stage all".
    repo.git(&["init", "-q", "inner"]);
    repo.write("inner/a.txt", b"x\n");
    assert_eq!(
        kind(
            changes::stage(&state, state.current_generation(), vec!["inner".into()])
                .await
                .map(|_| ())
        ),
        "nested_repository"
    );

    repo.write("plain.txt", b"x\n");
    let all = owned(&[("inner", "?"), ("plain.txt", "?")]);
    assert_eq!(letters(&state).await, all);
    let left = changes::stage_all(
        &state,
        state.current_generation(),
        vec!["inner".into(), "plain.txt".into()],
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(left).unwrap(),
        json!({"conflicts": [], "nested": ["inner"], "leftOver": [], "replaced": []})
    );
    let staged = owned(&[("inner", "?"), ("plain.txt", "A")]);
    assert_eq!(letters(&state).await, staged);

    let other = tempfile::tempdir().unwrap();
    let path = path_str(other.path());
    repo.git(&["init", "-q", "--object-format=sha256", &path]);
    let err = repo::open(&state, &path).await.unwrap_err();
    assert_eq!(err.kind, "unsupported_repository");
    assert!(err.message.contains("SHA-1"), "{}", err.message);
    // The repository that was open stays open.
    assert_eq!(
        repo::head(&state, state.current_generation())
            .await
            .unwrap()
            .branch
            .as_deref(),
        Some("local")
    );
}

#[tokio::test]
async fn the_new_commands_need_an_open_repository() {
    let state = AppState::new(Store::open_in_memory().unwrap());
    assert_eq!(
        repo::head(&state, state.current_generation())
            .await
            .unwrap_err()
            .kind,
        "no_repository"
    );
    let err = changes::stage_all(&state, state.current_generation(), vec!["a".into()])
        .await
        .unwrap_err();
    assert_eq!(err.kind, "no_repository");
}
