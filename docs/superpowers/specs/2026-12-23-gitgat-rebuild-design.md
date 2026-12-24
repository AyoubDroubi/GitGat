# Barrage Gate — Rebuild Design

Date: 2026-12-23
Status: Draft for owner approval
Owner: Ayoub Aldroubi

## 1. Intent

Barrage Gate is a native desktop version-control client, written in Rust, that
replaces day-to-day use of GitHub Desktop / VS Code's git panel / Visual Studio's
Git UI for teams that work with **unmergeable binary files** (Unreal Engine 5
`.uasset` / `.umap` / Blueprints, `.psd`, `.blend`, `.fbx`, unknown binaries).

Why it exists: two people editing the same binary file produce a conflict that
cannot be merged — one person's work is lost. Mainstream Git clients either have
no locking (GitHub Desktop, GitKraken, Sourcetree) or hide it (SmartGit). Azure
DevOps, the first forge we target, offers no documented, enforced file locking.
Barrage Gate makes **exclusive file locking a first-class, enforced workflow**, inside
a client that is light, modern, and pleasant to use.

Scope is version control only: Git operations, visualisation, locking, and the
forge features needed to get a change merged (PRs, their status). It is not an
IDE, not an asset browser, not a project-management tool.

The existing Barrage Gate (`main`, egui) is replaced, not refactored. A read-only review
found UI-thread blocking on every Git/forge call, client-only and partly
fail-open lock enforcement, and a control plane disconnected from real locks.
Selected pure logic is ported (section 12).

## 2. Users

