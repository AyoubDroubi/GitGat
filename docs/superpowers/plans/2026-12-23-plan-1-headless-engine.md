# Barrage Gate — Plan 1: Headless Engine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Cargo workspace on branch `v2` containing the UI-free engine of Barrage Gate — domain types, a safe async process runner, a Git adapter (gix reads + git CLI writes), LFS lockability/read-only handling, and the local SQLite store — fully covered by unit and temp-repo integration tests.

**Architecture:** Pure rules live in `barrage-core` (no I/O). `barrage-process` is the only place that spawns processes. `barrage-git` and `barrage-lfs` build on it; `barrage-store` is independent. Nothing here knows about Tauri, HTTP, or Azure — later plans add those crates on top.

**Tech Stack:** Rust 1.98.1 (edition 2024), tokio, tokio-util (`CancellationToken`), process-wrap (job objects / process groups), gix, rusqlite (bundled), thiserror, tempfile (dev).

**Spec:** `docs/superpowers/specs/2026-12-23-gitgat-rebuild-design.md` (roadmap: `docs/superpowers/plans/2026-12-23-gitgat-v2-roadmap.md`)

## Global Constraints

- Rust toolchain pinned to `1.98.1`, edition `2024`, components `clippy`, `rustfmt`.
- Every task passes `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` before its commit.
- No shell: processes are spawned with separate arguments only.
- Every git invocation runs with `GIT_TERMINAL_PROMPT=0` and never blocks on input.
- Pull is fast-forward only. No force push exists anywhere. Branch delete uses `-d` only.
- Discard never deletes untracked files. Dirty worktree (tracked changes) blocks branch switching.
- Lockability is resolved from the default branch tree, never from the working tree. `lfs.setlockablereadonly` is set to `false`; Barrage Gate manages read-only flags itself.
- Lock path comparison is case-insensitive; original case is kept for display.
- No tokens, PATs, or secrets in code, config, tests, or SQLite.
- No GitHub Actions; nothing under `.github/workflows/`.
- Owner rule: commits need the owner's explicit approval. The executor asks once at the start of execution for approval to commit locally on `v2`; nothing is pushed in this plan.
- Minimum Git version: 2.45 (needed for `check-attr --source`); checked by `GitCli::open`.

## Review Focus

1. **Paths with spaces, Unicode (Arabic), quotes, and leading dashes** — status/stage/discard must handle them exactly; `-z` parsing and `--` separators. Test: Task 6 and Task 7 integration tests use `Content/مستوى 1/-Hero "v2".uasset`.
2. **A remote that wants credentials** — fetch/push must fail fast with a clear error, never hang. Test: Task 5 (timeout + prompt-free env) and Task 8 (push to an `https://127.0.0.1:9/` remote returns an error within the timeout).
3. **Case-only differences on Windows** (`content/hero.uasset` vs `Content/Hero.uasset`) — same lock key. Test: Task 2.
4. **Discarding a read-only lockable file** — must restore content and leave the file read-only state managed by Barrage Gate, not crash. Test: Task 10.
5. **Empty repository / unborn HEAD and missing `origin/HEAD`** — history returns empty, default-branch lookup returns a typed error with the fix hint. Test: Task 9.

---

### Task 1: Branch, toolchain, and workspace skeleton

**Files:**
- Create: `Cargo.toml` (workspace), `rust-toolchain.toml`, `.gitignore`, `crates/barrage-core/Cargo.toml`, `crates/barrage-core/src/lib.rs`, same pair for `barrage-process`, `barrage-git`, `barrage-lfs`, `barrage-store`
- Modify: `README.md`, `AGENTS.md` (v2 rules)

**Interfaces:**
- Produces: crate names `barrage-core`, `barrage-process`, `barrage-git`, `barrage-lfs`, `barrage-store`; workspace-level `[workspace.dependencies]` for all shared deps.

