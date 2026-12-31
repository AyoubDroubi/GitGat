#[path = "../../../../crates/barrage-git/tests/support/mod.rs"]
mod support;

use std::{ffi::OsString, path::Path};

use barrage_gate_lib::{
    AppState,
    api::{branches, repo, settings},
};
use barrage_store::Store;
use serde_json::json;
use support::TestRepo;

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

async fn opened(repo: &TestRepo) -> AppState {
    let state = state_for(repo);
    repo::open(&state, &path_str(repo)).await.unwrap();
    state
}

/// `origin/main` carries a root `.gitattributes` that marks `*.uasset` and
/// `*.umap` lockable, alongside lines that must not count.
fn repo_with_rules() -> TestRepo {
    let repo = TestRepo::new();
    repo.write(
        ".gitattributes",
        b"# Unreal assets\r\n\
          *.uasset filter=lfs diff=lfs merge=lfs -text lockable\r\n\
          *.umap lockable\r\n\
          *.png -lockable\r\n\
          *.wav !lockable\r\n\
          *.fbx lockable=false\r\n\
          *.ini text eol=lf\r\n\
          [attr]binasset binary lockable\r\n",
    );
    repo.git(&["add", "--", ".gitattributes"]);
    repo.git(&["commit", "-m", "lockable rules"]);
    repo.git(&["push", "origin", "main"]);
    repo
}

// ------------------------------------------------------------ lock rules

