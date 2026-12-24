//! `barrage-locks` against the real Barrage Keeper on a real database.

#[path = "../../keeper/tests/common/mod.rs"]
mod common;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barrage_core::path::RepoPath;
use barrage_keeper::api::{AppState, Info, router};
use barrage_keeper::events::{EventHub, LockEvent};
use barrage_keeper::limits::CallerLimits;
use barrage_keeper::serve::{Limits, serve};
use barrage_keeper::store::{Actor, LockStore};
use barrage_locks::{
    HeldLock, KeeperAddress, KeeperClient, LinkState, LiveLocks, LockError, Snapshot, Token,
    TokenSource,
};
use common::fakes::{FakeAccess, FakeVerifier, REPO, SARA, UNENROLLED};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::timeout;
use uuid::Uuid;

/// Keeper's stand-in for Entra takes a person's name as their token.
struct SignedIn(&'static str);

#[async_trait]
impl TokenSource for SignedIn {
    async fn token(&self, _refused: Option<&Token>) -> Result<Token, LockError> {
        Ok(Token::new(self.0.into()))
    }

    fn me(&self) -> Option<Uuid> {
        None
    }
}

/// Serves Keeper with `REPO` enrolled, and returns its port.
async fn keeper() -> u16 {
    keeper_and_state().await.0
}

async fn keeper_and_state() -> (u16, AppState) {
    let pool = common::pool().await;
    let state = AppState {
        store: LockStore::new(pool.clone(), "contoso".into()),
        verifier: Arc::new(FakeVerifier),
        access: Arc::new(FakeAccess),
        events: EventHub::new(),
        access_recheck: Duration::from_millis(100),
        limits: CallerLimits::default(),
        health: common::health(&pool),
        info: Info::new(Uuid::nil(), "api://keeper".into()),
    };
    state.store.enroll(REPO, "game").await.unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = router(state.clone());
    tokio::spawn(serve(
        listener,
        app,
        Limits::default(),
        std::future::pending(),
    ));
    (port, state)
}

fn client(port: u16, person: &'static str) -> KeeperClient {
    let address = KeeperAddress::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    KeeperClient::new(address, Arc::new(SignedIn(person))).unwrap()
}

fn paths(raw: &[&str]) -> Vec<RepoPath> {
    raw.iter()
        .map(|raw| RepoPath::parse(raw).unwrap())
        .collect()
}

fn held(locks: &[HeldLock]) -> Vec<&str> {
    let mut paths: Vec<_> = locks.iter().map(|lock| lock.path.as_str()).collect();
    paths.sort_unstable();
    paths
}

/// Passes each request on, waits for Keeper's answer, and hangs up without it.
async fn losing_answers(keeper: u16) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut near, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut far = TcpStream::connect(("127.0.0.1", keeper)).await.unwrap();
                let (mut from_near, mut from_far) = ([0; 16 * 1024], [0; 1024]);
                loop {
                    tokio::select! {
                        read = near.read(&mut from_near) => match read {
                            Ok(read) if read > 0 => far.write_all(&from_near[..read]).await.unwrap(),
                            _ => return,
                        },
                        _ = far.read(&mut from_far) => return,
                    }
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn sara_locks_and_omar_sees_who_has_it() {
    let port = keeper().await;
    let (sara, omar) = (client(port, "sara"), client(port, "omar"));
    let taken = sara
        .lock(REPO, &paths(&["Content/Hero.uasset"]), Some("new hair"))
        .await
        .unwrap();
    assert_eq!(taken[0].owner_oid, SARA);
    assert_eq!(taken[0].note.as_deref(), Some("new hair"));
    assert!(taken[0].created_at > 1_700_000_000);
    assert!(taken[0].confirmed_at >= taken[0].created_at);

    let both = paths(&["Content/Door.uasset", "content/hero.uasset"]);
    match omar.lock(REPO, &both, None).await {
        Err(LockError::LockedByOthers(locks)) => {
            assert_eq!(held(&locks), ["Content/Hero.uasset"]);
            assert_eq!(locks[0].owner_name, "Sara");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(omar.list(REPO).await.unwrap(), taken);
}

#[tokio::test]
async fn a_release_names_the_grant() {
    let port = keeper().await;
    let sara = client(port, "sara");
    let hero = paths(&["Content/Hero.uasset"]);
    let first = sara.lock(REPO, &hero, None).await.unwrap();
    let released = sara.unlock(REPO, &first).await.unwrap();
    assert_eq!(released, first);
    let second = sara.lock(REPO, &hero, None).await.unwrap();

    match sara.unlock(REPO, &first).await {
        Err(LockError::Changed(locks)) => assert_eq!(locks, second),
        other => panic!("{other:?}"),
    }
    assert_eq!(sara.list(REPO).await.unwrap(), second);
}

#[tokio::test]
async fn a_dropped_answer_is_unknown() {
    let port = keeper().await;
    let sara = client(port, "sara");
    let cut_off = client(losing_answers(port).await, "sara");

    let hero = paths(&["Content/Hero.uasset"]);
    let locked = cut_off.lock(REPO, &hero, None).await;
    assert!(
        matches!(locked, Err(LockError::OutcomeUnknown)),
        "{locked:?}"
    );
    // It did happen: only a list can tell.
    let locks = sara.list(REPO).await.unwrap();
    assert_eq!(held(&locks), ["Content/Hero.uasset"]);

    let listed = cut_off.list(REPO).await;
    assert!(matches!(listed, Err(LockError::Offline)), "{listed:?}");

    let unlocked = cut_off.unlock(REPO, &locks).await;
    assert!(
        matches!(unlocked, Err(LockError::OutcomeUnknown)),
        "{unlocked:?}"
    );
    assert!(sara.list(REPO).await.unwrap().is_empty());
}

#[tokio::test]
async fn only_an_administrator_releases_the_lock_of_another() {
    let port = keeper().await;
    let (sara, omar) = (client(port, "sara"), client(port, "omar"));
    let locks = sara
        .lock(REPO, &paths(&["Content/Hero.uasset"]), None)
        .await
        .unwrap();
    match omar.unlock(REPO, &locks).await {
        Err(LockError::NotOwner(owned)) => assert_eq!(owned, locks),
        other => panic!("{other:?}"),
    }
    let forced = omar.force_unlock(REPO, &locks, "left").await;
    assert!(matches!(forced, Err(LockError::AdminsOnly)), "{forced:?}");
    let admin = client(port, "admin");
    let released = admin.force_unlock(REPO, &locks, "on holiday").await;
    assert_eq!(released.unwrap(), locks);
    assert!(sara.list(REPO).await.unwrap().is_empty());
}

#[tokio::test]
async fn who_may_not_or_cannot_be_checked_is_told_apart() {
    let port = keeper().await;
    let stranger = client(port, "stranger").list(REPO).await;
    assert!(matches!(stranger, Err(LockError::NoAccess)), "{stranger:?}");
    let unenrolled = client(port, "sara").list(UNENROLLED).await;
    assert!(
        matches!(unenrolled, Err(LockError::NoAccess)),
        "{unenrolled:?}"
    );
    let nobody = client(port, "nobody").list(REPO).await;
    assert!(matches!(nobody, Err(LockError::SignInNeeded)), "{nobody:?}");
    let outage = client(port, "outage").list(REPO).await;
    assert!(matches!(outage, Err(LockError::Offline)), "{outage:?}");
}

#[tokio::test]
async fn info_is_what_keeper_says() {
    let info = client(keeper().await, "sara").info().await.unwrap();
    assert_eq!(info.tenant_id, Uuid::nil());
    assert_eq!(info.audience, "api://keeper");
    assert_eq!(info.scope, "locks.readwrite");
}

/// A way to Keeper that can be cut. Cutting it ends what is open.
async fn cuttable(keeper: u16) -> (u16, watch::Sender<bool>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (cut, is_cut) = watch::channel(false);
    tokio::spawn(async move {
        loop {
            let (mut near, _) = listener.accept().await.unwrap();
            let mut is_cut = is_cut.clone();
            tokio::spawn(async move {
                let mut far = TcpStream::connect(("127.0.0.1", keeper)).await.unwrap();
                tokio::select! {
                    _ = is_cut.wait_for(|cut| *cut) => {}
                    _ = tokio::io::copy_bidirectional(&mut near, &mut far) => {}
                }
            });
        }
    });
    (port, cut)
}

async fn until(live: &LiveLocks, limit: u64, wanted: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let mut changed = live.changed();
    let limit = Duration::from_secs(limit);
    match timeout(limit, changed.wait_for(|snapshot| wanted(snapshot))).await {
        Ok(snapshot) => snapshot.unwrap().clone(),
        Err(_) => panic!("still {:?}", live.snapshot()),
    }
}

#[tokio::test]
async fn omar_sees_the_lock_and_its_release_at_once() {
    let port = keeper().await;
    let sara = client(port, "sara");
    let live = LiveLocks::start(client(port, "omar"), REPO, None);
    until(&live, 30, |snapshot| snapshot.state == LinkState::Connected).await;

    let hero = paths(&["Content/Hero.uasset"]);
    let locks = sara.lock(REPO, &hero, None).await.unwrap();
    let seen = until(&live, 2, |snapshot| !snapshot.locks.is_empty()).await;
    assert_eq!(*seen.locks, *locks);
    sara.unlock(REPO, &locks).await.unwrap();
    until(&live, 2, |snapshot| snapshot.locks.is_empty()).await;
}

#[tokio::test]
async fn the_release_of_an_unknown_grant_asks_for_the_list() {
    let (port, state) = keeper_and_state().await;
    let live = LiveLocks::start(client(port, "omar"), REPO, None);
    until(&live, 30, |snapshot| snapshot.state == LinkState::Connected).await;

    // Taken without an event, as when one is missed.
    let sara = Actor {
        oid: SARA,
        name: "Sara".into(),
    };
    let hero = paths(&["Content/Hero.uasset"]);
    let mut taken = state.store.lock(REPO, &sara, &hero, None).await.unwrap();
    let mut other = taken.new.remove(0);
    other.id = Uuid::from_u128(99);
    state.events.publish(LockEvent::Unlocked {
        repo: REPO,
        locks: vec![other],
    });
    let seen = until(&live, 10, |snapshot| !snapshot.locks.is_empty()).await;
    assert_eq!(held(&seen.locks), ["Content/Hero.uasset"]);
}

#[tokio::test]
async fn after_an_outage_the_list_is_right_again() {
    let port = keeper().await;
    let sara = client(port, "sara");
    let first = sara.lock(REPO, &paths(&["a"]), None).await.unwrap();
    let (way, cut) = cuttable(port).await;
    let live = LiveLocks::start(client(way, "omar"), REPO, None);
    until(&live, 30, |snapshot| snapshot.state == LinkState::Connected).await;

    cut.send_replace(true);
    let offline = until(&live, 30, |snapshot| {
        matches!(snapshot.state, LinkState::Offline { .. })
    })
    .await;
    assert_eq!(*offline.locks, *first);
    sara.lock(REPO, &paths(&["b"]), None).await.unwrap();
    cut.send_replace(false);
    let back = until(&live, 60, |snapshot| snapshot.state == LinkState::Connected).await;
    assert_eq!(held(&back.locks), ["a", "b"]);
}
