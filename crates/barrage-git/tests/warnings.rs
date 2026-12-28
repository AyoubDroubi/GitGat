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

#[tokio::test]
async fn rules_that_protect_less_are_named_with_the_types() {
    let repo = TestRepo::new();
    let git = repo.cli().await;
    let cancel = CancellationToken::new();
    let lfs = "filter=lfs diff=lfs merge=lfs -text";
    let rules = |lines: &[&str]| lines.join("\n") + "\n";
    let before = [
        format!("*.uasset {lfs} lockable"),
        format!("*.umap {lfs} lockable"),
        "*.txt text".to_owned(),
    ];
    let before: Vec<&str> = before.iter().map(String::as_str).collect();
    repo.git(&["lfs", "install", "--local"]);
    repo.write(".gitattributes", rules(&before).as_bytes());
    for file in [
        "Content/A.uasset",
        "Content/B.UASSET",
        "Content/L.umap",
        "a.txt",
    ] {
        repo.write(file, b"content");
    }
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-qm", "start"]);

    // Other rules, the same protection.
    let more = [before.as_slice(), &["*.png binary"]].concat();
    repo.write(".gitattributes", rules(&more).as_bytes());
    repo.git(&["add", ".gitattributes"]);
    assert_eq!(git.staged_warnings(&cancel).await.unwrap(), []);

    // No line for levels, and assets that nobody can lock any more.
    let less = format!("*.uasset {lfs}");
    repo.write(".gitattributes", rules(&[&less]).as_bytes());
    assert_eq!(git.staged_warnings(&cancel).await.unwrap(), []);
    repo.git(&["add", ".gitattributes"]);
    let found = git.staged_warnings(&cancel).await.unwrap();
    let Some(Warning::Unprotected { path, types, files }) = found.first() else {
        panic!("{found:?}");
    };
    assert_eq!(path, ".gitattributes");
    assert_eq!(types, &[".uasset", ".umap"]);
    assert_eq!(*files, 3);
}
