mod support;

use barrage_git::Outgoing;
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn pointer(digit: char, size: u64) -> String {
    let oid = digit.to_string().repeat(64);
    format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize {size}\n")
}

#[tokio::test]
async fn a_push_is_measured_before_it_starts() {
    let repo = TestRepo::new();
    let git = repo.cli().await;
    let cancel = CancellationToken::new();
    let nothing = Outgoing {
        commits: 0,
        files: 0,
        bytes: 0,
        unmeasured: 0,
    };
    assert_eq!(git.outgoing("main", &cancel).await.unwrap(), nothing);

    // One asset in two versions, and text.
    repo.write("Content/A b.uasset", pointer('1', 5_000).as_bytes());
    repo.write("a.txt", b"four");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "two"]);
    repo.write("Content/A b.uasset", pointer('2', 7_000).as_bytes());
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "three"]);
    let expected = Outgoing {
        commits: 2,
        files: 2,
        bytes: 12_004,
        unmeasured: 0,
    };
    assert_eq!(git.outgoing("main", &cancel).await.unwrap(), expected);

    // A new branch sends only what no branch of the server has.
    repo.git(&["push", "origin", "main"]);
    repo.git(&["switch", "-c", "feature/new"]);
    assert_eq!(git.outgoing("feature/new", &cancel).await.unwrap(), nothing);
    repo.write("b.txt", b"b");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "four"]);
    let new = git.outgoing("feature/new", &cancel).await.unwrap();
    assert_eq!((new.commits, new.files, new.bytes), (1, 1, 1));
    // Not the checked-out branch, but the one that is asked for.
    assert_eq!(git.outgoing("main", &cancel).await.unwrap(), nothing);
}
