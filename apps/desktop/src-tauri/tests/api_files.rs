#[path = "../../../../crates/barrage-git/tests/support/mod.rs"]
mod support;

use std::{ffi::OsString, path::Path};

use barrage_gate_lib::{
    AppState,
    api::{changes, files, repo},
};
use barrage_store::Store;
use serde_json::{Value, json};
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

/// A repository with an Unreal project in `Game`, whose log was committed.
async fn opened() -> (TestRepo, AppState, u64) {
    let repo = TestRepo::new();
    repo.write("Game/Shafaq.uproject", b"{}");
    repo.write("Game/Saved/old.log", b"old");
    repo.git(&["add", "--", "Game"]);
    repo.git(&["commit", "-m", "game"]);
    repo.write("Game/Saved/new.log", b"new");
    let state =
        AppState::new(Store::open_in_memory().unwrap()).with_git_env(hermetic_env(repo.home()));
    repo::open(&state, repo.work.path().to_str().unwrap())
        .await
        .unwrap();
    let id = state.current_generation();
    (repo, state, id)
}

/// As the UI sends them.
fn options(kind: &str) -> files::SuggestOptions {
    serde_json::from_value(json!({"kind": kind, "pluginPrograms": false, "bakedLighting": false}))
        .unwrap()
}

fn state_of(view: &Value, id: &str) -> Value {
    let files = view["files"].as_array().unwrap();
    files.iter().find(|f| f["id"] == id).unwrap().clone()
}

async fn listed(state: &AppState, id: u64) -> Value {
    serde_json::to_value(files::list(state, id).await.unwrap()).unwrap()
}

#[tokio::test]
async fn a_new_gitignore_goes_from_the_suggestion_to_the_disk_and_back() {
    let (repo, state, id) = opened().await;
    let before = listed(&state, id).await;
    assert_eq!(
        state_of(&before, "gitignore"),
        json!({"id": "gitignore", "name": ".gitignore", "state": "missing", "foundName": null})
    );
    assert_eq!(state_of(&before, "readme")["state"], "found");
    assert_eq!(before["projects"], json!(["Game"]));
    assert_eq!(before["trackedIgnored"], json!([]));

    let text = files::suggest(&state, id, "gitignore", options("unreal"))
        .await
        .unwrap();
    assert!(text.contains("\n/Game/Saved/\n"));
    let preview = files::preview(&state, id, &text).await.unwrap();
    assert_eq!(
        serde_json::to_value(&preview).unwrap(),
        json!({
            "hidden": {"total": 1, "paths": ["Game/Saved/new.log"]},
            "tracked": {"total": 1, "paths": ["Game/Saved/old.log"]},
        })
    );
    let on_disk = repo.work.path().join(".gitignore");
    assert!(!on_disk.exists(), "a preview writes nothing");

    files::create(&state, id, "gitignore", text.clone())
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&on_disk).unwrap(), text);
    let after = listed(&state, id).await;
    assert_eq!(state_of(&after, "gitignore")["state"], "found");
    assert_eq!(after["trackedIgnored"], json!(["Game/Saved/old.log"]));
    let status = changes::status(&state, id).await.unwrap();
    assert!(status.entries.iter().all(|e| e.staged.is_none()));

    files::undo(&state, id, "gitignore", text).await.unwrap();
    assert!(!on_disk.exists());
}

/// The window asks before it offers Undo again.
#[tokio::test]
async fn undo_is_offered_only_for_what_is_still_there_and_not_committed() {
    let (repo, state, id) = opened().await;
    let can =
        |text: &'static str, added: bool| files::can_undo(&state, id, "gitignore", text, added);
    assert!(!can("/a/\n", false).await.unwrap(), "there is no file");
    files::create(&state, id, "gitignore", "/a/\n".into())
        .await
        .unwrap();
    assert!(can("/a/\n", false).await.unwrap());
    files::add_rules(&state, id, vec!["/b/".into()])
        .await
        .unwrap();
    assert!(!can("/a/\n", false).await.unwrap(), "it was changed");
    assert!(can("/b/\n", true).await.unwrap());
    repo.git(&["add", ".gitignore"]);
    assert!(can("/b/\n", true).await.unwrap(), "staged is not committed");
    repo.git(&["commit", "-q", "-m", "rules"]);
    assert!(!can("/b/\n", true).await.unwrap());
}