- [ ] **Step 1: Install Rust if missing** — `cargo` is not on PATH on the owner's machine. Run `winget install Rustlang.Rustup`, then `rustup toolchain install 1.98.1 --component clippy rustfmt`. Ensure MSVC Build Tools (C++ workload) exist; install with `winget install Microsoft.VisualStudio.2022.BuildTools` plus the "Desktop development with C++" workload if `cargo build` reports `link.exe` missing.
- [ ] **Step 2: Create branch** — `git status` on `main` must be clean apart from the untracked `docs/superpowers/`. Run `git switch --orphan v2` (on Git 2.53 this starts with an empty index and removes tracked files from the working tree; untracked `docs/superpowers/` survives), then `git checkout main -- docs/LOCKING-ARCHITECTURE.md docs/SECURITY-THREAT-MODEL.md`. Expected: `git ls-files` lists only those two docs; `docs/superpowers/` is present untracked. `main` is untouched.
- [ ] **Step 3: Write workspace files** — root `Cargo.toml` with `resolver = "3"`, `members = ["crates/*"]`, `[workspace.package] edition = "2024", rust-version = "1.98"`, `[workspace.lints.rust] unsafe_code = "forbid"`, `[workspace.lints.clippy] all = "warn"`. Each crate `lints.workspace = true`. `.gitignore`: `/target`, `*.db`, `node_modules/`.
- [ ] **Step 4: Update AGENTS.md / README.md** — AGENTS.md for v2: active branch `v2`; `main` holds v1 until replaced; `production` reserved; spec + roadmap paths; keep the "No GitHub Actions" section verbatim; keep safety invariants from Global Constraints. README: one paragraph from spec §1 and the develop commands.
- [ ] **Step 5: Verify** — Run: `cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`. Expected: all succeed, 0 tests.
- [ ] **Step 6: Commit** — `git add -A && git commit -m "chore(v2): start v2 workspace from the rebuild design"`

### Task 2: `RepoPath` — normalised repository paths

**Files:**
- Create: `crates/barrage-core/src/path.rs`
- Modify: `crates/barrage-core/src/lib.rs`

**Interfaces:**
- Produces: `pub struct RepoPath` (`Clone, Debug`; `PartialEq/Eq/Hash/Ord` by `key`); `RepoPath::parse(raw: &str) -> Result<RepoPath, PathError>`; `fn as_str(&self) -> &str` (display form, `/`-separated, original case); `fn key(&self) -> &str` (lower-cased form); `impl Display`. `pub enum PathError { Empty, Absolute, ParentTraversal, Nul }` (thiserror).

- [ ] **Step 1: Write failing tests** in `path.rs` `#[cfg(test)]`:
  - `parse("Content\\Maps\\L1.umap").as_str() == "Content/Maps/L1.umap"`
  - `parse("./a//b").as_str() == "a/b"`
  - `parse("Content/Hero.uasset") == parse("content/hero.UASSET")` and both `key() == "content/hero.uasset"`
  - `parse("Content/مستوى 1/Hero.uasset").as_str()` round-trips unchanged
  - `parse("")` → `Empty`; `parse("/etc/x")` and `parse("C:/x")` and `parse("C:\\x")` → `Absolute`; `parse("a/../b")` → `ParentTraversal`; `parse("a\0b")` → `Nul`
- [ ] **Step 2: Run** `cargo test -p barrage-core path` — Expected: FAIL (not defined).
- [ ] **Step 3: Implement** — replace `\` with `/`, strip leading `./`, drop empty and `.` segments, reject per tests, `key = display.to_lowercase()`.
- [ ] **Step 4: Run** `cargo test -p barrage-core path` — Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): add normalised RepoPath`

### Task 3: Remote URL parsing (ported from v1 with fixes)

**Files:**
- Create: `crates/barrage-core/src/remote.rs`
- Reference (read only, on `main`): `src/forge.rs:817-948` and its tests `src/forge.rs:1011-1068`

