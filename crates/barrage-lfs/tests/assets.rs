#[path = "../../barrage-git/tests/support/mod.rs"]
mod support;

use std::{fmt::Write as _, io::Write as _, process::Stdio, time::Instant};

use barrage_core::AssetKind;
use barrage_git::{GitCli, GitError, GitErrorKind};
use barrage_lfs::{Asset, AssetList, list_assets, lock_rules};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

const RULES: &str = "*.uasset lockable\n*.umap lockable\n";

fn pointer(size: u64) -> Vec<u8> {
    format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize {size}\n",
        "b".repeat(64)
    )
    .into_bytes()
}

fn publish(repo: &TestRepo) {
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "content"]);
    repo.git(&["push", "origin", "main"]);
}

async fn list(git: &GitCli) -> Result<AssetList, GitError> {
    list_assets(git, &CancellationToken::new()).await
}

fn find<'a>(list: &'a AssetList, path: &str) -> &'a Asset {
    list.assets
        .iter()
        .find(|a| a.path.as_str() == path)
        .unwrap_or_else(|| panic!("{path} not listed"))
}

fn names(list: &AssetList) -> Vec<&str> {
    list.assets.iter().map(|a| a.path.as_str()).collect()
}

#[tokio::test]
async fn lists_the_default_branch_and_new_files_with_real_sizes() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", RULES.as_bytes());
    repo.write("Content/BP_Hero.uasset", &pointer(5_000_000_000));
    repo.write("Content/T_Raw.uasset", &vec![7u8; 300_000]);
    repo.write("Content/Small.uasset", b"tiny");
    repo.write("Content/مستوى 1/Town.umap", b"level");
    repo.write(
        "Content/__ExternalActors__/Maps/Town/A/BC/X.uasset",
        &pointer(10),
    );
    repo.write("Source/main.cpp", b"int main;");
    publish(&repo);

    // Committed on another branch, staged, untracked, ignored, deleted.
    repo.git(&["checkout", "-q", "-b", "feature"]);
    repo.write("Content/OnBranch.uasset", &pointer(77));
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "branch"]);
    repo.write("Content/Staged.uasset", b"12345");
    repo.write("Content/Gone.uasset", b"1");
    repo.git(&["add", "-A"]);
    std::fs::remove_file(repo.work.path().join("Content/Gone.uasset")).unwrap();
    repo.write("Content/SM_New.uasset", &pointer(4096));
    repo.write("notes.txt", b"x");
    repo.write("Saved/Auto.uasset", b"x");
    repo.write(".git/info/exclude", b"Saved/\n");
    // A local edit changes neither the listed size nor the rules.
    repo.write("Content/Small.uasset", b"edited, longer");
    repo.write(".gitattributes", b"");

    let list = list(&repo.cli().await).await.unwrap();
    assert_eq!(list.source, "origin/main");
    assert_eq!(
        names(&list),
        [
            "Content/__ExternalActors__/Maps/Town/A/BC/X.uasset",
            "Content/BP_Hero.uasset",
            "Content/OnBranch.uasset",
            "Content/SM_New.uasset",
            "Content/Small.uasset",
            "Content/Staged.uasset",
            "Content/T_Raw.uasset",
            "Content/مستوى 1/Town.umap",
        ]
    );
    let check = |path: &str, kind, size, is_new| {
        let a = find(&list, path);
        assert_eq!(
            (a.kind, a.size, a.is_new),
            (kind, Some(size), is_new),
            "{path}"
        );
    };
    check(
        "Content/BP_Hero.uasset",
        AssetKind::Blueprint,
        5_000_000_000,
        false,
    );
    check("Content/T_Raw.uasset", AssetKind::Texture, 300_000, false);
    check("Content/Small.uasset", AssetKind::Asset, 4, false);
    check("Content/مستوى 1/Town.umap", AssetKind::Level, 5, false);
    check("Content/OnBranch.uasset", AssetKind::Asset, 77, true);
    check("Content/Staged.uasset", AssetKind::Asset, 5, true);
    check("Content/SM_New.uasset", AssetKind::Mesh, 4096, true);
    let actor = &list.assets[0];
    assert_eq!(actor.kind, AssetKind::LevelActor);
    assert_eq!(actor.level.as_deref(), Some("Content/Maps/Town.umap"));
}