#[tokio::test]
async fn a_file_of_a_person_is_neither_replaced_nor_removed() {
    let (repo, state, id) = opened().await;
    repo.write(".gitignore", b"mine\n");
    let error = files::create(&state, id, "gitignore", "other\n".into())
        .await
        .unwrap_err();
    assert_eq!(error.kind, "file_exists");
    let error = files::undo(&state, id, "gitignore", "other\n".into())
        .await
        .unwrap_err();
    assert_eq!(error.kind, "file_changed");
    let kept = std::fs::read(repo.work.path().join(".gitignore")).unwrap();
    assert_eq!(kept, b"mine\n");
}

#[tokio::test]
async fn every_kind_of_the_ui_is_known_and_a_licence_gets_no_text() {
    let (_repo, state, id) = opened().await;
    for kind in ["unreal", "dotnet", "node", "rust", "unity", "empty"] {
        let text = files::suggest(&state, id, "gitignore", options(kind)).await;
        assert!(text.unwrap().starts_with("# "), "{kind}");
    }
    let error = files::suggest(&state, id, "license", options("empty"))
        .await
        .unwrap_err();
    assert_eq!(error.kind, "invalid_input");
}

#[tokio::test]
async fn a_long_preview_says_how_many_but_names_only_the_first() {
    let (repo, state, id) = opened().await;
    for n in 0..120 {
        repo.write(&format!("many/{n}.tmp"), b"x");
    }
    let preview = files::preview(&state, id, "*.tmp\n").await.unwrap();
    assert_eq!(preview.hidden.total, 120);
    assert_eq!(preview.hidden.paths.len(), 100);
}

#[tokio::test]
async fn a_tracked_file_that_a_rule_ignores_leaves_git_and_stays_on_the_disk() {
    let (repo, state, id) = opened().await;
    repo.write(".gitignore", b"# made again\n/Game/Saved/\n");
    let reason = files::why(&state, id, "Game/Saved/old.log").await.unwrap();
    assert_eq!(
        serde_json::to_value(&reason).unwrap(),
        json!({
            "rule": {"source": ".gitignore", "line": 2, "pattern": "/Game/Saved/", "ignores": true},
            "tracked": true,
        })
    );
    // A folder, as people write it.
    let folder = files::why(&state, id, "Game/Saved/").await.unwrap();
    assert_eq!(folder.rule.unwrap().line, 2);

    let error = files::stop_tracking(&state, id, vec!["README.md".into()])
        .await
        .unwrap_err();
    assert_eq!(error.kind, "invalid_input");

    files::stop_tracking(&state, id, vec!["Game/Saved/old.log".into()])
        .await
        .unwrap();
    assert!(repo.work.path().join("Game/Saved/old.log").exists());
    assert_eq!(listed(&state, id).await["trackedIgnored"], json!([]));
    let status = changes::status(&state, id).await.unwrap();
    let entry = status
        .entries
        .iter()
        .find(|e| e.path == "Game/Saved/old.log")
        .unwrap();
    assert_eq!(entry.staged.as_deref(), Some("D"));
}

/// It only leaves the index: a program that has the file open does not matter.
#[cfg(windows)]
#[tokio::test]
async fn a_file_in_use_can_leave_git_too() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let (repo, state, id) = opened().await;
    let file = repo.work.path().join("Game/Saved/old.log");
    let before = std::fs::read(&file).unwrap();
    repo.write(".gitignore", b"/Game/Saved/\n");
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&file)
        .unwrap();
    files::stop_tracking(&state, id, vec!["Game/Saved/old.log".into()])
        .await
        .unwrap();
    drop(held);
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

