mod common;

use std::fs;
use std::path::Path;
use std::process;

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
