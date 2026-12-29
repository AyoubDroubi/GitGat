//! The files of a comparison, and the editor that gets them.

#[path = "../../barrage-git/tests/support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};

use barrage_core::RepoPath;
use barrage_git::CompareTarget;
use barrage_unreal::{CompareError, prepare};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

const HERO: &str = "Content/بطل #1.uasset";

fn target(path: &str) -> CompareTarget {
    CompareTarget::Unstaged(RepoPath::parse(path).unwrap())
}

fn changed() -> TestRepo {
    let repo = TestRepo::new();
    repo.write(HERO, b"old");
    repo.write("notes.txt", b"text");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "one"]);
    repo.write(HERO, b"new");
    repo
}

fn compared(repo: &TestRepo) -> PathBuf {
    repo.work.path().join(".git/barrage-compare")
}

fn count(folder: &Path) -> usize {
    std::fs::read_dir(folder).map_or(0, Iterator::count)
}

#[tokio::test]
async fn both_versions_lie_in_the_git_folder_until_they_are_not_needed() {
    let repo = changed();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    let status = repo.git(&["status", "--porcelain"]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    let prepared = prepare(&cli, &target(HERO), &cancel).await.unwrap();
    assert_eq!(count(&compared(&repo)), 1);
    drop(prepared);
    assert_eq!(count(&compared(&repo)), 0);

    let (before, after) = prepare(&cli, &target(HERO), &cancel).await.unwrap().keep();
    let old = format!("before/بطل #1#{}.uasset", &head[..7]);
    assert!(before.ends_with(old), "{before:?}");
    assert!(after.ends_with("after/بطل #1.uasset"), "{after:?}");
    assert_eq!(std::fs::read(&before).unwrap(), b"old");
    assert_eq!(std::fs::read(&after).unwrap(), b"new");
    assert_eq!(repo.git(&["status", "--porcelain"]), status);
}

#[tokio::test]
async fn what_cannot_be_compared_leaves_no_files() {
    let repo = changed();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    let text = prepare(&cli, &target("notes.txt"), &cancel).await;
    assert!(matches!(text, Err(CompareError::NotAnAsset)), "{text:?}");
    let none = prepare(&cli, &target("New.uasset"), &cancel).await;
    assert!(matches!(none, Err(CompareError::OneVersion)), "{none:?}");
    cancel.cancel();
    assert!(prepare(&cli, &target(HERO), &cancel).await.is_err());
    assert_eq!(count(&compared(&repo)), 0);
}

#[cfg(windows)]
mod started {
    use std::{
        fs,
        time::{Duration, Instant},
    };

    use barrage_unreal::{Engine, check_engine_folder, find_project, start, start_and_follow};
    use serde_json::Value;

    use super::*;

    /// An engine whose editor is the stand-in, or a text that cannot start.
    fn engine(at: &Path, can_start: bool) -> Engine {
        let folder = at.join("Engine/Binaries/Win64");
        fs::create_dir_all(&folder).unwrap();
        let editor = folder.join("UnrealEditor.exe");
        if can_start {
            fs::copy(env!("CARGO_BIN_EXE_barrage-fake-unreal"), editor).unwrap();
        } else {
            fs::write(editor, "no program").unwrap();
        }
        check_engine_folder(at).unwrap()
    }

    fn seen(repo: &TestRepo) -> Value {
        let file = repo.work.path().join("seen.json");
        let until = Instant::now() + Duration::from_secs(60);
        while !file.exists() {
            assert!(Instant::now() < until, "the editor did not start");
            std::thread::sleep(Duration::from_millis(50));
        }
        serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn the_editor_gets_the_project_then_before_then_after() {
        let repo = changed();
        let (cli, cancel) = (repo.cli().await, CancellationToken::new());
        repo.write("لعبة $(1) 'a'.uproject", b"{}");
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(&dir.path().join("UE 5.7"), true);
        let project = find_project(&repo.work.path().join(HERO)).unwrap();
        let prepared = prepare(&cli, &target(HERO), &cancel).await.unwrap();
        start(&project, &engine, prepared).unwrap();
        let seen = seen(&repo);
        // It would keep its folder otherwise.
        fs::write(repo.work.path().join("close"), "").unwrap();
        assert_eq!(seen["args"][0], project.file.to_str().unwrap());
        assert_eq!(seen["args"][1], "-diff");
        assert_eq!(seen["args"].as_array().unwrap().len(), 4);
        assert_eq!(
            (&seen["before"], &seen["after"]),
            (&"old".into(), &"new".into())
        );
        // The editor may read them again.
        assert_eq!(count(&compared(&repo)), 1);
        // The program is let go before its folder is removed.
        std::thread::sleep(Duration::from_millis(500));
    }

    #[tokio::test]
    async fn a_followed_editor_takes_its_files_along_when_it_ends() {
        let repo = changed();
        let (cli, cancel) = (repo.cli().await, CancellationToken::new());
        repo.write("Game.uproject", b"{}");
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path(), true);
        let project = find_project(&repo.work.path().join(HERO)).unwrap();
        let prepared = prepare(&cli, &target(HERO), &cancel).await.unwrap();
        let running = start_and_follow(&project, &engine, prepared).unwrap();
        let seen = seen(&repo);
        assert_eq!(
            (&seen["before"], &seen["after"]),
            (&"old".into(), &"new".into())
        );
        assert_eq!(count(&compared(&repo)), 1);
        fs::write(repo.work.path().join("close"), "").unwrap();
        running.wait();
        assert_eq!(count(&compared(&repo)), 0);
    }

    #[tokio::test]
    async fn an_editor_that_does_not_start_leaves_no_files() {
        let repo = changed();
        let (cli, cancel) = (repo.cli().await, CancellationToken::new());
        repo.write("Game.uproject", b"{}");
        let dir = tempfile::tempdir().unwrap();
        let project = find_project(&repo.work.path().join(HERO)).unwrap();
        let broken = engine(dir.path(), false);
        let prepared = prepare(&cli, &target(HERO), &cancel).await.unwrap();
        let answer = start(&project, &broken, prepared);
        assert!(
            matches!(answer, Err(CompareError::NotStarted(_))),
            "{answer:?}"
        );
        // Unreal would cut its command line in this name.
        let other = engine(&dir.path().join("hero-DIFF"), true);
        let prepared = prepare(&cli, &target(HERO), &cancel).await.unwrap();
        let answer = start(&project, &other, prepared);
        assert!(
            matches!(answer, Err(CompareError::DiffInPath { .. })),
            "{answer:?}"
        );
        assert_eq!(count(&compared(&repo)), 0);
    }
}