#[tokio::test]
async fn rules_are_added_to_a_gitignore_and_taken_back() {
    let (repo, state, id) = opened().await;
    let path = repo.work.path().join(".gitignore");
    assert_eq!(listed(&state, id).await["missingRules"], json!([]));
    repo.write(".gitignore", b"# mine\r\nSaved/\r\n*.sln\r\n");
    let view = listed(&state, id).await;
    assert_eq!(view["kind"], "unreal");
    let missing: Vec<String> = serde_json::from_value(view["missingRules"].clone()).unwrap();
    assert!(missing.contains(&"/Game/Intermediate/".to_owned()));
    assert!(!missing.contains(&"/Game/Saved/".to_owned()));
    assert!(!missing.contains(&"/Game/*.sln".to_owned()));

    assert_eq!(view["leftOutRules"], json!([]));
    repo.write(
        ".gitignore",
        b"# mine\r\nSaved/\r\n!/Game/Binaries/Keep/\r\n",
    );
    let view = listed(&state, id).await;
    let left_out = json!([{ "rule": "/Game/Binaries/", "keeps": "!/Game/Binaries/Keep/" }]);
    assert_eq!(view["leftOutRules"], left_out);
    repo.write(".gitignore", b"# mine\r\nSaved/\r\n*.sln\r\n");

    let added = files::add_rules(&state, id, vec!["/Game/Intermediate/".into()])
        .await
        .unwrap();
    assert_eq!(added, "/Game/Intermediate/\r\n");
    let now = std::fs::read_to_string(&path).unwrap();
    assert_eq!(now, format!("# mine\r\nSaved/\r\n*.sln\r\n{added}"));
    files::undo_add_rules(&state, id, added.clone())
        .await
        .unwrap();
    let error = files::undo_add_rules(&state, id, added).await.unwrap_err();
    assert_eq!(error.kind, "file_changed");
    let error = files::add_rules(&state, id, vec!["a\nb".into()]).await;
    assert_eq!(error.unwrap_err().kind, "invalid_input");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"# mine\r\nSaved/\r\n*.sln\r\n"
    );
}

#[test]
fn a_licence_needs_an_owner_only_where_its_text_names_one() {
    assert!(
        files::licence("mit", 2026, "Studio")
            .unwrap()
            .contains("2026 Studio")
    );
    assert_eq!(
        files::licence("mit", 2026, " ").unwrap_err().kind,
        "invalid_input"
    );
    for id in ["apache2", "gpl3"] {
        assert!(files::licence(id, 2026, "").is_ok());
    }
    assert_eq!(
        files::licence("other", 2026, "x").unwrap_err().kind,
        "invalid_input"
    );
}

#[tokio::test]
async fn a_staged_file_with_a_password_is_named_but_its_content_is_not() {
    let (repo, state, id) = opened().await;
    repo.write(".env", b"KEY=hunter2\n");
    assert_eq!(files::staged_secrets(&state, id).await.unwrap(), []);
    repo.git(&["add", "--", ".env"]);
    let found = serde_json::to_value(files::staged_secrets(&state, id).await.unwrap()).unwrap();
    assert_eq!(
        found,
        json!([{"path": ".env", "secret": "name", "line": null}])
    );
}

/// The paths that a status lists.
async fn shown(state: &AppState, id: u64) -> String {
    let view = changes::status(state, id).await.unwrap();
    serde_json::to_string(&view).unwrap()
}

#[tokio::test]
async fn a_new_file_is_ignored_from_its_menu_and_shown_again() {
    let (repo, state, id) = opened().await;
    repo.write("Docs/a [draft].md", b"a");
    repo.write("Docs/b.md", b"b");
    let path = || vec!["Docs/a [draft].md".to_owned()];
    let rules = repo.work.path().join(".gitignore");
    for (target, rule, hides_b) in [
        (files::IgnoreTarget::File, "/Docs/a \\[draft\\].md", false),
        (files::IgnoreTarget::Kind, "*.md", true),
        (files::IgnoreTarget::Folder, "/Docs/", true),
    ] {
        let done = files::ignore(&state, id, &path(), target, false)
            .await
            .unwrap();
        assert_eq!(done.rules, [rule]);
        assert!(done.created && done.shown_by.is_none(), "{rule}");
        let now = shown(&state, id).await;
        assert!(!now.contains("draft"), "{rule}");
        assert_eq!(now.contains("b.md"), !hides_b, "{rule}");
        files::undo_ignore(&state, id, done.added, true, false)
            .await
            .unwrap();
        // It was not there before.
        assert!(!rules.exists());
        assert!(shown(&state, id).await.contains("draft"));
    }
}

#[tokio::test]
async fn a_rule_only_for_this_computer_changes_no_file_of_the_repository() {
    let (repo, state, id) = opened().await;
    repo.write("notes.txt", b"mine");
    let done = files::ignore(
        &state,
        id,
        &["notes.txt".into()],
        files::IgnoreTarget::File,
        true,
    )
    .await
    .unwrap();
    let now = shown(&state, id).await;
    assert!(!now.contains("notes.txt") && !now.contains(".gitignore"));
    let own = repo.work.path().join(".git/info/exclude");
    assert!(
        std::fs::read_to_string(&own)
            .unwrap()
            .ends_with("/notes.txt\n")
    );
    files::undo_ignore(&state, id, done.added, done.created, true)
        .await
        .unwrap();
    assert!(shown(&state, id).await.contains("notes.txt"));
}

