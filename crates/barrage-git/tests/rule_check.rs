//! Lines of a `.gitignore` that do not do what they seem to.

mod support;

use barrage_git::RuleFault;
use support::TestRepo;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn a_line_that_cannot_work_and_rules_that_hide_nothing_are_named() {
    let repo = TestRepo::new();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    assert_eq!(cli.check_rules(&cancel).await.unwrap().rules, 0);

    repo.write(
        ".gitignore",
        b"# Unreal\nSaved/\n!Saved/keep.txt\n*.log\n*.opensdf\n/Docs/*\n!/Docs/keep.md\n",
    );
    repo.write("Saved/keep.txt", b"1");
    repo.write("a.log", b"1");
    repo.write("Docs/draft.md", b"1");
    repo.write("Docs/keep.md", b"1");
    let found = cli.check_rules(&cancel).await.unwrap();
    assert_eq!(found.rules, 6);
    // `/Docs/*` hides what is in the folder and not the folder, so line 7 works.
    assert_eq!(
        found.faults,
        [RuleFault::FolderIgnored {
            line: 3,
            rule: "!Saved/keep.txt".into(),
            folder: "Saved".into()
        }]
    );
    assert_eq!(found.idle, ["*.opensdf"]);
}

#[tokio::test]
async fn what_a_fresh_copy_lacks_is_only_what_the_project_may_need() {
    let repo = TestRepo::new();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    repo.write(".gitignore", b"# Unreal\nSaved/\nBinaries/\n");
    repo.write("Saved/a.sav", b"1");
    repo.write("Binaries/Win64/Game.dll", b"1");
    repo.write("Content/Saved/BP_Door.uasset", b"1");
    repo.write("Plugins/WaterFX/Binaries/Win64/a.dll", b"1");
    repo.write("Plugins/WaterFX/Binaries/Win64/b.dll", b"1");
    let found = cli.fresh_copy(&cancel).await.unwrap();
    assert_eq!(found.asset_count, 1);
    let door = &found.assets[0];
    assert_eq!(door.path, "Content/Saved/BP_Door.uasset");
    assert_eq!((door.source.as_str(), door.line), (".gitignore", 2));
    assert_eq!(found.plugins.len(), 1);
    assert_eq!(found.plugins[0].path, "Plugins/WaterFX/Binaries/");
    assert_eq!(found.plugins[0].files, 2);
}
