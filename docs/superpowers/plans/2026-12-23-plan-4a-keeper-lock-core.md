# Barrage Keeper Lock Core (Plan 4a) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A tested Barrage Keeper service that takes, lists, releases and force-releases exclusive file locks over HTTP, and streams lock changes to clients.

**Architecture:** One axum binary over Postgres. Postgres's unique constraint decides who wins a lock; the service never decides that in memory. Token checking and repository permissions sit behind two traits, so everything is testable without Azure. The production permission implementation in this plan denies everyone until Plan 4b replaces it.

**Tech Stack:** Rust 2024, axum, sqlx (Postgres), jsonwebtoken, tokio, tracing. Tests use a real Postgres through `postgresql_embedded`.

**Spec:** `docs/superpowers/specs/2026-12-23-gitgat-rebuild-design.md` (9.1, 9.2, 9.6, 10)

## Scope

| Part | Contains | Needs |
|---|---|---|
| **4a (this plan)** | Schema, lock store, Entra token validation, lock API, SSE, audit | Nothing from the owner |
| **4b (written after spike 0a)** | On-behalf-of permission checks, enrollment, service hooks, `barrage/lock-check` status, release on merge, 10-minute reconcile, Railway staging | Azure test org and repo, two Entra app registrations, approval to create Railway resources |

4a alone does not protect a repository: the merge gate is in 4b.

## Global Constraints

- Rust edition 2024, `rust-version` 1.98, `unsafe_code = "forbid"`, `clippy -D warnings`, `cargo fmt --check`.
- No secrets in the repo. Configuration comes only from environment variables. Tokens, `Authorization` headers and database URLs are never logged.
- No GitHub Actions. No push without the owner's approval. `production` and `main` are not touched.
- `repoId` is the Azure DevOps repository GUID. Caller identity is the token's `oid`, never a name or email.
- Paths are repo-relative with forward slashes, compared by `barrage_core::path::RepoPath::key()`, shown in their original case.
- Batch lock is atomic: all paths lock or none do, and the response names every conflict.
- Every table carries `organization_id`.
- Locks are per path per repository, not per branch.
- Any failure to verify identity or permission refuses the request. There is no development bypass in the binary.
- Limits: 5,000 paths per request, 2 MiB request body, 500 characters for `note` and `reason`.

## Review Focus

1. Two people lock overlapping batches at the same moment, in opposite path order: one wins cleanly, the other gets every conflict, and there is no deadlock or 500. (Task 2)
2. The same asset arrives twice in one batch, or in different case (`Hero.uasset`, `hero.uasset`): it is one lock, not a conflict with yourself. (Task 2)
3. The client retries after a dropped connection: re-locking your own file succeeds and keeps the original time. Unlocking an already unlocked file succeeds. (Tasks 2 and 3)
4. Postgres is down or restarting: requests get 503, never "unlocked" or an empty list. (Task 5)
5. A token expires, or a person loses access, while their event stream is open: the stream ends. (Task 6)

## File Structure

```
services/keeper/
  Cargo.toml                 crate barrage-keeper (lib + bin)
  migrations/0001_locks.sql  schema
  src/lib.rs                 module exports
  src/main.rs                config, pool, migrations, serve, graceful shutdown
  src/config.rs              Config::from_env
  src/store.rs               LockStore: all SQL
  src/auth.rs                TokenVerifier, Identity, EntraVerifier (JWKS)
  src/access.rs              RepoAccess trait, DenyAll
  src/error.rs               ApiError -> HTTP response
  src/api.rs                 router, handlers, request and response types
  src/events.rs              EventHub, LockEvent, SSE stream
  tests/common/mod.rs        embedded Postgres, fake verifier and access
  tests/store.rs  tests/auth.rs  tests/api.rs  tests/events.rs
```

The spec named this folder `lock-service/`. It becomes `services/keeper` to match the Barrage names.

---

### Task 1: Crate, schema and test database

**Files:**
- Create: `services/keeper/Cargo.toml`, `services/keeper/migrations/0001_locks.sql`, `services/keeper/src/{lib,config}.rs`, `services/keeper/tests/common/mod.rs`, `services/keeper/tests/store.rs`
- Modify: `Cargo.toml` (workspace members)

**Interfaces:**
- Produces: `Config { database_url: String, port: u16, tenant_id: Uuid, audience: String, organization_id: String }`, `Config::from_env() -> Result<Config, ConfigError>`; `barrage_keeper::MIGRATOR: sqlx::migrate::Migrator`; test helper `common::pool().await -> PgPool`, which returns a fresh, migrated database for each test on one shared embedded server.

