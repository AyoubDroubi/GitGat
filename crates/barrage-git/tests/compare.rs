//! Which two versions of an asset a comparison shows, and their real contents.

mod support;

use std::path::Path;

use barrage_core::RepoPath;
use barrage_git::{CompareTarget, Compared, Content, GitCli};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

const ONE: &[u8] = b"first version";
const TWO: &[u8] = b"second version";
const THREE: &[u8] = b"third version";

fn rp(path: &str) -> RepoPath {
    RepoPath::parse(path).unwrap()
}

fn unstaged(path: &str) -> CompareTarget {
    CompareTarget::Unstaged(rp(path))
}

fn staged(path: &str) -> CompareTarget {
    CompareTarget::Staged(rp(path))
}

async fn versions(cli: &GitCli, target: &CompareTarget) -> Option<(Compared, Compared)> {
    cli.compare_versions(target, &CancellationToken::new())
        .await
        .unwrap()
}

/// Contents, path and label of a version.
fn seen(repo: &TestRepo, version: &Compared) -> (Vec<u8>, String, Option<String>) {
    let bytes = match &version.content {
        Content::Blob(id) => repo.git(&["cat-file", "blob", id]).into_bytes(),
        Content::Disk => std::fs::read(repo.work.path().join(version.path.as_str())).unwrap(),
    };
    let path = version.path.as_str().to_owned();
    (bytes, path, version.label.clone())
}

fn version(bytes: &[u8], path: &str, label: Option<&str>) -> (Vec<u8>, String, Option<String>) {
    (bytes.to_vec(), path.to_owned(), label.map(str::to_owned))
}

fn commit(repo: &TestRepo, message: &str) -> String {
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", message]);
    repo.git(&["rev-parse", "HEAD"]).trim().to_owned()
}

#[tokio::test]
async fn each_place_has_its_two_versions_and_names_them() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let names = ["Content/[A]+ #1.uasset", "Content/شخصيات/بطل رئيسي.uasset"];
    for name in names {
        repo.write(name, ONE);
    }
    // Only the first one, if the name were a pattern.
    repo.write("Content/A.uasset", THREE);
    let first = commit(&repo, "one");
    let short = Some(&first[..7]);
    for name in names {
        repo.write(name, TWO);
        let (before, after) = versions(&cli, &unstaged(name)).await.unwrap();
        assert_eq!(seen(&repo, &before), version(ONE, name, short));
        assert_eq!(seen(&repo, &after), version(TWO, name, None));

        repo.git(&["--literal-pathspecs", "add", "--", name]);
        repo.write(name, THREE);
        let (before, after) = versions(&cli, &unstaged(name)).await.unwrap();
        assert_eq!(seen(&repo, &before), version(TWO, name, Some("staged")));
        assert_eq!(seen(&repo, &after), version(THREE, name, None));
        let (before, after) = versions(&cli, &staged(name)).await.unwrap();
        assert_eq!(seen(&repo, &before), version(ONE, name, short));
        assert_eq!(seen(&repo, &after), version(TWO, name, Some("staged")));
    }
    let second = commit(&repo, "two");
    let target = CompareTarget::Commit {
        id: second.clone(),
        path: rp(names[0]),
    };
    let (before, after) = versions(&cli, &target).await.unwrap();
    assert_eq!(seen(&repo, &before), version(ONE, names[0], short));
    let label = Some(&second[..7]);
    assert_eq!(seen(&repo, &after), version(THREE, names[0], label));
}

#[tokio::test]
async fn a_renamed_file_is_compared_with_its_old_name() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let long = |last: &str| format!("{}{last}", "the same line\n".repeat(40)).into_bytes();
    repo.write("Content/Old.uasset", &long("1"));
    // Only upper and lower case change, which `RepoPath` does not tell apart.
    repo.write("Content/bp_case.uasset", &long("another one"));
    let first = commit(&repo, "one");
    repo.git(&["mv", "Content/Old.uasset", "Content/New.uasset"]);
    repo.git(&["mv", "Content/bp_case.uasset", "Content/BP_Case.uasset"]);
    repo.write("Content/New.uasset", &long("2"));
    repo.git(&["add", "-A"]);

    let (before, after) = versions(&cli, &staged("Content/New.uasset")).await.unwrap();
    let old = version(&long("1"), "Content/Old.uasset", Some(&first[..7]));
    assert_eq!(seen(&repo, &before), old);
    assert_eq!(after.path.as_str(), "Content/New.uasset");
    let (before, _) = versions(&cli, &staged("Content/BP_Case.uasset"))
        .await
        .unwrap();
    assert_eq!(before.path.as_str(), "Content/bp_case.uasset");

    let id = commit(&repo, "two");
    let path = rp("Content/New.uasset");
    let (before, _) = versions(&cli, &CompareTarget::Commit { id, path })
        .await
        .unwrap();
    assert_eq!(seen(&repo, &before), old);
}

