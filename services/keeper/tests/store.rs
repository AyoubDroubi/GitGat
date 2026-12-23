mod common;

use std::fs;
use std::path::Path;
use std::process;
use std::sync::Arc;

use barrage_core::path::RepoPath;
use barrage_keeper::store::{Actor, LockRow, LockStore, StoreError};
use sqlx::PgPool;
use tokio::sync::Barrier;
use uuid::Uuid;

const ORG: &str = "contoso";
const REPO: Uuid = Uuid::from_u128(1);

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

fn conflicts(result: Result<Vec<LockRow>, StoreError>) -> Vec<LockRow> {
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
        .unwrap();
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
    let rows = store.lock(REPO, &sara(), &batch, None).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, "Hero.uasset");
    assert_eq!(
        stored(&pool).await,
        [("Hero.uasset".to_string(), "Sara".to_string())]
    );
}

#[tokio::test]
async fn relocking_my_own_file_keeps_original() {
    let (store, pool) = enrolled().await;
    let first = store
        .lock(REPO, &sara(), &paths(&["Hero.uasset"]), Some("first"))
        .await
        .unwrap();
    let second = store
        .lock(REPO, &sara(), &paths(&["hero.uasset"]), Some("second"))
        .await
        .unwrap();
    // Same path spelling, note and `created_at` as the first time.
    assert_eq!(second, first);
    let audited = "select count(*) from audit_events where kind = 'lock'";
    assert_eq!(count(&pool, audited).await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn opposite_order_batches_do_not_deadlock() {
    let (store, _pool) = enrolled().await;
    for round in 0..50 {
        let forward: Vec<String> = (0..40).map(|i| format!("r{round}/f{i:02}")).collect();
        let backward: Vec<String> = forward.iter().rev().cloned().collect();
        let start = Arc::new(Barrier::new(2));
        let spawn = |actor: Actor, batch: Vec<RepoPath>| {
            let (store, start) = (store.clone(), start.clone());
            tokio::spawn(async move {
                start.wait().await;
                store.lock(REPO, &actor, &batch, None).await
            })
        };
        let first = spawn(sara(), paths(&forward));
        let second = spawn(omar(), paths(&backward));
        let results = [first.await.unwrap(), second.await.unwrap()];

        let won = results.iter().filter(|result| result.is_ok()).count();
        assert_eq!(won, 1, "round {round}: {results:?}");
        let lost = results.into_iter().find(Result::is_err).unwrap();
        assert_eq!(conflicts(lost).len(), 40, "round {round}");
    }
}

/// Makes the next `times` row inserts vanish, which is what the store sees when
/// a lock is released between its insert and its select.
async fn swallow_inserts(pool: &PgPool, times: i32) {
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "create sequence swallowed; \
         create function swallow() returns trigger language plpgsql as \
         $$ begin if nextval('swallowed') <= {times} then return null; end if; \
         return new; end $$; \
         create trigger swallow before insert on locks \
         for each row execute function swallow();"
    )))
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_lock_released_midway_is_retried() {
    let (store, pool) = enrolled().await;
    swallow_inserts(&pool, 3).await;
    let rows = store
        .lock(REPO, &sara(), &paths(&["a"]), None)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(count(&pool, "select count(*) from audit_events").await, 1);
}

#[tokio::test]
async fn retries_give_up_after_three() {
    let (store, pool) = enrolled().await;
    swallow_inserts(&pool, i32::MAX).await;
    let result = store.lock(REPO, &sara(), &paths(&["a"]), None).await;
    assert!(matches!(result, Err(StoreError::Unavailable(_))));
    let attempts = count(&pool, "select last_value from swallowed").await;
    assert_eq!(attempts, 4);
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