- [ ] **Step 1: Add the crate.** Add `services/keeper` to the workspace. Use `sqlx` with `default-features = false` and features `runtime-tokio, tls-rustls, postgres, uuid, chrono, migrate, macros`. If Cargo reports a `links = "sqlite3"` conflict with `rusqlite`, exclude `services/keeper` from the root workspace and give it its own `[workspace]` and `Cargo.lock`. Do not change the `rusqlite` version.

- [ ] **Step 2: Write the failing tests.**

```rust
#[tokio::test]
async fn migrations_create_the_schema() {
    let pool = common::pool().await;
    let tables: Vec<String> = sqlx::query_scalar(
        "select table_name::text from information_schema.tables \
         where table_schema = 'public' and table_name in ('repositories','locks','audit_events') \
         order by 1",
    ).fetch_all(&pool).await.unwrap();
    assert_eq!(tables, ["audit_events", "locks", "repositories"]);
}

// in src/config.rs
#[test]
fn missing_variable_is_named_without_values() {
    let err = Config::from_lookup(|k| (k != "ENTRA_TENANT_ID").then(|| "x".into())).unwrap_err();
    assert!(err.to_string().contains("ENTRA_TENANT_ID"));
}
```

- [ ] **Step 3: Run** `cargo test -p barrage-keeper`. Expected: FAIL (no migrator, no `Config`).

- [ ] **Step 4: Write the schema and config.**

```sql
create table repositories (
  id uuid primary key,
  organization_id text not null,
  name text not null,
  enrolled_at timestamptz not null default now()
);
create table locks (
  id uuid primary key,
  organization_id text not null,
  repository_id uuid not null references repositories(id),
  path text not null,
  path_key text not null,
  owner_oid uuid not null,
  owner_name text not null,
  note text,
  created_at timestamptz not null default now(),
  unique (repository_id, path_key)
);
create index locks_owner on locks (repository_id, owner_oid);
create table audit_events (
  id bigint generated always as identity primary key,
  organization_id text not null,
  repository_id uuid not null references repositories(id),
  kind text not null check (kind in ('lock','unlock','force_unlock')),
  path text not null,
  path_key text not null,
  actor_oid uuid not null,
  actor_name text not null,
  previous_owner_oid uuid,
  previous_owner_name text,
  reason text,
  created_at timestamptz not null default now()
);
create index audit_repo on audit_events (repository_id, id desc);
```

`from_env` calls `from_lookup(impl Fn(&str) -> Option<String>)`. Variables: `DATABASE_URL`, `PORT` (default 8080), `ENTRA_TENANT_ID`, `ENTRA_AUDIENCE`, `AZDO_ORGANIZATION`. `Config`'s `Debug` prints `database_url` as `[redacted]`.

- [ ] **Step 5: Run** `cargo test -p barrage-keeper`. Expected: PASS. Then run `cargo test --workspace`. Expected: the existing 307 tests still pass.

- [ ] **Step 6: Commit** `feat(keeper): add service crate, schema and test database`.

---

### Task 2: Take locks atomically

**Files:**
- Create: `services/keeper/src/store.rs`
- Test: `services/keeper/tests/store.rs`

**Interfaces:**
- Consumes: `common::pool()`, `RepoPath::{parse, as_str, key}`.
- Produces:

```rust
pub struct Actor { pub oid: Uuid, pub name: String }
#[derive(Serialize)]
pub struct LockRow { pub path: String, pub owner_oid: Uuid, pub owner_name: String,
                     pub note: Option<String>, pub created_at: DateTime<Utc> }
pub enum StoreError { UnknownRepository, Conflict(Vec<LockRow>), NotOwner(Vec<LockRow>), Unavailable(sqlx::Error) }
impl LockStore {
    pub fn new(pool: PgPool, organization_id: String) -> Self;
    pub async fn enroll(&self, repo: Uuid, name: &str) -> Result<(), StoreError>;
    pub async fn lock(&self, repo: Uuid, actor: &Actor, paths: &[RepoPath], note: Option<&str>) -> Result<Vec<LockRow>, StoreError>;
}
```