**Interfaces:**
- Produces: `pub enum Remote { AzureDevOps(AzureRepoId), GitHub { owner: String, repo: String }, Other }`; `pub struct AzureRepoId { pub organization: String, pub project: String, pub repository: String }` (`Clone, Debug, PartialEq, Eq`); `pub fn parse_remote(url: &str) -> Remote`; `impl Remote { pub fn lfs_capable_transport(&self, url: &str) -> bool }` (false for Azure SSH URLs).

- [ ] **Step 1: Port v1 tests and add new ones:**
  - `https://dev.azure.com/shafaq/Game%20Project/_git/Hero%20Repo` → `AzureRepoId { organization: "shafaq", project: "Game Project", repository: "Hero Repo" }`
  - `https://user@dev.azure.com/shafaq/Proj/_git/Repo` → strips user
  - `https://shafaq.visualstudio.com/Proj/_git/Repo` and `https://shafaq.visualstudio.com/DefaultCollection/Proj/_git/Repo` → `organization: "shafaq"`
  - `git@ssh.dev.azure.com:v3/shafaq/Proj/Repo` → Azure, and `lfs_capable_transport` is `false`
  - `https://github.com/owner/repo.git` and `git@github.com:owner/repo.git` → GitHub
  - `https://gitlab.com/a/b` → `Other`
- [ ] **Step 2: Run** `cargo test -p barrage-core remote` — Expected: FAIL.
- [ ] **Step 3: Implement** — port parsing; percent-decode project and repository segments (`percent-encoding` crate); trailing `.git` and `/` stripped.
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): parse Azure DevOps and GitHub remotes`

### Task 4: Status, lock and commit-graph models

**Files:**
- Create: `crates/barrage-core/src/status.rs`, `crates/barrage-core/src/lock.rs`, `crates/barrage-core/src/graph.rs`

**Interfaces:**
- Produces:
  - `pub enum ChangeKind { Added, Modified, Deleted, Renamed { from: RepoPath }, Copied { from: RepoPath }, TypeChanged, Untracked }`
  - `pub struct FileChange { pub path: RepoPath, pub staged: Option<ChangeKind>, pub unstaged: Option<ChangeKind>, pub conflicted: bool }`
  - `pub struct Lock { pub path: RepoPath, pub owner_oid: String, pub owner_name: String, pub created_at: i64 }`
  - `pub enum LockState { Unlocked, Mine(Lock), Theirs(Lock) }`; `pub fn lock_state(path: &RepoPath, locks: &[Lock], my_oid: &str) -> LockState`
  - `pub struct CommitNode { pub id: String, pub parents: Vec<String> }`; `pub struct GraphRow { pub column: usize, pub parent_columns: Vec<usize>, pub width: usize }`; `pub fn layout(commits: &[CommitNode]) -> Vec<GraphRow>`

- [ ] **Step 1: Write failing tests:**
  - `lock_state` returns `Mine` when `owner_oid == my_oid`, `Theirs` otherwise, `Unlocked` when absent; matching is by `RepoPath` key (case-insensitive).
  - `layout` linear history `c3→c2→c1` → columns `[0,0,0]`, widths `[1,1,1]`.
  - Branch + merge: commits newest-first `m(p: a,b)`, `a(p: base)`, `b(p: base)`, `base()` → `m.column=0, m.parent_columns=[0,1]`, `a.column=0`, `b.column=1, b.parent_columns=[0]`, `base.column=0, base.width=1`.
  - Two branch tips with no merge `x(p: base)`, `y(p: base)`, `base` → `x.column=0`, `y.column=1`, `base.column=0`.
- [ ] **Step 2: Run** `cargo test -p barrage-core` — Expected: FAIL.
- [ ] **Step 3: Implement `layout`** with this algorithm:
  ```text
  lanes: Vec<Option<id>> = []
  for commit (newest first):
    column = index of lanes[i] == commit.id, else first None slot, else push
    set every other lane equal to commit.id to None        // branches converging
    lanes[column] = first parent (or None if root)
    for each further parent p:
      col = index of lane == p, else first None slot (≠ column), else push; lanes[col] = p
    parent_columns = column of each parent in lanes after assignment
    trim trailing None lanes; width = max(lanes.len(), column + 1)
  ```
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): add status, lock and graph models`

