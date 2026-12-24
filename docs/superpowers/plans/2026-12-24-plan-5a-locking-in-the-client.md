# Locking in the Client (Plan 5a) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Status: draft. The owner has not approved it. No code may start before that.**

**Goal:** Barrage Gate and `barrage` can take, show, respect and release Barrage Keeper locks, proven against a real Keeper with test accounts, before anything from Azure is needed.

**Architecture:** A new crate, `barrage-locks`, holds the HTTP client, the live lock list and the rules of what may be committed. Gate and the command line both use it, so they cannot disagree. Who the person is and which repository this is come through two traits; 5a has only test implementations of them, 5b adds Microsoft Entra and Azure DevOps.

**Tech Stack:** Rust 2024, reqwest (rustls), tokio, rusqlite (existing store), Tauri 2, Svelte 5. Tests run the real Keeper on its embedded Postgres.

**Spec:** `docs/superpowers/specs/2026-12-23-gitgat-rebuild-design.md` (9.1 to 9.4, 9.6, 10.6) and `docs/superpowers/specs/2026-12-24-link-assets-cli-design.md` (2, 3, 4), which wins where they differ.

## Why this comes in parts

The roadmap has 4b (Keeper on Azure) before 5 (locking in the client). 4b waits for an Azure organisation, a test repository and two Entra app registrations. Most of 5 does not, in the same way 4a did not.

| Part | Contains | Needs from the owner | Protects files? |
|---|---|---|---|
| **5a (this plan)** | Lock client, live list, read-only files, stage and commit gate, Assets screen, CLI commands. Hidden in released builds | Approval of this plan | No |
| 0 and 4b | Real permissions in Keeper, enrolment, `barrage/lock-check`, release on merge | Azure organisation, test repository, two Entra registrations, approval for each Railway change | Merges, yes |
| 5b | Entra sign-in, repository GUID from Azure, linking screen switched on, trial by two people | The same, and a second person for the trial | Yes, end to end |

**After 5a nothing is protected yet.** What stops a bad merge is the check in 4b.

## Decisions for the owner

1. **Do 5a before Azure is ready?** Recommended: yes. Otherwise all locking work waits for the Entra registrations.
2. **Keeper cannot be reached: may a person still commit protected files?** The spec says no. Recommended: keep it. Everything else in Gate goes on working, and files that are not protected can be committed.
3. **Files a person has already changed when locking is switched on.** Recommended: Gate lists them and offers to lock them. It never reverts them or makes them read-only.

## Settled after the review of 2026-12-24

An independent review of Tasks 1 and 2 and of this plan found the gaps below. **Where this section and a task differ, this section wins.** Each point gets its test in the task it names.

1. **Never lock an old copy (Tasks 4, 5).** The order is: take the lock, fetch the default branch, compare, and give the lock back if the copy is old. Fetching first is not enough: a teammate can merge between the check and the lock. If the fetch fails, the lock is given back too, and the message says that the server could not be asked.
2. **What "old" means (Task 4).** Not "the disk differs from the default branch": that refuses everyone who has already edited the file, and pulling would not help them. A copy is old if the default branch changed the file after the point where the current branch left it: its blob at `merge-base(HEAD, default)` differs from its blob at the default branch, and the one at `HEAD` differs from it too. The disk is not read, so LFS pointers need no filter. `may_lock(default_branch_blob, disk_blob)` becomes `may_lock(at_default: Option<&str>, at_merge_base: Option<&str>, at_head: Option<&str>)`.
   - Tests: Omar has not fetched since Sara merged: refused, and his grant is gone. Omar has edited the file and nobody else has: allowed. Sara on a branch with a committed change: allowed. A new file: allowed. The fetch fails: refused, nothing stays locked.
3. **One computer at a time (Tasks 3, 4, 5, 6).** Keeper knows the person, not the computer. So each clone remembers the ids of the grants it took (table `own_grant (repo_root, lock_id, taken_with)`, `taken_with` is `gate` or `cli`). A lock is "mine here" only if its id is among them. Mine but taken elsewhere: the file is read-only here, a commit of it is refused, and the text is "You hold this on another computer". "Move the lock here" locks again: that gives a new id, so the other clone loses it at its next list, and its commits at once, because a commit asks Keeper. **The owner may change this**; the other way is to let both computers write and merge by hand.
   - `barrage lock` of a file that this clone already holds succeeds and says since when. `barrage unlock` refuses a grant with `taken_with = gate` unless `--taken-in-gate` is given: an agent must not end the lock its person is working under.