#[tokio::test]
async fn lock_rules_reads_lockable_patterns_from_the_default_branch() {
    let repo = repo_with_rules();
    let state = opened(&repo).await;
    let rules = settings::lock_rules(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(rules.patterns, ["*.uasset", "*.umap"]);
    assert_eq!(rules.source, "origin/main");
    assert_eq!(
        serde_json::to_value(&rules).unwrap(),
        json!({"patterns": ["*.uasset", "*.umap"], "source": "origin/main", "nested": []})
    );
}

#[tokio::test]
async fn lock_rules_ignore_the_working_tree_and_unpushed_commits() {
    let repo = repo_with_rules();
    // Committed locally but not pushed, then edited again in the worktree.
    repo.write(".gitattributes", b"*.uasset lockable\n*.wav lockable\n");
    repo.git(&["commit", "-am", "local rules"]);
    repo.write(".gitattributes", b"*.txt lockable\n");
    let state = opened(&repo).await;
    let rules = settings::lock_rules(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(rules.patterns, ["*.uasset", "*.umap"]);
}

#[tokio::test]
async fn lock_rules_are_empty_without_a_root_gitattributes() {
    let repo = TestRepo::new();
    let state = opened(&repo).await;
    let rules = settings::lock_rules(&state, state.current_generation())
        .await
        .unwrap();
    assert!(rules.patterns.is_empty());
    assert_eq!(rules.source, "origin/main");
}

#[tokio::test]
async fn lock_rules_without_a_default_branch_fail_with_its_kind() {
    let repo = repo_with_rules();
    repo.git(&["remote", "set-head", "origin", "-d"]);
    let state = opened(&repo).await;
    let err = settings::lock_rules(&state, state.current_generation())
        .await
        .unwrap_err();
    assert_eq!(err.kind, "no_default_branch");
}

#[tokio::test]
async fn settings_commands_need_an_open_repository_where_they_touch_one() {
    let state = AppState::new(Store::open_in_memory().unwrap());
    assert_eq!(
        settings::lock_rules(&state, state.current_generation())
            .await
            .unwrap_err()
            .kind,
        "no_repository"
    );
    assert_eq!(
        settings::apply_large_repo_settings(&state, state.current_generation())
            .await
            .unwrap_err()
            .kind,
        "no_repository"
    );
}

// ------------------------------------------------------- app settings

#[tokio::test]
async fn theme_setting_round_trips_through_the_store() {
    let state = AppState::new(Store::open_in_memory().unwrap());
    assert_eq!(settings::get_setting(&state, "theme").await.unwrap(), None);
    settings::set_setting(&state, "theme", "light")
        .await
        .unwrap();
    assert_eq!(
        settings::get_setting(&state, "theme").await.unwrap(),
        Some("light".to_owned())
    );
    settings::set_setting(&state, "theme", "dark")
        .await
        .unwrap();
    assert_eq!(
        settings::get_setting(&state, "theme").await.unwrap(),
        Some("dark".to_owned())
    );
}

#[tokio::test]
async fn only_allowlisted_keys_and_values_are_accepted() {
    let state = AppState::new(Store::open_in_memory().unwrap());
    for (key, value) in [
        ("core.hooksPath", "x"),
        ("token", "secret"),
        ("", "dark"),
        ("theme", "purple"),
        ("theme", ""),
    ] {
        let err = settings::set_setting(&state, key, value).await.unwrap_err();
        assert_eq!(err.kind, "invalid_input", "{key}={value}");
    }
    let err = settings::get_setting(&state, "token").await.unwrap_err();
    assert_eq!(err.kind, "invalid_input");
}

// ------------------------------------------------------- the typed message

#[tokio::test]
async fn a_typed_message_is_kept_for_a_repository_that_was_opened() {
    let repo = TestRepo::new();
    let state = state_for(&repo);
    let half = settings::TypedMessage {
        summary: "half".into(),
        description: "why".into(),
    };
    // Nothing is kept for a folder that was never opened here.
    settings::keep_message(&state, &path_str(&repo), half.clone())
        .await
        .unwrap();
    assert_eq!(
        settings::typed_message(&state, &path_str(&repo))
            .await
            .unwrap(),
        settings::TypedMessage::default()
    );
    let root = repo::open(&state, &path_str(&repo)).await.unwrap().root;
    settings::keep_message(&state, &root, half.clone())
        .await
        .unwrap();
    assert_eq!(settings::typed_message(&state, &root).await.unwrap(), half);

    let huge = settings::TypedMessage {
        summary: String::new(),
        description: "x".repeat(2 * 1024 * 1024),
    };
    let err = settings::keep_message(&state, &root, huge)
        .await
        .unwrap_err();
    assert_eq!(err.kind, "invalid_input");
    assert_eq!(settings::typed_message(&state, &root).await.unwrap(), half);
}

// ------------------------------------------------------- tools and config

fn git_config(repo: &TestRepo, key: &str) -> String {
    repo.git(&["config", "--local", "--get", key])
        .trim()
        .to_owned()
}

#[tokio::test]
async fn large_repo_settings_are_written_to_the_local_config() {
    let repo = TestRepo::new();
    let state = opened(&repo).await;
    settings::apply_large_repo_settings(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(git_config(&repo, "feature.manyFiles"), "true");
    assert_eq!(git_config(&repo, "core.untrackedCache"), "true");
    assert_eq!(git_config(&repo, "index.version"), "4");
    assert_eq!(git_config(&repo, "core.fsmonitor"), "true");
    // Turn the daemon off again so the temp folder can be removed.
    repo.git(&["config", "--local", "core.fsmonitor", "false"]);
}

#[tokio::test]
async fn tool_versions_report_git() {
    let state = AppState::new(Store::open_in_memory().unwrap());
    let versions = settings::tool_versions(&state).await.unwrap();
    let git = versions
        .git
        .clone()
        .expect("git is installed on the test machine");
    assert!(git.starts_with(|c: char| c.is_ascii_digit()), "{git}");
    let v = serde_json::to_value(&versions).unwrap();
    assert!(v.get("gitLfs").is_some());
}

// ------------------------------------------------ branch list resilience

#[tokio::test]
async fn a_branch_whose_tip_cannot_be_read_has_no_summary_instead_of_failing_the_list() {
    let repo = TestRepo::new();
    // A branch ref pointing at a blob: its "tip commit" cannot be read.
    let blob = repo.git(&["hash-object", "-w", "--", "README.md"]);
    let ref_file = repo.work.path().join(".git/refs/heads/broken");
    std::fs::write(&ref_file, format!("{}\n", blob.trim())).unwrap();
    let state = opened(&repo).await;
    let listed = branches::list(&state, state.current_generation())
        .await
        .unwrap();
    let broken = listed.iter().find(|b| b.name == "broken").unwrap();
    assert_eq!(broken.tip_summary, None);
    let main = listed.iter().find(|b| b.name == "main").unwrap();
    assert_eq!(main.tip_summary.as_deref(), Some("initial"));
}

#[tokio::test]
async fn a_start_without_a_copy_of_the_old_data_is_said() {
    let state = AppState::new(Store::open_in_memory().unwrap());
    assert_eq!(settings::start_warning(&state).await.unwrap(), None);

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("g.db");
    drop(Store::open(&db).unwrap());
    // As a version before this one left it, with a folder in the way.
    let old = rusqlite::Connection::open(&db).unwrap();
    old.execute_batch("DROP TABLE typed_message; DROP TABLE own_grant; PRAGMA user_version = 2;")
        .unwrap();
    drop(old);
    std::fs::create_dir(barrage_store::backup_path(&db, 2)).unwrap();
    std::fs::write(barrage_store::backup_path(&db, 2).join("x"), b"").unwrap();

    let state = AppState::new(Store::open(&db).unwrap());
    let warning = settings::start_warning(&state).await.unwrap().unwrap();
    assert_eq!(warning.kind, "no_backup");
    assert!(warning.message.contains("could not keep a copy"));
}
