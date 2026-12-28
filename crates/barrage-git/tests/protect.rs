//! Types of files that no rule protects.

mod support;

use barrage_git::{Unprotected, protection_rules};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn of(ending: &str, files: usize, bytes: u64, in_git: usize) -> Unprotected {
    Unprotected {
        ending: ending.to_owned(),
        files,
        bytes,
        in_git,
    }
}

#[tokio::test]
async fn types_without_a_rule_are_counted_until_the_rule_is_written() {
    let repo = TestRepo::new();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    assert_eq!(cli.unprotected(&cancel).await.unwrap(), []);

    repo.write(".gitignore", b"/Saved/\n");
    repo.write(".gitattributes", b"*.psd filter=lfs\n");
    repo.write("Content/مستوى/L [1].umap", b"12345");
    repo.write("Content/A.uasset", b"123");
    repo.git(&["add", "Content"]);
    repo.git(&["commit", "-qm", "assets"]);
    repo.write("Content/B.UASSET", b"1234567");
    repo.write("Content/Hero.psd", b"1");
    repo.write("Saved/C.uasset", b"1");
    repo.write("a.ini", b"1");
    assert_eq!(
        cli.unprotected(&cancel).await.unwrap(),
        [of(".uasset", 2, 10, 1), of(".umap", 1, 5, 1)]
    );

    let rules = protection_rules(&[".uasset".to_owned()]).unwrap();
    repo.write(".gitattributes", format!("{}\n", rules[0]).as_bytes());
    assert_eq!(
        cli.unprotected(&cancel).await.unwrap(),
        [of(".umap", 1, 5, 1), of(".psd", 1, 1, 0)]
    );
}
