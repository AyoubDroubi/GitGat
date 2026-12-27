mod support;

use barrage_git::{Secret, Suspect};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn suspect(path: &str, secret: Secret, line: Option<usize>) -> Suspect {
    Suspect {
        path: path.to_owned(),
        secret,
        line,
    }
}

#[tokio::test]
async fn only_what_the_next_commit_adds_is_suspected() {
    let repo = TestRepo::new();
    let git = repo.cli().await;
    let cancel = CancellationToken::new();
    let address = |word: &str| format!("db = postgres://app:{word}@host/game\n");
    repo.write("settings.ini", address("Tr0ub4dor").as_bytes());
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "settings"]);

    // Not staged: not part of the commit.
    repo.write("web/.env", b"A=1\n");
    assert_eq!(git.staged_secrets(&cancel).await.unwrap(), []);

    // The old password moved down a line, and that is all.
    let old = format!("# database\n{}", address("Tr0ub4dor"));
    repo.write("settings.ini", old.as_bytes());
    repo.git(&["add", "-A"]);
    let env = suspect("web/.env", Secret::Name, None);
    assert_eq!(
        git.staged_secrets(&cancel).await.unwrap(),
        std::slice::from_ref(&env)
    );

    repo.write(
        "settings.ini",
        format!("{old}{}", address("n3wOne")).as_bytes(),
    );
    repo.git(&["add", "-A"]);
    assert_eq!(
        git.staged_secrets(&cancel).await.unwrap(),
        [suspect("settings.ini", Secret::Password, Some(3)), env]
    );
}