- [ ] **Step 1: Write the failing tests.** Each enrolls a repository first, with actors `sara` and `omar`.
  - `lock_returns_rows_in_display_case`: locking `Content/Hero.uasset` returns that exact path, owned by Sara.
  - `lock_unknown_repository_fails`: `Err(StoreError::UnknownRepository)`.
  - `batch_is_all_or_nothing`: Omar holds `b`. Sara locking `[a, b, c]` gets `Conflict` with exactly one row, `b` owned by Omar, and afterwards the `locks` table holds only `b`.
  - `conflict_ignores_case`: Omar holds `Content/Hero.uasset`; Sara locking `content/hero.UASSET` conflicts.
  - `duplicate_spellings_in_one_batch_are_one_lock`: `[Hero.uasset, hero.uasset]` returns one row and stores one row.
  - `relocking_my_own_file_keeps_original`: the second call succeeds with the same `created_at`, and `audit_events` has one `lock` row.
  - `opposite_order_batches_do_not_deadlock`: 50 rounds; two tasks lock the same 40 paths, one in reverse order. Every round has exactly one `Ok` and one `Conflict` of 40 rows, and no `Unavailable`.

- [ ] **Step 2: Run** `cargo test -p barrage-keeper --test store`. Expected: FAIL (`LockStore` not found).

- [ ] **Step 3: Implement.** Remove duplicates by `key()`, keeping the first spelling, and **sort by key** (this prevents the deadlock). In one transaction:
  1. Insert all rows with `on conflict (repository_id, path_key) do nothing returning path_key`.
  2. Select every requested key.
  3. If any row belongs to someone else, roll back and return `Conflict` with those rows.
  4. If a key is missing because its lock was released between 1 and 2, roll back and retry the transaction, at most 3 times, then return `Unavailable`.
  5. Write one `lock` audit row for each newly inserted key, and commit.

- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `feat(keeper): take locks atomically`.

---

### Task 3: List, unlock and force-unlock

**Files:**
- Modify: `services/keeper/src/store.rs`
- Test: `services/keeper/tests/store.rs`

**Interfaces:**
- Produces, on `LockStore`:

```rust
pub async fn list(&self, repo: Uuid, path_prefix: Option<&str>, owner: Option<Uuid>) -> Result<Vec<LockRow>, StoreError>;
pub async fn unlock(&self, repo: Uuid, actor: &Actor, paths: &[RepoPath]) -> Result<Vec<LockRow>, StoreError>;
pub async fn force_unlock(&self, repo: Uuid, actor: &Actor, paths: &[RepoPath], reason: &str) -> Result<Vec<LockRow>, StoreError>;
```

Both unlock functions return the rows they actually removed.

- [ ] **Step 1: Write the failing tests.**
  - `list_filters_by_prefix_and_owner`: prefix `content/maps` matches `Content/Maps/A.umap` but not `Content/MapsOld/B.umap`; results are ordered by `path_key`.
  - `list_prefix_treats_percent_and_underscore_literally`: prefix `Content/A_B` does not match `Content/AxB/f.uasset`.
  - `unlock_removes_mine`: returns the row; the file can then be locked by Omar.
  - `unlock_is_all_or_nothing`: Sara unlocking `[mine, omars]` gets `NotOwner([omars])`, and both locks remain.
  - `unlock_absent_is_ok_and_empty`: `Ok(vec![])` with no audit row.
  - `force_unlock_records_previous_owner_and_reason`: the audit row has kind `force_unlock`, the admin as actor, Omar as previous owner and the exact reason.
  - `unlock_does_not_release_a_newer_lock`: run `unlock` by Sara alongside an admin force-unlock followed by Omar locking the same file, for 50 rounds. Omar's lock is never deleted by Sara's call.

- [ ] **Step 2: Run** `cargo test -p barrage-keeper --test store`. Expected: the new tests FAIL.
- [ ] **Step 3: Implement.** Select the rows `for update` in `path_key` order, check ownership, delete by `id`, write audit rows and commit. A prefix matches the key exactly or as `prefix + '/'`, using `starts_with()`, not `like`.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `feat(keeper): list, release and force-release locks`.

---

### Task 4: Validate Entra tokens

**Files:**
- Create: `services/keeper/src/auth.rs`, `services/keeper/tests/auth.rs`

**Interfaces:**
- Produces:

```rust
pub struct Identity { pub oid: Uuid, pub name: String, pub expires_at: DateTime<Utc> }
pub enum AuthError { Invalid, KeysUnavailable }
#[async_trait] pub trait TokenVerifier: Send + Sync { async fn verify(&self, bearer: &str) -> Result<Identity, AuthError>; }
#[async_trait] pub trait KeySource: Send + Sync { async fn fetch(&self) -> Result<jsonwebtoken::jwk::JwkSet, AuthError>; }
impl EntraVerifier { pub fn new(keys: Arc<dyn KeySource>, tenant_id: Uuid, audience: String) -> Self; }
pub struct HttpKeySource; // https://login.microsoftonline.com/{tenant}/discovery/v2.0/keys
```

