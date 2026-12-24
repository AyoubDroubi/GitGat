mod common;

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process;
use std::sync::Arc;
use std::time::{Duration, Instant};

use barrage_core::path::RepoPath;
use barrage_keeper::store::{Actor, LockRow, LockStore, StoreError, request_pool_options};
use sqlx::{PgPool, Postgres, Transaction};
use tokio::sync::Barrier;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use uuid::Uuid;

const ORG: &str = "contoso";
const REPO: Uuid = Uuid::from_u128(1);
/// Only reached when something is broken.
const PATIENCE: Duration = Duration::from_secs(30);

/// A store on a fresh database with `REPO` enrolled.
async fn enrolled() -> (LockStore, PgPool) {
    let pool = common::pool().await;
    let store = LockStore::new(pool.clone(), ORG.into());
    store.enroll(REPO, "game").await.unwrap();
    (store, pool)
}

fn sara() -> Actor {
    Actor {
        oid: Uuid::from_u128(0x5a),
        name: "Sara".into(),
    }
}

fn omar() -> Actor {
    Actor {
        oid: Uuid::from_u128(0x0a),
        name: "Omar".into(),
    }
}

fn paths<S: AsRef<str>>(raw: &[S]) -> Vec<RepoPath> {
    raw.iter()
        .map(|path| RepoPath::parse(path.as_ref()).unwrap())
        .collect()
}

/// `rows` as a release names them.
fn named(rows: &[LockRow]) -> HashMap<RepoPath, Uuid> {
    rows.iter()
        .map(|row| (RepoPath::parse(&row.path).unwrap(), row.id))
        .collect()
}

/// `raw` with ids that no lock has.
fn unknown<S: AsRef<str>>(raw: &[S]) -> HashMap<RepoPath, Uuid> {
    paths(raw)
        .into_iter()
        .map(|path| (path, Uuid::nil()))
        .collect()
}

fn changed<T: std::fmt::Debug>(result: Result<T, StoreError>) -> Vec<LockRow> {
    match result {
        Err(StoreError::Changed(rows)) => rows,
        other => panic!("expected Changed, got {other:?}"),
    }
}

/// The outcome of a spawned call. Longer than any deadlock or statement limit.
async fn finished<T>(call: JoinHandle<T>) -> T {
    timeout(PATIENCE, call)
        .await
        .expect("still running")
        .unwrap()
}