4. **After a lost answer (Tasks 5, 6).** Keeper may finish after the client has listed, so one list proves nothing. Repeat the same request instead, for at most 30 seconds: `lock` is safe to repeat for its owner, `unlock` names its grant. Until one is answered the state is "not known yet", flags stay as they are and commits of the file are refused.
5. **One flag update at a time (Task 3).** They run one after the other, each with the newest snapshot, and one that is waiting is replaced by a newer one. Also once when a repository is opened, for what a crash left.
6. **Another account (Task 5).** Signing in as somebody else drops the `LiveLocks` and starts a new one: `me` changes only when a list is published.
7. **After every lock, unlock and `Changed`, `refresh()` (Task 5).** Locking again gives a new id that Keeper does not announce.
8. **`Connected` can be old (Task 4).** Staging also looks at `fetched_at`: older than two minutes, it asks Keeper first.
9. **Unlock before the merge (Task 5).** Unlock asks once more if a commit that changes the file is not on the default branch yet, not only if it is not pushed: the next person would start from the version before it.
10. **Push is not refused.** A commit made under a lock that was forced away later can still be pushed to a branch. The check in 4b stops its merge. `docs/LOCKING-ARCHITECTURE.md` promises a check at push; correct it in Task 7.
11. **Clocks (Task 5).** Lock times are Keeper's, `fetched_at` and `since` are this computer's. An age is never shown as negative. In 5b the token is renewed before it expires.
12. **The store.** A development build uses `<app data>/dev`, so it cannot make the installed app's database too new. A release that contains this work cannot be undone by installing 0.1.1 again; its notes must say so.

## Global Constraints

- `unsafe_code = "forbid"`, `rust-version` 1.98, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, at the root and in `services/keeper`. In `apps/desktop/ui`: `npm test`, `npm run check`, `npm run build`.
- Keeper itself does not change in 5a, only its tests may. No deployment, no Railway change.
- Lockability comes from the default branch's tree, never from the working tree (`barrage_lfs::lockable_paths`). If it cannot be read, protected actions are refused.
- Paths are compared by `RepoPath::key()` and shown as they are spelled.
- Identity is the token's `oid`, never a name.
- Tokens stay in memory: never in SQLite, the journal, logs, errors or `Debug` output.
- Only `https` addresses, except loopback.
- A repository that is not linked behaves exactly as today: no read-only flags, no gate, no requests.
- Events are hints. After `ready`, on `resync`, after reconnecting and every 60 seconds the client lists again.
- 503 or a lost connection on a change means the outcome is unknown: list before saying anything.
- Limits of Keeper: 5,000 paths and 2 MiB per request, 8 requests of one person at once.
- No commit, push or release without the owner's approval.

## Review Focus

1. **The network drops while locking.** Gate must not say "locked" or "not locked" until it has listed again. (Task 1)
2. **A teammate's lock is taken or forced away while I commit.** The gate asks Keeper at that moment and does not trust the list on screen. (Task 4)
3. **A file has unsaved or uncommitted work when its lock goes away.** The work is never reverted, and the file stays writable until it is clean. (Task 3)
4. **A pull or switch replaces read-only files.** It must succeed, and the flags must be right afterwards, also when it stops half way. (Task 3)
5. **Another repository is opened while a lock request runs.** Its answer must not appear in, or set flags in, the new one. (Task 5)

## File Structure

```
crates/barrage-locks/
  src/lib.rs        exports
  src/address.rs    KeeperAddress: which addresses are accepted
  src/client.rs     KeeperClient: one method per endpoint
  src/error.rs      LockError
  src/sign_in.rs    trait TokenSource, trait RepoIdentity
  src/live.rs       LiveLocks: list, events, polling, state
  src/gate.rs       what needs a lock, and who holds it
  src/files.rs      which files are read-only
crates/barrage-store/src/{lib,migrations}.rs   lock id and note in the cache, linked address
crates/barrage-git/src/tree.rs                 blob ids of paths in a tree
apps/desktop/src-tauri/src/api/locks.rs        commands for the UI
apps/desktop/ui/src/lib/stores/locks.svelte.ts live state in the UI
crates/barrage-cli/src/commands.rs             lock, unlock, locks
services/keeper/tests/client.rs                barrage-locks against the real Keeper
```

`barrage-locks` must not depend on `barrage-store`: rusqlite and sqlx cannot share a lock file, and `services/keeper/tests/client.rs` needs the crate as a dev-dependency.

---

### Task 1: Talk to Keeper

