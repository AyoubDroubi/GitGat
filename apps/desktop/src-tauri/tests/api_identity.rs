//! A command meant for one repository never acts on another, whatever the
//! timing. Both repositories hold the same paths, so a command that reached
//! the wrong one would succeed there.

#[path = "../../../../crates/barrage-git/tests/support/mod.rs"]
mod support;

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

use barrage_gate_lib::{
    AppState,
    api::{assets, branches, changes, history, repo, settings},
    error::ApiError,
};
use barrage_git::OperationSlot;
use barrage_store::Store;
use support::TestRepo;

const FILE: &str = "README.md";
const EDITED: &[u8] = b"hours of work\n";

fn state_for(repo: &TestRepo) -> AppState {
    let home = repo.home();
    let env: Vec<(OsString, OsString)> = vec![
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), home.join("gitconfig").into()),
        ("HOME".into(), home.into()),
        ("USERPROFILE".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.into()),
    ];
    AppState::new(Store::open_in_memory().unwrap()).with_git_env(env)
}

async fn open(state: &AppState, repo: &TestRepo) -> u64 {
    repo::open(state, repo.work.path().to_str().unwrap())
        .await
        .unwrap()
        .generation
}

/// The same path is edited, and a branch `other` exists.
fn edited() -> TestRepo {
    let repo = TestRepo::new();
    repo.git(&["branch", "other"]);
    repo.write(FILE, EDITED);
    repo
}

/// Everything a command could have changed.
fn picture(repo: &TestRepo) -> (Vec<u8>, String, String) {
    (
        std::fs::read(repo.work.path().join(FILE)).unwrap(),
        repo.git(&["status", "--porcelain=v2", "--branch"]),
        repo.git(&["for-each-ref"]),
    )
}

fn refused<T: std::fmt::Debug>(result: Result<T, ApiError>) {
    assert_eq!(result.unwrap_err().kind, "repository_changed");
}

fn files() -> Vec<String> {
    vec![FILE.to_owned()]
}

#[tokio::test]
async fn commands_for_the_repository_before_do_not_touch_the_open_one() {
    let (a, b) = (edited(), edited());
    b.git(&["add", "--", FILE]);
    let state = state_for(&a);
    let old = open(&state, &a).await;
    let new = open(&state, &b).await;
    assert_ne!(old, new);
    let before = (picture(&a), picture(&b));

    refused(changes::discard(&state, old, files()).await);
    refused(changes::unstage(&state, old, files()).await);
    refused(changes::stage(&state, old, files()).await);
    refused(changes::stage_all(&state, old, files()).await);
    refused(changes::restore_left_over(&state, old, files()).await);
    refused(changes::undo_stage(&state, old, Vec::new()).await);
    refused(changes::take_version(&state, old, FILE, barrage_git::Side::Mine).await);
    refused(changes::unresolve(&state, old, FILE).await);
    refused(changes::put_old_version(&state, old, FILE, "HEAD", FILE).await);
    refused(changes::abort_merge(&state, old).await);
    refused(branches::revert(&state, old, "x", "x").await);
    refused(branches::undo_commit(&state, old, "x").await);
    refused(changes::commit(&state, old, "x").await);
    refused(changes::commit_with_left_over(&state, old, "x").await);
    refused(branches::create(&state, old, "x", "HEAD").await);
    refused(branches::delete(&state, old, "other").await);
    refused(branches::fetch(&state, old).await);
    refused(branches::pull(&state, old).await);
    refused(branches::combine_preview(&state, old).await);
    refused(branches::combine(&state, old, "", "", &Default::default()).await);
    refused(branches::push(&state, old, "main", false).await);
    refused(branches::cancel_network(&state, old).await);
    refused(branches::detect_default_branch(&state, old).await);
    refused(settings::apply_large_repo_settings(&state, old).await);
    b.git(&["restore", "--staged", "--worktree", "--", FILE]);
    refused(branches::switch(&state, old, "other").await);
    assert_eq!(b.git(&["branch", "--show-current"]).trim(), "main");
    b.write(FILE, EDITED);
    b.git(&["add", "--", FILE]);

    // Reading would show one repository's files as the other's.
    let id = "a".repeat(40);
    refused(repo::head(&state, old).await);
    refused(changes::status(&state, old).await);
    refused(changes::merge_versions(&state, old, FILE).await);
    refused(branches::revert_preview(&state, old, "x").await);
    refused(branches::can_undo_commit(&state, old, "x").await);
    refused(changes::diff(&state, old, FILE, false, false, false).await);
    refused(branches::list(&state, old).await);
    refused(branches::list_remote(&state, old).await);
    refused(history::page(&state, old, 0, 10).await);
    refused(history::files(&state, old, &id).await);
    refused(history::file_diff(&state, old, &id, FILE, false, false).await);
    refused(assets::load(&state, old).await);
    refused(assets::page(&state, old, assets::AssetQuery::default(), 0, 10, false).await);
    refused(settings::lock_rules(&state, old).await);

    assert_eq!((picture(&a), picture(&b)), before);
    // The open one is still at the person's service.
    changes::unstage(&state, new, files()).await.unwrap();
    changes::discard(&state, new, files()).await.unwrap();
}

