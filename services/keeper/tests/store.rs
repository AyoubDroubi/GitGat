mod common;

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