#[tokio::test]
async fn one_version_alone_is_nothing_to_compare() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    for name in ["Gone", "GoneStaged", "Emptied"] {
        repo.write(&format!("{name}.uasset"), ONE);
    }
    repo.write("WasEmpty.uasset", b"");
    let first = commit(&repo, "one");
    let work = repo.work.path();
    std::fs::remove_file(work.join("Gone.uasset")).unwrap();
    repo.git(&["rm", "-q", "GoneStaged.uasset"]);
    repo.write("Emptied.uasset", b"");
    repo.write("WasEmpty.uasset", ONE);
    repo.write("Untracked.uasset", ONE);
    // Not the content of `GoneStaged`: git would call the two a rename.
    repo.write("NewStaged.uasset", TWO);
    repo.git(&["add", "NewStaged.uasset"]);
    repo.write("Intended.uasset", ONE);
    repo.git(&["add", "-N", "Intended.uasset"]);
    let of_first = |path| CompareTarget::Commit {
        id: first.clone(),
        path: rp(path),
    };
    for target in [
        unstaged("Gone.uasset"),
        staged("GoneStaged.uasset"),
        unstaged("Emptied.uasset"),
        unstaged("WasEmpty.uasset"),
        unstaged("Untracked.uasset"),
        staged("NewStaged.uasset"),
        unstaged("Intended.uasset"),
        unstaged("Nowhere.uasset"),
        of_first("Gone.uasset"),
    ] {
        assert_eq!(versions(&cli, &target).await, None, "{target:?}");
    }
    let root = repo.git(&["rev-list", "--max-parents=0", "HEAD"]);
    let in_root = CompareTarget::Commit {
        id: root.trim().to_owned(),
        path: rp("README.md"),
    };
    assert_eq!(versions(&cli, &in_root).await, None);
}

#[tokio::test]
async fn links_are_not_compared_and_a_conflict_is_refused() {
    let repo = TestRepo::new();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    repo.write("target.txt", ONE);
    let id = repo.git(&["hash-object", "-w", "target.txt"]);
    let link = |id: &str| format!("120000,{},Link.uasset", id.trim());
    repo.git(&["update-index", "--add", "--cacheinfo", &link(&id)]);
    repo.git(&["commit", "-q", "-m", "link"]);
    repo.write("target.txt", TWO);
    let id = repo.git(&["hash-object", "-w", "target.txt"]);
    repo.git(&["update-index", "--cacheinfo", &link(&id)]);
    assert_eq!(versions(&cli, &staged("Link.uasset")).await, None);
    repo.git(&["reset", "-q", "--hard"]);

    repo.write("Both.uasset", ONE);
    commit(&repo, "base");
    repo.git(&["switch", "-q", "-c", "other"]);
    repo.write("Both.uasset", TWO);
    commit(&repo, "theirs");
    repo.git(&["switch", "-q", "main"]);
    repo.write("Both.uasset", THREE);
    commit(&repo, "mine");
    let merge = std::process::Command::new("git")
        .args(["merge", "-q", "other"])
        .current_dir(repo.work.path())
        .envs(support::hermetic_env(repo.home()))
        .output()
        .unwrap();
    assert!(!merge.status.success(), "the merge should stop");
    for target in [unstaged("Both.uasset"), staged("Both.uasset")] {
        let error = cli.compare_versions(&target, &cancel).await.unwrap_err();
        assert_eq!(error.kind().as_str(), "conflicts");
    }
}

/// Two versions of an asset in LFS; the second one lies in the folder.
fn with_lfs() -> TestRepo {
    let repo = TestRepo::new();
    repo.git(&["lfs", "install", "--local"]);
    repo.write(
        ".gitattributes",
        b"*.uasset filter=lfs diff=lfs merge=lfs -text\n",
    );
    repo.write("Hero.uasset", ONE);
    commit(&repo, "one");
    repo.git(&["push", "-q"]);
    repo.write("Hero.uasset", TWO);
    repo
}

fn forget_objects(repo: &TestRepo) {
    std::fs::remove_dir_all(repo.work.path().join(".git/lfs/objects")).unwrap();
}