#[tokio::test]
async fn opening_the_same_folder_again_is_another_identity() {
    let a = edited();
    let state = state_for(&a);
    let first = open(&state, &a).await;
    let second = open(&state, &a).await;
    refused(changes::discard(&state, first, files()).await);
    assert_eq!(picture(&a).0, EDITED);
    changes::discard(&state, second, files()).await.unwrap();
}

/// A discard goes out again and again while another repository opens. Whatever
/// moment it hits, the other one keeps its edit.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_command_during_an_open_acts_on_its_own_repository_or_not_at_all() {
    let (a, b) = (edited(), edited());
    let state = state_for(&a);
    let (mut done, mut refusals) = (0, 0);
    for _ in 0..4 {
        let old = open(&state, &a).await;
        let opening = tokio::spawn({
            let (state, path) = (state.clone(), b.work.path().to_str().unwrap().to_owned());
            async move { repo::open(&state, &path).await.unwrap() }
        });
        loop {
            let last = opening.is_finished();
            a.write(FILE, EDITED);
            match changes::discard(&state, old, files()).await {
                Ok(_) => {
                    done += 1;
                    assert_eq!(picture(&a).0, b"# test\n");
                }
                Err(e) => {
                    refusals += 1;
                    assert_eq!(e.kind, "repository_changed");
                    assert_eq!(picture(&a).0, EDITED);
                }
            }
            assert_eq!(picture(&b).0, EDITED, "the other repository lost work");
            if last {
                break;
            }
        }
        opening.await.unwrap();
    }
    assert!(done > 0 && refusals > 0, "{done} done, {refusals} refused");
}

#[tokio::test]
async fn an_open_that_fails_leaves_the_repository_usable() {
    let a = edited();
    let state = state_for(&a);
    let id = open(&state, &a).await;
    let plain = tempfile::tempdir().unwrap();
    for path in [plain.path().to_path_buf(), plain.path().join("nope")] {
        let failed = repo::open(&state, path.to_str().unwrap()).await;
        assert_eq!(failed.unwrap_err().kind, "not_a_repository");
    }
    assert_eq!(changes::status(&state, id).await.unwrap().generation, id);
    changes::stage(&state, id, files()).await.unwrap();
}

#[tokio::test]
async fn the_open_that_started_last_stays() {
    let (a, b) = (edited(), edited());
    let state = state_for(&a);
    let slow = repo::open(&state, a.work.path().to_str().unwrap());
    tokio::pin!(slow);
    tokio::select! {
        biased;
        _ = &mut slow => panic!("an open waits for git"),
        () = std::future::ready(()) => {}
    }
    let new = open(&state, &b).await;
    refused(slow.await);
    assert_eq!(changes::status(&state, new).await.unwrap().generation, new);
}

/// A git hook that says it runs and goes on when it is told to.
struct Hook {
    running: PathBuf,
    go: PathBuf,
}

