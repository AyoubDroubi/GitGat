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
    assert_eq!(second.locks, first.locks);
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
    let (first, second) = (first.await.unwrap(), second.await.unwrap());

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
        .unwrap()
        .locks;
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
    assert_eq!(hold(&store, &sara(), &batch).await.len(), 5000);
    let audited = "select count(*) from audit_events where kind = 'lock'";
    assert_eq!(count(&pool, audited).await, 5000);
    let removed = store.unlock(REPO, &sara(), &paths(&batch)).await.unwrap();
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
    let spelled = paths(&["content/hero.UASSET"]);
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
    hold(&store, &sara(), &["mine"]).await;
    let theirs = hold(&store, &omar(), &["omars-b", "omars-a"]).await;
    let wanted = paths(&["omars-b", "mine", "omars-a"]);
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
    let absent = paths(&["nothing"]);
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
        .force_unlock(REPO, &admin(), &paths(&["hero.uasset"]), "on leave")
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
    hold(&store, &sara(), &["a"]).await;
    let other = LockStore::new(pool.clone(), "fabrikam".into());
    let wanted = paths(&["a"]);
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
         create trigger isolation before insert or delete on locks \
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
    store.unlock(REPO, &sara(), &paths(&["a"])).await.unwrap();
    store
        .force_unlock(REPO, &admin(), &paths(&["b"]), "why")
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn unlock_does_not_release_a_newer_lock() {
    let (store, pool) = enrolled().await;
    for round in 0..50 {
        let file = [format!("f{round}")];
        hold(&store, &sara(), &file).await;
        let start = Arc::new(Barrier::new(2));
        let release = {
            let (store, start, file) = (store.clone(), start.clone(), paths(&file));
            tokio::spawn(async move {
                start.wait().await;
                store.unlock(REPO, &sara(), &file).await
            })
        };
        let takeover = {
            let (store, start, file) = (store.clone(), start.clone(), paths(&file));
            tokio::spawn(async move {
                start.wait().await;
                store
                    .force_unlock(REPO, &admin(), &file, "handover")
                    .await?;
                store.lock(REPO, &omar(), &file, None).await
            })
        };
        // If Sara is late she finds Omar's lock and is told so.
        match release.await.unwrap() {
            Ok(rows) => assert!(rows.iter().all(|row| row.owner_oid == sara().oid)),
            Err(StoreError::NotOwner(rows)) => assert_eq!(rows[0].owner_oid, omar().oid),
            Err(other) => panic!("round {round}: {other:?}"),
        }
        takeover.await.unwrap().unwrap();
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
    hold(&store, &sara(), &["a"]).await;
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
    let release = tokio::spawn(async move { store.unlock(REPO, &sara(), &paths(&["a"])).await });
    let waiting = "select count(*) from pg_stat_activity \
                   where datname = current_database() and wait_event_type = 'Lock'";
    while count(&pool, waiting).await == 0 {
        assert!(
            !release.is_finished(),
            "unlock did not wait for the takeover"
        );
        tokio::task::yield_now().await;
    }
    takeover.commit().await.unwrap();
    assert_eq!(release.await.unwrap().unwrap(), []);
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
    let released = store.unlock(REPO, &sara(), &paths(&["é", "z"])).await;
    assert_eq!(names(&released.unwrap()), ["z", "é"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn unlock_and_force_unlock_in_opposite_orders_do_not_deadlock() {
    let (store, pool) = enrolled().await;
    for round in 0..50 {
        let files: Vec<String> = (0..40).map(|i| format!("r{round}/f{i:02}")).collect();
        hold(&store, &sara(), &files).await;
        let start = Arc::new(Barrier::new(2));
        let spawn = |actor: Actor, batch: Vec<RepoPath>, forced: bool| {
            let (store, start) = (store.clone(), start.clone());
            tokio::spawn(async move {
                start.wait().await;
                if forced {
                    store.force_unlock(REPO, &actor, &batch, "cleanup").await
                } else {
                    store.unlock(REPO, &actor, &batch).await
                }
            })
        };
        let mut backward = paths(&files);
        backward.reverse();
        let own = spawn(sara(), paths(&files), false);
        let forced = spawn(admin(), backward, true);
        let released = own.await.unwrap().unwrap().len() + forced.await.unwrap().unwrap().len();
        assert_eq!(released, 40, "round {round}");
        assert!(stored(&pool).await.is_empty());
    }
}