First users (owner's reading, not yet confirmed): the owner's own Unreal team at
Shafaq Studio, on Azure DevOps, Windows workstations. Design choices favour that
team; nothing in the design prevents a later public release.

## 3. Goals

1. A user can clone/open a repo, see changes, stage, commit, branch, pull, push,
   browse history as a graph, and diff text and images — without the UI ever
   freezing, on repositories the size of a UE5 project (≈500k files, many GB of LFS).
2. Exclusive locking on Azure DevOps that is **enforced server-side**: a change to a
   lockable file cannot be merged into a protected branch unless the PR author held
   the lock on that file.
3. Lock state is visible everywhere a file appears (file tree, changes list,
   history), with owner and age, and refreshes in near real time.
4. Sign-in with Microsoft Entra; Barrage Gate never asks for or stores a PAT.
5. Provider-pluggable from day one: Azure DevOps first; GitHub, GitLab, Bitbucket
   later without changing the core.

## 4. Non-goals (v1)

- GitHub / GitLab / Bitbucket support (architecture allows it; not built in v1).
- Azure Pipelines UI, work items, notifications feed.
- Azure DevOps Server (on-prem). Cloud (`dev.azure.com`) only.
- Unreal Editor plugin (planned next phase; see 11).
- Organisation admin portal, RBAC beyond "repo admin", dashboards, analytics.
- Rebase/cherry-pick/stash UI beyond the minimum safe set in 8.
- macOS/Linux packaging (code stays cross-platform; Windows is the only shipped build).

## 5. Anti-goals (failure even if it "works")

- Two people can end up editing the same locked binary without one of them being
  stopped before merge.
- The UI freezes during fetch/push/status/login.
- Protection silently turns off (fail-open) when something errors, or because a
  user edited `.gitattributes` locally.
- The lock service becomes a second, contradictory source of truth that does not
  match what the merge gate checks.
- Barrage Gate stores tokens/PATs in plain files, logs, or the repo.
- Locking becomes so noisy (One-File-Per-Actor generating hundreds of locks) that
  people turn it off.

## 6. Constraints

- Rust (2024 edition), Windows-first.
- No secrets in the repo; refresh tokens only in the OS keychain.
- No GitHub Actions (existing owner decision). Lock service deploys via Railway's
  Git integration; desktop builds are made locally.
- Azure Repos + Git LFS works over HTTPS only (no SSH for LFS).
- Azure push limit 5 GB per push; LFS objects excluded.
- Azure DevOps legacy OAuth apps are closed to new registrations; global PATs stop
  working 2027-01-27. Auth must be Microsoft Entra.

## 7. Approaches considered

**A. Provider-native LFS locks only.** No server of ours; use `git lfs lock` against
Azure Repos. Rejected: Azure support for the LFS locking API is undocumented and
reports conflict (some succeed, others get "does not support the LFS locking
API"); and even when it works, Azure never rejects a push or merge for a locked
file — enforcement would be client-only.

**B. Our own lock service for every provider** (Anchorpoint model). One behaviour
everywhere, rich features. Cost: every team must run the service even on forges
that already lock; other tools (UE Git plugin, `git lfs locks`) can't see our locks.

**C. Hybrid — chosen.** A `LockBackend` trait in the client. On Azure DevOps the
backend is **Barrage Keeper** (ours), which is also the merge gate. On
GitHub/GitLab (later) the backend can be native LFS locks, keeping compatibility
with other tools. For v1 (Azure only) B and C are identical in what gets built;
C only keeps the door open.

Owner approved the lock-service direction on 2026-12-23.

## 8. Desktop client

### 8.1 Stack

| Concern | Choice | Reason |
|---|---|---|
| Shell | Tauri 2 | Highest visual ceiling, native Arabic/RTL, small installer (WebView2) |
| Frontend | Svelte 5 + TypeScript, Vite | Light, fast, used by GitButler for the same kind of app |
| Big lists | Virtualised rendering; Rust sends only the visible window | 500k-file trees, long histories |
| Commit graph | Lanes computed in Rust, drawn on `<canvas>` | Speed |
| Git reads | `gix` (gitoxide): history walk, refs, blobs, tree diffs | Fast, in-process |
| Git writes / network / status | system `git` CLI | gix lacks push/rebase/sparse/fsmonitor-aware status |
| LFS transfer | `git-lfs` CLI | It is the smudge/clean filter anyway |
| Async | tokio | |
| HTTP | reqwest (rustls default) | |
| Local DB | rusqlite (bundled) | Settings, recents, lock cache, operation journal |
| File watching | notify (debounced; overflow ⇒ full rescan) | |
| Secrets | keyring crate (Windows Credential Manager) | |
| Updates | Tauri updater plugin | |

Minimum Git for Windows version is pinned and checked at startup (builder picks
the exact version after the benchmark spike).

### 8.2 Workspace layout (Cargo workspace)

```
crates/
  barrage-core      domain types + rules, no I/O (paths, lock model, status model)
  barrage-process   async process runner: no shell, timeouts, cancellation,
                   GIT_TERMINAL_PROMPT=0, output redaction
  barrage-git       gix reads + git CLI writes; parsers (porcelain v2 -z, worktrees)
  barrage-lfs       git-lfs CLI wrapper, lockable-attribute resolution
  barrage-locks     LockBackend trait + ServiceLockBackend (+ LfsLockBackend later)
  barrage-forge     ForgeProvider trait + Azure DevOps REST implementation
  barrage-auth      Entra OAuth (auth code + PKCE, loopback; device-code fallback),
                   token refresh, keychain storage, git credential helper
  barrage-store     SQLite: recents, settings, lock cache, operation journal
  barrage-app       Tauri commands/events, app state, background job scheduler
ui/                Svelte app
lock-service/      axum + Postgres (section 9)
```

Rule: `barrage-core` depends on nothing; UI talks only to `barrage-app`; every Git,
LFS, HTTP call runs off the UI thread as a cancellable job that reports progress
through Tauri events.

### 8.3 v1 screens

1. **Repositories** — clone (HTTPS, Azure picker after sign-in), open local,
   recents.
2. **Changes** — working tree list with lock badges, stage/unstage, commit,
   discard (tracked files only), text diff, image diff (side-by-side + onion skin),
   binary metadata diff (size, hash) for `.uasset` etc.
3. **History** — commit graph, commit details, per-commit diff, file history.
4. **Branches** — list, create, switch (blocked when dirty), safe delete (`-d`),
   fetch / pull (ff-only) / push.
5. **Locks** — all locks in the repo (mine / others), filter by folder and owner,
   batch lock/unlock, request-unlock note, admin force-unlock with reason.
6. **Pull requests** — list, create, view status checks (including Barrage Gate's lock
   check), open in browser. Review/approve/complete stay in the browser in v1.
7. **Settings / Accounts** — Entra account, Git/LFS versions, performance flags
   applied to the repo.

Safety invariants ported from v1: ff-only pull; no force push; discard never deletes
untracked files; dirty tree blocks branch switch and reset; destructive actions
need typed confirmation; risky operations go to the journal.

### 8.4 Large-repo performance

On open, Barrage Gate offers to apply: `feature.manyFiles=true`, `core.fsmonitor=true`,
`core.untrackedCache=true`, index v4. Status uses `git status --porcelain=v2 -z`
with fsmonitor; gix status is benchmarked as an alternative in the spike and the
faster wins.

## 9. Locking

### 9.1 What is lockable

A file is lockable if `.gitattributes` **on the repo's default branch tip** marks it
`lockable` (e.g. `*.uasset filter=lfs diff=lfs merge=lfs -text lockable`).
Both the client and the service resolve this from the default branch — for every
purpose, including the PR check in 9.5 regardless of the PR's target branch —
never from the working tree, so a local edit to `.gitattributes` cannot remove
protection.

Because git-lfs's own `lfs.setlockablereadonly` follows the working tree's
`.gitattributes`, Barrage Gate sets `lfs.setlockablereadonly=false` and manages the
read-only flag itself from the default-branch rules and the lock list. A PR
that changes `.gitattributes` lock rules is flagged and requires a repo admin's
approval (status check fails with a reason until an admin overrides it).

Barrage Gate offers a "Protect file types" action that writes the patterns via a normal
commit/PR.

### 9.2 Lock model

- Lock = `(id, repository_id, path, owner_oid, owner_display_name, created_at, confirmed_at, note)`.
- `id` names one grant. When the owner locks the path again, the lock gets a new `id` and
  `confirmed_at`, and the rest stays.
- `path` is repo-relative, forward slashes, case-folded for comparison
  (Windows/UE are case-insensitive), original case kept for display.
- `owner_oid` is the Entra object ID — never a display name or git `user.name`.
- Uniqueness of `(repository_id, normalised_path)` is enforced by a database
  unique constraint; the losing request gets `409` with the current owner.
- Locks are not branch-scoped in v1 (one lock per path per repository). Branch-aware
  locks (Unity "Smart Locks" style) are a later phase.

### 9.3 Workflow (Perforce-style explicit checkout)

1. Lockable files are read-only on disk unless I hold the lock
   (`lfs.setlockablereadonly` semantics, applied by Barrage Gate).
2. I press **Lock** (single or batch, e.g. a folder or all of a level's
   `__ExternalActors__`). Before locking, Barrage Gate checks my copy of the file is at the
   remote default-branch version; if not, it refuses and offers to pull first
   (prevents locking a stale file).
   - **New files** (not on the default branch) can be locked by path; the staleness
     check is skipped. Barrage Gate offers to lock a new lockable file the moment it
     appears in Changes.
   - **Deletes** need the lock on the deleted path.
   - **Renames/moves** need locks on both the old and the new path.
3. File becomes writable; I edit, stage, commit, push, open a PR.
4. Barrage Gate's lock check on the PR passes because I hold every lock touched.
5. When the PR is **completed into the default branch**, the service releases the
   locks on the files that PR changed. PRs completed into any other branch release
   nothing (the change has not reached the default branch yet). I can also unlock
   manually at any time (with a warning if I have unpushed or un-merged changes to
   the file).

Auto-lock-on-first-edit (Anchorpoint model) is out of v1: with read-only files the
editor cannot save before a lock exists, so explicit Lock is the trigger. The
Unreal plugin (later) will prompt to lock when an asset is first dirtied.

### 9.4 Enforcement layers

| Layer | Where | Stops |
|---|---|---|
| 1. Read-only files | Client | Accidental edits in any tool |
| 2. Stage/commit gate | Client | Committing a lockable file without holding its lock (fail-closed if the service is unreachable) |
| 3. PR status check | Barrage Keeper + Azure branch policy | **Merging** a lockable change whose author does not hold the lock — works no matter which client made the commit |
| 4. Required status policy on the default branch, pinned to the service principal as the only authorised poster | Azure (configured once per repo) | Direct pushes (any required policy forces PRs) and spoofed statuses posted by anyone else |

Layers 3 and 4 are the guarantee. Layers 1–2 are early, friendly feedback.

Known gap: identities with Azure's "Bypass policies when pushing / completing
pull requests" permission can skip layers 3–4. Enrollment (10.4) lists every
identity holding those permissions on the repo and warns the admin; Barrage Gate does
not change Azure permissions itself.

### 9.5 Lock check rule (layer 3)

For the PR's latest iteration, take every changed path that is lockable per 9.1
(target branch's `.gitattributes`). The check **succeeds** only if each such path is
currently locked by the PR's author. The PR payload's `createdBy.id` is an Azure
DevOps identity ID, not an Entra object ID; the service resolves it to the Entra
`oid` through the Azure DevOps Identities API (`originId`) and caches the mapping.
Otherwise **fails** with a
list: `Content/Hero.uasset — not locked` / `— locked by Sara`.
Re-evaluated on every new iteration ("reset status on new changes") and when a
relevant lock changes.

### 9.6 Force unlock

Repository admins can force-unlock with
a mandatory reason. The previous owner is shown the event in Barrage Gate. Every
lock/unlock/force-unlock is appended to an audit table.

## 10. Barrage Keeper

### 10.1 Responsibilities (and nothing else)

1. Store locks and audit events.
2. Lock API for the desktop client.
3. Receive Azure DevOps service-hook events (PR created, updated, completed) and
   post the `barrage/lock-check` PR status.
4. Release locks on PR completion (9.3 step 5).
5. Push lock-change events to connected clients (Server-Sent Events) so badges
   update without polling; clients also poll every 60 s as a fallback.

### 10.2 API (v1)

```
GET    /v1/repos/{repoId}/locks?path_prefix=&owner=
POST   /v1/repos/{repoId}/locks            { paths: [...], note? }  → all-or-nothing
DELETE /v1/repos/{repoId}/locks            { locks: [{ path, id }] } → own locks
POST   /v1/repos/{repoId}/locks/force-unlock { locks, reason }       → admin
GET    /v1/repos/{repoId}/events            (SSE)
POST   /v1/hooks/azure                      (service hook receiver)
GET    /healthz   (serving)
GET    /readyz    (the database answers)
```

`repoId` is the Azure DevOps repository GUID. Batch lock is atomic: either all
paths lock or none, and the response names the conflicts. A release is atomic too and removes only
the locks it names by `path` and `id`: if a path now holds another lock, nothing is released and the
answer is `409` `changed` with the current ones.

### 10.3 Auth

- **Tenancy:** v1 is single-tenant — one Entra tenant, one Azure DevOps
  organisation, one deployment. Every table still carries `organization_id` so a
  later multi-org service does not need a schema rewrite.
- **Desktop → service:** the desktop's Entra access token issued for the Lock
  Service's own app registration (API scope `locks.readwrite`). The service validates
  signature (Entra JWKS), audience, issuer, and the configured tenant ID.
  Caller identity = token `oid`.
- **Service → Azure DevOps:** a service principal (Entra app with client secret or
  certificate, stored in Railway environment variables) added to the Azure DevOps
  organisation with permission to read repos/PRs and write PR statuses.
- **Azure → service hook:** Azure service hook with basic-auth credentials
  (stored as Railway variables) over HTTPS.
- Authorisation: Azure DevOps can only evaluate permissions for the identity that
  makes the call, so the service uses the **on-behalf-of** flow: it exchanges the
  caller's token for an Azure DevOps token and asks Azure DevOps, as the caller,
  whether they can read the repository (cached for 5 minutes). Repo admin = the
  caller holds Azure DevOps "Manage permissions" on that repository (same OBO
  check). This is the single definition of repo admin used in 9.6 and 10.4.

### 10.4 Repository enrollment

A repo admin enables locking from Barrage Gate (Repository → Settings → "Enable Barrage Gate
locking"). Barrage Gate calls the service, which:
1. records the repository,
2. creates the Azure service-hook subscriptions,
3. creates (or tells the admin how to create, if permissions are missing) one branch
   policy on the default branch: status check `barrage/lock-check` required, with the
   service principal as the only authorised identity and "reset on new changes" on.
   No reviewer policy is added — the team's existing review rules are untouched.
4. reports identities holding bypass-policy permissions (see 9.4).

### 10.5 Stack and hosting

Rust, axum, sqlx, Postgres. Hosted on Railway (service + Postgres) through Railway's
Git integration: a staging service deploys from `v2` during development; the
`production` branch is repointed to v2 only with the owner's explicit authorisation
(it is reserved per AGENTS.md). Migrations run on
start-up. Daily Postgres backups (Railway).

### 10.6 Failure behaviour

| Situation | Behaviour |
|---|---|
| Service unreachable | Desktop shows cached locks marked "stale"; Lock/Unlock disabled; stage/commit of lockable files blocked; everything else works |
| Service down while a PR is open | Status stays pending/failed → merge blocked until it is back (fail-closed) |
| Token expired | Silent refresh; if refresh fails, prompt sign-in; never downgrade protection |
| Hook event missed | Every 10 minutes the service reconciles open PRs (re-posts status) and PRs completed in the last 24 h (releases any locks not yet released) |

## 11. Phases

0. **Spikes (before code is kept):**
   a) Azure Repos LFS: confirm push/pull of LFS over HTTPS with an Entra token
      through Barrage Gate's credential helper.
   b) Large-repo benchmark on a real UE5 project: `git status` (+fsmonitor) vs gix
      status, history walk, initial tree load. Sets the performance budget.
   c) Tauri list of 500k rows with Rust-side windowing at 60 fps.
1. **Core client:** workspace, process runner, auth, repos, changes, commit,
   branches, sync, history graph, diffs. Usable without locking.
2. **Barrage Keeper + locking in the client:** API, enrollment, read-only, badges,
   Locks screen, stage/commit gate, PR status check, release on merge, force unlock.
3. **Azure PRs:** list/create/status in the client.
4. **Ship:** Windows installer, auto-update, crash reporting, docs.
Later: Unreal Editor plugin (lock prompt on dirty, badges in Content Browser via the
Barrage Keeper API), GitHub/GitLab providers with `LfsLockBackend`, branch-aware locks,
soft locks.

## 12. Ported from Barrage Gate v1

Pure logic with its tests, adapted: Azure/GitHub remote URL parsers (add
`%`-decoding), porcelain v2 parser (switch to `-z`), worktree parser, conflict-marker
detection, credential redaction, the safety invariants in 8.3, and the reasoning in
`docs/LOCKING-ARCHITECTURE.md` (with the lock authority changed to the Barrage Keeper).
Everything else — `ui.rs`, `ProcessRunner`, the match-per-method forge, the
control-plane and its migrations, the CI YAML, the certification docs — is discarded.

## 13. Repository and branches

v2 is developed in this repository on a new branch `v2`, starting from an empty tree
with this document carried over. v1 remains on `main` until v2 reaches phase 1 and the
owner approves replacing it. Layout: Cargo workspace at the root, `ui/`,
`lock-service/`, `docs/`.

## 14. Calls made by the designer (owner to check)

- Windows-only shipping, Azure cloud only, no on-prem.
- Explicit Lock (Perforce style), not auto-lock-on-edit.
- Locks release on PR completion, not on push.
- Locks are repository-wide, not per-branch, in v1.
- Force unlock by Azure project administrators, with reason and audit.
- PR review/approve/complete stays in the browser in v1.
- Tauri + Svelte for UI (GPUI was the runner-up).
- Barrage Keeper on Railway with Postgres; staging deploys from `v2`.
- Single tenant / single Azure DevOps org in v1 (schema ready for more).
- New files lockable by path; renames need both paths locked.
- Lock rules always read from the default branch; locks release only on PRs
  completed into the default branch.
- No reviewer policy added; only the `barrage/lock-check` status policy.
- Repo admin = Azure DevOps "Manage permissions" on the repo.
- Team workflow unknown → assume artists may commit straight to `main` today, so
  phase 2 includes a one-click **Submit** (create branch → push → open PR with
  auto-complete) for lockable changes.
- Assume the Azure DevOps org is backed by an Entra (work) tenant and the owner can
  register apps and grant admin consent; spike 0a verifies this first.
- Assume some users may already run Unreal's Git/LFS plugin; Barrage Gate detects it in
  the project's `.uproject`/plugin config and warns that both must not manage
  read-only flags/locks at the same time.
- Owner confirmed (2026-12-23): Barrage Keeper and its Postgres run on Railway
  (Railway-managed Postgres). Full roadmap (all phases in 11), not only the MVP.

## 15. Left to the builder

Exact crate versions, Svelte component library and visual design system, graph
layout algorithm, SQLite schema, Postgres schema details beyond 9.2, SSE vs WebSocket
detail, logging/telemetry library, installer technology details, test framework
layout.
