#[path = "../../../../crates/barrage-git/tests/support/mod.rs"]
mod support;

use barrage_gate_lib::{
    AppState,
    api::{changes, repo, settings},
};
use barrage_store::Store;
use support::TestRepo;

#[tokio::test]
async fn the_status_tells_that_lfs_is_not_set_up_until_it_is() {
    let work = TestRepo::new();
    work.write(".gitattributes", b"*.uasset filter=lfs -text\n");
    work.write("Hero.uasset", b"asset");
    let home = work.home();
    let env = vec![
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), home.join("gitconfig").into()),
        ("HOME".into(), home.into()),
        ("USERPROFILE".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.into()),
    ];
    let state = AppState::new(Store::open_in_memory().unwrap()).with_git_env(env);
    repo::open(&state, work.work.path().to_str().unwrap())
        .await
        .unwrap();
    let id = state.current_generation();

    assert!(changes::status(&state, id).await.unwrap().lfs_missing);
    assert!(!settings::lfs_ready(&state, id).await.unwrap());
    let paths = vec!["Hero.uasset".to_owned()];
    let error = changes::stage(&state, id, paths.clone()).await.unwrap_err();
    assert_eq!(error.kind, "lfs_not_set_up");

    settings::allow_long_paths(&state, id).await.unwrap();
    settings::set_up_lfs(&state, id).await.unwrap();
    assert!(!changes::status(&state, id).await.unwrap().lfs_missing);
    assert!(settings::lfs_ready(&state, id).await.unwrap());
    changes::stage(&state, id, paths).await.unwrap();
}