### Task 5: Safe async process runner

**Files:**
- Create: `crates/barrage-process/src/lib.rs`, `crates/barrage-process/src/redact.rs`
- Reference: v1 `src/process.rs:74+` (`sanitize`)

**Interfaces:**
- Produces:
  - `pub struct CommandSpec { pub program: PathBuf, pub args: Vec<OsString>, pub cwd: PathBuf, pub env: Vec<(OsString, OsString)>, pub stdin: Option<Vec<u8>>, pub timeout: Duration }` with `CommandSpec::new(program, cwd) -> Self` (timeout default 120 s) and builder `arg/args/env/stdin/timeout`.
  - `pub struct Output { pub code: i32, pub stdout: Vec<u8>, pub stderr: String }` with `fn ensure_success(self, what: &str) -> Result<Output, ProcessError>`.
  - `pub enum ProcessError { Spawn { program: String, source: io::Error }, Timeout { after: Duration }, Cancelled, Failed { what: String, code: i32, stderr: String } }`
  - `pub async fn run(spec: CommandSpec, cancel: &CancellationToken) -> Result<Output, ProcessError>`
  - `pub fn redact(text: &str) -> String`

- [ ] **Step 1: Write failing tests** (`tests/runner.rs`, using `git` as the program so tests are cross-platform):
  - `run(git --version)` → `code == 0`, stdout starts with `git version`.
  - env: a tiny helper binary `src/bin/gitgat-test-helper.rs` (located in tests via `env!("CARGO_BIN_EXE_gitgat-test-helper")`) with modes `env <NAME>` (prints the variable) and `sleep <ms>`. `run(helper env GIT_TERMINAL_PROMPT)` → stdout `0`; same for `GCM_INTERACTIVE` → `never`.
  - timeout: `run(helper sleep 10000)` with `timeout(200ms)` → `Err(Timeout)` returned within 2 s.
  - cancel: `run(helper sleep 10000)`, token cancelled after 100 ms → `Err(Cancelled)` within 2 s, and the helper's PID no longer exists.
  - stdin: `run(git hash-object --stdin)` with `stdin(b"hello\n")` → stdout `ce013625030ba8dba906f756967f9e9ca394464a`.
  - `redact("https://user:ghp_abc123@github.com x")` → contains no `ghp_abc123`; `redact("Authorization: Bearer eyJ...")` → bearer value replaced with `***`.
- [ ] **Step 2: Run** `cargo test -p barrage-process` — Expected: FAIL.
- [ ] **Step 3: Implement** with `tokio::process::Command` wrapped by `process-wrap` (`JobObject` on Windows, `ProcessGroup` on Unix) so timeout/cancel kill the whole tree (git spawns `git-remote-https`, `git-lfs`). Always set env `GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`, `LC_ALL=C`; on Windows set `CREATE_NO_WINDOW`. Read stdout/stderr concurrently; stderr passed through `redact` before it is stored.
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `feat(process): add cancellable, prompt-free process runner`

### Task 6: `GitCli::open` and status

**Files:**
- Create: `crates/barrage-git/src/lib.rs`, `crates/barrage-git/src/cli.rs`, `crates/barrage-git/src/porcelain.rs`, `crates/barrage-git/src/error.rs`, `crates/barrage-git/tests/support/mod.rs`, `crates/barrage-git/tests/status.rs`
- Reference: v1 `src/git.rs:804-871` (`parse_porcelain_v2`, line-based — replace with `-z`)

