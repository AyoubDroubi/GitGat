//! Compare in Unreal Editor, with a stand-in for the editor.
#![cfg(windows)]

#[path = "../../../../crates/barrage-git/tests/support/mod.rs"]
mod support;

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

use barrage_gate_lib::{
    AppState,
    api::{
        compare::{self, TargetView},
        repo, settings,
    },
};
use barrage_store::Store;
use barrage_unreal::EngineSources;
use support::TestRepo;
use tempfile::TempDir;

const HERO: &str = "Content/Hero.uasset";
const MINUTE: Duration = Duration::from_secs(60);

fn hero() -> TargetView {
    TargetView::Unstaged { path: HERO.into() }
}

/// Of the crate `barrage-unreal`; `cargo test --workspace` builds it.
fn stand_in() -> PathBuf {
    let test = std::env::current_exe().unwrap();
    let folder = test.parent().unwrap().parent().unwrap();
    let file = folder.join("barrage-fake-unreal.exe");
    assert!(file.exists(), "run `cargo build -p barrage-unreal` first");
    file
}

/// An engine 5.7.4 in `folder`.
fn engine(folder: &Path, can_start: bool) {
    let programs = folder.join("Engine/Binaries/Win64");
    fs::create_dir_all(&programs).unwrap();
    let editor = programs.join("UnrealEditor.exe");
    if can_start {
        fs::copy(stand_in(), editor).unwrap();
    } else {
        fs::write(editor, "no program").unwrap();
    }
    fs::create_dir_all(folder.join("Engine/Build")).unwrap();
    let version = r#"{"MajorVersion":5,"MinorVersion":7,"PatchVersion":4}"#;
    fs::write(folder.join("Engine/Build/Build.version"), version).unwrap();
}

struct Open {
    state: AppState,
    repo: TestRepo,
    engines: TempDir,
}