/// Returns once `waiters` statements are waiting for a lock.
async fn until_waiting(pool: &PgPool, waiters: i64) {
    let waiting = "select count(*) from pg_stat_activity \
                   where datname = current_database() and wait_event_type = 'Lock'";
    timeout(PATIENCE, async {
        while count(pool, waiting).await < waiters {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("too few statements are waiting");
}

/// Holds the row of `path` until the transaction ends.
async fn hold_row(pool: &PgPool, path: &str) -> Transaction<'static, Postgres> {
    let mut hold = pool.begin().await.unwrap();
    let held = sqlx::query("select 1 from locks where path = $1 for update")
        .bind(path)
        .fetch_all(&mut *hold)
        .await
        .unwrap();
    assert_eq!(held.len(), 1, "{path} is not locked");
    hold
}

/// Every stored row, in byte order.
async fn rows(store: &LockStore) -> Vec<LockRow> {
    store.list(REPO, None, None).await.unwrap()
}

/// Every stored lock, as `(path, owner_name)`.
async fn stored(pool: &PgPool) -> Vec<(String, String)> {
    sqlx::query_as("select path, owner_name from locks order by path")
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

fn conflicts<T: std::fmt::Debug>(result: Result<T, StoreError>) -> Vec<LockRow> {
    match result {
        Err(StoreError::Conflict(rows)) => rows,
        other => panic!("expected a conflict, got {other:?}"),
    }
}

#[tokio::test]
async fn migrations_create_the_schema() {
    let pool = common::pool().await;
    let tables: Vec<String> = sqlx::query_scalar(
        "select table_name::text from information_schema.tables \
         where table_schema = 'public' and table_name in ('repositories','locks','audit_events') \
         order by 1",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(tables, ["audit_events", "locks", "repositories"]);
}

#[tokio::test]
async fn every_pool_gets_its_own_database() {
    let first = common::pool().await;
    let second = common::pool().await;
    sqlx::query(
        "insert into repositories (id, organization_id, name) \
         values (gen_random_uuid(), 'org', 'game')",
    )
    .execute(&first)
    .await
    .unwrap();
    let seen: i64 = sqlx::query_scalar("select count(*) from repositories")
        .fetch_one(&second)
        .await
        .unwrap();
    assert_eq!(seen, 0);
}

#[test]
fn database_errors_are_shown_without_the_password() {
    let shown = common::scrubbed("bad url postgres://postgres:s3cretpw@host/db", "s3cretpw");
    assert_eq!(shown, "bad url postgres://postgres:[redacted]@host/db");
}

#[test]
fn run_directory_is_kept_while_the_server_is_not_confirmed_stopped() {
    let run_dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("keep-unconfirmed-{}", process::id()));
    fs::create_dir_all(run_dir.join("data")).unwrap();
    // No `pg_ctl` here, so neither `stop` nor `status` can confirm anything.
    common::clean_up(&run_dir.join("no-pg_ctl"), &run_dir, true, 1);
    assert!(run_dir.exists());
    // A server that was never started needs no confirmation.
    common::clean_up(&run_dir.join("no-pg_ctl"), &run_dir, false, 1);
    assert!(!run_dir.exists());
}

#[tokio::test]
async fn lock_returns_rows_in_display_case() {
    let (store, _pool) = enrolled().await;
    let rows = store
        .lock(REPO, &sara(), &paths(&["Content/Hero.uasset"]), Some("rig"))
        .await
        .unwrap()
        .locks;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, "Content/Hero.uasset");
    assert_eq!(rows[0].owner_oid, sara().oid);
    assert_eq!(rows[0].owner_name, "Sara");
    assert_eq!(rows[0].note.as_deref(), Some("rig"));
}

#[tokio::test]
async fn lock_unknown_repository_fails() {
    let (store, pool) = enrolled().await;
    let result = store
        .lock(Uuid::from_u128(2), &sara(), &paths(&["a"]), None)
        .await;
    assert!(matches!(result, Err(StoreError::UnknownRepository)));
    assert!(stored(&pool).await.is_empty());
}

#[tokio::test]
async fn another_organization_cannot_lock_or_take_over_the_repository() {
    let (_store, pool) = enrolled().await;
    let other = LockStore::new(pool.clone(), "fabrikam".into());
    let locked = other.lock(REPO, &sara(), &paths(&["a"]), None).await;
    assert!(matches!(locked, Err(StoreError::UnknownRepository)));
    let taken = other.enroll(REPO, "stolen").await;
    assert!(matches!(taken, Err(StoreError::UnknownRepository)));
    let row: (String, String) = sqlx::query_as("select organization_id, name from repositories")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row, (ORG.to_string(), "game".to_string()));
}

#[tokio::test]
async fn enroll_is_idempotent_and_follows_a_rename() {
    let (store, pool) = enrolled().await;
    store.enroll(REPO, "game").await.unwrap();
    store.enroll(REPO, "game-renamed").await.unwrap();
    let names: Vec<String> = sqlx::query_scalar("select name from repositories")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(names, ["game-renamed"]);
}

#[tokio::test]
async fn batch_is_all_or_nothing() {
    let (store, pool) = enrolled().await;
    store
        .lock(REPO, &omar(), &paths(&["b"]), None)
        .await
        .unwrap();
    let batch = paths(&["a", "b", "c"]);
    let rows = conflicts(store.lock(REPO, &sara(), &batch, None).await);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, "b");
    assert_eq!(rows[0].owner_oid, omar().oid);
    assert_eq!(stored(&pool).await, [("b".to_string(), "Omar".to_string())]);
    assert_eq!(count(&pool, "select count(*) from audit_events").await, 1);
}

#[tokio::test]
async fn conflict_ignores_case() {
    let (store, _pool) = enrolled().await;
    let held = paths(&["Content/Hero.uasset"]);
    store.lock(REPO, &omar(), &held, None).await.unwrap();
    let wanted = paths(&["content/hero.UASSET"]);
    let rows = conflicts(store.lock(REPO, &sara(), &wanted, None).await);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, "Content/Hero.uasset");
}

#[tokio::test]
async fn duplicate_spellings_in_one_batch_are_one_lock() {
    let (store, pool) = enrolled().await;
    let batch = paths(&["Hero.uasset", "hero.uasset"]);
    let rows = store.lock(REPO, &sara(), &batch, None).await.unwrap().locks;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, "Hero.uasset");
    assert_eq!(
        stored(&pool).await,
        [("Hero.uasset".to_string(), "Sara".to_string())]
    );
}

#[tokio::test]
async fn relocking_my_own_file_confirms_it_and_keeps_the_original() {
    let (store, pool) = enrolled().await;
    let first = store
        .lock(REPO, &sara(), &paths(&["Hero.uasset"]), Some("first"))
        .await
        .unwrap();
    let renamed = Actor {
        name: "Sara K".into(),
        ..sara()
    };
    let second = store
        .lock(REPO, &renamed, &paths(&["hero.uasset"]), Some("second"))
        .await
        .unwrap();
    let (old, again) = (&first.locks[0], &second.locks[0]);
    assert_ne!(again.id, old.id);
    assert_eq!(old.confirmed_at, old.created_at);
    assert!(again.confirmed_at > old.confirmed_at);
    // The rest is as it was the first time.
    let expected = LockRow {
        id: again.id,
        confirmed_at: again.confirmed_at,
        ..old.clone()
    };
    assert_eq!(*again, expected);
    assert_eq!(rows(&store).await, second.locks);
    assert_eq!(first.new, first.locks);
    assert_eq!(second.new, []);
    let audited = "select count(*) from audit_events where kind = 'lock'";
    assert_eq!(count(&pool, audited).await, 1);
}

