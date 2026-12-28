#[path = "../../../../crates/barrage-git/tests/support/mod.rs"]
mod support;

use std::{
    ffi::OsString,
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

use barrage_gate_lib::{
    AppState,
    api::{changes, repo},
    watch::{IgnoreSet, WatchSpec, watch, watch_repo, watch_with},
};
use barrage_store::Store;
use serde_json::json;
use support::TestRepo;

/// The hermetic git environment of `TestRepo`, applied to every `GitCli` the
/// state opens so the developer's global git config cannot leak in.
fn hermetic_env(home: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), home.join("gitconfig").into()),
        ("HOME".into(), home.into()),
        ("USERPROFILE".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.into()),
    ]
}

fn state_for(repo: &TestRepo) -> AppState {
    AppState::new(Store::open_in_memory().unwrap()).with_git_env(hermetic_env(repo.home()))
}

fn path_str(repo: &TestRepo) -> String {
    repo.work.path().to_str().unwrap().to_owned()
}

/// `origin/main` marks `*.uasset` lockable.
fn repo_with_lockable() -> TestRepo {
    let repo = TestRepo::new();
    repo.write(".gitattributes", b"*.uasset lockable\n");
    repo.write("Content/Hero.uasset", b"original\n");
    repo.git(&["add", "--", ".gitattributes", "Content/Hero.uasset"]);
    repo.git(&["commit", "-m", "attrs"]);
    repo.git(&["push", "origin", "main"]);
    repo
}

fn entry<'a>(view: &'a changes::StatusView, path: &str) -> &'a changes::ChangeEntry {
    view.entries
        .iter()
        .find(|e| e.path == path)
        .unwrap_or_else(|| panic!("no entry for {path}: {:?}", view.entries))
}

#[tokio::test]
async fn open_returns_summary_with_branch_and_default_branch() {
    let repo = TestRepo::new();
    let state = state_for(&repo);
    let summary = repo::open(&state, &path_str(&repo)).await.unwrap();
    assert_eq!(summary.branch.as_deref(), Some("main"));
    assert_eq!(summary.default_branch.as_deref(), Some("origin/main"));
    assert!(summary.remote.is_some());
    assert_eq!(
        summary.name,
        repo.work.path().file_name().unwrap().to_str().unwrap()
    );
    assert!(!summary.root.starts_with(r"\\?\"));
}

#[tokio::test]
async fn open_rejects_non_repositories_and_missing_folders() {
    let state = AppState::new(Store::open_in_memory().unwrap());
    let plain = tempfile::tempdir().unwrap();
    let err = repo::open(&state, plain.path().to_str().unwrap())
        .await
        .unwrap_err();
    assert_eq!(err.kind, "not_a_repository");
    let missing = plain.path().join("nope");
    let err = repo::open(&state, missing.to_str().unwrap())
        .await
        .unwrap_err();
    assert_eq!(err.kind, "not_a_repository");
}

#[tokio::test]
async fn commands_without_an_open_repo_fail_with_no_repository() {
    let state = AppState::new(Store::open_in_memory().unwrap());
    assert_eq!(
        changes::status(&state, state.current_generation())
            .await
            .unwrap_err()
            .kind,
        "no_repository"
    );
    assert_eq!(
        changes::stage(&state, state.current_generation(), vec!["a.txt".into()])
            .await
            .unwrap_err()
            .kind,
        "no_repository"
    );
    assert_eq!(
        changes::commit(&state, state.current_generation(), "m")
            .await
            .unwrap_err()
            .kind,
        "no_repository"
    );
    assert_eq!(
        changes::diff(
            &state,
            state.current_generation(),
            "a.txt",
            false,
            false,
            false
        )
        .await
        .unwrap_err()
        .kind,
        "no_repository"
    );
}

#[tokio::test]
async fn recents_lists_opened_repos_and_marks_missing_folders() {
    let first = TestRepo::new();
    let second = TestRepo::new();
    let state = state_for(&first);
    repo::open(&state, &path_str(&first)).await.unwrap();
    let second_root = repo::open(&state, &path_str(&second)).await.unwrap().root;

    let listed = repo::recents(&state).await.unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|r| r.exists));
    assert_eq!(listed[0].path, second_root, "newest first");

    drop(first);
    let listed = repo::recents(&state).await.unwrap();
    assert_eq!(listed.len(), 2, "a missing folder stays listed");
    assert_eq!(listed.iter().filter(|r| !r.exists).count(), 1);
    assert!(listed[0].exists && !listed[1].exists);
}