- [ ] **Step 1: Write the failing tests.** Generate an RSA key pair at run time with the `rsa` dev-dependency; commit no key files.
  - `valid_token_gives_oid_and_name`.
  - `rejects`, table-driven, each `Err(Invalid)`: wrong audience, wrong issuer, wrong `tid`, expired by 5 minutes, `nbf` 5 minutes ahead, signed by another key, `alg: none`, `HS256` signed with the public key, missing `oid`, `scp` without `locks.readwrite`.
  - `unknown_key_id_refreshes_once`: keys rotate; the new token verifies after exactly one extra `fetch`.
  - `unknown_key_ids_cannot_flood_fetches`: 100 tokens with random `kid` cause at most one more `fetch` within 60 seconds.
  - `keys_unavailable_is_not_invalid`: a failing `fetch` with no cache returns `KeysUnavailable`.

- [ ] **Step 2: Run** `cargo test -p barrage-keeper --test auth`. Expected: FAIL.
- [ ] **Step 3: Implement.** Allow only `RS256`. Issuer is `https://login.microsoftonline.com/{tenant}/v2.0`, leeway 60 seconds. Split `scp` on spaces and match the whole word. Cache keys for 24 hours; refresh for an unknown `kid` at most once per 60 seconds. If `name` is absent, use `preferred_username`, then the `oid`.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `feat(keeper): validate Entra access tokens`.

---

### Task 5: Lock API

**Files:**
- Create: `services/keeper/src/{api,access,error,main}.rs`, `services/keeper/tests/api.rs`
- Modify: `services/keeper/tests/common/mod.rs`

**Interfaces:**
- Consumes: `LockStore`, `TokenVerifier`.
- Produces:

```rust
pub enum Access { None, Read, Admin }
#[async_trait] pub trait RepoAccess: Send + Sync {
    async fn access(&self, caller: &Identity, bearer: &str, repo: Uuid) -> Result<Access, AccessError>;
}
pub struct DenyAll;   // always Ok(Access::None); what main.rs uses until Plan 4b
pub struct AppState { pub store: LockStore, pub verifier: Arc<dyn TokenVerifier>, pub access: Arc<dyn RepoAccess>, pub events: EventHub }
pub fn router(state: AppState) -> axum::Router;
```

`EventHub` is a unit struct with `publish(&self, LockEvent)` doing nothing in this task; Task 6 fills it in. `LockEvent` is defined in Task 6's Interfaces block; create the type here.

| Request | Success | Errors |
|---|---|---|
| `GET /v1/repos/{id}/locks?path_prefix=&owner=` | 200 `{locks:[LockRow]}` | 401, 404, 503 |
| `POST /v1/repos/{id}/locks` `{paths, note?}` | 200 `{locks:[LockRow]}` | 400, 409 `conflicts`, 413 |
| `DELETE /v1/repos/{id}/locks` `{paths}` | 200 `{released:[LockRow]}` | 403 `conflicts` |
| `POST /v1/repos/{id}/locks/force-unlock` `{paths, reason}` | 200 `{released:[LockRow]}` | 400 blank reason, 403 not admin |
| `GET /healthz` | 200 whenever Keeper is serving. `GET /readyz`: 200 when the database answered the last check | `/readyz`: 503 |

Errors are `{"error":{"code","message","conflicts"?}}`. Codes: `unauthenticated`, `not_found`, `forbidden`, `not_owner`, `locked`, `invalid_request`, `too_large`, `unavailable`.

- [ ] **Step 1: Write the failing tests**, calling the router through `tower::ServiceExt::oneshot` with a fake verifier (token `sara` is Sara) and a fake access map.
  - `lock_list_unlock_round_trip`.
  - `conflict_is_409_and_names_the_owner`: `error.conflicts[0].owner_name == "Omar"`.
  - `no_token_is_401` for every `/v1` route.
  - `no_access_and_unknown_repository_look_the_same`: both 404 `not_found` with identical bodies.
  - `reader_cannot_force_unlock`: 403 `forbidden`, and the lock remains.
  - `blank_reason_is_rejected`: `"   "` gives 400.
  - `bad_paths_are_rejected`: `../x`, `C:/x`, an empty string and an empty list each give 400, with nothing locked.
  - `limits_are_enforced`: 5,001 paths give 413; a 501-character note gives 400.
  - `database_down_is_503`: close the pool; list, lock and `/healthz` give 503, and the body contains no SQL or host name.
  - `verifier_or_access_outage_is_503`: `KeysUnavailable` and `AccessError` give 503, not 401 or 404.
  - `deny_all_refuses_everything`: with `DenyAll`, list gives 404.