**Files:**
- Create: `crates/barrage-locks/{Cargo.toml,src/lib.rs,src/address.rs,src/client.rs,src/error.rs,src/sign_in.rs}`
- Test: `services/keeper/tests/client.rs`; modify `services/keeper/Cargo.toml` (dev-dependency)

**Interfaces:**
- Produces:

```rust
pub struct KeeperAddress(/* private */);
impl KeeperAddress { pub fn parse(raw: &str) -> Result<Self, LockError>; pub fn host(&self) -> &str; }

#[async_trait] pub trait TokenSource: Send + Sync { async fn token(&self) -> Result<Token, LockError>; }
#[async_trait] pub trait RepoIdentity: Send + Sync { async fn repo_id(&self) -> Result<Uuid, LockError>; }
pub struct Token { /* private; Debug prints [redacted] */ }

pub struct HeldLock { pub id: Uuid, pub path: RepoPath, pub owner_oid: Uuid, pub owner_name: String,
                      pub note: Option<String>, pub created_at: i64, pub confirmed_at: i64 }

pub enum LockError { Address, SignInNeeded, NoAccess, Offline, OutcomeUnknown, LockedByOthers(Vec<HeldLock>),
                     Changed(Vec<HeldLock>), NotOwner(Vec<HeldLock>), TooMany, Limit, Refused(String) }

impl KeeperClient {
    pub fn new(address: KeeperAddress, tokens: Arc<dyn TokenSource>) -> Self;
    pub async fn info(&self) -> Result<KeeperInfo, LockError>;            // sends no token
    pub async fn list(&self, repo: Uuid) -> Result<Vec<HeldLock>, LockError>;
    pub async fn lock(&self, repo: Uuid, paths: &[RepoPath], note: Option<&str>) -> Result<Vec<HeldLock>, LockError>;
    pub async fn unlock(&self, repo: Uuid, locks: &[HeldLock]) -> Result<Vec<HeldLock>, LockError>;
    pub async fn force_unlock(&self, repo: Uuid, locks: &[HeldLock], reason: &str) -> Result<Vec<HeldLock>, LockError>;
}
```

- [ ] **Step 1: Failing tests.** In `address.rs`: `https://keeper.example.com` is accepted; `http://keeper.example.com`, an address with a user name or password, and `file:///x` are `LockError::Address`; `http://127.0.0.1:8080` is accepted.
  In `services/keeper/tests/client.rs`, over a real listener with `FakeVerifier` and `FakeAccess`:
  - `sara_locks_and_omar_sees_who_has_it`: Omar's `lock` is `LockedByOthers` with `owner_name == "Sara"`, and nothing of his batch is locked.
  - `a_release_names_the_grant`: Sara locks twice and releases with the first `HeldLock`: `Changed`, and the lock stays.
  - `a_dropped_answer_is_unknown`: a proxy closes the connection after the request was sent: `OutcomeUnknown` for `lock` and `unlock`, `Offline` for `list`.
  - `a_redirect_is_not_followed`: a 302 to another host gives `Refused`, and that host sees no request.
  - `no_token_in_text`: `format!("{:?} {}", error, error)` never contains the token.