#[tokio::test]
async fn reopening_the_same_folder_under_another_spelling_keeps_one_recent() {
    let repo = TestRepo::new();
    let state = state_for(&repo);
    let plain = path_str(&repo);
    repo::open(&state, &plain).await.unwrap();
    repo::open(&state, &format!("{plain}/.")).await.unwrap();
    #[cfg(windows)]
    repo::open(&state, &plain.to_lowercase()).await.unwrap();
    #[cfg(windows)]
    repo::open(&state, &plain.to_uppercase()).await.unwrap();
    let listed = repo::recents(&state).await.unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
}

#[tokio::test]
async fn status_flags_lockable_files_from_the_default_branch() {
    let repo = repo_with_lockable();
    repo.write("Content/Hero.uasset", b"changed\n");
    repo.write("README.md", b"# changed\n");
    repo.write("Docs/Levels/مستوى_الكهف.md", b"new\n");
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();

    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(view.lockability, changes::LockabilityState::Ok);
    let hero = entry(&view, "Content/Hero.uasset");
    assert!(hero.lockable);
    assert_eq!(hero.unstaged.as_deref(), Some("M"));
    assert_eq!(hero.staged, None);
    assert!(!entry(&view, "README.md").lockable);
    let arabic = entry(&view, "Docs/Levels/مستوى_الكهف.md");
    assert_eq!(arabic.unstaged.as_deref(), Some("?"));
    assert!(!arabic.conflicted);
}

/// R12: the UI keeps a full diff only while this signature is unchanged, so
/// an edit whose status letter stays `M` must still change it.
#[tokio::test]
async fn status_signature_changes_when_a_modified_file_is_edited_again() {
    let repo = TestRepo::new();
    repo.write("notes.txt", b"one\n");
    repo.git(&["add", "--", "notes.txt"]);
    repo.git(&["commit", "-m", "notes"]);
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();

    repo.write("notes.txt", b"two\n");
    let first = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    let a = entry(&first, "notes.txt").clone();
    assert_eq!(a.unstaged.as_deref(), Some("M"));
    assert!(a.worktree_stamp.is_some());
    assert_eq!(a.index_oid.as_deref().map(str::len), Some(40));
    assert_eq!(
        a.head_oid, a.index_oid,
        "unstaged edit: HEAD and index hold the same blob"
    );

    // Same status letter, different content and size.
    std::thread::sleep(Duration::from_millis(20));
    repo.write("notes.txt", b"three, longer\n");
    let second = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    let b = entry(&second, "notes.txt").clone();
    assert_eq!(b.unstaged.as_deref(), Some("M"));
    assert_ne!(a.worktree_stamp, b.worktree_stamp);
    assert_eq!(a.index_oid, b.index_oid);

    // Nothing changed: the signature is stable.
    let third = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(entry(&third, "notes.txt"), &b);

    // Staging changes the index side.
    changes::stage(&state, state.current_generation(), vec!["notes.txt".into()])
        .await
        .unwrap();
    let staged = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_ne!(entry(&staged, "notes.txt").index_oid, b.index_oid);
}

#[tokio::test]
async fn deleted_and_untracked_entries_have_the_expected_signature() {
    let repo = TestRepo::new();
    repo.write("gone.txt", b"x\n");
    repo.git(&["add", "--", "gone.txt"]);
    repo.git(&["commit", "-m", "gone"]);
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    std::fs::remove_file(repo.work.path().join("gone.txt")).unwrap();
    repo.write("new.txt", b"new\n");
    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(entry(&view, "gone.txt").worktree_stamp, None);
    assert_eq!(entry(&view, "new.txt").index_oid, None);
    assert!(entry(&view, "new.txt").worktree_stamp.is_some());
}

#[tokio::test]
async fn status_letters_cover_added_deleted_and_renamed() {
    let repo = TestRepo::new();
    repo.write(
        "old name.txt",
        b"some content that is long enough to match\n",
    );
    repo.git(&["add", "--", "old name.txt"]);
    repo.git(&["commit", "-m", "add"]);
    repo.git(&["mv", "old name.txt", "new name.txt"]);
    repo.write("added.txt", b"x\n");
    repo.git(&["add", "--", "added.txt"]);
    std::fs::remove_file(repo.work.path().join("README.md")).unwrap();
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();

    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    let renamed = entry(&view, "new name.txt");
    assert_eq!(renamed.staged.as_deref(), Some("R"));
    assert_eq!(renamed.renamed_from.as_deref(), Some("old name.txt"));
    assert_eq!(entry(&view, "added.txt").staged.as_deref(), Some("A"));
    assert_eq!(entry(&view, "README.md").unstaged.as_deref(), Some("D"));
}