**Interfaces:**
- Consumes: `barrage_process::{run, CommandSpec, ProcessError}`, `barrage_core::{RepoPath, FileChange, ChangeKind}`
- Produces:
  - `pub enum GitError { Process(ProcessError), NotARepository(PathBuf), GitTooOld { found: String, required: &'static str }, DirtyWorktree, UntrackedDiscard(Vec<RepoPath>), InvalidRefName(String), NoDefaultBranch { hint: &'static str }, Parse(String), Gix(String) }`
  - `pub struct GitCli { root: PathBuf, git: PathBuf }`; `pub async fn open(path: &Path, cancel: &CancellationToken) -> Result<GitCli, GitError>`; `pub fn root(&self) -> &Path`
  - `pub async fn status(&self, cancel: &CancellationToken) -> Result<Vec<FileChange>, GitError>`
  - `pub fn parse_porcelain_v2_z(bytes: &[u8]) -> Result<Vec<FileChange>, GitError>`
  - test support: `pub struct TestRepo { pub remote: TempDir, pub work: TempDir }` with `TestRepo::new() -> TestRepo` (bare remote, clone, `user.name/email` set, initial commit on `main`, `origin/HEAD` set), `write(&self, rel: &str, contents: &[u8])`, `git(&self, args: &[&str]) -> String` (sync helper via `std::process::Command`, tests only)

- [ ] **Step 1: Write failing tests:**
  - parser unit tests on literal byte strings for: ordinary change `1 .M ...`, staged add `1 A. ...`, rename `2 R. ... R100 ... new\0old`, unmerged `u ...`, untracked `? path`, and a path containing a newline.
  - `open` on a non-repo dir → `NotARepository`; git version parse rejects `2.44.0` → `GitTooOld`.
  - integration: in `TestRepo`, write `Content/مستوى 1/-Hero "v2".uasset` and modify `README.md`; `status()` returns exactly those two entries with `unstaged == Some(Untracked)` / `Some(Modified)` and the exact `as_str()` paths.
- [ ] **Step 2: Run** `cargo test -p barrage-git` — Expected: FAIL.
- [ ] **Step 3: Implement** — `open`: `git --version` (≥ 2.45) then `git -C <path> rev-parse --show-toplevel`. `status`: `git status --porcelain=v2 -z --untracked-files=all --no-renames=false`. Every path-taking command puts `--` before paths.
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `feat(git): open repositories and read status`

### Task 7: Stage, unstage, commit, discard

**Files:**
- Modify: `crates/barrage-git/src/cli.rs`
- Create: `crates/barrage-git/tests/changes.rs`

**Interfaces:**
- Produces: on `GitCli` — `stage(&self, paths: &[RepoPath], cancel) -> Result<(), GitError>`; `unstage(...)`; `commit(&self, message: &str, cancel) -> Result<String /* full sha */, GitError>`; `discard(&self, paths: &[RepoPath], cancel) -> Result<(), GitError>`

- [ ] **Step 1: Write failing tests:**
  - stage then unstage the Arabic/dash/quote path → status flips `staged` Some→None.
  - `commit("feat: x\n\nbody")` returns a 40-hex sha; `git log -1 --format=%B` equals the message; empty message → `GitError::Parse`.
  - `discard` of a modified tracked file restores original bytes.
  - `discard` including an untracked path → `Err(UntrackedDiscard([that path]))` and **no file is touched** (tracked one in the same call stays modified).
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement** — `git add --`, `git restore --staged --`, commit via `git commit -F -` (message on stdin), sha from `git rev-parse HEAD`; discard checks status first, then `git restore --worktree --`.
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `feat(git): stage, unstage, commit and safe discard`

### Task 8: Branches and sync

**Files:**
- Modify: `crates/barrage-git/src/cli.rs`
- Create: `crates/barrage-git/tests/branches.rs`