- [ ] **Step 2: Run** `cargo test --test client` in `services/keeper`. Expected: FAIL, the crate is missing.
- [ ] **Step 3: Implement.** Redirects off, connect limit 5 s, request limit 15 s (Keeper's own is 10 s). `401` is `SignInNeeded` after one retry with a new token; `404` is `NoAccess`; `429` waits for `Retry-After` once; `503` is `OutcomeUnknown` on a change and `Offline` on a read. Batches over 5,000 paths are refused as `Limit`, not split: a split batch is not all or none.
- [ ] **Step 4: Run** the same command and the root checks. Expected: PASS.
- [ ] **Step 5: Commit** `feat(locks): client for Barrage Keeper` (after approval).

### Task 2: A live list that knows how old it is

**Files:**
- Create: `crates/barrage-locks/src/live.rs`
- Modify: `crates/barrage-store/src/{lib,migrations}.rs`
- Test: `services/keeper/tests/client.rs`, `crates/barrage-store/src/tests.rs`

**Interfaces:**
- Produces:

```rust
pub enum LinkState { NotLinked, SignInNeeded, Connecting, Connected, Offline { since: i64 }, NoAccess }
pub struct Snapshot { pub state: LinkState, pub me: Option<Uuid>, pub locks: Arc<[HeldLock]>, pub fetched_at: Option<i64> }
impl LiveLocks {
    pub fn start(client: KeeperClient, repo: Uuid, first: Option<Snapshot>) -> Self;  // ends when dropped
    pub fn snapshot(&self) -> Snapshot;
    pub fn changed(&self) -> watch::Receiver<Snapshot>;
    pub async fn refresh(&self) -> Result<Snapshot, LockError>;   // asks Keeper now
}
```

- Store: migration adds `id`, `note` and `confirmed_at` to `lock_cache` and empties it. New table `keeper_link (repo_root text primary key, address text not null, repo_id text)`.

- [ ] **Step 1: Failing tests.** Omar's list shows Sara's lock within 2 s of it being taken. An `unlocked` event with an id that is not on the list causes a new list, not a removal. An unknown event `kind` causes a new list. When Keeper stops, the state is `Offline` and the old locks stay; when it is back, `Connected`, and a lock taken in between is there. An event that arrives during a list is applied after it. Store: an existing 0.1.1 database opens and keeps recents and settings.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.** Open the stream, wait for `ready`, then list. Reconnect after 1, 2, 4 … 60 s with jitter. The stream ending after 15 minutes is normal (Railway's proxy) and never shows as `Offline` if the reconnect succeeds.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(locks): live lock list with offline state`.

### Task 3: Read-only files

**Files:**
- Create: `crates/barrage-locks/src/files.rs`
- Modify: `crates/barrage-git/src/update.rs`
- Test: `crates/barrage-locks/tests/files.rs`

**Interfaces:**
- Consumes: `barrage_lfs::{lockable_paths, set_read_only}`, `Snapshot`.
- Produces: `pub async fn apply(git: &GitCli, locks: &Snapshot, cancel) -> Result<Applied, GitError>`; `Applied { read_only: usize, writable: usize, kept_changed: Vec<RepoPath>, failed: Vec<(RepoPath, String)> }`; `pub async fn release_all(git: &GitCli, cancel) -> Result<Applied, GitError>`.

| File | Flag |
|---|---|
| Not lockable | Never touched |
| Lockable, locked by me | Writable |
| Lockable, not mine, unchanged | Read-only |
| Lockable, not mine, but changed or untracked | Left as it is, and listed in `kept_changed` |
| Any, when the repository is unlinked | Writable again (`release_all`) |

- [ ] **Step 1: Failing tests,** one for each row, and: `a_pull_replaces_a_read_only_file` (the pull succeeds, the new content is there, the file is read-only again); the same for switch and discard; `a_pull_that_stops_half_way_leaves_the_flags_right`; offline keeps my files writable.
- [ ] **Step 2: Run** `cargo test -p barrage-locks --test files`. Expected: FAIL.
- [ ] **Step 3: Implement.** Apply after linking, when the list changes, and after every pull, switch and discard, whether it succeeded or not.
- [ ] **Step 4: Run.** Expected: PASS. On 50,000 files `apply` with nothing to change takes under 2 s.
- [ ] **Step 5: Commit** `feat(locks): keep files read-only that I have not locked`.

### Task 4: The gate before stage and commit

**Files:**
- Create: `crates/barrage-locks/src/gate.rs`
- Modify: `crates/barrage-git/src/tree.rs`, `apps/desktop/src-tauri/src/api/changes.rs`, `crates/barrage-cli/src/{commands,codes}.rs`
- Test: `crates/barrage-locks/tests/gate.rs`, `apps/desktop/src-tauri/tests/`, `crates/barrage-cli/tests/cli.rs`

**Interfaces:**
- Produces:

```rust
pub struct Missing { pub path: RepoPath, pub held_by: Option<HeldLock> }   // None: nobody holds it
pub async fn missing_locks(git: &GitCli, changes: &[FileChange], locks: &Snapshot, cancel) -> Result<Vec<Missing>, GitError>;
/// `None`: the file is not there. A new file may always be locked.
pub fn may_lock(default_branch_blob: Option<&str>, disk_blob: Option<&str>) -> Result<(), Stale>;
```

- `GitCli::tree_blobs(&self, tree: &str, paths: &[RepoPath], cancel) -> Result<HashMap<RepoPath, String>, GitError>`.
- Error kinds in Gate and CLI: `lock_needed` (exit 3) and `locks_unavailable` (exit 4), both naming the files.

- [ ] **Step 1: Failing tests.** A changed `Hero.uasset` nobody locked: `Missing { held_by: None }`. Locked by Sara: named. Mine: nothing missing. A deletion needs its lock. A rename needs both paths. `hero.uasset` against a lock on `Hero.uasset` is the same file. A staged file whose content equals the default branch's needs no lock, so concluding a merge from the default branch works. A lock forced away one second before the commit: refused, although the last snapshot still shows it. Keeper stopped: a protected file is `locks_unavailable`, and a commit of `README.md` alone succeeds. "Stage all" leaves files without a lock out and says which.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement.** Stage reads the snapshot. Commit calls `refresh()` first if a protected file is staged. There is no way round it in Gate or the CLI, in the same way there is no force push.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(locks): refuse to commit protected files without their lock`.

### Task 5: Locks in the Assets and Changes screens

**Files:**
- Create: `apps/desktop/src-tauri/src/api/locks.rs`
- Modify: `apps/desktop/src-tauri/src/{commands,lib,state}.rs`, `apps/desktop/src-tauri/src/api/{assets,repo}.rs`, `apps/desktop/ui/src/lib/{api,types,mock,messages}.ts`, `apps/desktop/ui/src/lib/stores/{locks,assets}.svelte.ts`, `LockBadge.svelte`, `AssetFilters.svelte`, `Rail.svelte`, the Assets, Changes and Settings screens
- Test: `apps/desktop/src-tauri/tests/api_locks.rs`, vitest beside each store and component

**Interfaces:**
- Commands: `lock_state`, `lock_paths(paths, note)`, `unlock_paths(paths)`, `force_unlock(paths, reason)`, `link_keeper(address)`, `unlink_keeper`. Event `locks-changed` carries the repository's generation.
- Replaces the mock-only `MockLock`, `MockLockOwner` and `LockFilter` types by real ones of the same look.

- [ ] **Step 1: Failing tests.** Locking a selection is all or none, and a conflict names the owner and the file. An old copy of a file is refused with "Pull first". Unlock with work that is not pushed asks once more. An answer for a repository that is no longer open changes nothing. An address from `.barrage.toml` is contacted only after the person agrees to the host by name. Offline: the last locks are shown with their age, and Lock and Unlock are disabled with the reason. In a released build without sign-in, no lock control is shown.
- [ ] **Step 2: Run** `cargo test -p barrage-gate` and `npm test`. Expected: FAIL.
- [ ] **Step 3: Implement** the boards of the page "Planned locks with Keeper" in the canvas "Barrage Gate Design" (https://claude.ai/artifact/Gi1AefJSSgSzcoaUnm8gMm), with the owner's comments on them. A state without a board gets one first.
- [ ] **Step 4: Run.** Expected: PASS. Then try it in the real window with two test accounts on two clones.
- [ ] **Step 5: Commit** `feat(desktop): lock and unlock assets`.

### Task 6: Locks on the command line

**Files:**
- Modify: `crates/barrage-cli/src/{args,commands,codes,describe,doctor}.rs`
- Test: `crates/barrage-cli/tests/cli.rs`

**Interfaces:**
- `barrage locks [--mine] [--folder <path>]`, `barrage lock <paths…> [--note <text>]`, `barrage unlock <paths…>`. No force-unlock: an agent should not be able to take away someone's lock in one call.
- Codes: `not_linked`, `sign_in_needed`, `locked` (3), `lock_needed` (3), `locks_unavailable` (4), `outcome_unknown` (4).

- [ ] **Step 1: Failing tests.** `lock` on a file Sara has: exit 3, JSON code `locked`, with her name and the path. `describe` lists the commands only in builds that can sign in. `doctor` reports the link state.
- [ ] **Step 2: Run** `cargo test -p barrage-cli`. Expected: FAIL.
- [ ] **Step 3: Implement.** **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(cli): lock, unlock and locks`.

### Task 7: Two people, one file

**Files:**
- Create: `services/keeper/tests/two_people.rs`
- Modify: `docs/HANDOVER.md`

- [ ] **Step 1: One test through the whole of 5a.** Two clones, Sara and Omar, the real Keeper. Sara locks `Content/Hero.uasset`: her copy is writable, Omar's stays read-only and shows her name. Omar's commit of it is refused. Sara commits, pushes and unlocks. Omar cannot lock it until he pulls, and can afterwards.
- [ ] **Step 2: Run** all checks, at the root, in `services/keeper` and in `apps/desktop/ui`. Expected: PASS.
- [ ] **Step 3: An independent review** of the whole branch. Anything that can lose work, damage a file or touch the wrong repository blocks.
- [ ] **Step 4: Commit** `docs: locking in the client, not yet linked to Azure`.

## Left out of 5a

- Sign-in, the repository's GUID and the switch that shows all this to people: 5b.
- Blocking a merge, release on merge, the list of past forced releases: 4b.
- Locking by itself on the first edit, locks per branch, the Unreal plugin: later, as in the spec.