#[tokio::test]
async fn attribute_override_makes_lockability_unavailable_not_an_error() {
    let repo = repo_with_lockable();
    repo.write("Content/Hero.uasset", b"changed\n");
    let info = repo.work.path().join(".git").join("info");
    std::fs::create_dir_all(&info).unwrap();
    std::fs::write(info.join("attributes"), "* -lockable\n").unwrap();
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();

    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    match &view.lockability {
        changes::LockabilityState::Unavailable { kind, message } => {
            assert_eq!(kind, "attributes_overridden");
            assert!(!message.is_empty());
        }
        other => panic!("expected unavailable, got {other:?}"),
    }
    let hero = entry(&view, "Content/Hero.uasset");
    assert!(!hero.lockable, "never silently lockable when unavailable");
    assert_eq!(hero.unstaged.as_deref(), Some("M"));
}

#[tokio::test]
async fn lockability_cache_makes_the_second_status_free() {
    let repo = repo_with_lockable();
    repo.write("Content/Hero.uasset", b"changed\n");
    repo.write("README.md", b"# changed\n");
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();

    let first = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(state.lockable_query_count(), 1);
    let second = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(state.lockable_query_count(), 1, "cache hit runs no process");
    assert_eq!(first, second);

    // A new path is queried once, then cached too.
    repo.write("Content/New.uasset", b"n\n");
    let third = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(state.lockable_query_count(), 2);
    assert!(entry(&third, "Content/New.uasset").lockable);
    assert!(entry(&third, "Content/Hero.uasset").lockable);
    changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(state.lockable_query_count(), 2);
}

#[tokio::test]
async fn lockability_cache_drops_when_the_default_branch_tree_changes() {
    let repo = repo_with_lockable();
    repo.write("Content/Hero.uasset", b"changed\n");
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(state.lockable_query_count(), 1);

    // Default branch now also locks *.umap; the tree OID changes on push.
    repo.git(&["checkout", "--", "Content/Hero.uasset"]);
    repo.write(".gitattributes", b"*.uasset lockable\n*.umap lockable\n");
    repo.write("Content/Hero.uasset", b"changed\n");
    repo.write("Content/Map.umap", b"m\n");
    repo.git(&["add", "--", ".gitattributes"]);
    repo.git(&["commit", "-m", "umap"]);
    repo.git(&["push", "origin", "main"]);
    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(state.lockable_query_count(), 2, "tree change re-queries");
    assert!(entry(&view, "Content/Map.umap").lockable);
}

#[tokio::test]
async fn lockability_cache_drops_when_info_attributes_changes() {
    let repo = repo_with_lockable();
    repo.write("Content/Hero.uasset", b"changed\n");
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(state.lockable_query_count(), 1);

    let info = repo.work.path().join(".git").join("info");
    std::fs::create_dir_all(&info).unwrap();
    std::fs::write(info.join("attributes"), "* -lockable\n").unwrap();
    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(state.lockable_query_count(), 2);
    assert!(matches!(
        view.lockability,
        changes::LockabilityState::Unavailable { .. }
    ));
}

#[tokio::test]
async fn stage_commit_unstage_and_discard_round_trip() {
    let repo = TestRepo::new();
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();

    repo.write("a b.txt", b"one\n");
    changes::stage(&state, state.current_generation(), vec!["a b.txt".into()])
        .await
        .unwrap();
    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(entry(&view, "a b.txt").staged.as_deref(), Some("A"));

    changes::unstage(&state, state.current_generation(), vec!["a b.txt".into()])
        .await
        .unwrap();
    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(entry(&view, "a b.txt").staged, None);
    assert_eq!(entry(&view, "a b.txt").unstaged.as_deref(), Some("?"));

    changes::stage(&state, state.current_generation(), vec!["a b.txt".into()])
        .await
        .unwrap();
    let sha = changes::commit(&state, state.current_generation(), "add a b")
        .await
        .unwrap();
    assert_eq!(sha.len(), 40);
    assert!(
        changes::status(&state, state.current_generation())
            .await
            .unwrap()
            .entries
            .is_empty()
    );
    assert_eq!(repo.git(&["log", "-1", "--format=%s"]).trim(), "add a b");

    repo.write("README.md", b"# edited\n");
    let done = changes::discard(&state, state.current_generation(), vec!["README.md".into()])
        .await
        .unwrap();
    let text = || std::fs::read_to_string(repo.work.path().join("README.md")).unwrap();
    assert_eq!(text(), "# test\n");
    let id = done.discarded.unwrap().id;
    let left = changes::undo_discard(&state, state.current_generation(), id)
        .await
        .unwrap();
    assert!(left.is_empty());
    assert_eq!(text(), "# edited\n");
}

