# Barrage Keeper

Keeper holds exclusive locks on files that cannot be merged. It checks the caller's Microsoft Entra
token, takes, lists, releases and force-releases locks over HTTP, keeps them in Postgres with an
audit trail, and streams lock changes to clients.

**Until Plan 4b it refuses every repository, so it protects nothing yet.** The repository permission
check denies everyone, nothing enrolls a repository, and there is no merge gate.

## Configuration

Only environment variables. An empty value counts as not set. The schema is migrated at start-up.

| Variable | Required | Meaning |
|---|---|---|
| `DATABASE_URL` | yes | Postgres connection URL. It holds a password and is never logged. The role must be able to create tables. |
| `ENTRA_TENANT_ID` | yes | UUID of the Entra tenant whose tokens are accepted. |
| `ENTRA_AUDIENCE` | yes | The audience (`aud`) a token must be issued for. |
| `AZDO_ORGANIZATION` | yes | The Azure DevOps organization whose locks this instance holds. |
| `PORT` | no | Port to listen on. Has a built-in default. |
| `LOG_LEVEL` | no | `error`, `warn`, `info`, `debug` or `trace`. Informational if unset or not recognised. |

## Tests

Keeper is its own Cargo workspace (sqlx and the SQLite library of Barrage Gate cannot share a lock
file), so run cargo from `services/keeper`:

```
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The first test run downloads a portable Postgres through `postgresql_embedded` into `target/`. No
installed database is needed.

One ignored test reads Microsoft's public signing keys over the network:

```
cargo test --lib reads_microsofts_published_keys -- --ignored
```

## Endpoints

All but `/healthz` need `Authorization: Bearer <token>`. `{id}` is the Azure DevOps repository GUID.
Errors are `{"error":{"code","message","conflicts"?}}`.

| Request | Does |
|---|---|
| `GET /healthz` | 200 if the database answers, 503 if not. |
| `GET /v1/repos/{id}/locks` | Lists locks, optionally filtered by `path_prefix` and `owner`. |
| `POST /v1/repos/{id}/locks` | Locks `paths`, all or none, with an optional `note`. 409 names the conflicts. |
| `DELETE /v1/repos/{id}/locks` | Releases the caller's own locks on `paths`. |
| `POST /v1/repos/{id}/locks/force-unlock` | Administrators only: releases `paths`, with a `reason`. |
| `GET /v1/repos/{id}/events` | Server-sent events: `ready`, then `locks`, or `resync`. |

### Events are hints

Events can arrive out of commit order, or be missed. The database decides who holds a lock. A client
opens the stream, waits for `ready`, and then lists. It lists again on `resync`, after reconnecting,
and every 60 seconds.

## Running

Keeper runs as a **single replica**: the event hub lives in one process, so a change made through
one instance is not announced by another.

### Before any deployment (Plan 4b)

- Limits for slow, idle and stalled connections, including a write timeout. Today a client that stops
  reading keeps its socket open.
- Real repository permissions in place of `DenyAll`.
