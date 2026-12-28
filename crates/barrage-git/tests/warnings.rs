mod support;

use barrage_git::Warning;
use support::TestRepo;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn what_the_next_commit_would_regret_is_named() {
    let repo = TestRepo::new();
    repo.git(&["config", "core.autocrlf", "false"]);
    let git = repo.cli().await;
    let cancel = CancellationToken::new();
    let signs = b"<<<<<<< HEAD\na\n=======\nb\n>>>>>>> main\n";
    repo.write("Hero.uproject", b"{}");
    repo.write("a.ini", b"one\ntwo\n");
    repo.write("b.ini", b"one\ntwo\n");
    repo.write("how-to.md", signs);
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-qm", "start"]);
    assert_eq!(git.staged_warnings(&cancel).await.unwrap(), []);

    repo.write("a.ini", b"one\r\ntwo\r\n");
    repo.write("b.ini", signs);
    // The signs were there on purpose before.
    repo.write("how-to.md", &[signs.as_slice(), b"more\n"].concat());
    repo.write("Saved/Logs/a.log", b"a");
    repo.write("Saved/b.sav", b"b");
    repo.write("Hero.psd", &vec![7; 50 * 1024 * 1024 + 1]);
    assert_eq!(git.staged_warnings(&cancel).await.unwrap(), []);
    repo.git(&["add", "-A"]);
    let path = |p: &str| p.to_owned();
    assert_eq!(
        git.staged_warnings(&cancel).await.unwrap(),
        [
            Warning::UnrealFolder {
                path: path("Saved/"),
                files: 2
            },
            Warning::Large {
                path: path("Hero.psd"),
                bytes: 50 * 1024 * 1024 + 1
            },
            Warning::LineEndings {
                path: path("a.ini")
            },
            Warning::ConflictSigns {
                path: path("b.ini"),
                line: 1
            },
        ]
    );
}