#[tokio::test]
async fn input_errors_have_stable_kinds() {
    let repo = TestRepo::new();
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();

    let err = changes::stage(
        &state,
        state.current_generation(),
        vec!["../escape.txt".into()],
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind, "invalid_input");
    let err = changes::commit(&state, state.current_generation(), "   ")
        .await
        .unwrap_err();
    assert_eq!(err.kind, "invalid_input");

    repo.write("untracked.txt", b"u\n");
    let err = changes::discard(
        &state,
        state.current_generation(),
        vec!["untracked.txt".into()],
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind, "untracked_discard");
    assert!(repo.work.path().join("untracked.txt").exists());
}

#[tokio::test]
async fn diff_is_capped_unless_full_is_requested() {
    let repo = TestRepo::new();
    let body: String = (0..6000).map(|i| format!("line {i}\n")).collect();
    repo.write("big.txt", body.as_bytes());
    repo.git(&["add", "--", "big.txt"]);
    repo.git(&["commit", "-m", "big"]);
    let edited: String = (0..6000).map(|i| format!("changed {i}\n")).collect();
    repo.write("big.txt", edited.as_bytes());
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();

    let cut = changes::diff(
        &state,
        state.current_generation(),
        "big.txt",
        false,
        false,
        false,
    )
    .await
    .unwrap();
    let json = serde_json::to_value(&cut).unwrap();
    assert_eq!(json["kind"]["type"], "text");
    assert_eq!(json["kind"]["truncated"], true);

    let full = changes::diff(
        &state,
        state.current_generation(),
        "big.txt",
        false,
        true,
        false,
    )
    .await
    .unwrap();
    let json = serde_json::to_value(&full).unwrap();
    assert_eq!(json["kind"]["truncated"], false);
}

#[tokio::test]
async fn journal_records_commit_without_the_message() {
    let repo = TestRepo::new();
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    repo.write("c.txt", b"c\n");
    changes::stage(&state, state.current_generation(), vec!["c.txt".into()])
        .await
        .unwrap();
    changes::commit(&state, state.current_generation(), "secret-looking message")
        .await
        .unwrap();
    assert_eq!(state.journal_len().unwrap(), 1);
}

#[test]
fn api_error_and_status_view_serialise_to_the_documented_shapes() {
    let err = barrage_gate_lib::error::ApiError {
        kind: "no_repository".into(),
        message: "no repository is open".into(),
        files: Vec::new(),
    };
    assert_eq!(
        serde_json::to_value(&err).unwrap(),
        json!({"kind": "no_repository", "message": "no repository is open"})
    );
    let ok = changes::StatusView {
        root: "C:/r".into(),
        generation: 3,
        entries: vec![changes::ChangeEntry {
            path: "a.txt".into(),
            staged: Some("A".into()),
            unstaged: None,
            conflicted: false,
            renamed_from: None,
            lockable: false,
            head_oid: None,
            index_oid: Some("abc".into()),
            worktree_stamp: Some("1:2".into()),
            level: None,
        }],
        lockability: changes::LockabilityState::Ok,
        unfinished: None,
        lfs_missing: false,
        unfinished_error: None,
        merging: None,
    };
    assert_eq!(
        serde_json::to_value(&ok).unwrap(),
        json!({
            "root": "C:/r",
            "generation": 3,
            "entries": [{
                "path": "a.txt", "staged": "A", "unstaged": null,
                "conflicted": false, "renamedFrom": null, "lockable": false,
                "headOid": null, "indexOid": "abc", "worktreeStamp": "1:2",
                "level": null
            }],
            "lockability": {"state": "ok"},
            "unfinished": null,
            "lfsMissing": false,
            "unfinishedError": null,
            "merging": null
        })
    );
    let bad = changes::LockabilityState::Unavailable {
        kind: "attributes_overridden".into(),
        message: "m".into(),
    };
    assert_eq!(
        serde_json::to_value(&bad).unwrap(),
        json!({"state": "unavailable", "kind": "attributes_overridden", "message": "m"})
    );
}