- [ ] **Step 2: Run** `cargo test -p barrage-keeper --test api`. Expected: FAIL.
- [ ] **Step 3: Implement.** An extractor verifies the token, then resolves access; `Access::None` returns 404. `main.rs` runs migrations, serves on `0.0.0.0:{PORT}`, stops gracefully on Ctrl+C and SIGTERM, and logs method, route template, status and duration only.
- [ ] **Step 4: Run** `cargo test -p barrage-keeper`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(keeper): add the lock HTTP API`.

---

### Task 6: Live lock events

**Files:**
- Create: `services/keeper/src/events.rs`, `services/keeper/tests/events.rs`
- Modify: `services/keeper/src/api.rs`

**Interfaces:**
- Produces: `GET /v1/repos/{id}/events` (SSE), and

```rust
#[derive(Clone, Serialize)] #[serde(tag = "kind", rename_all = "snake_case")]
pub enum LockEvent {
    Locked { repo: Uuid, locks: Vec<LockRow> },
    Unlocked { repo: Uuid, locks: Vec<LockRow> },
    ForceUnlocked { repo: Uuid, locks: Vec<LockRow>, by: String, reason: String },
}
impl EventHub { pub fn new() -> Self; pub fn publish(&self, e: LockEvent); pub fn subscribe(&self) -> broadcast::Receiver<LockEvent>; }
```

SSE event names: `ready` (first message), `locks` (data is the `LockEvent`), `resync` (the client must list again).

- [ ] **Step 1: Write the failing tests** against a server on an ephemeral port.
  - `subscriber_sees_lock_and_unlock` in order, after `ready`.
  - `events_do_not_cross_repositories`: a subscriber of repository A receives nothing for B.
  - `failed_lock_publishes_nothing`: a 409 sends no event.
  - `slow_subscriber_gets_resync`: overflowing the buffer produces `resync`, not a silent gap.
  - `stream_ends_when_token_expires`: an identity expiring in 1 second ends the stream within 3 seconds.
  - `stream_ends_when_access_is_lost`: the fake access map changes to `None`; the stream ends at the next re-check (test interval 100 ms).
  - `stream_needs_a_token`: 401 without one.

- [ ] **Step 2: Run** `cargo test -p barrage-keeper --test events`. Expected: FAIL.
- [ ] **Step 3: Implement.** Use a `tokio::sync::broadcast` channel of capacity 1,024. Publish only after the transaction commits, and only when at least one row changed. Subscribe before sending `ready`. Send a keep-alive every 15 seconds and re-check access every 5 minutes (injectable for tests).

The channel lives in one process, so Keeper runs as a single replica. During a deploy overlap a client can miss an event; its 60-second poll (spec 10.1) corrects that.

- [ ] **Step 4: Run** `cargo test -p barrage-keeper`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(keeper): stream lock changes`.

---

### Task 7: Run it for real and document it

**Files:**
- Create: `services/keeper/README.md`, `services/keeper/tests/binary.rs`
- Modify: `docs/superpowers/plans/2026-12-23-gitgat-v2-roadmap.md` (split row 4 into 4a and 4b)

- [ ] **Step 1: Write the test** `binary_starts_migrates_and_reports_health`: start the built binary (`env!("CARGO_BIN_EXE_barrage-keeper")`) against an empty embedded database. `/healthz` returns 200 within 10 seconds, `/v1/repos/{uuid}/locks` without a token returns 401, and the captured output does not contain the database password.
- [ ] **Step 2: Run** `cargo test -p barrage-keeper --test binary`. Fix whatever fails.
- [ ] **Step 3: Write the README:** what Keeper does, the environment variable names (no values), how to run the tests, and that until 4b it refuses every repository.
- [ ] **Step 4: Run the full gate:** `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`. Expected: all pass.
- [ ] **Step 5: Commit** `docs(keeper): document the service and split plan 4`.

## Spec coverage

| Spec | Where |
|---|---|
| 9.2 lock model, unique constraint, 409 with owner | Tasks 1, 2, 5 |
| 9.6 force unlock with reason, audit | Tasks 3, 5 |
| 10.1 items 1, 2, 5 | Tasks 2, 3, 5, 6 |
| 10.2 API except `/v1/hooks/azure` | Tasks 5, 6 |
| 10.3 desktop token validation | Task 4 |
| 9.1 lockable check, 9.5, 10.1 items 3 and 4, 10.3 on-behalf-of and hooks, 10.4, 10.5 hosting, 10.6 reconcile | Plan 4b |

In 4a, Keeper accepts a lock on any valid path. It does not check that the file type is lockable, because that needs the repository's `.gitattributes` from Azure (4b).