/// The rule of a folder further in counts more than the one in the root.
#[tokio::test]
async fn a_line_that_shows_the_file_again_is_named() {
    let (repo, state, id) = opened().await;
    repo.write("Docs/.gitignore", b"# keep\n!*.log\n");
    repo.write("Docs/a.log", b"a");
    let done = files::ignore(
        &state,
        id,
        &["Docs/a.log".into()],
        files::IgnoreTarget::Kind,
        false,
    )
    .await
    .unwrap();
    let rule = done.shown_by.unwrap();
    assert_eq!((rule.source.as_str(), rule.line), ("Docs/.gitignore", 2));
    assert_eq!(rule.pattern, "!*.log");
}

#[tokio::test]
async fn a_file_that_git_holds_is_not_ignored() {
    let (repo, state, id) = opened().await;
    repo.write("Game/Saved/old.log", b"changed");
    repo.write("LICENSE", b"mine");
    for (path, target) in [
        ("Game/Saved/old.log", files::IgnoreTarget::File),
        ("LICENSE", files::IgnoreTarget::Kind),
        ("LICENSE", files::IgnoreTarget::Folder),
    ] {
        let error = files::ignore(&state, id, &[path.into()], target, false).await;
        assert_eq!(error.unwrap_err().kind, "invalid_input", "{path}");
    }
    assert!(!repo.work.path().join(".gitignore").exists());
}

#[tokio::test]
async fn staged_folders_of_unreal_leave_the_commit_and_are_ignored() {
    let (repo, state, id) = opened().await;
    repo.git(&["add", "-A"]);
    let warned = files::staged_warnings(&state, id).await.unwrap();
    assert_eq!(
        serde_json::to_value(&warned).unwrap(),
        json!([{"kind": "unrealFolder", "path": "Game/Saved/", "files": 1}])
    );
    let done = files::ignore_folders(&state, id, &["Game/Saved/".into()])
        .await
        .unwrap();
    assert_eq!(done.rules, ["/Game/Saved/"]);
    assert!(done.created);
    assert!(!shown(&state, id).await.contains("new.log"));
    assert_eq!(files::staged_warnings(&state, id).await.unwrap(), []);
    assert!(repo.work.path().join("Game/Saved/new.log").exists());
    files::undo_ignore(&state, id, done.added, done.created, false)
        .await
        .unwrap();
    assert!(shown(&state, id).await.contains("new.log"));
    let error = files::ignore_folders(&state, id, &["Game/Saved".into()]).await;
    assert_eq!(error.unwrap_err().kind, "invalid_input");
}

#[tokio::test]
async fn folders_stay_in_the_commit_when_the_rule_or_git_fails() {
    let (repo, state, id) = opened().await;
    repo.git(&["add", "-A"]);
    let staged = || repo.git(&["diff", "--cached", "--name-only"]);
    let before = staged();
    assert!(before.contains("Game/Saved/new.log"));
    let rules = repo.work.path().join(".gitignore");
    // A folder has the name: the rule cannot be written.
    std::fs::create_dir(&rules).unwrap();
    let error = files::ignore_folders(&state, id, &["Game/Saved/".into()]).await;
    assert!(error.is_err());
    assert_eq!(staged(), before);
    std::fs::remove_dir(&rules).unwrap();
    // Git cannot write its index: the rule goes again.
    let lock = repo.work.path().join(".git/index.lock");
    std::fs::write(&lock, b"").unwrap();
    let error = files::ignore_folders(&state, id, &["Game/Saved/".into()]).await;
    assert!(error.is_err());
    std::fs::remove_file(&lock).unwrap();
    assert_eq!(staged(), before);
    assert!(!rules.exists());
}

#[tokio::test]
async fn an_unreal_project_without_rules_is_told_once_it_has_generated_files() {
    let (repo, state, id) = opened().await;
    // Only the new file counts: the old one is in git already.
    assert_eq!(files::missing_ignore(&state, id).await.unwrap(), Some(1));
    repo.write(".gitignore.txt", b"Saved/\n");
    assert_eq!(files::missing_ignore(&state, id).await.unwrap(), None);
    let done = files::repair(&state, id, "gitignore").await.unwrap();
    assert!(!shown(&state, id).await.contains("new.log"));
    files::undo_repair(&state, id, "gitignore", done)
        .await
        .unwrap();
    assert!(repo.work.path().join(".gitignore.txt").exists());
    let error = files::repair(&state, id, "readme").await.unwrap_err();
    assert_eq!(error.kind, "file_changed");
}