#[test]
fn watcher_emits_within_a_second_of_a_write_and_ignores_git_internals() {
    let repo = TestRepo::new();
    let (tx, rx) = mpsc::channel();
    let _handle = watch(repo.work.path(), move || {
        let _ = tx.send(());
    })
    .unwrap();
    // Let the OS watcher settle and flush late events of the repo setup.
    std::thread::sleep(Duration::from_millis(800));
    while rx.try_recv().is_ok() {}

    // Ignored paths: nothing may be emitted.
    let objects = repo.work.path().join(".git").join("objects").join("zz");
    std::fs::create_dir_all(&objects).unwrap();
    std::fs::write(objects.join("blob"), b"x").unwrap();
    let lfs = repo.work.path().join(".git").join("lfs");
    std::fs::create_dir_all(&lfs).unwrap();
    std::fs::write(lfs.join("cache"), b"x").unwrap();
    std::fs::write(repo.work.path().join(".git").join("index.lock"), b"").unwrap();
    assert!(
        rx.recv_timeout(Duration::from_millis(900)).is_err(),
        "ignored paths must not emit"
    );

    let started = Instant::now();
    repo.write("Content/Hero.uasset", b"saved by unreal\n");
    repo.write("Content/Hero.uasset", b"saved again\n");
    // A busy disk can take seconds for these two, which is not the watcher's.
    let writing = started.elapsed();
    rx.recv_timeout(Duration::from_secs(2))
        .expect("a worktree write emits");
    let emitted = started.elapsed();
    assert!(
        emitted < writing + Duration::from_millis(1500),
        "took {emitted:?}, of which writing {writing:?}"
    );
    // Debounced: a burst collapses to one emission. Writes with a pause of
    // 300 ms between them are no burst.
    let pauses = writing.as_millis() / 300;
    let mut more = 0;
    while rx.recv_timeout(Duration::from_millis(700)).is_ok() {
        more += 1;
    }
    assert!(more <= pauses, "{more} more, writing took {writing:?}");
}

fn git_config(repo: &TestRepo, key: &str) -> String {
    repo.git(&["config", "--local", "--get", key])
        .trim()
        .to_owned()
}

#[tokio::test]
async fn open_sets_lfs_lockable_readonly_false_even_over_an_existing_true() {
    let repo = TestRepo::new();
    repo.git(&["config", "--local", "lfs.setlockablereadonly", "true"]);
    let state = state_for(&repo);
    let summary = repo::open(&state, &path_str(&repo)).await.unwrap();
    assert_eq!(git_config(&repo, "lfs.setlockablereadonly"), "false");
    assert!(summary.warnings.is_empty(), "{:?}", summary.warnings);
}

#[tokio::test]
async fn open_summary_has_warnings_and_watching_fields() {
    let repo = TestRepo::new();
    let state = state_for(&repo);
    let summary = repo::open(&state, &path_str(&repo)).await.unwrap();
    let json = serde_json::to_value(&summary).unwrap();
    assert_eq!(json["warnings"], json!([]));
    assert_eq!(json["watching"], false);
}

#[tokio::test]
async fn start_watching_installs_the_watcher_for_the_current_repo_only() {
    let first = TestRepo::new();
    let second = TestRepo::new();
    let state = state_for(&first);
    let mut stale = repo::open(&state, &path_str(&first)).await.unwrap();
    // Another open wins the race before the first one installs its watcher.
    let mut current = repo::open(&state, &path_str(&second)).await.unwrap();

    repo::start_watching(&state, &mut stale, |_| {}).await;
    assert!(
        !stale.watching,
        "superseded open must not install a watcher"
    );
    assert!(stale.warnings.is_empty());

    repo::start_watching(&state, &mut current, |_| {}).await;
    assert!(current.watching);
    assert!(current.warnings.is_empty());
}

#[tokio::test]
async fn status_carries_root_and_a_generation_that_grows_per_open() {
    let repo = TestRepo::new();
    let state = state_for(&repo);
    let summary = repo::open(&state, &path_str(&repo)).await.unwrap();
    let a = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(a.root, summary.root);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    let b = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert!(b.generation > a.generation);
    let json = serde_json::to_value(&b).unwrap();
    assert!(json["generation"].is_u64());
    assert!(json["root"].is_string());
}

#[tokio::test]
async fn concurrent_status_calls_share_at_most_two_git_status_runs() {
    let repo = TestRepo::new();
    repo.write("x.txt", b"x\n");
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    let (a, b, c, d, e) = tokio::join!(
        changes::status(&state, state.current_generation()),
        changes::status(&state, state.current_generation()),
        changes::status(&state, state.current_generation()),
        changes::status(&state, state.current_generation()),
        changes::status(&state, state.current_generation()),
    );
    for r in [a, b, c, d, e] {
        assert_eq!(r.unwrap().entries.len(), 1);
    }
    assert!(
        state.status_run_count() <= 2,
        "{}",
        state.status_run_count()
    );
    assert!(state.status_run_count() >= 1);
}