/// Sara and Omar lock their batches at the same moment on an empty table: one
/// gets all of it, the other gets every shared path as a conflict.
async fn race(store: &LockStore, pool: &PgPool, sara_wants: &[String], omar_wants: &[String]) {
    sqlx::query("delete from locks")
        .execute(pool)
        .await
        .unwrap();
    let start = Arc::new(Barrier::new(2));
    let spawn = |actor: Actor, batch: Vec<RepoPath>| {
        let (store, start) = (store.clone(), start.clone());
        tokio::spawn(async move {
            start.wait().await;
            store.lock(REPO, &actor, &batch, None).await
        })
    };
    let first = spawn(sara(), paths(sara_wants));
    let second = spawn(omar(), paths(omar_wants));
    let (first, second) = (finished(first).await, finished(second).await);

    let (winner, mut won, lost) = match (first, second) {
        (Ok(taken), lost @ Err(_)) => (sara(), taken.locks, conflicts(lost)),
        (lost @ Err(_), Ok(taken)) => (omar(), taken.locks, conflicts(lost)),
        other => panic!("expected exactly one winner, got {other:?}"),
    };
    won.sort_by(|a, b| a.path.cmp(&b.path));
    let mut shared: Vec<&String> = sara_wants
        .iter()
        .filter(|path| omar_wants.contains(path))
        .collect();
    let taken: Vec<&String> = lost.iter().map(|row| &row.path).collect();
    shared.sort();
    assert_eq!(taken, shared, "{sara_wants:?}");
    assert!(lost.iter().all(|row| row.owner_oid == winner.oid));
    let held: Vec<(String, String)> = won
        .iter()
        .map(|row| (row.path.clone(), winner.name.clone()))
        .collect();
    assert_eq!(stored(pool).await, held);
    assert_eq!(held.len(), 40);
}

#[tokio::test(flavor = "multi_thread")]
async fn opposite_order_batches_do_not_deadlock() {
    let (store, pool) = enrolled().await;
    for round in 0..50 {
        let files = |range: std::ops::Range<u32>| -> Vec<String> {
            range.map(|i| format!("r{round}/f{i:02}")).collect()
        };
        let mut backward = files(0..40);
        backward.reverse();
        race(&store, &pool, &files(0..40), &backward).await;
        // Only half of each batch is shared.
        let mut overlapping = files(20..60);
        overlapping.reverse();
        race(&store, &pool, &files(0..40), &overlapping).await;
    }
}

/// Must not happen, but if it does nothing may be reported as locked.
#[tokio::test]
async fn a_lock_that_was_not_written_fails_the_batch() {
    let (store, pool) = enrolled().await;
    sqlx::raw_sql(
        "create function swallow() returns trigger language plpgsql as \
         $$ begin if new.path = 'b' then return null; end if; return new; end $$; \
         create trigger swallow before insert on locks \
         for each row execute function swallow();",
    )
    .execute(&pool)
    .await
    .unwrap();
    let batch = paths(&["a", "b"]);
    let result = store.lock(REPO, &sara(), &batch, None).await;
    assert!(matches!(result, Err(StoreError::Unavailable(_))));
    assert!(stored(&pool).await.is_empty());
}

#[tokio::test]
async fn database_failure_is_unavailable_with_a_fixed_message() {
    let (store, pool) = enrolled().await;
    pool.close().await;
    let error = store
        .lock(REPO, &sara(), &paths(&["a"]), None)
        .await
        .unwrap_err();
    assert!(matches!(error, StoreError::Unavailable(_)));
    assert_eq!(error.to_string(), "the lock database is unavailable");
}

fn admin() -> Actor {
    Actor {
        oid: Uuid::from_u128(0xad),
        name: "Admin".into(),
    }
}

/// Takes `raw` for `actor`.
async fn hold<S: AsRef<str>>(store: &LockStore, actor: &Actor, raw: &[S]) -> Vec<LockRow> {
    let taken = store.lock(REPO, actor, &paths(raw), None).await.unwrap();
    taken.locks
}

fn names(rows: &[LockRow]) -> Vec<&str> {
    rows.iter().map(|row| row.path.as_str()).collect()
}

const AUDITED_RELEASES: &str = "select count(*) from audit_events where kind <> 'lock'";

