# Barrage Gate — Plan 3a: Desktop Shell for Local Repositories

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A runnable Tauri 2 + Svelte 5 desktop app that opens local repositories and gives daily Git work — Changes (stage, commit, discard, diffs), History (graph), Branches (create/switch/delete, fetch/pull/push) and a Locks view of lockable files — in the "Graphite & Signal" theme, built on the Plan 1 engine.

**Architecture:** `apps/desktop/src-tauri` is a workspace crate `barrage-gate` that owns app state and exposes Tauri commands; each command is a thin async wrapper over a plain Rust function in `src-tauri/src/api/*.rs` so it is testable without IPC. The Svelte app talks only to `ui/src/lib/api.ts`, which calls `invoke` inside Tauri and a fixture backend (`ui/src/lib/mock.ts`) in a plain browser, so every screen can be viewed and checked in a browser preview.

**Tech Stack:** Tauri 2.x, Svelte 5 (runes) + TypeScript + Vite, `@tauri-apps/api`, `@tauri-apps/plugin-dialog`, vitest, svelte-check; Rust side reuses barrage-core / -process / -git / -lfs / -store.

**Spec:** `docs/superpowers/specs/2026-12-23-gitgat-rebuild-design.md` (§8.1–8.4, §9.1, §9.3 badges). Visual reference: the "Barrage Gate — Views" design canvas (https://claude.ai/artifact/Gi1AefJSSgSzcoaUnm8gMm) — its Theme artboard holds the exact tokens copied below.

**Ordering note:** the roadmap put Auth + Azure (Plan 2) before the shell. Ruling: the shell for LOCAL repositories needs no auth, so it is built first to get a testable product sooner; Azure clone/sign-in plug into the Repositories screen in Plan 2.

## Global Constraints

- All Plan 1 Global Constraints still bind (no shell, prompt-free git, ff-only pull, no force push, `-d` only, discard never deletes untracked, dirty blocks switch, lockability from the default-branch tree, no secrets stored).
- The UI thread never runs git: every command is `async` and does blocking gix work in `tokio::task::spawn_blocking`.
- Command errors cross IPC as `{ "kind": string, "message": string }` (`kind` = the `GitError`/`StoreError` variant name in snake_case); the UI shows `message`, never a raw debug dump.
- Theme tokens (dark, default): ground `#0E1116`, rail `#12161C`, panel `#10141A`, surface `#151A21`, surface-raised `#1B212A`, line `#222A34`, line-strong `#262E39`, text `#E6EAF0`, text-2 `#B7C1CD`, text-3 `#9AA6B5`, text-4 `#8792A1`, signal `#5EC4B6`, signal-hover `#8ADBD0`, lock-mine `#6EA8FE` (text `#9EC6FF`), lock-theirs `#F0A35E` (text `#F5B77D`), added `#3FB950`, deleted `#F47067`, modified `#E3B341`, selected-row `#1B2530`. Light: ground `#F7F8FA`, surface `#FFFFFF`, line `#DDE2E8`, text `#1A2028`, signal `#0F8A7C`, lock-mine text `#1F5FBF` on `#E3EEFF`, lock-theirs text `#9A4A0B` on `#FCEBDC`, modified `#9A6700`.
- Type: Inter (UI), JetBrains Mono (paths, hashes, diffs), IBM Plex Sans Arabic fallback for Arabic text; sizes 20 / 15 / 13 / 12 / 11 (labels uppercase, 0.06em tracking). Fonts are bundled locally (no network at runtime).
- Shape: radius 6 badges, 8 controls, 12 panels; 4 px spacing grid; list rows 44 px; rail 232 px; 1 px borders, no drop shadows; visible 2 px signal focus ring on every focusable element.
- Accessibility: real `<button>`/`<input>`/`<label>`; every icon-only button has `aria-label`; text contrast ≥ 4.5:1; lock state never by colour alone (icon + owner name); full keyboard use (↑/↓ move in lists, Space toggles stage, Enter opens, Ctrl+Enter commits, Ctrl+K focuses filter).
- Lists that can exceed 200 rows are virtualised; Rust returns pages, never whole 100k-row lists.
- `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace`, `npm run check` (svelte-check), `npm test` (vitest) and `npm run build` pass before every commit.
- Owner rule: local commits on `v2` only; no push.

## Review Focus

1. **Arabic, spaces, quotes and leading-dash paths** render correctly (bidi-isolated, no mirroring of the path separators) in every list and in the diff header. Test: Task 5 vitest renders `Docs/Levels/مستوى_الكهف.md` inside `<bdi>`.
2. **A long git operation (push/fetch) while the user keeps clicking** — UI stays responsive, buttons show progress and are disabled, a second click doesn't start a second push, and Cancel works. Test: Task 4 Rust test that a second `push` while one runs returns `kind: "busy"`; Task 6 vitest that the Push button is disabled while pending.
3. **Repository changed outside Barrage Gate** (Unreal saves files) — the Changes list refreshes within ~1 s without a manual refresh. Test: Task 3 watcher test writes a file and expects a `repo-changed` event.
4. **A huge diff or binary file selected** — no freeze; binary shows the size/hash card; text diffs over 5,000 lines are truncated with a "show full diff" action. Test: Task 2 parser returns `Binary` for `.uasset`; Task 5 vitest for truncation.
5. **No repository open / repo deleted from disk** — clear empty state with "Open repository", and a recent entry whose folder is gone is marked missing instead of erroring. Test: Task 3 `recents` marks `exists: false`.

---

### Task 1: Scaffold the desktop app and theme

**Files:**
- Create: `apps/desktop/src-tauri/{Cargo.toml,build.rs,tauri.conf.json,capabilities/default.json,icons/*}`, `apps/desktop/src-tauri/src/{main.rs,lib.rs}`, `apps/desktop/ui/{package.json,vite.config.ts,tsconfig.json,svelte.config.js,index.html}`, `apps/desktop/ui/src/{main.ts,App.svelte}`, `apps/desktop/ui/src/styles/{tokens.css,base.css}`, `apps/desktop/ui/src/fonts/*` (Inter, JetBrains Mono, IBM Plex Sans Arabic woff2, OFL licences)
- Create: `apps/desktop/ui/src/lib/components/{Rail.svelte,Icon.svelte}`
- Modify: root `Cargo.toml` (`members = ["crates/*", "apps/desktop/src-tauri"]`), `.gitignore` (`apps/desktop/ui/node_modules`, `apps/desktop/ui/dist`)

**Interfaces:**
- Produces: crate `barrage-gate`; `pub fn run()` in lib.rs (Tauri builder); `tokens.css` defining every Global Constraints token as CSS variables (`--ground`, `--rail`, `--panel`, `--surface`, `--surface-raised`, `--line`, `--line-strong`, `--text`, `--text-2`, `--text-3`, `--text-4`, `--signal`, `--signal-hover`, `--lock-mine`, `--lock-mine-text`, `--lock-theirs`, `--lock-theirs-text`, `--added`, `--deleted`, `--modified`, `--row-selected`, `--radius-badge`, `--radius-control`, `--radius-panel`) with a `[data-theme="light"]` override block; `Icon.svelte` (`name: "changes"|"history"|"branches"|"locks"|"pulls"|"lock"|"search"|"chevron"|"shield"|"branch"|"logo"`, `size = 16`) inline stroke SVGs as in the design.
- npm scripts: `dev`, `build`, `check`, `test`; `tauri.conf.json` `build.devUrl = "http://localhost:1420"`, `frontendDist = "../ui/dist"`, window 1440×900, min 1100×700, title "Barrage Gate".

- [ ] **Step 1:** Install Tauri prerequisites if missing (WebView2 is present on Windows 11): `cargo install tauri-cli --version "^2" --locked`. Create the Vite Svelte-TS app in `apps/desktop/ui` (current create-vite template), add `@tauri-apps/api`, `@tauri-apps/plugin-dialog`, `vitest`, `@testing-library/svelte`, `jsdom`.
- [ ] **Step 2: Write failing test** `ui/src/styles/tokens.test.ts`: parses `tokens.css` and asserts each variable in Interfaces exists with the exact dark hex from Global Constraints, and the light block overrides `--ground`, `--surface`, `--text`, `--signal`.
- [ ] **Step 3:** Run `npm test` — Expected: FAIL.
- [ ] **Step 4: Implement** tokens.css, base.css (font-faces from local files, body `background: var(--ground)`, focus ring rule `:focus-visible { outline: 2px solid var(--signal); outline-offset: 2px }`), `Rail.svelte` matching the design's rail (logo, repo card, nav items with counts, footer "Lock service not connected" grey dot in this plan), `App.svelte` with a two-column shell and a route store (`changes|history|branches|locks|repositories`).
- [ ] **Step 5:** Run `npm test && npm run check && npm run build && cargo build -p barrage-gate` — Expected: all succeed.
- [ ] **Step 6: Commit** `feat(desktop): scaffold Tauri + Svelte shell with Graphite & Signal theme`

### Task 2: File diffs in the engine

**Files:**
- Create: `crates/barrage-git/src/diff.rs`, `crates/barrage-git/tests/diff.rs`
- Modify: `crates/barrage-git/src/lib.rs`, `crates/barrage-git/src/cli.rs`

**Interfaces:**
- Produces: `pub enum DiffKind { Text { hunks: Vec<Hunk>, truncated: bool }, Binary { old_size: Option<u64>, new_size: Option<u64> } }`; `pub struct Hunk { pub header: String, pub old_start: u32, pub new_start: u32, pub lines: Vec<DiffLine> }`; `pub struct DiffLine { pub kind: LineKind, pub old_no: Option<u32>, pub new_no: Option<u32>, pub text: String }`; `pub enum LineKind { Context, Added, Deleted, NoNewline }`; `pub struct FileDiff { pub path: RepoPath, pub kind: DiffKind }` (all `Serialize`); `GitCli::diff_file(&self, path: &RepoPath, staged: bool, cancel) -> Result<FileDiff, GitError>`; `pub fn parse_unified(path: &RepoPath, bytes: &[u8], max_lines: usize) -> Result<FileDiff, GitError>`. Untracked files diff against `/dev/null` (`git diff --no-index`, exit code 1 is success there).

- [ ] **Step 1: Failing tests:** parser on literal unified diffs — one hunk with `+`/`-`/context and correct line numbers; `\ No newline at end of file` → `NoNewline`; `Binary files a/x and b/x differ` → `Binary`; 6,000 added lines with `max_lines = 5000` → `truncated: true` and 5,000 lines. Integration: modified tracked file (unstaged and staged), an untracked new text file, a `.uasset` with binary bytes → `Binary` with both sizes, an Arabic-named file.
- [ ] **Step 2:** `cargo test -p barrage-git diff` — FAIL.
- [ ] **Step 3: Implement** with `git diff --no-color --no-ext-diff -U3 [--cached] --literal-pathspecs -- <path>`; sizes for binary via `git cat-file -s` (index/HEAD side) and filesystem metadata (worktree side). Default `max_lines = 5000`.
- [ ] **Step 4:** PASS. **Step 5: Commit** `feat(git): parse file diffs including binary and untracked files`

### Task 3: App state, repositories, status with lock flags, watcher

**Files:**
- Create: `apps/desktop/src-tauri/src/{state.rs,error.rs,watch.rs}`, `apps/desktop/src-tauri/src/api/{mod.rs,repo.rs,changes.rs}`, `apps/desktop/src-tauri/src/commands.rs`, `apps/desktop/src-tauri/tests/api_repo.rs`

**Interfaces:**
- Consumes: `GitCli`, `barrage_lfs::lockable_paths`, `GitCli::default_branch_tree`, `Store`.
- Produces:
  - `pub struct AppState { store: Mutex<Store>, repo: RwLock<Option<OpenRepo>>, busy: Mutex<HashSet<&'static str>> }`; `OpenRepo { git: GitCli, root: PathBuf, cancel: CancellationToken }`
  - `#[derive(Serialize)] pub struct ApiError { pub kind: String, pub message: String }` with `From<GitError>`, `From<StoreError>`
  - `api::repo::open(state, path) -> Result<RepoSummary, ApiError>`; `RepoSummary { root: String, name: String, branch: Option<String>, remote: Option<String>, default_branch: Option<String> }`
  - `api::repo::recents(state) -> Result<Vec<RecentEntry>, ApiError>`; `RecentEntry { path, name, last_opened, exists: bool }`
  - `api::changes::status(state) -> Result<StatusView, ApiError>`; `StatusView { entries: Vec<ChangeEntry>, lockability: LockabilityState }`; `LockabilityState` serialises as `{ "state": "ok" }` or `{ "state": "unavailable", "kind": String, "message": String }` (ruling R1: lockability errors never blank the list; every entry is `lockable: false` and the UI shows a persistent warning banner); `ChangeEntry { path: String, staged: Option<String>, unstaged: Option<String>, conflicted: bool, renamed_from: Option<String>, lockable: bool }` (status letters `A M D R C T ?`)
  - Lockability cache (final-review Important 4): `lockable_paths` results are cached in AppState keyed by `(default-branch tree OID, info/attributes mtime+len)`; a status refresh only re-queries paths not in the cache, and the cache is dropped when the tree OID changes.
  - Recents paths are canonicalised (`dunce::canonicalize`-style, no `\\?\` prefix) and compared case-insensitively on Windows before `touch_recent`; journal entries older than 90 days are pruned on open.
  - `api::changes::{stage, unstage, discard}(state, paths: Vec<String>)`, `commit(state, message) -> Result<String, ApiError>`, `diff(state, path, staged) -> Result<FileDiff, ApiError>`
  - Store DB path: `<app local data dir>/barrage-gate.db` (never a synced/roaming folder).
  - `watch.rs`: debounced (300 ms) `notify` watcher on the open repo root, ignoring `.git/objects` and `.git/lfs`; emits Tauri event `repo-changed`; overflow → still emits.
  - Commands in `commands.rs` registered in `lib.rs`: `open_repo`, `recent_repos`, `get_status`, `stage_paths`, `unstage_paths`, `discard_paths`, `commit`, `file_diff`.
- [ ] **Step 1: Failing tests** (call `api::*` directly with an `AppState` built on a temp store and `TestRepo`-style repos): open a repo → summary with branch `main` and default `origin/main`; recents lists it and marks a deleted folder `exists: false`; `status` flags `Content/Hero.uasset` `lockable: true` (default-branch `.gitattributes`) and `README.md` false; an `info/attributes` override makes `status` return entries with `lockability: { state: "unavailable", kind: "attributes_overridden" }` (not an error, never silently "ok"); a second status call with no tree change runs no `check-attr`/`ls-tree` process (cache hit, assert via a counter on the cache); stage/commit round-trip; watcher emits within 1 s of a write (test the watcher function with a channel, not the Tauri event).
- [ ] **Step 2:** FAIL. **Step 3: Implement.** No repo open → `ApiError { kind: "no_repository" }`. **Step 4:** PASS. **Step 5: Commit** `feat(desktop): repository state, status with lockability and file watcher`

### Task 4: Branches, sync and history commands

**Files:**
- Create: `apps/desktop/src-tauri/src/api/{branches.rs,history.rs}`, `apps/desktop/src-tauri/tests/api_branches.rs`
- Modify: `commands.rs`, `lib.rs`

**Interfaces:**
- Produces: `api::branches::{list, create(name, start), switch(name), delete(name), fetch, pull, push(branch, set_upstream), cancel_network}`; network ops take a "busy" slot keyed `"network"` — a second concurrent network op → `ApiError { kind: "busy" }`; `cancel_network` cancels the open repo's token and replaces it. `api::history::page(state, skip: usize, limit: usize) -> Result<HistoryPage, ApiError>`; `HistoryPage { rows: Vec<HistoryRow>, has_more: bool }`; `HistoryRow { id, short_id, parents, summary, author_name, time, refs: Vec<RefLabel>, graph: GraphRow }`; `RefLabel { name, kind: "head"|"local"|"remote"|"tag" }`. Graph: layout over the topological ids from 0 to `skip + limit` (cached per HEAD tip in state) so columns stay continuous across pages. Commands: `list_branches`, `create_branch`, `switch_branch`, `delete_branch`, `fetch`, `pull`, `push`, `cancel_network`, `history_page`.
- [ ] **Step 1: Failing tests:** busy guard (start a push to a slow fake remote via a `TestRepo` remote URL that hangs — e.g. a local TCP listener that never responds — then a second push → `busy`; cancel → first returns `cancelled`); history page 2 rows' graph columns equal the columns a single full layout gives; refs labels include `main` (head) and `origin/main` (remote) and tags.
- [ ] **Step 2:** FAIL. **Step 3: Implement.** **Step 4:** PASS. **Step 5: Commit** `feat(desktop): branch, sync and paged history commands`

### Task 5: API client, mock backend, Repositories and Changes screens

**Files:**
- Create: `ui/src/lib/api.ts`, `ui/src/lib/mock.ts`, `ui/src/lib/types.ts`, `ui/src/lib/stores/{repo.svelte.ts,changes.svelte.ts}`, `ui/src/screens/{Repositories.svelte,Changes.svelte}`, `ui/src/lib/components/{FileRow.svelte,LockBadge.svelte,DiffView.svelte,CommitBox.svelte,Toast.svelte,EmptyState.svelte}`, tests next to each as `*.test.ts`

**Interfaces:**
- Consumes: the Tauri commands of Tasks 3–4 by exact name; `types.ts` mirrors every Rust struct field-for-field (camelCase via `#[serde(rename_all = "camelCase")]` on the Rust side — add it there in this task if Task 3 didn't).
- Produces: `api.ts` exports one async function per command (`openRepo(path)`, `recentRepos()`, `getStatus()`, `stagePaths(paths)`, …) that throws `ApiError`; uses `mock.ts` when `!('__TAURI_INTERNALS__' in window)`. `mock.ts` serves the exact fixture data of the design canvas (ShafaqGame, the 7 changes, Sara's lock as a "theirs" example flagged via a mock-only `lockOwner` field shown in the Locks screen later).
- Changes screen per the design's Changes artboard: Staged/Changes sections with counts and Stage all / Unstage all; row = checkbox, status letter colour, file name + dim folder (in `<bdi>`), right side lockable badge ("Lockable" dashed chip in this plan; Yours/Theirs come with Plan 5); selection highlight; DiffView with Unified/Split toggle, line numbers, added/deleted tints, binary card, truncation notice with "Show full diff"; CommitBox (summary required, description, Ctrl+Enter, button label "Commit N files to <branch>", disabled when nothing staged); Discard asks for confirmation naming the files; errors → Toast with `message`.
- Repositories screen: Open folder (dialog plugin), recents with missing-folder state, empty state.
- [ ] **Step 1: Failing tests (vitest + testing-library):** FileRow renders Arabic path inside `<bdi>`; LockBadge shows text + icon for every state (not colour alone); DiffView marks binary and truncation; CommitBox disabled with 0 staged, label text exact, Ctrl+Enter calls `commit`; Changes groups staged/unstaged correctly from fixture; Space on a focused row toggles stage.
- [ ] **Step 2:** FAIL. **Step 3: Implement.** **Step 4:** `npm test && npm run check && npm run build` PASS. **Step 5: Commit** `feat(desktop): repositories and changes screens`

### Task 6: History and Branches screens

**Files:**
- Create: `ui/src/screens/{History.svelte,Branches.svelte}`, `ui/src/lib/components/{GraphCanvas.svelte,VirtualList.svelte,CommitDetails.svelte,BranchRow.svelte,SyncButtons.svelte}`, `ui/src/lib/stores/{history.svelte.ts,branches.svelte.ts}`, tests
- Modify: `Rail.svelte` / top bar (branch pill, ahead/behind, Fetch/Pull/Push)

**Interfaces:**
- History per the design's History artboard: columns Graph / Message / Author / Date / Commit; ref chips (head = signal, local = lock-mine colours, remote/tag = neutral); `VirtualList` (row height 44, overscan 10) loads further pages from `historyPage` as the user scrolls; `GraphCanvas` draws lanes and dots from `graph` rows on a `<canvas>` per visible window with lane colours cycling signal → lock-mine → lock-theirs → added; details pane with parents and changed files.
- Branches per the design's Branches artboard: local list (current highlighted, ahead/behind chips, Switch / Push / Publish / Delete), remote list (Check out), "Safe by default" card, blocked-switch alert when dirty (`dirty_worktree` error kind) linking to Changes.
- SyncButtons: disabled + spinner while pending, Cancel appears for network ops, `busy` error shows "Another sync is running".
- [ ] **Step 1: Failing tests:** VirtualList renders only visible rows for 10,000 items; GraphCanvas maps columns to x = 20 + 24·column; SyncButtons disables Push while pending; Branches shows the dirty alert on `dirty_worktree`.
- [ ] **Step 2:** FAIL. **Step 3: Implement.** **Step 4:** PASS. **Step 5: Commit** `feat(desktop): history graph and branches screens`

### Task 7: Locks view, Settings, and app verification

**Files:**
- Create: `ui/src/screens/{Locks.svelte,Settings.svelte}`, `apps/desktop/src-tauri/src/api/settings.rs`
- Modify: `commands.rs`, `lib.rs`

**Interfaces:**
- Locks (this plan, before the Barrage Keeper): lockable patterns read from the default branch (`api::settings::lock_rules(state) -> LockRules { patterns: Vec<String>, source: String }` from the tree root `.gitattributes` lines that set `lockable`), list of lockable changed files, and a clear banner "Lock service not connected — locks arrive with the Barrage Keeper" using the design's card style. Mock backend shows the full design (mine/theirs/stale) so the final look can be reviewed.
- Settings: Git and git-lfs versions, "Optimise for large repositories" button calling `apply_large_repo_settings`, theme toggle (dark/light persisted via Store setting `theme`).
- [ ] **Step 1: Failing tests:** `lock_rules` returns `["*.uasset", "*.umap"]` from a test repo; Locks screen shows the not-connected banner with real backend data; theme toggle sets `data-theme="light"` on `<html>` and persists via `setSetting`.
- [ ] **Step 2:** FAIL. **Step 3: Implement.** **Step 4:** PASS.
- [ ] **Step 5: Verify the real app:** `cargo tauri dev` from `apps/desktop` (background), open a real repository (this repo), and check every screen against the design canvas; fix mismatches.
- [ ] **Step 6: Commit** `feat(desktop): locks view, settings and theme toggle`