**Interfaces:**
- Produces: `pub struct Branch { pub name: String, pub upstream: Option<String>, pub ahead: u32, pub behind: u32, pub is_head: bool }`; on `GitCli`: `branches(cancel) -> Result<Vec<Branch>, GitError>`, `create_branch(name: &str, start: &str, cancel)`, `switch(name: &str, cancel)`, `delete_branch(name: &str, cancel)`, `fetch(cancel)`, `pull(cancel)`, `push(branch: &str, set_upstream: bool, cancel)`

- [ ] **Step 1: Write failing tests:**
  - `create_branch("feature/hero", "main")` then `branches()` contains it with `is_head == false`.
  - `create_branch("bad..name", ...)` → `InvalidRefName`.
  - with a modified tracked file, `switch("feature/hero")` → `DirtyWorktree`; with only an untracked file it succeeds.
  - `delete_branch` of an unmerged branch fails (git `-d` refuses) and the branch still exists.
  - two clones of one bare remote: clone A commits + `push("main", false)`; clone B `fetch` → `behind == 1`; B `pull` fast-forwards. Divergent history → `pull` returns `Process(Failed)` and HEAD is unchanged.
  - push to a remote URL `https://127.0.0.1:9/x.git` returns an error in under 30 s (no hang).
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement** — `for-each-ref refs/heads --format=%(refname:short)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(HEAD)`; validate names with `git check-ref-format --branch`; `branch -d`; `fetch --prune origin`; `pull --ff-only`; `push origin <branch>` (+ `-u` when asked). Fetch/pull/push use a 15-minute timeout (LFS); others keep the default.
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `feat(git): branches, fetch, ff-only pull and push`

### Task 9: History (gix), default branch, large-repo settings

**Files:**
- Create: `crates/barrage-git/src/history.rs`, `crates/barrage-git/src/config.rs`, `crates/barrage-git/tests/history.rs`

**Interfaces:**
- Produces:
  - `pub struct CommitSummary { pub id: String, pub parents: Vec<String>, pub author_name: String, pub author_email: String, pub time: i64, pub summary: String }`
  - `pub fn history(root: &Path, start: &str, skip: usize, limit: usize) -> Result<Vec<CommitSummary>, GitError>` (sync; callers use `spawn_blocking`); topological, newest first
  - `GitCli::default_branch(&self, cancel) -> Result<String /* e.g. "origin/main" */, GitError>`
  - `GitCli::apply_large_repo_settings(&self, cancel) -> Result<(), GitError>`

- [ ] **Step 1: Write failing tests:**
  - 3 commits → `history(root, "HEAD", 0, 10)` returns 3 newest-first; `skip=1, limit=1` returns the middle one; `parents` match `git rev-list --parents`.
  - merge commit has two parents and feeds `barrage_core::graph::layout` without panic.
  - freshly `git init` repo (unborn HEAD) → `Ok(vec![])`.
  - `default_branch` returns `origin/main` in `TestRepo`; after `git remote set-head origin -d` → `NoDefaultBranch { hint: "git remote set-head origin --auto" }`.
  - `apply_large_repo_settings` → local config has `feature.manyFiles=true`, `core.fsmonitor=true`, `core.untrackedCache=true`, `index.version=4`.
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement** — `gix::open`, `rev_parse_single(start)`, `ancestors().sorting(ByCommitTime newest first)`; unborn → empty. `default_branch` from `git symbolic-ref --short refs/remotes/origin/HEAD`. Settings via `git config --local`.
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `feat(git): history via gix, default branch and large-repo settings`

### Task 10: LFS lockability and read-only management

**Files:**
- Create: `crates/barrage-lfs/src/lib.rs`, `crates/barrage-lfs/tests/lockable.rs`