#[tokio::test]
async fn an_empty_folder_is_kept_and_let_go_again() {
    let (repo, state, id) = opened().await;
    std::fs::create_dir_all(repo.work.path().join("Game/Content/Boss")).unwrap();
    let boss = ["Game/Content/Boss".to_owned()];
    assert_eq!(files::empty_folders(&state, id).await.unwrap(), boss);
    let made = files::keep_folders(&state, id, &boss).await.unwrap();
    assert_eq!(made, boss);
    assert!(
        shown(&state, id)
            .await
            .contains("Game/Content/Boss/.gitkeep")
    );
    assert!(files::empty_folders(&state, id).await.unwrap().is_empty());
    // It is not empty any more, so there is nothing to do.
    let again = files::keep_folders(&state, id, &boss).await.unwrap();
    assert!(again.is_empty());
    files::undo_keep_folders(&state, id, &made).await.unwrap();
    assert_eq!(files::empty_folders(&state, id).await.unwrap(), boss);
    repo.write("Game/Content/Boss/.gitkeep", b"why it is here");
    let error = files::undo_keep_folders(&state, id, &made)
        .await
        .unwrap_err();
    assert_eq!(error.kind, "file_changed");
}

#[tokio::test]
async fn the_rules_of_this_computer_are_listed_without_comments() {
    let (repo, state, id) = opened().await;
    repo.write(".git/info/exclude", b"# mine\n\n*.user\n/notes/\n");
    let view = listed(&state, id).await;
    assert_eq!(view["ownRules"], json!(["*.user", "/notes/"]));
}

#[tokio::test]
async fn types_are_protected_with_a_file_that_undo_removes_again() {
    let (repo, state, id) = opened().await;
    repo.write("Content/A.uasset", b"asset");
    let open = files::unprotected(&state, id).await.unwrap();
    assert_eq!((open[0].ending.as_str(), open[0].files), (".uasset", 1));
    assert_eq!(
        files::protect(&state, id, vec![".ini".into()])
            .await
            .unwrap_err()
            .kind,
        "invalid_input"
    );
    let done = files::protect(&state, id, vec![".uasset".into()])
        .await
        .unwrap();
    assert!(done.created);
    assert!(files::unprotected(&state, id).await.unwrap().is_empty());
    assert!(
        files::can_undo(&state, id, "gitattributes", &done.added, true)
            .await
            .unwrap()
    );
    files::undo_protect(&state, id, done.added, done.created)
        .await
        .unwrap();
    assert!(!repo.work.path().join(".gitattributes").exists());
}

#[tokio::test]
async fn rules_from_another_repository_are_written_to_both_files_and_taken_back() {
    let (repo, state, id) = opened().await;
    repo.write(".gitignore", b"mine\n");
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join(".gitignore"), "/.vs/\n").unwrap();
    std::fs::write(other.path().join(".gitattributes"), "*.umap lockable\n").unwrap();
    let path = other.path().to_string_lossy().into_owned();
    let found = files::rules_to_copy(&state, id, path).await.unwrap();
    let done = files::copy_rules(&state, id, found.ignore, found.attributes)
        .await
        .unwrap();
    let read = |name: &str| std::fs::read_to_string(repo.work.path().join(name));
    assert_eq!(read(".gitignore").unwrap(), "mine\n/.vs/\n");
    assert_eq!(read(".gitattributes").unwrap(), "*.umap lockable\n");
    assert!(done.attributes.created);

    // One changed file keeps both as they are.
    repo.write(".gitattributes", b"*.umap lockable\n*.psd lockable\n");
    let refused = files::undo_copy_rules(&state, id, done.clone()).await;
    assert_eq!(refused.unwrap_err().kind, "file_changed");
    assert_eq!(read(".gitignore").unwrap(), "mine\n/.vs/\n");
    repo.write(".gitattributes", b"*.umap lockable\n");
    files::undo_copy_rules(&state, id, done).await.unwrap();
    assert_eq!(read(".gitignore").unwrap(), "mine\n");
    assert!(read(".gitattributes").is_err());
}