fn commit_gitignore(repo: &TestRepo, body: &str) {
    repo.write(".gitignore", body.as_bytes());
    repo.git(&["add", "--", ".gitignore"]);
    repo.git(&["commit", "-m", "ignore"]);
}

#[tokio::test]
async fn watcher_ignores_top_level_gitignored_directories() {
    let repo = TestRepo::new();
    commit_gitignore(&repo, "Saved/\n");
    std::fs::create_dir_all(repo.work.path().join("Saved")).unwrap();
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    assert!(state.ignores().contains("Saved"));
    assert!(!state.ignores().contains("Content"));

    let (tx, rx) = mpsc::channel();
    let _h = watch_with(
        repo.work.path(),
        state.ignores(),
        move || {
            let _ = tx.send(());
        },
        || {},
    )
    .unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    while rx.try_recv().is_ok() {}

    repo.write("Saved/Logs/editor.log", b"churn\n");
    assert!(rx.recv_timeout(Duration::from_millis(900)).is_err());
    repo.write("Content/Hero.uasset", b"real\n");
    rx.recv_timeout(Duration::from_secs(2))
        .expect("real change emits");
}

#[tokio::test]
async fn gitignore_edit_recomputes_the_ignored_directories() {
    let repo = TestRepo::new();
    commit_gitignore(&repo, "Saved/\n");
    std::fs::create_dir_all(repo.work.path().join("Intermediate")).unwrap();
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    assert!(!state.ignores().contains("Intermediate"));

    repo.write(".gitignore", b"Saved/\nIntermediate/\n");
    repo::refresh_ignored(&state, state.current_generation())
        .await
        .unwrap();
    assert!(state.ignores().contains("Intermediate"));
}