**Interfaces:**
- Consumes: `GitCli`, `GitCli::default_branch`, `RepoPath`
- Produces:
  - `pub async fn lockable_paths(git: &GitCli, treeish: &str, paths: &[RepoPath], cancel) -> Result<Vec<RepoPath>, GitError>`
  - `pub async fn configure_repository(git: &GitCli, cancel) -> Result<(), GitError>` (sets `lfs.setlockablereadonly=false`)
  - `pub fn set_read_only(root: &Path, paths: &[RepoPath], read_only: bool) -> Vec<(RepoPath, io::Error)>` (missing files skipped silently; other failures returned)

- [ ] **Step 1: Write failing tests:**
  - default branch `.gitattributes` has `*.uasset lockable`; working tree `.gitattributes` edited to remove it → `lockable_paths(git, "origin/main", [Content/Hero.uasset, README.md])` still returns `[Content/Hero.uasset]`.
  - case: `Content/HERO.UASSET` is lockable under `*.uasset` on every OS (lockability must match the case-insensitive lock key; the call always passes `-c core.ignorecase=true`).
  - 10 000 paths resolve with a single process invocation in under 5 s.
  - a tracked lockable file is modified, then `set_read_only(true)`; `GitCli::discard` on it succeeds and restores the original bytes; calling `set_read_only(true)` again leaves it read-only (the caller re-applies flags after any checkout/discard).
  - `configure_repository` → `lfs.setlockablereadonly` is `false`.
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement** — `git -c core.ignorecase=true check-attr --source <treeish> -z --stdin lockable`, stdin = NUL-separated paths; output triples `path\0lockable\0value\0`, lockable when value is `set`.
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `feat(lfs): resolve lockability from the default branch and manage read-only`

### Task 11: Local SQLite store

**Files:**
- Create: `crates/barrage-store/src/lib.rs`, `crates/barrage-store/src/migrations.rs`

**Interfaces:**
- Consumes: `barrage_core::{Lock, RepoPath}`
- Produces: `pub struct Store`; `Store::open(path: &Path) -> Result<Store, StoreError>`; `Store::open_in_memory()`; `touch_recent(&self, path: &Path)`; `recents(&self, limit: usize) -> Vec<RecentRepo { path: PathBuf, last_opened: i64 }>`; `get_setting(&self, key: &str) -> Option<String>`; `set_setting(&self, key: &str, value: &str)`; `journal_append(&self, e: &JournalEntry) -> i64` with `JournalEntry { repo: PathBuf, operation: String, detail: String, outcome: String }`; `replace_lock_cache(&self, repo_id: &str, locks: &[Lock], fetched_at: i64)`; `cached_locks(&self, repo_id: &str) -> (Vec<Lock>, Option<i64> /* fetched_at */)`. All fallible methods return `Result<_, StoreError>`.

- [ ] **Step 1: Write failing tests** — migrations from empty DB set `PRAGMA user_version = 1`; reopening does not re-run them; `recents` ordered by last_opened desc and limited; settings round-trip; journal ids increase; `replace_lock_cache` replaces (not appends) and `cached_locks` returns case-insensitive-unique paths with `fetched_at`; a store file containing anything token-like is impossible by construction (no token column) — assert schema has no column named like `%token%`/`%secret%`/`%pat%`.
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement** — rusqlite bundled, WAL mode, migrations keyed on `user_version`; lock cache PK `(repo_id, path_key)`.
- [ ] **Step 4: Run** — Expected: PASS.
- [ ] **Step 5: Commit** `feat(store): local SQLite store for recents, settings, journal and lock cache`

### Task 12: Engine verification pass

- [ ] **Step 1:** Run `cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` — Expected: all pass.
- [ ] **Step 2:** Confirm Global Constraints by search: no `--force`, `-D `, `clean -f`, `sh -c`, `cmd /C` in `crates/` (`rg -n -- '--force|branch -D|clean -f|sh -c|cmd /C' crates` returns nothing outside tests asserting their absence).
- [ ] **Step 3:** Update roadmap row 1 status to "done" with the test count; commit `docs: mark plan 1 complete`.