impl Open {
    /// A changed asset in a project of Unreal 5.7. No engine is known yet.
    async fn new() -> Self {
        let repo = TestRepo::new();
        repo.write("Game.uproject", br#"{"EngineAssociation":"5.7"}"#);
        repo.write(HERO, b"old");
        repo.write("notes.txt", b"old");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", "one"]);
        repo.write(HERO, b"new");
        repo.write("notes.txt", b"new");
        let home = repo.home();
        let env: Vec<(OsString, OsString)> = vec![
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            ("GIT_CONFIG_GLOBAL".into(), home.join("gitconfig").into()),
            ("HOME".into(), home.into()),
            ("USERPROFILE".into(), home.into()),
            ("XDG_CONFIG_HOME".into(), home.into()),
        ];
        let state = AppState::new(Store::open(&home.join("gate.db")).unwrap())
            .with_git_env(env)
            .with_engines(EngineSources::default());
        let this = Self {
            state,
            repo,
            engines: tempfile::tempdir().unwrap(),
        };
        this.open_again().await;
        this
    }

    async fn with_engine() -> Self {
        let this = Self::new().await;
        engine(this.engines.path(), true);
        this.add_engine().await;
        this
    }

    async fn open_again(&self) {
        let path = self.repo.work.path().to_str().unwrap();
        repo::open(&self.state, path).await.unwrap();
    }

    async fn add_engine(&self) -> Vec<compare::EngineView> {
        let folder = self.engines.path().to_str().unwrap();
        compare::add_folder(&self.state, folder).await.unwrap()
    }

    fn generation(&self) -> u64 {
        self.state.current_generation()
    }

    async fn check(&self, target: TargetView) -> Result<compare::CheckView, (String, String)> {
        let answer = compare::check(&self.state, self.generation(), target).await;
        answer.map_err(|e| (e.kind, e.message))
    }

    async fn prepare(&self) -> String {
        let answer = compare::prepare(&self.state, self.generation(), hero()).await;
        answer.unwrap().id
    }

    /// The kind of the refusal.
    async fn refused(&self, id: &str) -> String {
        let answer = compare::open(&self.state, self.generation(), id, || {}).await;
        answer.unwrap_err().kind
    }

    fn copies(&self) -> usize {
        let folder = self.repo.work.path().join(".git/barrage-compare");
        fs::read_dir(folder).map_or(0, Iterator::count)
    }
}

#[tokio::test]
async fn what_stands_in_the_way_has_its_own_kind() {
    let open = Open::new().await;
    let kind = async |target| open.check(target).await.unwrap_err();
    let text = TargetView::Unstaged {
        path: "notes.txt".into(),
    };
    assert_eq!(kind(text).await.0, "not_an_asset");
    open.repo.write("Content/New.uasset", b"new");
    let new = TargetView::Unstaged {
        path: "Content/New.uasset".into(),
    };
    assert_eq!(kind(new).await.0, "one_version");
    let missing = ("engine_not_found".to_owned(), "5.7".to_owned());
    assert_eq!(kind(hero()).await, missing);
    let project = |text: &str| open.repo.write("Game.uproject", text.as_bytes());
    project(r#"{"EngineAssociation":"{0B1C2D3E-4F50-4617-8899-AABBCCDDEEFF}"}"#);
    assert_eq!(kind(hero()).await.0, "custom_engine_not_found");
    engine(open.engines.path(), false);
    let folder = dunce::canonicalize(open.engines.path()).unwrap();
    project(&serde_json::json!({ "EngineAssociation": folder }).to_string());
    let (name, message) = kind(hero()).await;
    assert_eq!(name, "engine_not_trusted");
    assert_eq!(message, folder.display().to_string());
    fs::remove_file(open.repo.work.path().join("Game.uproject")).unwrap();
    assert_eq!(kind(hero()).await.0, "no_project");
}

#[tokio::test]
async fn the_editor_opens_once_for_a_project_until_it_is_closed() {
    let open = Open::with_engine().await;
    let ready = open.check(hero()).await.unwrap();
    assert_eq!((ready.engine.as_str(), ready.download), ("5.7.4", None));
    let id = open.prepare().await;
    assert_eq!(open.refused("another").await, "compare_expired");
    let (tell, closed) = mpsc::channel();
    compare::open(&open.state, open.generation(), &id, move || {
        tell.send(()).unwrap();
    })
    .await
    .unwrap();
    assert_eq!(open.refused(&id).await, "compare_expired");
    let running = open.check(hero()).await.unwrap_err();
    assert_eq!(running.0, "compare_running");

    let seen = open.repo.work.path().join("seen.json");
    let until = Instant::now() + MINUTE;
    while !seen.exists() {
        assert!(Instant::now() < until, "the editor did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    // It belongs to the project, not to this time that it was opened.
    open.open_again().await;
    assert_eq!(open.check(hero()).await.unwrap_err().0, "compare_running");
    assert!(closed.try_recv().is_err());
    open.repo.write("close", b"");
    closed.recv_timeout(MINUTE).unwrap();
    open.check(hero()).await.unwrap();
    assert_eq!(open.copies(), 0);
}

#[tokio::test]
async fn an_editor_that_does_not_start_can_be_tried_again() {
    let open = Open::new().await;
    engine(open.engines.path(), false);
    open.add_engine().await;
    let id = open.prepare().await;
    let answer = compare::open(&open.state, open.generation(), &id, || {}).await;
    let error = answer.unwrap_err();
    assert_eq!(error.kind, "editor_not_started");
    assert!(!error.message.is_empty());
    assert_eq!(open.copies(), 0);
    open.check(hero()).await.unwrap();
}

#[tokio::test]
async fn what_is_ready_goes_with_a_cancel_and_with_another_repository() {
    let open = Open::with_engine().await;
    let id = open.prepare().await;
    assert_eq!(open.copies(), 1);
    // Only one is kept.
    let newer = open.prepare().await;
    assert_eq!(open.copies(), 1);
    assert_eq!(open.refused(&id).await, "compare_expired");
    compare::cancel(&open.state, open.generation())
        .await
        .unwrap();
    assert_eq!(open.copies(), 0);
    assert_eq!(open.refused(&newer).await, "compare_expired");
    compare::cancel(&open.state, open.generation())
        .await
        .unwrap();

    let before = open.generation();
    let id = open.prepare().await;
    open.open_again().await;
    assert_eq!(open.copies(), 0);
    assert_eq!(open.refused(&id).await, "compare_expired");
    let old = compare::check(&open.state, before, hero()).await;
    assert_eq!(old.unwrap_err().kind, "repository_changed");
}

#[tokio::test]
async fn an_added_folder_is_kept_once_and_is_no_setting_of_the_window() {
    let open = Open::new().await;
    let folder = open.engines.path().to_str().unwrap();
    let refused = compare::add_folder(&open.state, folder).await.unwrap_err();
    assert_eq!(refused.kind, "not_an_engine");
    assert!(compare::engines(&open.state).await.unwrap().is_empty());
    engine(open.engines.path(), false);
    for _ in 0..2 {
        let list = open.add_engine().await;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].version, "5.7.4");
        assert!(list[0].added);
    }
    let shown = open.add_engine().await.remove(0).folder;
    let left = compare::remove_folder(&open.state, &shown).await.unwrap();
    assert!(left.is_empty());
    assert!(open.engines.path().is_dir(), "nothing is deleted");
    open.add_engine().await;
    let key = "unreal_engine_folders";
    let stored = {
        let store = Store::open(&open.repo.home().join("gate.db")).unwrap();
        let stored = store.get_setting(key).unwrap().unwrap();
        // Whatever stands there, the window still opens.
        store.set_setting(key, "{ broken").unwrap();
        stored
    };
    let stored: Vec<PathBuf> = serde_json::from_str(&stored).unwrap();
    assert_eq!(stored.len(), 1);
    assert!(compare::engines(&open.state).await.unwrap().is_empty());
    assert!(settings::get_setting(&open.state, key).await.is_err());
    assert!(settings::set_setting(&open.state, key, "[]").await.is_err());
}