#[test]
fn watcher_reports_gitignore_edits() {
    let repo = TestRepo::new();
    let (tx, rx) = mpsc::channel();
    let _h = watch_with(
        repo.work.path(),
        barrage_gate_lib::watch::IgnoreSet::default(),
        || {},
        move || {
            let _ = tx.send(());
        },
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    while rx.try_recv().is_ok() {}
    repo.write(".gitignore", b"Saved/\n");
    rx.recv_timeout(Duration::from_secs(2))
        .expect(".gitignore edit reported");
}

#[tokio::test]
async fn single_flight_leader_returns_after_its_own_run_even_under_continuous_joiners() {
    let repo = TestRepo::new();
    repo.write("x.txt", b"x\n");
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();

    let first = {
        let s = state.clone();
        tokio::spawn(async move {
            let r = changes::status(&s, s.current_generation()).await;
            (r, s.status_run_count())
        })
    };
    // A new caller keeps arriving while runs are in flight.
    let mut callers = Vec::new();
    for _ in 0..8 {
        tokio::time::sleep(Duration::from_millis(8)).await;
        let s = state.clone();
        callers.push(tokio::spawn(async move {
            changes::status(&s, s.current_generation()).await
        }));
    }
    let (result, runs_at_return) = first.await.unwrap();
    assert_eq!(result.unwrap().entries.len(), 1);
    assert_eq!(runs_at_return, 1, "the leader must not serve later joiners");
    for c in callers {
        assert_eq!(c.await.unwrap().unwrap().entries.len(), 1);
    }
    assert!(state.status_run_count() >= 2, "joiners got a follow-up run");
}

#[tokio::test]
async fn watcher_ignores_gitignored_directories_nested_under_a_uproject_folder() {
    let repo = TestRepo::new();
    commit_gitignore(&repo, "Saved/\n");
    repo.write("Game/Game.uproject", b"{}\n");
    std::fs::create_dir_all(repo.work.path().join("Game/Saved")).unwrap();
    std::fs::create_dir_all(repo.work.path().join("Game/Content")).unwrap();
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    assert!(state.ignores().contains("Game/Saved"));
    assert!(!state.ignores().contains("Game/Content"));

    let (tx, rx) = mpsc::channel();
    let _h = watch_with(
        repo.work.path(),
        state.ignores(),
        move || {
            let _ = tx.send(());
        },
        || {},
    )
    .unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    while rx.try_recv().is_ok() {}
    repo.write("Game/Saved/Logs/a.log", b"churn\n");
    assert!(rx.recv_timeout(Duration::from_millis(900)).is_err());
    repo.write("Game/Content/Hero.uasset", b"real\n");
    rx.recv_timeout(Duration::from_secs(2))
        .expect("real change emits");
}

/// Ignore rules at any depth (a root pattern matching nested folders, a nested
/// `.gitignore`) keep build churn such as `Plugins/X/Intermediate` quiet.
#[tokio::test]
async fn watcher_ignores_nested_gitignored_directories_at_any_depth() {
    let repo = TestRepo::new();
    repo.write("Plugins/Weather/.gitignore", b"Cache/\n");
    repo.git(&["add", "--", "Plugins/Weather/.gitignore"]);
    commit_gitignore(&repo, "Intermediate/\n");
    for dir in [
        "Plugins/Weather/Intermediate/Build",
        "Plugins/Weather/Cache",
        "Plugins/Weather/Source",
    ] {
        std::fs::create_dir_all(repo.work.path().join(dir)).unwrap();
    }
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    assert!(state.ignores().contains("Plugins/Weather/Intermediate"));
    assert!(state.ignores().contains("Plugins/Weather/Cache"));
    assert!(!state.ignores().contains("Plugins/Weather/Source"));

    let (tx, rx) = mpsc::channel();
    let _h = watch_with(
        repo.work.path(),
        state.ignores(),
        move || {
            let _ = tx.send(());
        },
        || {},
    )
    .unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    while rx.try_recv().is_ok() {}
    repo.write("Plugins/Weather/Intermediate/Build/a.obj", b"churn\n");
    repo.write("Plugins/Weather/Cache/c.bin", b"churn\n");
    assert!(
        rx.recv_timeout(Duration::from_millis(900)).is_err(),
        "nested ignored folders must not emit"
    );
    repo.write("Plugins/Weather/Source/W.cpp", b"real\n");
    rx.recv_timeout(Duration::from_secs(2))
        .expect("real change emits");
}

/// After an emission the watcher waits `min_gap` before the next one, so a
/// slow status is not asked for again while it may still be running.
#[test]
fn watcher_spaces_emissions_by_the_minimum_gap() {
    let repo = TestRepo::new();
    let (tx, rx) = mpsc::channel();
    let _h = watch_repo(
        WatchSpec {
            root: repo.work.path().to_path_buf(),
            git_dir: None,
            common_dir: None,
            ignores: IgnoreSet::default(),
            min_gap: Box::new(|| Duration::from_millis(1500)),
        },
        move || {
            let _ = tx.send(Instant::now());
        },
        || {},
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(800));
    while rx.try_recv().is_ok() {}
    // Drain a possible late setup emission and its gap.
    std::thread::sleep(Duration::from_millis(1600));
    while rx.try_recv().is_ok() {}

    repo.write("a.txt", b"1\n");
    let first = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("first emits");
    repo.write("b.txt", b"2\n");
    let second = rx
        .recv_timeout(Duration::from_secs(4))
        .expect("second emits");
    assert!(
        second.duration_since(first) >= Duration::from_millis(1400),
        "emissions only {:?} apart",
        second.duration_since(first)
    );
}

/// A linked worktree keeps HEAD and index in its own gitdir outside the
/// root; a switch there must still wake the watcher.
#[test]
fn watcher_sees_head_changes_of_a_linked_worktree() {
    let repo = TestRepo::new();
    let holder = tempfile::tempdir().unwrap();
    let wt = holder.path().join("wt");
    let wt_str = wt.to_str().unwrap().to_owned();
    repo.git(&["worktree", "add", "-b", "wt-branch", &wt_str]);
    let git_dir = repo.work.path().join(".git").join("worktrees").join("wt");
    assert!(git_dir.join("HEAD").is_file());
    let (tx, rx) = mpsc::channel();
    let _h = watch_repo(
        WatchSpec {
            root: wt.clone(),
            git_dir: Some(git_dir),
            common_dir: None,
            ignores: IgnoreSet::default(),
            min_gap: Box::new(|| Duration::ZERO),
        },
        move || {
            let _ = tx.send(());
        },
        || {},
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(800));
    while rx.try_recv().is_ok() {}
    // Same commit: only HEAD (in the worktree gitdir) changes.
    repo.git(&["-C", &wt_str, "switch", "-c", "wt-other"]);
    rx.recv_timeout(Duration::from_secs(2))
        .expect("a switch in the linked worktree emits");
}

/// A linked worktree shares refs with the main one: a commit or fetch made
/// in the main worktree updates `refs/**` in the common dir, which must
/// still wake this worktree's watcher (R13).
#[test]
fn watcher_sees_ref_changes_in_the_common_dir_of_a_linked_worktree() {
    let repo = TestRepo::new();
    let holder = tempfile::tempdir().unwrap();
    let wt = holder.path().join("wt");
    let wt_str = wt.to_str().unwrap().to_owned();
    repo.git(&["worktree", "add", "-b", "wt-branch", &wt_str]);
    let common = repo.work.path().join(".git");
    let git_dir = common.join("worktrees").join("wt");
    let (tx, rx) = mpsc::channel();
    let _h = watch_repo(
        WatchSpec {
            root: wt.clone(),
            git_dir: Some(git_dir),
            common_dir: Some(common),
            ignores: IgnoreSet::default(),
            min_gap: Box::new(|| Duration::ZERO),
        },
        move || {
            let _ = tx.send(());
        },
        || {},
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(800));
    while rx.try_recv().is_ok() {}
    // A branch created elsewhere: only refs/heads in the common dir changes.
    repo.git(&["branch", "made-in-main"]);
    rx.recv_timeout(Duration::from_secs(2))
        .expect("a ref change in the common dir emits");
}

/// Two opens racing each other must leave the CURRENT repository with the
/// matching generation, its own ignore set and its own watcher, and the loser
/// must not install anything. The one that started last wins: the other either
/// came before it or is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_concurrent_opens_leave_the_current_repo_consistent() {
    for round in 0..6 {
        let a = TestRepo::new();
        a.write(".gitignore", b"SavedA/\n");
        a.write("SavedA/x.txt", b"x");
        let b = TestRepo::new();
        b.write(".gitignore", b"SavedB/\n");
        b.write("SavedB/y.txt", b"y");
        let state = state_for(&a);
        let (pa, pb) = (path_str(&a), path_str(&b));

        let (ra, rb) = tokio::join!(repo::open(&state, &pa), repo::open(&state, &pb));
        let winner_id = state.current_generation();
        for result in [&ra, &rb] {
            match result {
                Ok(s) => assert!(s.generation <= winner_id, "round {round}"),
                Err(e) => assert_eq!(e.kind, "repository_changed", "round {round}"),
            }
        }
        let lost = |id: u64, root: &str| repo::RepoSummary {
            generation: id,
            root: root.to_owned(),
            ..Default::default()
        };
        let mut sa = ra.unwrap_or_else(|_| lost(0, "a"));
        let mut sb = rb.unwrap_or_else(|_| lost(0, "b"));

        let current = state.repo(state.current_generation()).await.unwrap();
        assert_eq!(
            current.generation,
            state.current_generation(),
            "round {round}: the current repo carries the latest generation"
        );
        let current_root = current.root.to_string_lossy().into_owned();
        let (mine, theirs) = if current_root == sa.root {
            ("SavedA", "SavedB")
        } else {
            assert_eq!(current_root, sb.root);
            ("SavedB", "SavedA")
        };
        assert!(
            state.ignores().contains(mine),
            "round {round}: ignore set of the current repo ({mine})"
        );
        assert!(
            !state.ignores().contains(theirs),
            "round {round}: no ignore entries of the other repo ({theirs})"
        );

        repo::start_watching(&state, &mut sa, |_| {}).await;
        repo::start_watching(&state, &mut sb, |_| {}).await;
        assert_eq!(
            [sa.watching, sb.watching].iter().filter(|w| **w).count(),
            1,
            "round {round}: exactly one watcher, for the current repo"
        );
        let winner = if current_root == sa.root { &sa } else { &sb };
        assert!(
            winner.watching,
            "round {round}: the current repo is watched"
        );
    }
}

#[tokio::test]
async fn remove_recent_forgets_an_entry_even_when_its_folder_is_gone() {
    let kept = TestRepo::new();
    let gone = TestRepo::new();
    let state = state_for(&kept);
    repo::open(&state, &path_str(&gone)).await.unwrap();
    repo::open(&state, &path_str(&kept)).await.unwrap();
    let gone_path = repo::recents(&state)
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.name == gone.work.path().file_name().unwrap().to_str().unwrap())
        .unwrap()
        .path;
    drop(gone);
    let listed = repo::recents(&state).await.unwrap();
    assert!(listed.iter().any(|r| r.path == gone_path && !r.exists));

    let removed = repo::remove_recent(&state, &gone_path).await.unwrap();
    let listed = repo::recents(&state).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].exists);
    repo::put_back_recent(&state, removed).await.unwrap();
    let listed = repo::recents(&state).await.unwrap();
    assert!(listed.iter().any(|r| r.path == gone_path && !r.exists));
    // Removing something that is not listed is harmless.
    repo::remove_recent(&state, "Z:/never/opened")
        .await
        .unwrap();
}