#[tokio::test]
async fn lock_audits_only_the_new_files_of_a_mixed_batch() {
    let (store, pool) = enrolled().await;
    hold(&store, &sara(), &["b"]).await;
    let wanted = paths(&["c", "B", "a"]);
    let taken = store.lock(REPO, &sara(), &wanted, None).await.unwrap();
    assert_eq!(names(&taken.locks), ["a", "b", "c"]);
    assert_eq!(names(&taken.new), ["a", "c"]);
    let audited: Vec<String> = sqlx::query_scalar("select path from audit_events order by id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(audited, ["b", "a", "c"]);
}

#[tokio::test]
async fn a_batch_of_five_thousand_paths_locks_and_unlocks() {
    let (store, pool) = enrolled().await;
    let batch: Vec<String> = (0..5000).map(|i| format!("Content/f{i:04}")).collect();
    let first = hold(&store, &sara(), &batch).await;
    assert_eq!(first.len(), 5000);
    // Again, so that every row is updated.
    let held = hold(&store, &sara(), &batch).await;
    let audited = "select count(*) from audit_events where kind = 'lock'";
    assert_eq!(count(&pool, audited).await, 5000);
    let refused = store.unlock(REPO, &sara(), &named(&first)).await;
    assert_eq!(changed(refused).len(), 5000);
    let removed = store.unlock(REPO, &sara(), &named(&held)).await.unwrap();
    assert_eq!(removed.len(), 5000);
    assert!(stored(&pool).await.is_empty());
    assert_eq!(count(&pool, AUDITED_RELEASES).await, 5000);
}

#[tokio::test]
async fn list_filters_by_prefix_and_owner() {
    let (store, _pool) = enrolled().await;
    hold(
        &store,
        &omar(),
        &["Content/MapsOld/B.umap", "Content/Maps/Z.umap"],
    )
    .await;
    hold(&store, &sara(), &["Content/Maps/A.umap"]).await;
    let list = async |prefix: Option<&str>, owner: Option<Uuid>| {
        let rows = store.list(REPO, prefix, owner).await.unwrap();
        rows.into_iter().map(|row| row.path).collect::<Vec<_>>()
    };
    let all = [
        "Content/Maps/A.umap",
        "Content/Maps/Z.umap",
        "Content/MapsOld/B.umap",
    ];
    assert_eq!(list(None, None).await, all);
    assert_eq!(list(Some("content/maps"), None).await, all[..2]);
    // A trailing slash means the same folder.
    assert_eq!(list(Some("CONTENT/Maps/"), None).await, all[..2]);
    // An empty prefix is no filter.
    assert_eq!(list(Some(""), None).await, all);
    assert_eq!(list(Some("/"), None).await, all);
    // A whole path matches itself.
    assert_eq!(list(Some("content/maps/z.umap"), None).await, all[1..2]);
    assert_eq!(list(None, Some(sara().oid)).await, all[..1]);
    assert_eq!(
        list(Some("content/maps"), Some(omar().oid)).await,
        all[1..2]
    );
}

#[tokio::test]
async fn list_prefix_treats_percent_and_underscore_literally() {
    let (store, _pool) = enrolled().await;
    hold(
        &store,
        &sara(),
        &["Content/AxB/f.uasset", "Content/A_B/f.uasset"],
    )
    .await;
    let under = store.list(REPO, Some("Content/A_B"), None).await.unwrap();
    assert_eq!(names(&under), ["Content/A_B/f.uasset"]);
    let percent = store.list(REPO, Some("Content/%"), None).await.unwrap();
    assert!(percent.is_empty());
}

#[tokio::test]
async fn unlock_removes_mine() {
    let (store, pool) = enrolled().await;
    let held = hold(&store, &sara(), &["Content/Hero.uasset"]).await;
    let spelled = HashMap::from([(paths(&["content/hero.UASSET"]).remove(0), held[0].id)]);
    let removed = store.unlock(REPO, &sara(), &spelled).await.unwrap();
    assert_eq!(removed, held);
    let audit: (String, String, Uuid, Option<Uuid>, Option<String>) = sqlx::query_as(
        "select kind, path, actor_oid, previous_owner_oid, reason from audit_events \
         where kind <> 'lock'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        audit,
        (
            "unlock".into(),
            "Content/Hero.uasset".into(),
            sara().oid,
            None,
            None
        )
    );
    hold(&store, &omar(), &["Content/Hero.uasset"]).await;
}

#[tokio::test]
async fn unlock_is_all_or_nothing() {
    let (store, pool) = enrolled().await;
    let mut wanted = named(&hold(&store, &sara(), &["mine"]).await);
    let theirs = hold(&store, &omar(), &["omars-b", "omars-a"]).await;
    wanted.extend(named(&theirs));
    match store.unlock(REPO, &sara(), &wanted).await {
        Err(StoreError::NotOwner(rows)) => assert_eq!(rows, theirs),
        other => panic!("expected NotOwner, got {other:?}"),
    }
    assert_eq!(stored(&pool).await.len(), 3);
    assert_eq!(count(&pool, AUDITED_RELEASES).await, 0);
}

#[tokio::test]
async fn unlock_absent_is_ok_and_empty() {
    let (store, pool) = enrolled().await;
    let absent = unknown(&["nothing"]);
    assert_eq!(store.unlock(REPO, &sara(), &absent).await.unwrap(), []);
    let forced = store.force_unlock(REPO, &admin(), &absent, "gone").await;
    assert_eq!(forced.unwrap(), []);
    assert_eq!(count(&pool, AUDITED_RELEASES).await, 0);
}

#[tokio::test]
async fn force_unlock_records_previous_owner_and_reason() {
    let (store, pool) = enrolled().await;
    let held = hold(&store, &omar(), &["Hero.uasset"]).await;
    let removed = store
        .force_unlock(REPO, &admin(), &named(&held), "on leave")
        .await
        .unwrap();
    assert_eq!(removed, held);
    assert!(stored(&pool).await.is_empty());
    let audit: (String, String, Uuid, String, Uuid, String, String) = sqlx::query_as(
        "select kind, path, actor_oid, actor_name, previous_owner_oid, \
         previous_owner_name, reason from audit_events where kind <> 'lock'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        audit,
        (
            "force_unlock".into(),
            "Hero.uasset".into(),
            admin().oid,
            "Admin".into(),
            omar().oid,
            "Omar".into(),
            "on leave".into()
        )
    );
}

#[tokio::test]
async fn reading_and_releasing_need_a_repository_of_this_organization() {
    let (store, pool) = enrolled().await;
    let wanted = named(&hold(&store, &sara(), &["a"]).await);
    let other = LockStore::new(pool.clone(), "fabrikam".into());
    for (store, repo) in [(&other, REPO), (&store, Uuid::from_u128(2))] {
        let results = [
            store.list(repo, None, None).await,
            store.unlock(repo, &sara(), &wanted).await,
            store.force_unlock(repo, &admin(), &wanted, "why").await,
        ];
        for result in results {
            assert!(
                matches!(result, Err(StoreError::UnknownRepository)),
                "{result:?}"
            );
        }
    }
    assert_eq!(stored(&pool).await.len(), 1);
}

#[tokio::test]
async fn transactions_are_read_committed_whatever_the_server_default() {
    let (_store, pool) = enrolled().await;
    sqlx::raw_sql(
        "create function require_read_committed() returns trigger language plpgsql as \
         $$ begin if current_setting('transaction_isolation') <> 'read committed' then \
         raise exception 'wrong isolation'; end if; \
         return coalesce(new, old); end $$; \
         create trigger isolation before insert or update or delete on locks \
         for each row execute function require_read_committed();",
    )
    .execute(&pool)
    .await
    .unwrap();
    let strict = (*pool.connect_options())
        .clone()
        .options([("default_transaction_isolation", "serializable")]);
    let store = LockStore::new(PgPool::connect_with(strict).await.unwrap(), ORG.into());

    hold(&store, &sara(), &["a", "b"]).await;
    let held = hold(&store, &sara(), &["a", "b"]).await;
    let (a, b) = (named(&held[..1]), named(&held[1..]));
    store.unlock(REPO, &sara(), &a).await.unwrap();
    store.force_unlock(REPO, &admin(), &b, "why").await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn unlock_does_not_release_a_newer_lock() {
    let (store, pool) = enrolled().await;
    for round in 0..50 {
        let file = [format!("f{round}")];
        let saras = named(&hold(&store, &sara(), &file).await);
        let start = Arc::new(Barrier::new(2));
        let release = {
            let (store, start, saras) = (store.clone(), start.clone(), saras.clone());
            tokio::spawn(async move {
                start.wait().await;
                store.unlock(REPO, &sara(), &saras).await
            })
        };
        let takeover = {
            let (store, start, file) = (store.clone(), start.clone(), paths(&file));
            tokio::spawn(async move {
                start.wait().await;
                store
                    .force_unlock(REPO, &admin(), &saras, "handover")
                    .await?;
                store.lock(REPO, &omar(), &file, None).await
            })
        };
        // If Sara is late she finds Omar's lock and is told so.
        match finished(release).await {
            Ok(rows) => assert!(rows.iter().all(|row| row.owner_oid == sara().oid)),
            Err(StoreError::NotOwner(rows)) => assert_eq!(rows[0].owner_oid, omar().oid),
            Err(other) => panic!("round {round}: {other:?}"),
        }
        finished(takeover).await.unwrap();
        let owner: Option<String> =
            sqlx::query_scalar("select owner_name from locks where path = $1")
                .bind(&file[0])
                .fetch_optional(&pool)
                .await
                .unwrap();
        assert_eq!(owner.as_deref(), Some("Omar"), "round {round}");
    }
}

/// The same handover, held at the worst moment: Sara's call starts while the
/// takeover is written but not yet committed.
#[tokio::test(flavor = "multi_thread")]
async fn unlock_waiting_on_a_takeover_spares_the_new_owner() {
    let (store, pool) = enrolled().await;
    let saras = named(&hold(&store, &sara(), &["a"]).await);
    let mut takeover = pool.begin().await.unwrap();
    sqlx::raw_sql(
        "delete from locks; \
         insert into locks \
         (id, organization_id, repository_id, path, path_key, owner_oid, owner_name) \
         select gen_random_uuid(), organization_id, id, 'a', 'a', gen_random_uuid(), 'Omar' \
         from repositories",
    )
    .execute(&mut *takeover)
    .await
    .unwrap();
    let release = tokio::spawn(async move { store.unlock(REPO, &sara(), &saras).await });
    until_waiting(&pool, 1).await;
    takeover.commit().await.unwrap();
    assert_eq!(finished(release).await.unwrap(), []);
    assert_eq!(stored(&pool).await, [("a".to_string(), "Omar".to_string())]);
}

/// A migrated database that sorts text by language, whatever the machine does,
/// with `REPO` enrolled.
async fn enrolled_by_language() -> (LockStore, PgPool) {
    let first = common::pool().await;
    sqlx::raw_sql(
        "create database by_language template template0 encoding 'UTF8' \
         locale 'C' locale_provider icu icu_locale 'und'",
    )
    .execute(&first)
    .await
    .unwrap();
    let options = (*first.connect_options()).clone().database("by_language");
    let pool = PgPool::connect_with(options).await.unwrap();
    barrage_keeper::MIGRATOR.run(&pool).await.unwrap();
    let store = LockStore::new(pool.clone(), ORG.into());
    store.enroll(REPO, "game").await.unwrap();
    (store, pool)
}

#[tokio::test]
async fn rows_and_audit_are_in_byte_order_whatever_the_database_collation() {
    let (store, pool) = enrolled_by_language().await;
    let rows = hold(&store, &sara(), &["é", "z"]).await;
    assert_eq!(names(&rows), ["z", "é"]);
    let listed = store.list(REPO, None, None).await.unwrap();
    assert_eq!(names(&listed), ["z", "é"]);
    for (table, by_key) in [
        ("locks", "select path from locks order by path_key"),
        (
            "audit_events",
            "select path from audit_events order by path_key",
        ),
    ] {
        let sorted: Vec<String> = sqlx::query_scalar(by_key).fetch_all(&pool).await.unwrap();
        assert_eq!(sorted, ["z", "é"], "{table}");
    }
    let audited: Vec<String> = sqlx::query_scalar("select path from audit_events order by id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(audited, ["z", "é"]);
    let by_language: Vec<String> = sqlx::query_scalar("select path from locks order by path")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(by_language, ["é", "z"], "the checks above prove nothing");
    let released = store.unlock(REPO, &sara(), &named(&rows)).await;
    assert_eq!(names(&released.unwrap()), ["z", "é"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn unlock_and_force_unlock_in_different_orders_do_not_deadlock() {
    let (store, pool) = enrolled().await;
    for round in 0..50 {
        let files: Vec<String> = (0..40).map(|i| format!("r{round}/f{i:02}")).collect();
        let held = hold(&store, &sara(), &files).await;
        let start = Arc::new(Barrier::new(2));
        // Each batch is a map of its own, so their orders differ.
        let spawn = |actor: Actor, forced: bool| {
            let (store, start, batch) = (store.clone(), start.clone(), named(&held));
            tokio::spawn(async move {
                start.wait().await;
                if forced {
                    store.force_unlock(REPO, &actor, &batch, "cleanup").await
                } else {
                    store.unlock(REPO, &actor, &batch).await
                }
            })
        };
        let (own, forced) = (spawn(sara(), false), spawn(admin(), true));
        let released = finished(own).await.unwrap().len() + finished(forced).await.unwrap().len();
        assert_eq!(released, 40, "round {round}");
        assert!(stored(&pool).await.is_empty());
    }
}

/// An admin whose first answer was lost repeats the call after someone else
/// has locked the file.
#[tokio::test]
async fn a_repeated_force_unlock_spares_the_next_owner() {
    let (store, pool) = enrolled().await;
    let omars = named(&hold(&store, &omar(), &["a"]).await);
    let by = admin();
    let force = || store.force_unlock(REPO, &by, &omars, "on leave");
    assert_eq!(force().await.unwrap().len(), 1);
    // Nobody holds it yet: a retry succeeds.
    assert_eq!(force().await.unwrap(), []);
    let saras = hold(&store, &sara(), &["a"]).await;
    assert_eq!(changed(force().await), saras);
    assert_eq!(rows(&store).await, saras);
    assert_eq!(count(&pool, AUDITED_RELEASES).await, 1);
}

/// Sara's unlock is still running when she locks one of its files again. Its
/// first row is held here, so it cannot have reached the second.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_release_spares_a_file_locked_again_meanwhile() {
    for forced in [false, true] {
        let (store, pool) = enrolled().await;
        let old = hold(&store, &sara(), &["a", "b"]).await;
        let first = hold_row(&pool, "a").await;
        let release = {
            let (store, old) = (store.clone(), named(&old));
            tokio::spawn(async move {
                if forced {
                    store.force_unlock(REPO, &admin(), &old, "why").await
                } else {
                    store.unlock(REPO, &sara(), &old).await
                }
            })
        };
        until_waiting(&pool, 1).await;
        let again = timeout(PATIENCE, hold(&store, &sara(), &["b"]))
            .await
            .unwrap();
        assert!(!release.is_finished());
        first.rollback().await.unwrap();

        assert_eq!(changed(finished(release).await), again);
        assert_eq!(rows(&store).await, [old[0].clone(), again[0].clone()]);
        assert_eq!(count(&pool, AUDITED_RELEASES).await, 0);
    }
}

/// The other order: the unlock has the row, so locking again waits for it and
/// then takes a lock of its own.
#[tokio::test(flavor = "multi_thread")]
async fn locking_again_during_an_unlock_takes_a_new_lock() {
    let (store, pool) = enrolled().await;
    let old = hold(&store, &sara(), &["a"]).await;
    // Stops the unlock between locking its row and deleting it.
    let mut audit = pool.begin().await.unwrap();
    sqlx::query("lock table audit_events in exclusive mode")
        .execute(&mut *audit)
        .await
        .unwrap();
    let release = {
        let (store, old) = (store.clone(), named(&old));
        tokio::spawn(async move { store.unlock(REPO, &sara(), &old).await })
    };
    until_waiting(&pool, 1).await;
    let again = {
        let store = store.clone();
        tokio::spawn(async move { store.lock(REPO, &sara(), &paths(&["a"]), None).await })
    };
    until_waiting(&pool, 2).await;
    audit.rollback().await.unwrap();

    assert_eq!(finished(release).await.unwrap(), old);
    let again = finished(again).await.unwrap();
    assert_eq!(again.new, again.locks);
    assert_ne!(again.locks[0].id, old[0].id);
    assert_eq!(rows(&store).await, again.locks);
}

#[tokio::test]
async fn a_release_that_names_an_older_lock_releases_nothing() {
    let (store, pool) = enrolled().await;
    let old = hold(&store, &sara(), &["a", "b", "c"]).await;
    let again = hold(&store, &sara(), &["b"]).await;
    let wanted = named(&old);
    assert_eq!(changed(store.unlock(REPO, &sara(), &wanted).await), again);
    let forced = store.force_unlock(REPO, &admin(), &wanted, "why").await;
    assert_eq!(changed(forced), again);
    // Ids of the right locks on the wrong paths match nothing.
    let swapped = HashMap::from([
        (paths(&["a"]).remove(0), old[2].id),
        (paths(&["c"]).remove(0), old[0].id),
    ]);
    let refused = changed(store.unlock(REPO, &sara(), &swapped).await);
    assert_eq!(names(&refused), ["a", "c"]);
    assert_eq!(stored(&pool).await.len(), 3);
    assert_eq!(count(&pool, AUDITED_RELEASES).await, 0);
}

#[tokio::test]
async fn someone_elses_lock_is_reported_before_a_changed_one() {
    let (store, _pool) = enrolled().await;
    let old = hold(&store, &sara(), &["mine"]).await;
    hold(&store, &sara(), &["mine"]).await;
    let theirs = hold(&store, &omar(), &["theirs"]).await;
    for id in [theirs[0].id, Uuid::nil()] {
        let mut wanted = named(&old);
        wanted.extend([(paths(&["theirs"]).remove(0), id)]);
        match store.unlock(REPO, &sara(), &wanted).await {
            Err(StoreError::NotOwner(rows)) => assert_eq!(rows, theirs),
            other => panic!("expected NotOwner, got {other:?}"),
        }
    }
    assert_eq!(rows(&store).await.len(), 2);
}

#[tokio::test]
async fn a_conflict_leaves_my_own_locks_as_they_were() {
    let (store, pool) = enrolled().await;
    hold(&store, &sara(), &["a", "c"]).await;
    hold(&store, &omar(), &["b"]).await;
    let before = rows(&store).await;
    let batch = paths(&["d", "c", "b", "a"]);
    let refused = conflicts(store.lock(REPO, &sara(), &batch, None).await);
    assert_eq!(refused, before[1..2]);
    // Ids and `confirmed_at` included.
    assert_eq!(rows(&store).await, before);
    assert_eq!(count(&pool, "select count(*) from audit_events").await, 3);
}

/// Sara locks and is refused by Omar's `a`, but first has to wait for `b`. Omar
/// cannot release `a` in between, so she is always told who is in the way.
#[tokio::test(flavor = "multi_thread")]
async fn a_lock_in_the_way_stays_until_it_is_reported() {
    let (store, pool) = enrolled().await;
    let in_the_way = hold(&store, &omar(), &["a", "b"]).await;
    let second = hold_row(&pool, "b").await;
    let refused = {
        let store = store.clone();
        tokio::spawn(async move { store.lock(REPO, &sara(), &paths(&["a", "b"]), None).await })
    };
    until_waiting(&pool, 1).await;
    let release = {
        let (store, omars) = (store.clone(), named(&in_the_way[..1]));
        tokio::spawn(async move { store.unlock(REPO, &omar(), &omars).await })
    };
    until_waiting(&pool, 2).await;
    second.rollback().await.unwrap();
    assert_eq!(conflicts(finished(refused).await), in_the_way);
    assert_eq!(finished(release).await.unwrap(), in_the_way[..1]);
}

/// A transaction that is left open without a statement running: the database
/// ends it, or its rows would stay locked for as long as the connection lives.
#[tokio::test]
async fn an_abandoned_transaction_frees_its_rows() {
    let (store, pool) = enrolled().await;
    let held = hold(&store, &sara(), &["a"]).await;
    let serving = request_pool_options()
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let _abandoned = hold_row(&serving, "a").await;
    let started = Instant::now();
    let wanted = named(&held);
    let released = timeout(PATIENCE, store.unlock(REPO, &sara(), &wanted)).await;
    let took = started.elapsed();
    assert_eq!(released.expect("the row is still held").unwrap(), held);
    // The limit is 8 seconds, counted from just before the clock here.
    assert!(took >= Duration::from_secs(7), "{took:?}");
    assert!(took < Duration::from_secs(15), "{took:?}");
}

/// Sara locks files again, last one first, while half of them are released
/// under their old ids. Whoever comes first, she holds what she was told.
async fn relock_against_release(forced: bool) {
    let (store, _pool) = enrolled().await;
    for round in 0..50 {
        let files = |range: std::ops::Range<u32>| -> Vec<String> {
            range.map(|i| format!("r{round}/f{i:02}")).collect()
        };
        let old = hold(&store, &sara(), &files(0..40)).await;
        let start = Arc::new(Barrier::new(2));
        let release = {
            let (store, start, old) = (store.clone(), start.clone(), named(&old[..30]));
            tokio::spawn(async move {
                start.wait().await;
                if forced {
                    store.force_unlock(REPO, &admin(), &old, "cleanup").await
                } else {
                    store.unlock(REPO, &sara(), &old).await
                }
            })
        };
        let again = {
            let (store, start) = (store.clone(), start.clone());
            let mut backward = paths(&files(10..50));
            backward.reverse();
            tokio::spawn(async move {
                start.wait().await;
                store.lock(REPO, &sara(), &backward, None).await
            })
        };
        let (release, again) = (finished(release).await, finished(again).await.unwrap());
        assert_eq!(again.locks.len(), 40);
        let mut expected = match release {
            Ok(released) => {
                assert_eq!(released, old[..30], "round {round}");
                assert_eq!(again.new.len(), 30, "round {round}");
                Vec::new()
            }
            other => {
                assert_eq!(changed(other), again.locks[..20], "round {round}");
                assert_eq!(again.new.len(), 10, "round {round}");
                old[..10].to_vec()
            }
        };
        expected.extend(again.locks);
        let prefix = format!("r{round}");
        let held = store.list(REPO, Some(&prefix), None).await.unwrap();
        assert_eq!(held, expected, "round {round}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn locking_again_and_unlocking_in_opposite_orders_do_not_deadlock() {
    relock_against_release(false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn locking_again_and_force_unlocking_in_opposite_orders_do_not_deadlock() {
    relock_against_release(true).await;
}

#[track_caller]
fn assert_limited<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    assert!(matches!(result, Err(StoreError::LockLimit)), "{result:?}");
}

#[tokio::test]
async fn the_lock_limit_is_per_person_and_repository() {
    let (store, pool) = enrolled().await;
    let store = store.with_max_held(3);
    let other = Uuid::from_u128(2);
    store.enroll(other, "other").await.unwrap();
    let mine = hold(&store, &sara(), &["a", "b"]).await;
    // All or nothing here too, with no audit of what did not happen.
    let audited = count(&pool, "select count(*) from audit_events").await;
    assert_limited(store.lock(REPO, &sara(), &paths(&["c", "d"]), None).await);
    assert_eq!(rows(&store).await, mine);
    assert_eq!(
        count(&pool, "select count(*) from audit_events").await,
        audited
    );

    hold(&store, &sara(), &["b", "c"]).await;
    assert_limited(store.lock(REPO, &sara(), &paths(&["a", "d"]), None).await);
    // At the limit, or over a lowered one, what is held can be asked for again.
    let lowered = store.clone().with_max_held(1);
    let mine = hold(&lowered, &sara(), &["a", "b", "c"]).await;
    // Someone else's lock is the better answer.
    hold(&store, &omar(), &["x", "y", "z"]).await;
    conflicts(store.lock(REPO, &sara(), &paths(&["d", "x"]), None).await);
    store
        .lock(other, &sara(), &paths(&["a", "b", "c"]), None)
        .await
        .unwrap();
    store
        .unlock(REPO, &sara(), &named(&mine[..1]))
        .await
        .unwrap();
    hold(&store, &sara(), &["d"]).await;
}

#[tokio::test]
async fn the_default_lock_limit_is_twenty_thousand() {
    let (store, pool) = enrolled().await;
    sqlx::query(
        "insert into locks (id, organization_id, repository_id, path, path_key, owner_oid, owner_name) \
         select gen_random_uuid(), $1, $2, 'f' || n, 'f' || n, $3, 'Sara' \
         from generate_series(1, 19999) n",
    )
    .bind(ORG)
    .bind(REPO)
    .bind(sara().oid)
    .execute(&pool)
    .await
    .unwrap();
    assert_limited(store.lock(REPO, &sara(), &paths(&["a", "b"]), None).await);
    hold(&store, &sara(), &["a"]).await;
    assert_limited(store.lock(REPO, &sara(), &paths(&["b"]), None).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_requests_at_once_cannot_both_pass_the_lock_limit() {
    let (store, pool) = enrolled().await;
    let store = store.with_max_held(3);
    // Stops the first with its rows written and not committed.
    let mut audit = pool.begin().await.unwrap();
    sqlx::query("lock table audit_events in exclusive mode")
        .execute(&mut *audit)
        .await
        .unwrap();
    let calls = [["a", "b"], ["c", "d"]].map(|wanted| {
        let store = store.clone();
        tokio::spawn(async move { store.lock(REPO, &sara(), &paths(&wanted), None).await })
    });
    until_waiting(&pool, 2).await;
    audit.rollback().await.unwrap();
    let mut taken = 0;
    for call in calls {
        match finished(call).await {
            Ok(_) => taken += 1,
            limited => assert_limited(limited),
        }
    }
    assert_eq!(taken, 1);
    assert_eq!(rows(&store).await.len(), 2);
}