#[tokio::test]
async fn a_changed_case_is_not_a_new_file() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", RULES.as_bytes());
    repo.write("Content/Hero.uasset", b"x");
    publish(&repo);
    repo.git(&["mv", "Content/Hero.uasset", "Content/tmp.uasset"]);
    repo.git(&["mv", "Content/tmp.uasset", "Content/HERO.uasset"]);
    let list = list(&repo.cli().await).await.unwrap();
    assert_eq!(names(&list), ["Content/Hero.uasset"]);
    assert!(!list.assets[0].is_new);
}

#[tokio::test]
async fn unreadable_rules_are_an_error_never_an_empty_list() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", RULES.as_bytes());
    repo.write("Content/Hero.uasset", b"x");
    publish(&repo);
    let git = repo.cli().await;
    let cancel = CancellationToken::new();

    repo.write(".git/info/attributes", b"*.uasset -lockable\n");
    let e = list(&git).await.unwrap_err();
    assert_eq!(e.kind(), GitErrorKind::AttributesOverridden);
    let e = lock_rules(&git, &cancel).await.unwrap_err();
    assert_eq!(e.kind(), GitErrorKind::AttributesOverridden);
    std::fs::remove_file(repo.work.path().join(".git/info/attributes")).unwrap();

    repo.git(&["remote", "set-head", "origin", "--delete"]);
    let e = list(&git).await.unwrap_err();
    assert_eq!(e.kind(), GitErrorKind::NoDefaultBranch);

    cancel.cancel();
    assert!(list_assets(&git, &cancel).await.is_err());
}

#[tokio::test]
async fn a_repository_that_protects_nothing_has_an_empty_list() {
    let repo = TestRepo::new();
    let git = repo.cli().await;
    assert!(list(&git).await.unwrap().assets.is_empty());
    let rules = lock_rules(&git, &CancellationToken::new()).await.unwrap();
    assert!(rules.patterns.is_empty() && rules.nested.is_empty());
}

#[tokio::test]
async fn rules_come_from_the_default_branch_and_name_nested_files() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", RULES.as_bytes());
    repo.write("Art/.gitattributes", b"*.psd lockable\n");
    repo.write("Art/a.psd", b"x");
    publish(&repo);
    repo.write(".gitattributes", b"");
    let git = repo.cli().await;
    let rules = lock_rules(&git, &CancellationToken::new()).await.unwrap();
    assert_eq!(rules.patterns, ["*.uasset", "*.umap"]);
    assert_eq!(rules.nested, ["Art/.gitattributes"]);
    assert_eq!(names(&list(&git).await.unwrap()), ["Art/a.psd"]);
}

/// Puts a file whose name git accepts and `RepoPath` does not on `main` of
/// the remote, without a working tree that could not hold it.
fn publish_odd_names(repo: &TestRepo) {
    let mut stream = b"commit refs/heads/odd\ncommitter T <t@example.invalid> 1700000000 +0000\n\
        data 1\nx\nfrom refs/heads/main^0\n"
        .to_vec();
    for name in [
        &b"\"Content/caf\\351.uasset\""[..],
        b"\"Art\\351/.gitattributes\"",
    ] {
        stream.extend_from_slice(b"M 100644 inline ");
        stream.extend_from_slice(name);
        stream.extend_from_slice(b"\ndata 1\nx\n");
    }
    stream.extend_from_slice(b"done\n");
    let mut import = std::process::Command::new("git")
        .args(["fast-import", "--quiet", "--done"])
        .current_dir(repo.work.path())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    import.stdin.take().unwrap().write_all(&stream).unwrap();
    assert!(import.wait().unwrap().success());
    repo.git(&["update-ref", "refs/remotes/origin/main", "refs/heads/odd"]);
}

#[tokio::test]
async fn a_name_that_cannot_be_used_is_reported_beside_the_good_files() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", RULES.as_bytes());
    repo.write("Content/Hero.uasset", b"x");
    publish(&repo);
    publish_odd_names(&repo);
    let git = repo.cli().await;
    let list = list(&git).await.unwrap();
    assert_eq!(names(&list), ["Content/Hero.uasset"]);
    let unlisted: Vec<_> = list
        .unlisted
        .iter()
        .map(|f| (f.name.as_str(), f.is_new))
        .collect();
    assert_eq!(
        unlisted,
        [
            (r"Art\xE9/.gitattributes", false),
            (r"Content/caf\xE9.uasset", false)
        ]
    );
    let rules = lock_rules(&git, &CancellationToken::new()).await.unwrap();
    assert_eq!(rules.nested, [r"Art\xE9/.gitattributes"]);

    // Every other problem is still an error.
    repo.write(".git/info/attributes", b"*.uasset -lockable\n");
    let e = list_assets(&git, &CancellationToken::new())
        .await
        .unwrap_err();
    assert_eq!(e.kind(), GitErrorKind::AttributesOverridden);
}