impl Hook {
    fn install(repo: &TestRepo, name: &str) -> Self {
        let hooks = repo.work.path().join(".git").join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let hook = Self {
            running: hooks.join("running"),
            go: hooks.join("go"),
        };
        let sh = |p: &Path| p.to_str().unwrap().replace('\\', "/");
        let script = format!(
            "#!/bin/sh\necho x > '{}'\ni=0\nwhile [ ! -f '{}' ] && [ $i -lt 600 ]; do sleep 0.1; i=$((i+1)); done\nexit 0\n",
            sh(&hook.running),
            sh(&hook.go)
        );
        let file = hooks.join(name);
        std::fs::write(&file, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        hook
    }

    async fn wait(&self) {
        let started = Instant::now();
        while !self.running.exists() {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "the hook never ran"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn release(&self) {
        std::fs::write(&self.go, b"").unwrap();
    }
}

#[derive(Debug, Clone, Copy)]
enum Running {
    Commit,
    Switch,
    Pull,
    Push,
}

/// Opening another repository neither stops a running operation nor frees its
/// lock, and does not make the other repository wait for it.
async fn survives_an_open(operation: Running) {
    let (a, b) = (TestRepo::new(), edited());
    a.git(&["branch", "other"]);
    let (hook, slot) = match operation {
        Running::Commit => ("pre-commit", OperationSlot::Worktree),
        Running::Switch => ("post-checkout", OperationSlot::Worktree),
        Running::Pull => ("post-merge", OperationSlot::Worktree),
        Running::Push => ("pre-push", OperationSlot::Network),
    };
    match operation {
        Running::Commit => {
            a.write(FILE, b"next\n");
            a.git(&["add", "--", FILE]);
        }
        Running::Switch => {}
        Running::Pull => {
            let second = a.clone_second();
            second.write(FILE, b"theirs\n");
            second.git(&["commit", "-am", "theirs"]);
            second.git(&["push", "origin", "main"]);
        }
        Running::Push => {
            a.commit_at("mine", 1_700_000_100);
        }
    }
    let untouched = picture(&b);
    let hook = Hook::install(&a, hook);
    let state = state_for(&a);
    let old = open(&state, &a).await;
    let running = tokio::spawn({
        let state = state.clone();
        async move {
            match operation {
                Running::Commit => changes::commit(&state, old, "mine").await.map(|_| ()),
                Running::Switch => branches::switch(&state, old, "other").await,
                Running::Pull => branches::pull(&state, old).await,
                Running::Push => branches::push(&state, old, "main", false).await,
            }
        }
    });
    hook.wait().await;

    let new = open(&state, &b).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!running.is_finished(), "{operation:?} was stopped");
    let cli = a.cli().await;
    assert!(
        cli.begin_operation(slot).is_err(),
        "{operation:?} lost its lock"
    );
    assert_eq!(picture(&b), untouched);
    changes::stage(&state, new, files()).await.unwrap();
    branches::fetch(&state, new).await.unwrap();
    // Not even the same folder, opened again, gets in its way.
    let again = open(&state, &a).await;
    let e = match slot {
        OperationSlot::Worktree => changes::stage(&state, again, files()).await.unwrap_err(),
        OperationSlot::Network => branches::fetch(&state, again).await.unwrap_err(),
    };
    assert_eq!(e.kind, "busy");

    hook.release();
    running.await.unwrap().unwrap();
    drop(cli.begin_operation(slot).expect("the lock is free again"));
    match operation {
        Running::Commit => assert_eq!(a.git(&["log", "-1", "--format=%s"]).trim(), "mine"),
        Running::Switch => assert_eq!(a.git(&["branch", "--show-current"]).trim(), "other"),
        Running::Pull => assert_eq!(picture(&a).0, b"theirs\n"),
        Running::Push => {
            let remote = a.git(&["ls-remote", "origin", "refs/heads/main"]);
            assert!(remote.starts_with(a.git(&["rev-parse", "main"]).trim()));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_commit_finishes_in_its_own_repository() {
    survives_an_open(Running::Commit).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_switch_finishes_in_its_own_repository() {
    survives_an_open(Running::Switch).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_pull_finishes_in_its_own_repository() {
    survives_an_open(Running::Pull).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_push_finishes_in_its_own_repository() {
    survives_an_open(Running::Push).await;
}

/// The status is shared between callers; never across repositories.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_status_is_always_the_one_of_the_repository_asked_for() {
    let (a, b) = (edited(), TestRepo::new());
    let state = state_for(&a);
    for _ in 0..6 {
        let old = open(&state, &a).await;
        let asked: Vec<_> = (0..4)
            .map(|_| {
                let state = state.clone();
                tokio::spawn(async move { changes::status(&state, old).await })
            })
            .collect();
        let new = open(&state, &b).await;
        let (x, y) = tokio::join!(changes::status(&state, new), changes::status(&state, new));
        for view in [x.unwrap(), y.unwrap()] {
            assert_eq!((view.generation, view.entries.len()), (new, 0));
        }
        for answer in asked {
            match answer.await.unwrap() {
                Ok(view) => assert_eq!((view.generation, view.entries.len()), (old, 1)),
                Err(e) => assert!(
                    ["repository_changed", "cancelled"].contains(&e.kind.as_str()),
                    "{e:?}"
                ),
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn file_events_name_their_repository_and_end_with_it() {
    let (a, b) = (TestRepo::new(), TestRepo::new());
    let state = state_for(&a);
    let (tx, rx) = mpsc::channel();
    let watch = async |repo: &TestRepo| {
        let mut summary = repo::open(&state, repo.work.path().to_str().unwrap())
            .await
            .unwrap();
        let tx = tx.clone();
        repo::start_watching(&state, &mut summary, move |id| tx.send(id).unwrap()).await;
        assert!(summary.watching);
        summary.generation
    };
    let old = watch(&a).await;
    a.write(FILE, b"1\n");
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), old);
    let new = watch(&b).await;
    while rx.recv_timeout(Duration::from_secs(1)).is_ok() {}
    a.write(FILE, b"2\n");
    assert!(rx.recv_timeout(Duration::from_secs(2)).is_err());
    b.write(FILE, b"3\n");
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), new);
}
