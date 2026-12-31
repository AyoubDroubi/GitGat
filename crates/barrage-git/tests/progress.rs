//! How far a transfer is, as git says it.

mod support;

use std::sync::{Arc, Mutex};

use barrage_git::{OnProgress, Progress, Step};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn listening() -> (OnProgress, Arc<Mutex<Vec<Progress>>>) {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let into = heard.clone();
    (
        OnProgress::new(move |p| into.lock().unwrap().push(p)),
        heard,
    )
}

fn whole(heard: &Mutex<Vec<Progress>>, step: Step) -> bool {
    let heard = heard.lock().unwrap();
    heard
        .iter()
        .any(|p| p.step == step && p.percent == Some(100) && p.bytes.is_some())
}

#[tokio::test]
async fn a_push_and_a_pull_say_how_far_they_are() {
    let cancel = CancellationToken::new();
    let repo = TestRepo::new();
    let (on_progress, heard) = listening();
    let cli = repo.cli().await.with_progress(on_progress);
    repo.write("a.txt", b"first\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "first"]);
    cli.push("main", false, &cancel).await.unwrap();
    assert!(whole(&heard, Step::Sending), "{heard:?}");

    repo.git(&["reset", "-q", "--hard", "HEAD~1"]);
    // git says nothing about a handful of objects that it unpacks one by one.
    repo.git(&["config", "fetch.unpackLimit", "1"]);
    // Not here any more, so that the server has to send it.
    repo.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    repo.git(&["update-ref", "-d", "ORIG_HEAD"]);
    repo.git(&["reflog", "expire", "--expire=now", "--all"]);
    repo.git(&["gc", "-q", "--prune=now"]);
    heard.lock().unwrap().clear();
    cli.pull(&cancel).await.unwrap();
    assert!(whole(&heard, Step::Receiving), "{heard:?}");
}

/// What git says about a failure is told without the lines about progress.
#[tokio::test]
async fn a_failure_is_told_without_the_progress() {
    let repo = TestRepo::new();
    let (on_progress, _) = listening();
    let cli = repo.cli().await.with_progress(on_progress);
    repo.git(&["remote", "set-url", "origin", "nowhere/at/all"]);
    let cancel = CancellationToken::new();
    let plain = repo.cli().await.fetch(&cancel).await.unwrap_err();
    let error = cli.fetch(&cancel).await.unwrap_err();
    assert_eq!(error.kind(), plain.kind());
    assert!(error.to_string().contains("nowhere"), "{error}");
}