/// Blobs missing from a partial clone are neither downloaded nor guessed.
#[tokio::test]
async fn a_partial_clone_lists_unknown_sizes_without_downloading() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", RULES.as_bytes());
    repo.write("Content/Hero.uasset", b"x");
    publish(&repo);
    // Same effect as a blob-less clone: the object is not there.
    let oid = repo.git(&["rev-parse", "HEAD:Content/Hero.uasset"]);
    let (dir, file) = oid.trim().split_at(2);
    let object = repo.work.path().join(".git/objects").join(dir).join(file);
    let mut permissions = std::fs::metadata(&object).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&object, permissions).unwrap();
    std::fs::remove_file(&object).unwrap();

    let list = list(&repo.cli().await).await.unwrap();
    assert_eq!(names(&list), ["Content/Hero.uasset"]);
    assert_eq!(list.assets[0].size, None);
}

/// Builds `count` files with `git fast-import`: half level actors, some
/// sources, the rest blueprints, all assets as LFS pointers. Nothing is
/// checked out.
fn generated(count: usize) -> TestRepo {
    let repo = TestRepo::new();
    let mut stream = String::from(
        "commit refs/heads/generated\ncommitter T <t@example.invalid> 1700000000 +0000\ndata 1\nx\n",
    );
    let mut add = |path: &str, data: &str| {
        write!(
            stream,
            "M 100644 inline {path}\ndata {}\n{data}\n",
            data.len()
        )
        .unwrap();
    };
    add(".gitattributes", RULES);
    for i in 0..count {
        let data = format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{i:064x}\nsize {}\n",
            i + 1000
        );
        // Spreads like Unreal's hashed folder names.
        let hash = format!("{:016X}", (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        match i % 10 {
            0 | 2 | 4 | 6 | 8 => add(
                &format!(
                    "Content/__ExternalActors__/Maps/World{}/L_{}/{}/{}/{}.uasset",
                    i % 7,
                    i % 20,
                    &hash[..1],
                    &hash[1..3],
                    &hash[3..]
                ),
                &data,
            ),
            1 => add(&format!("Source/Mod{}/File{i}.cpp", i % 50), "int x;"),
            _ => add(&format!("Content/Set{}/BP_Asset{i}.uasset", i % 400), &data),
        }
    }
    stream.push_str("done\n");
    let mut import = std::process::Command::new("git")
        .args(["fast-import", "--quiet", "--done"])
        .current_dir(repo.work.path())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    import
        .stdin
        .take()
        .unwrap()
        .write_all(stream.as_bytes())
        .unwrap();
    assert!(import.wait().unwrap().success());
    repo.git(&[
        "update-ref",
        "refs/remotes/origin/main",
        "refs/heads/generated",
    ]);
    // The index of someone who has this branch checked out (files themselves
    // would only cost time: tracked ones are never read from disk).
    repo.git(&["read-tree", "refs/heads/generated"]);
    repo
}

/// Lists the generated repository and returns the git processes it took.
async fn list_counting(count: usize) -> (AssetList, usize) {
    let repo = generated(count);
    let trace = repo.home().join("trace.log");
    let git = repo.cli().await.with_env("GIT_TRACE", &trace);
    let list = list(&git).await.unwrap();
    let text = std::fs::read_to_string(&trace).unwrap();
    (list, text.matches("trace: built-in: git").count())
}

#[tokio::test]
async fn the_number_of_processes_does_not_grow_with_the_repository() {
    let (small, few) = list_counting(20).await;
    let (large, many) = list_counting(6_000).await;
    assert_eq!((small.assets.len(), large.assets.len()), (18, 5_400));
    assert!(few > 0);
    assert_eq!(few, many);
}

/// `cargo test --release -p barrage-lfs --test assets -- --ignored --nocapture`
/// (`BARRAGE_SCALE=500000` for another size).
#[tokio::test]
#[ignore = "measurement, not a check"]
async fn measure_a_large_repository() {
    let count = std::env::var("BARRAGE_SCALE")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(100_000);
    let repo = generated(count);
    let git = repo.cli().await;
    for round in 1..=3 {
        let started = Instant::now();
        let list = list(&git).await.unwrap();
        println!(
            "{count} files, {} assets, round {round}: {:.2?}",
            list.assets.len(),
            started.elapsed()
        );
        assert_eq!(list.assets.len(), count - count / 10);
        assert!(
            list.assets
                .iter()
                .all(|a| a.size >= Some(1000) && !a.is_new)
        );
    }
}