async fn write(cli: &GitCli, version: &Compared, to: &Path) -> Result<(), String> {
    cli.write_contents(version, to, &CancellationToken::new())
        .await
        .map_err(|e| e.kind().as_str().to_owned())
}

#[tokio::test]
async fn the_real_contents_are_written_and_downloaded_when_they_are_missing() {
    let repo = with_lfs();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    let out = tempfile::tempdir().unwrap();
    let to = |name: &str| out.path().join(name);
    let (before, after) = versions(&cli, &unstaged("Hero.uasset")).await.unwrap();
    assert_eq!(cli.missing_bytes(&before, &cancel).await.unwrap(), None);
    write(&cli, &before, &to("here")).await.unwrap();
    assert_eq!(std::fs::read(to("here")).unwrap(), ONE);

    // git-lfs would answer with the pointer, and say that all went well.
    repo.git(&["config", "lfs.fetchexclude", "*"]);
    repo.git(&["config", "lfs.skipdownloaderrors", "true"]);
    forget_objects(&repo);
    let size = Some(ONE.len() as u64);
    assert_eq!(cli.missing_bytes(&before, &cancel).await.unwrap(), size);
    write(&cli, &before, &to("downloaded")).await.unwrap();
    assert_eq!(std::fs::read(to("downloaded")).unwrap(), ONE);
    assert_eq!(cli.missing_bytes(&before, &cancel).await.unwrap(), None);

    // The asset in the folder never arrived.
    let Content::Blob(id) = &before.content else {
        panic!("{before:?}")
    };
    let pointer = repo.git(&["cat-file", "blob", id]);
    repo.write("Hero.uasset", pointer.as_bytes());
    write(&cli, &after, &to("from the folder")).await.unwrap();
    assert_eq!(std::fs::read(to("from the folder")).unwrap(), ONE);
}

#[tokio::test]
async fn a_version_that_cannot_be_had_leaves_nothing() {
    let repo = with_lfs();
    let cli = repo.cli().await;
    let out = tempfile::tempdir().unwrap();
    let to = out.path().join("before");
    let (before, _) = versions(&cli, &unstaged("Hero.uasset")).await.unwrap();
    forget_objects(&repo);
    repo.git(&["config", "lfs.transfer.maxretries", "1"]);
    repo.git(&["config", "lfs.url", "http://127.0.0.1:1/lfs"]);
    let kind = write(&cli, &before, &to).await.unwrap_err();
    assert!(
        ["lfs_download", "remote_unavailable"].contains(&kind.as_str()),
        "{kind}"
    );
    repo.git(&["config", "--unset", "lfs.url"]);
    std::fs::remove_dir_all(repo.remote.path().join("lfs/objects")).unwrap();
    let kind = write(&cli, &before, &to).await.unwrap_err();
    assert_eq!(kind, "lfs_not_on_server");
    assert!(!to.exists());

    let nowhere = out.path().join("no folder/before");
    let (_, after) = versions(&cli, &unstaged("Hero.uasset")).await.unwrap();
    assert_eq!(
        write(&cli, &after, &nowhere).await.unwrap_err(),
        "temp_write"
    );
}

#[tokio::test]
async fn a_file_without_lfs_is_copied_byte_for_byte_and_can_be_deleted() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let large = b"line\r\n\0".repeat(1000);
    repo.write("Small.uasset", b"a\r\n\0b");
    repo.write("Large.uasset", &large);
    commit(&repo, "one");
    let disk = repo.work.path().join("Large.uasset");
    repo.write("Small.uasset", b"changed");
    repo.write("Large.uasset", TWO);
    let mut rights = std::fs::metadata(&disk).unwrap().permissions();
    rights.set_readonly(true);
    std::fs::set_permissions(&disk, rights).unwrap();
    let out = tempfile::tempdir().unwrap();
    for (name, old) in [("Small.uasset", &b"a\r\n\0b"[..]), ("Large.uasset", &large)] {
        let (before, after) = versions(&cli, &unstaged(name)).await.unwrap();
        let to = |side: &str| out.path().join(format!("{side} {name}"));
        write(&cli, &before, &to("before")).await.unwrap();
        write(&cli, &after, &to("after")).await.unwrap();
        assert_eq!(std::fs::read(to("before")).unwrap(), old);
        // Windows deletes no file that is read-only.
        std::fs::remove_file(to("after")).unwrap();
        // One that is there already may be somebody's.
        assert_eq!(
            write(&cli, &before, &to("before")).await.unwrap_err(),
            "temp_write"
        );
        assert_eq!(std::fs::read(to("before")).unwrap(), old);
    }
}
