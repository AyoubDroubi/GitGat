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
| `AZDO_ORGANIZATION` | yes | The Azure DevOps organization whose locks this instance holds. Case and surrounding spaces are ignored. |
| `PORT` | no | Port to listen on. 8080 if not set. |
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
| `POST /v1/repos/{id}/locks` | Locks `paths`, all or none, with an optional `note`. 409 `locked` names the conflicts. |
| `DELETE /v1/repos/{id}/locks` | Releases the caller's own `locks`, each `{"path","id"}`, all or none. |
| `POST /v1/repos/{id}/locks/force-unlock` | Administrators only: the same for anyone's `locks`, with a `reason`. |
| `GET /v1/repos/{id}/events` | Server-sent events: `ready`, then `locks`, or `resync`. |

A repository the caller may not read, or that Keeper does not know, is 404, like one that does not
exist.

Limits: 5,000 paths or locks and 2 MiB per request, 1,024 bytes per path, 500 characters for `note`
and `reason`, and 10 seconds per request. More entries or bytes are 413, a longer text or path is 400.

### Lock ids

The `id` of a lock names one grant. Locking a path one already holds succeeds and gives it a new `id`
and `confirmed_at`; the rest stays, and it is not announced. A release only removes the lock it names:

- no lock on the path now: already released, ignored;
- another `id`: 409 `changed` with the current locks, and nothing is released;
- someone else's lock, unless forced: 403 `not_owner`, and nothing is released.

### Rules for clients

- 503, or a lost connection, on a change means the outcome is unknown: the change may still happen.
  List before believing either.
- 409 `changed` means the lock is not the one you saw. List and decide again; do not just repeat the
  release with the new `id`.
- Compare `released` with what was asked for. If a lock changed hands while the release waited, the
  answer is 200 without that path, and the newer lock stays.
- Buffer events that arrive while a list is in flight, and apply them after it.
- An event `kind` you do not know means list again.

### Events are hints

Events can arrive out of commit order, or be missed. The database decides who holds a lock. A client
opens the stream, waits for `ready`, and then lists. It lists again on `resync`, after reconnecting,
and every 60 seconds. `resync` means that events were dropped, or that one was over 64 KiB.

A stream ends when its token expires or the caller loses access. The client reconnects with a new
token.

## Running

Keeper runs as a **single replica**: the event hub lives in one process, so a change made through
one instance is not announced by another.

### Before any deployment (Plan 4b)

- Limits for slow, idle and stalled connections, including a write timeout. Today a client that stops
  reading keeps its socket open.
- Limits per caller on concurrent requests, running changes and open streams.
- A cap on the locks one person can hold.
- `/healthz` isolated from the pool that serves requests.
- A test on Linux that sends the service a real SIGTERM.
- No transaction-mode pooler in front of Postgres: the timeouts are session settings.
- Real repository permissions in place of `DenyAll`.
