# Barrage Keeper

Keeper holds exclusive locks on files that cannot be merged. It checks the caller's Microsoft Entra
token, takes, lists, releases and force-releases locks over HTTP, keeps them in Postgres with an
audit trail, and streams lock changes to clients.

**For now it refuses every repository, so it protects nothing yet.** The repository permission check
denies everyone, nothing enrolls a repository, and there is no merge gate. That is the safe state to
deploy it in.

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

All but `/healthz` and `/v1/info` need `Authorization: Bearer <token>`. `{id}` is the Azure DevOps
repository GUID. Errors are `{"error":{"code","message","conflicts"?}}`.

| Request | Does |
|---|---|
| `GET /healthz` | 200 if the database answered the last check, 503 if not. |
| `GET /v1/info` | What a client needs to sign in: `service`, `api_version`, `tenant_id`, `audience`, `scope`. |
| `GET /v1/repos/{id}/locks` | Lists locks, optionally filtered by `path_prefix` and `owner`. |
| `POST /v1/repos/{id}/locks` | Locks `paths`, all or none, with an optional `note`. 409 `locked` names the conflicts. |
| `DELETE /v1/repos/{id}/locks` | Releases the caller's own `locks`, each `{"path","id"}`, all or none. |
| `POST /v1/repos/{id}/locks/force-unlock` | Administrators only: the same for anyone's `locks`, with a `reason`. |
| `GET /v1/repos/{id}/events` | Server-sent events: `ready`, then `locks`, or `resync`. |

A repository the caller may not read, or that Keeper does not know, is 404, like one that does not
exist.

`scope` is the name of the permission alone, `locks.readwrite`, as a token's `scp` holds it. A client
asks Entra for it together with the audience.

### Limits

| Limit | Value | Beyond it |
|---|---|---|
| Paths or locks in one request | 5,000 | 413 `too_large` |
| Request body | 2 MiB | 413 `too_large` |
| One path | 1,024 bytes | 400 `invalid_request` |
| `note` and `reason` | 500 characters | 400 `invalid_request` |
| One request, its body included | 10 seconds | 503 `unavailable` |
| Locks one person holds in one repository | 20,000 | 409 `lock_limit`, and nothing is locked |
| Requests of one person at once | 8 | 429 `too_many_requests` |
| Open event streams of one person | 16 | 429 `too_many_requests` |
| Request headers, or an idle connection | 75 seconds | closed |
| A write for which the peer makes no room | 30 seconds | closed |
| Open connections | 512 | they wait to be accepted |

- A person is the `oid` of a verified token. Nothing is counted by address: behind a proxy many people
  share few.
- A 429 has a `Retry-After` header, in seconds. A change counts until it is done, also when its request
  has already timed out or been given up.
- At the lock limit, locking again what one already holds still works.
- Requests by one person that take locks in the same repository run one after another.
- An event stream sends a comment every 15 seconds, so none of these limits cuts a quiet one.
- The peer makes room only by reading a good part of what is buffered (up to 130 KB when measured on
  Windows), so one that reads more slowly than that in 30 seconds is closed too.
- `/healthz` reads the result of a check made every 5 seconds on a database connection of its own. It
  can be about 7 seconds old.

### Lock ids

The `id` of a lock names one grant. Locking a path one already holds succeeds and gives it a new `id`
and `confirmed_at`; the rest stays, and it is not announced. A release only removes the lock it names:

- no lock on the path now: already released, ignored;
- another `id`: 409 `changed` with the current locks, and nothing is released;
- someone else's lock, unless forced: 403 `not_owner`, and nothing is released.

### Rules for clients

- 503, or a lost connection, on a change means the outcome is unknown: the change may still happen.
  List before believing either.
- 409 is `locked`, `changed` or `lock_limit`: go by the `code`. The last one names no conflicts.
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
token. Railway's proxy also ends any request, so any stream, after 15 minutes.

## Running

Keeper runs as a **single replica**: the event hub lives in one process, so a change made through
one instance is not announced by another.

It uses up to 11 database connections: 10 for requests and one for the health check. On SIGTERM or
Ctrl+C it ends the event streams, finishes running requests and stops, within 10 seconds. The platform
must allow it that long: Railway's draining time is zero unless set.

### Container image

The build context is the root of the repository, because Keeper needs `crates/barrage-core`:

```
docker build -f services/keeper/Dockerfile .
```

On Railway, set `RAILWAY_DOCKERFILE_PATH=services/keeper/Dockerfile` and leave the root directory at the
top of the repository. The image holds the binary on a distroless base without a shell, and runs as uid
65532. A file that the build newly needs must be added to the `Dockerfile` and to `.dockerignore`, which
lets nothing else through.

### Still open

- Real repository permissions in place of `DenyAll`, before the first repository is enrolled.
- SIGTERM has not been observed on Linux yet: check that a redeploy logs `shutting down`.
- No transaction-mode pooler in front of Postgres: the timeouts are session settings.
- Someone without a token can still take all 512 connections, for up to 75 seconds at a time. Only the
  proxy in front can tell such callers apart.
