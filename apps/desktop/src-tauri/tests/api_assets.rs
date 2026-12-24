//! The Assets view against real repositories.

#[path = "../../../../crates/barrage-git/tests/support/mod.rs"]
mod support;

use std::{ffi::OsString, path::Path};

use barrage_gate_lib::{
    AppState,
    api::{
        assets::{self, AssetQuery, AssetRow, AssetsPage},
        changes, repo,
    },
};
use barrage_store::Store;
use serde_json::json;
use support::TestRepo;

const RULES: &[u8] = b"*.uasset lockable\n*.umap lockable\n";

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

fn path_str(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

fn publish(repo: &TestRepo) {
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "content"]);
    repo.git(&["push", "origin", "main"]);
}

/// Two protected files on the default branch, opened.
async fn opened() -> (TestRepo, AppState) {
    let repo = TestRepo::new();
    repo.write(".gitattributes", RULES);
    repo.write("Content/BP_Hero.uasset", b"hero");
    repo.write("Content/Maps/Town.umap", b"town!");
    publish(&repo);
    let state = state_for(&repo);
    repo::open(&state, &path_str(repo.work.path()))
        .await
        .unwrap();
    (repo, state)
}

async fn page(state: &AppState) -> AssetsPage {
    assets::page(
        state,
        state.current_generation(),
        AssetQuery::default(),
        0,
        100,
        true,
    )
    .await
    .unwrap()
}

/// (path, is new, status letter) of each row.
fn rows(page: &AssetsPage) -> Vec<(&str, bool, Option<&str>)> {
    page.rows
        .iter()
        .map(|r| match r {
            AssetRow::Asset {
                path,
                is_new,
                change,
                ..
            } => (path.as_str(), *is_new, change.map(|c| c.status)),
            AssetRow::Group { .. } => panic!("no groups here"),
        })
        .collect()
}

#[tokio::test]
async fn unchanged_files_are_listed_with_what_the_ui_reads() {
    let (_repo, state) = opened().await;
    let e = assets::page(
        &state,
        state.current_generation(),
        AssetQuery::default(),
        0,
        10,
        false,
    )
    .await
    .unwrap_err();
    assert_eq!(e.kind, "assets_not_loaded");

    let summary = assets::load(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!((summary.total, summary.source.as_str()), (2, "origin/main"));
    let page = page(&state).await;
    assert_eq!(
        serde_json::to_value(&page).unwrap(),
        json!({
            "revision": summary.revision,
            "offset": 0,
            "totalRows": 2,
            "matches": 2,
            "rows": [
                {"type": "asset", "path": "Content/BP_Hero.uasset", "kind": "blueprint", "size": 4,
                 "isNew": false, "change": null, "nested": false, "actors": null},
                {"type": "asset", "path": "Content/Maps/Town.umap", "kind": "level", "size": 5,
                 "isNew": false, "change": null, "nested": false, "actors": null},
            ],
            "facets": {
                "kinds": {"blueprint": 1, "level": 1},
                "changed": 0,
                "folders": [{"name": "Content", "count": 2}],
                "folderTotal": 1,
            },
        })
    );
}

#[tokio::test]
async fn only_new_files_and_local_changes_move_on_a_refresh() {
    let (repo, state) = opened().await;
    let first = assets::load(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(state.asset_listing_count(), 1);
    // Nothing happened: nothing to draw again.
    assert_eq!(
        assets::load(&state, state.current_generation())
            .await
            .unwrap(),
        first
    );

    repo.write("Content/BP_Hero.uasset", b"changed");
    repo.write("Content/BP_New.uasset", b"new file");
    repo.write("notes.txt", b"not protected");
    changes::status(&state, state.current_generation())
        .await
        .unwrap();
    let second = assets::load(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(second.total, 3);
    assert_ne!(second.revision, first.revision);
    assert_eq!(
        rows(&page(&state).await),
        [
            ("Content/BP_Hero.uasset", false, Some("M")),
            ("Content/BP_New.uasset", true, Some("?")),
            ("Content/Maps/Town.umap", false, None),
        ]
    );

    // Committed only here: still new to the default branch, no longer changed.
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "local"]);
    changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assets::load(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(
        rows(&page(&state).await)[1],
        ("Content/BP_New.uasset", true, None)
    );

    std::fs::remove_file(repo.work.path().join("Content/BP_New.uasset")).unwrap();
    changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(
        assets::load(&state, state.current_generation())
            .await
            .unwrap()
            .total,
        2
    );
    assert_eq!(state.asset_listing_count(), 1, "listed once for all of it");
}

#[tokio::test]
async fn a_new_default_branch_tree_is_listed_again() {
    let (repo, state) = opened().await;
    assets::load(&state, state.current_generation())
        .await
        .unwrap();
    repo.write("Content/BP_Next.uasset", b"next");
    publish(&repo);
    let summary = assets::load(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!((summary.total, state.asset_listing_count()), (3, 2));
    assert!(rows(&page(&state).await).iter().all(|r| !r.1));
}

#[tokio::test]
async fn unreadable_rules_leave_no_list_behind() {
    let (repo, state) = opened().await;
    assets::load(&state, state.current_generation())
        .await
        .unwrap();
    let info = repo.work.path().join(".git/info/attributes");
    std::fs::create_dir_all(info.parent().unwrap()).unwrap();
    std::fs::write(&info, b"*.uasset -lockable\n").unwrap();
    let e = assets::load(&state, state.current_generation())
        .await
        .unwrap_err();
    assert_eq!(e.kind, "attributes_overridden");
    let e = assets::page(
        &state,
        state.current_generation(),
        AssetQuery::default(),
        0,
        10,
        false,
    )
    .await
    .unwrap_err();
    assert_eq!(e.kind, "assets_not_loaded");

    std::fs::remove_file(&info).unwrap();
    assert_eq!(
        assets::load(&state, state.current_generation())
            .await
            .unwrap()
            .total,
        2
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn another_repository_never_sees_the_first_ones_files() {
    let (_first, state) = opened().await;
    let second = TestRepo::new();
    let loading = tokio::spawn({
        let state = state.clone();
        async move { assets::load(&state, state.current_generation()).await }
    });
    repo::open(&state, &path_str(second.work.path()))
        .await
        .unwrap();
    // Either it was done before the switch or it was cancelled by it.
    if let Err(e) = loading.await.unwrap() {
        assert_eq!(e.kind, "cancelled", "{}", e.message);
    }
    let e = assets::page(
        &state,
        state.current_generation(),
        AssetQuery::default(),
        0,
        10,
        false,
    )
    .await
    .unwrap_err();
    assert_eq!(e.kind, "assets_not_loaded");
    // The second repository protects nothing, which is an answer, not an error.
    assert_eq!(
        assets::load(&state, state.current_generation())
            .await
            .unwrap()
            .total,
        0
    );
}

#[tokio::test]
async fn without_a_repository_or_default_branch_it_says_which() {
    let repo = TestRepo::new();
    let state = state_for(&repo);
    assert_eq!(
        assets::load(&state, state.current_generation())
            .await
            .unwrap_err()
            .kind,
        "no_repository"
    );
    repo.git(&["remote", "set-head", "origin", "--delete"]);
    repo::open(&state, &path_str(repo.work.path()))
        .await
        .unwrap();
    assert_eq!(
        assets::load(&state, state.current_generation())
            .await
            .unwrap_err()
            .kind,
        "no_default_branch"
    );
}
