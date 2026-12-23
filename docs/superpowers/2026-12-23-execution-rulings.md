# Barrage Gate v2 — rulings and deferred items (2026-12-23)

Every decision the controller made on the owner's behalf during subagent-driven execution, and every review finding deferred instead of fixed. Each ruling says what it costs if wrong.

## 2026-12-23-plan-1-headless-engine

### Rulings
- Ruling: R1 skip T1 step 2 (branch/worktree already made by controller in D:/00_Ai/GitGat-v2, tracked set = the two v1 docs + docs/superpowers) — keeps main checkout untouched — cost if wrong: none.
- Ruling: R2 T6 status uses `git status --porcelain=v2 -z --untracked-files=all --renames` — plan flag was invalid — cost if wrong: rename detection off, caught by T6 rename test.
- Ruling: R3 license — use `license = "MIT"` (matches v1 GitGat, owner's prior choice) instead of UNLICENSED; fixed in Task 2 commit — cost if wrong: one-line change.
- Ruling: R4 fold T2 minors (pinning tests a..b / C:foo / C: / .. ; doc comment on key() "lower-cased, not Unicode-folded, no NFC normalisation") into T3 commit — cheap regression guard — cost if wrong: none.
- Ruling: R5 Task 9 history must be topological newest-first (gix topo sort or `--topo-order`), not commit-time sort as plan step 3 says — spec 8.1 graph needs child-before-parent — cost if wrong: leaked lanes in UI. Carry into T9 dispatch.
- Ruling: R6 `Output.truncated` is true whenever a pipe-holding descendant keeps EOF away (even with complete data). Task 6+ must NOT fail on `truncated` alone: -z parsers verify record completeness (every record NUL-terminated) and fail only if truncated AND the last record is incomplete; otherwise log a warning — avoids failing every status after fsmonitor starts if Git for Windows lets handles inherit — cost if wrong: rare unnoticed truncation of a whole-record boundary (needs >500 ms idle stall mid-output).
- Ruling: R7 T6 "Important" was only a mis-stated comment (--no-optional-locks rationale) — fold correction into T7 commit instead of a fix round — code is correct — cost if wrong: none.
- Ruling: R8 override plan's for-each-ref format: use %(refname:lstrip=2) and %(upstream:lstrip=2) — spec needs names usable by switch/delete/push — cost if wrong: none (lstrip is exact for refs/heads).
- Ruling: R9 keep git switch DWIM (remote-only branch → tracking branch), document it — useful for "checkout a teammate's branch" — cost if wrong: one flag.
- Ruling: R10 fold T9 minors 1 (gix open must bail_if_untrusted like git CLI) and 4 (default_branch without --short, strip refs/remotes/) into T10 commit — consistency/safety, cheap — cost if wrong: none.
- Ruling: R11 plan's check-attr --source approach is insufficient alone — add: neutralise system/global attrs (GIT_ATTR_NOSYSTEM=1, core.attributesFile=empty/null), refuse with typed error if $GIT_DIR/info/attributes mentions `lockable` or defines a macro, query by resolved tree OID of refs/remotes/origin/<default>, canonicalise directory case against the tree. — spec anti-goal fail-open — cost if wrong: false "tampered" errors for users with unrelated info/attributes macros (rare).
- Ruling: R12 info/attributes detector = byte-level allowlist: any non-blank non-comment line whose attribute names are outside {text, eol, crlf, diff, merge, filter, binary, whitespace, export-ignore, export-subst, delta, encoding, working-tree-encoding} → AttributesOverridden; read errors other than NotFound → Err (fail closed) — closes macro-from-tree channel too — cost if wrong: rare clear error asking user to edit .git/info/attributes.
- Ruling: R13 bad cached row → skip the row (cache miss for that path), no error — it's a cache, fail-closed happens at the lock service — cost if wrong: one stale badge.
- Ruling: R14 fold the rename into Task 12 (mechanical, before the desktop plan builds on the names).
- Ruling: R15 final fix wave = Important 1-3 + fix-now/cheap minors (graph doc, redact commit stdout, strip inherited GIT_DIR/GIT_WORK_TREE/GIT_INDEX_FILE/GIT_CONFIG_* env, hermetic env hook on GitCli for tests, widen timing margins, mark v1 LOCKING-ARCHITECTURE.md superseded). Important 4 → Plan 3a Task 3 (cache per tree OID). Important 5 → Plan 4 design (shared matcher/bare mirror, store Rust key, shared conformance corpus). SAFETY minors → blocking for Plan 5.

### Deferred minors
- Task 3: minor (deferred): query/fragment not stripped (?version=GBmain ends up in repo name)
- Task 3: minor (deferred): port in host → Other (fail-safe)
- Task 3: minor (deferred): visualstudio.com org lowercased vs dev.azure.com case kept
- Task 3: minor (deferred): project-less https://dev.azure.com/org/_git/Repo → Other
- Task 3: minor (deferred): tests for ADO Server / GHE → Other, uppercase host
- Task 3: minor (deferred): ssh:// with no path → LFS true; trailing-dot host / git+ssh:// not treated as Azure SSH
- Task 3: minor (deferred): parse_github doesn't validate/decode segments
- Task 3: minor (deferred): ssh_parts treats `C:/...` as scp host `c` — harmless now, beware reuse
- Task 4: minor (deferred): layout has no seed state for paged history (Plan 3 UI: seed-and-return or whole-history layout)
- Task 4: minor (deferred): width excludes converging lanes — renderer uses max of adjacent rows
- Task 4: minor (deferred): O(n·L) linear scans; HashMap index if profiling shows it
- Task 4: minor (deferred): graph.rs doc says lane open "forever" → "until end of slice"
- Task 5: minor (deferred): no partial stderr on Timeout/Cancel
- Task 5: minor (deferred): read_to_end unbounded memory
- Task 5: minor (deferred): leaked blocking-pool thread per daemon start on Windows when grace fires (comment it)
- Task 5: minor (deferred): JWT regex matches mid-word / misses 5-part JWE
- Task 5: minor (deferred): post-exit re-drain in timeout/cancel try_wait branch has no hard cap (chatty descendant holding pipe)
- Task 5: minor (deferred): Output.truncated doc says "treat as error" — conflicts with R6; fix doc in Task 6
- Task 5: minor (deferred): large-tail test `<2900ms` timing margin
- Task 6: minor (deferred): non-UTF-8 path fails whole status
- Task 6: minor (deferred): open() on dubious-ownership (exit 128) reported as NotARepository without stderr — fold into T7
- Task 6: minor (deferred): git resolved from PATH only; configurable later (Plan 3 settings)
- Task 6: minor (deferred): GitCli integration tests use developer's global config
- Task 7: minor (deferred): discard "refuse untracked" enforced for exact paths only, not directory pathspecs (safe — git leaves untracked alone)
- Task 7: minor (deferred): gpgsign/pinentry would hold commit until 120 s timeout with vague error
- Task 7: minor (deferred): unborn guard relies on symbolic-ref failing for corrupt target (show-ref reports corrupt as missing) — verify on git 2.45
- Task 7: minor (deferred): dead Parse arm cli.rs:185-187; no tests for detached-HEAD unstage and "exited with code N"
- Task 8: minor (deferred): --track on refs/remotes ref not covered by a fetch refspec / ambiguous remotes can die after ref written
- Task 9: minor (deferred): malformed commit signature aborts whole page; SHA-256 repos give unfriendly Gix error; no shallow-clone test; lane-open comment overstated
- Task 10: minor (deferred): ls-tree -r -d per call — cache per tree OID in Plan 5
- Task 10: minor (deferred): TOCTOU between detector read and check-attr spawn (local-only)
- Task 10: minor (deferred): gitlink/dir entry named .gitattributes at tree root → generic error when info/attributes active
- Task 11: minor (deferred): WAL on synced/network folder silently falls back — DB must live under local app-data (Plan 3)
- Task 11: minor (deferred): journal has no retention/pruning or index (Plan 3)
- Task 11: minor (deferred): refused-too-new DB still switched to WAL before version check; migrations.rs import placement; bad rows skipped silently (add debug log later)
- Final fix wave: minor (deferred): create_branch wrapped in Interrupted though it writes a ref not the index; no linked-worktree test for the index.lock probe

## 2026-12-23-plan-3a-desktop-shell

### Rulings
- Ruling: R1 `get_status` returns `StatusView { entries: Vec<ChangeEntry>, lockability: LockabilityState }` where LockabilityState = { state: "ok" } | { state: "unavailable", kind, message }; when unavailable every entry has `lockable: false` AND the UI shows a persistent warning banner (Changes + Locks) — Plan 5's stage gate treats "unavailable" as blocked (fail closed) — avoids a blank screen while still surfacing the problem — cost if wrong: UI shape change in one place.
- Ruling: R2 fonts via npm `@fontsource/inter`, `@fontsource/jetbrains-mono`, `@fontsource/ibm-plex-sans-arabic` (bundled by Vite, OFL); Tauri CLI via npm devDependency `@tauri-apps/cli` (no global cargo install) — reproducible, no ad-hoc downloads — cost if wrong: none.
- Ruling: R3 fold Task 1 Important (CSP null → strict CSP) into Task 3 commit (first task touching src-tauri config again) — cost if wrong: none.
- Ruling: R4 fix all three in Task 3 (single-flight status + ignore top-level gitignored dirs in watcher) — the UE editor case is the primary user — cost if wrong: none.
- Ruling: R5 file_diff: `full: bool` flag (default false → 5000 cap); no magic numbers; `maxLines` removed from the command.
- Ruling: R6 fold T3 minors into Task 4 commit: generation assigned inside set_repo under the write lock (fix interleaved-open regression); Weak<Inner> in the rescan closure (break Arc cycle); with_git_env must not fail silently — cheap, touches same state.rs — cost if wrong: none.
- Ruling: R7 fold into Task 6: first-status error → in-page error state with Retry (not a forever skeleton); production-without-Tauri → persistent in-page error, not only a toast — user-facing, cheap — cost if wrong: none.
- Ruling: R8 gone flag added to barrage_git::Branch/BranchView (engine-level, not UI inference) — single source of truth — cost if wrong: none.
- Ruling: R9 accept T6 fix decisions: merge diffs vs first parent via two-tree diff-tree (more correct than -m --first-parent); failed/cancelled fetch skips all refreshes; renamed file's diff shown as add of new path (rename shown in list); commit-file rows 32 px (dense secondary list per artboard; 44 px rule applies to primary lists) — cost if wrong: small UI tweak.
- Ruling: R10 fold T6 minors into Task 7: one bad tip → tipSummary None (don't fail the branch list); history refresh re-reads selection after awaits; .details scrolls again; force `--src-prefix=a/ --dst-prefix=b/` (or -c diff.noprefix=false -c diff.mnemonicPrefix=false) on every diff parse_unified reads — cheap hardening — cost if wrong: none.
- Ruling: R11 one fix wave = I1-I3 + fix-now triage (theme.init keep cache on error, canvas recolour on theme, Windows README command, watcher error toast dedupe) + M1 (not_fully_merged/diverged kinds), M2 reopen last repo, M3 switch progress + worktree-busy message, M4 serialize stage ops, M5 skip unchanged diff reload, M6 narrow capabilities, M9 no-remote/no-origin-HEAD informational + "set-head --auto" action, M10 remove missing recent. Deferred: M7 mock drift (partly), M8 copy, M11 lazy history.
- Ruling: R12 residual Important (M5 stale diff when status letters unchanged) is load-bearing (live-diff use case) — fixed in the Barrage restyle task: reload capped diffs always on refresh; keep-skip only for full diffs whose signature (incl. index oid from porcelain v2 + worktree mtime/size) is unchanged — cost if wrong: one extra diff call per refresh.
- Ruling: R13 fold into the restyle task too: toast de-dup only for background/watcher-origin errors; busy("worktree") text names the actual op; watch git common dir refs/** + packed-refs for linked worktrees.

### Deferred minors
- Task 1: minor (deferred): Rail hex literals (#1F2A33 active, #5B6675 dot) should be tokens before light theme (Task 7)
- Task 1: minor (deferred): font OFL licences not recorded in repo (release step)
- Task 2: minor (deferred): unbounded process output buffering for giant text diffs (numstat pre-check or runner cap later)
- Task 2: minor (deferred): mixed LFS case (pointer in index vs real binary in worktree) gives inconsistent sizes; stale "capped at 5,000" doc on diff_file_with_limit, diff_file lost doc; textconv test asserts weakly (marker-file test better)
- Task 3: minor (deferred): Tauri arg-deserialisation errors arrive as plain strings → api.ts must normalise to {kind:"internal"} (Task 5)
- Task 3: minor (deferred): CSP not exercised at runtime → verify in Task 7 run
- Task 3: minor (deferred): ignore filter doesn't rescan on .git/info/exclude or core.excludesFile edits; force-added tracked files under ignored dirs missed by watcher until next refresh
- Task 3: minor (deferred): M3 ignore-set check-then-set not atomic (microsecond window, filtering only); N1 test could assert hand-off happened; ignored_dirs `:name` unit test
- Task 4: minor (deferred): concurrent history misses can shrink cache; cancel token read before busy slot (tiny window); refs() ignores truncated; history walk not cancellable; concurrent-open test uses join! not spawn
- Task 4: minor (deferred): different-tip-set walks thrash cache; gix opened twice per page; single topo walk still scales with history size on huge repos (spike 0b / commit-graph)
- Task 5: minor (deferred): watcher refresh errors toast every time (dedupe); VirtualList keys by index; light-theme token gaps (Task 7)
- Task 5: minor (deferred): startWatching/stopWatching race leaks one listener (App mounts once); MOCK_ALLOWED duplicated condition; loading-label fixed 46px height; no tests for stopWatching/App cleanup
- Task 6: minor (deferred): history search (needs backend query); roving tabindex for lists; theme change doesn't recolour canvas until scroll; branches not refreshed on external switch; RefChip head vs local by colour+weight only
- Task 6: minor (deferred): shallow boundary commit listed as whole-tree add (label it in UI later); fullLoading true during first capped load (cosmetic)
- Task 7: minor (deferred): lockable_patterns display parser lives in desktop crate (move to barrage-lfs later); "updated…" doesn't tick; light text-3/4 nearly identical + status-off dot 2.8:1 (design review); R10(d) tests never RED (regression guards only)
- Task 7: minor (deferred): theme.init treats failed get_setting as dark and overwrites cache; start.test order-dependent; README tauri command POSIX-style
- Final fix wave: minor (deferred): refresh() microtask race can start one overlapping status (results still ordered); IgnoreSet is_dir syscall per event
- Restyle task: minor (deferred): stamp misses same-tick equal-size edit; stat runs after lockability (could join); error text for common-dir; window bg always dark (light flash)

## 2026-12-23-plan-4a-keeper-lock-core

Executed 2026-12-23 and 2026-12-24, commits `ee8b093..47164d8` plus this document. T1 to T7 are the plan tasks.

### Rulings
- Ruling: R1 report missing required variables before parsing any value — the test passes "x" for PORT — cost if wrong: none.
- Ruling: R2 T5 creates src/events.rs with LockEvent and a no-op EventHub — T6 replaces the body — cost if wrong: none.
- Ruling: R3 T6 adds `access_recheck: Duration` to AppState (main uses 300 s) — tests need 100 ms — cost if wrong: one field.
- Ruling: R4 over-limit bodies and malformed JSON also use the error envelope (413 too_large, 400 invalid_request) — client parses one shape — cost if wrong: none.
- Ruling: R5 SIGTERM handling is cfg(unix), Ctrl+C everywhere — Railway is Linux, dev is Windows — cost if wrong: none.
- Ruling: R6 Keeper is its own workspace (sqlite links conflict, plan's fallback) — all Keeper commands run inside services/keeper; T7 gate runs both workspaces and AGENTS.md says so — cost if wrong: a missed gate.
- Ruling: R7 fold T1 minors 1-4 (build.rs migrations trigger, silent watchdog, unix cleanup loop, dropped errors) into round 1 — same small files, later tasks depend on them — cost if wrong: none.
- Ruling: R8 commit trailer names the model that wrote the commit (Sonnet) — accurate attribution, no amend — cost if wrong: none.
- Ruling: R9 T5 logs StoreError via Display only, never Debug — carry into T5 dispatch — cost if wrong: a leaked host name in logs.
- Ruling: R10 T3 row locks are taken in `path_key collate "C"` order, matching the byte order lock() sorts by in Rust — one global order whatever the database collation — cost if wrong: none.
- Ruling: R11 fold T2 minors 1-4 (explicit insert order, explicit read committed, deadlock test ownership + partial overlap, mixed batch + 5,000 paths tests) into T3 — same files, cheap — cost if wrong: none.
- Ruling: R12 T5 rejects paths over 1,024 bytes with 400 — btree index rejects ~2,700 bytes and would read as an outage — cost if wrong: raise one constant.
- Ruling: R13 T5 normalises `\` to `/` in path_prefix; list stays without a row limit in 4a (a truncated lock list would read as "unlocked") — cost if wrong: large responses on huge repos, paginate in 4b.
- Ruling: R14 T5 parses path_prefix through RepoPath (bad prefix → 400; empty or "/" → no filter), supersedes the `\` part of R13 — cost if wrong: none.
- Ruling: R15 T5 also adds the concurrent unlock/force_unlock opposite-order test and orders lock()'s rows by collate "C" — cost if wrong: none.
- Ruling: R16 T4 key cache: 24 h, then refresh must succeed or KeysUnavailable; failed fetches retried at most every 5 s; unknown kid inside the 60 s window → Invalid — fail closed without hammering Microsoft — cost if wrong: a longer outage if Entra's key endpoint is down for a day.
- Ruling: R17 confirm T4: the 60 s window starts on a successful refresh, failures retry after 5 s; an empty key set counts as a failed fetch — matches R16 — cost if wrong: none.
- Ruling: R18 T7 runs HttpKeySource once against Entra's public `common` key endpoint by hand (ignored test, no identifiers sent) — proves the TLS setup — cost if wrong: none.
- Ruling: R19 T5 logs key-fetch failures (reason only) — an outage must be diagnosable — cost if wrong: none.
- Ruling: R20 fold T4 minors into T5: log fetch failure causes, set failed_at when the fetch task panics, honour a declared jwk alg other than RS256 (skip), tests for RS384/PS256 and a realistic Entra key entry — small, same crate — cost if wrong: none.
- Ruling: R21 T6 treats an already past expires_at (leeway) as ending the stream at once after `ready` — cost if wrong: none, client refreshes its token.
- Ruling: R22 no squash of 2f2eb5c/1fb5a5a — history stays append-only, HEAD is green — cost if wrong: one flaky commit when bisecting.
- Ruling: R23 T6 runs each change plus its publish in a spawned task, so a timeout or disconnect cannot commit without publishing — cost if wrong: none; the 60 s poll is the fallback.
- Ruling: R24 accept T5 calls: non-UUID repo id = 404, wrong content type = 400, LOG_LEVEL, Taken { locks, new } — cost if wrong: small API change before any client exists.
- Ruling: R25 fold T5 minors 3, 4, 6, 7, 8 into T6 (method "other", catch-panic with envelope, bearer contract test, lock route on a silent database, collation assert) — same files — cost if wrong: none.
- Ruling: R26 T7 takes minor 5 (firm shutdown bound) and automates start-up failure and log-content checks on the real binary — cost if wrong: none.
- Ruling: R27 slow/idle connection limits: decide in 4b with Railway's proxy facts; README names it as open — Keeper is not deployed in 4a — cost if wrong: a public service open to slow clients, so 4b must not deploy without it.
- Ruling: R28 EventHub gets close(); main calls it on shutdown so open streams do not hold every deploy for 10 s — cost if wrong: none.
- Ruling: R29 T7 sets a Postgres statement_timeout (8 s) on Keeper's pool, not on migrations — a detached change must not hold one of 10 connections forever — cost if wrong: a slow query fails as 503.
- Ruling: R30 out-of-commit-order events accepted in 4a: badges are advisory, the store decides, the 60 s list corrects — README and Plan 5 must say events are hints — cost if wrong: a badge wrong for up to 60 s.
- Ruling: R31 closing a stalled socket (write/idle timeout) joins R27 in 4b, required before any deploy; T6 releases bearer, watch and receiver on time — cost if wrong: idle sockets held on an undeployed service.
- Ruling: R32 fold T6 minors into T7: Arc<LockEvent> in the hub, whole-call timeouts in tests/events.rs, expiry test within 3 s as the brief says, silent-database test pinned near 10 s, a panic inside a change task gives 503 — cost if wrong: none.
- Ruling: R33 silent database network (statement_timeout is server side) and transaction-mode poolers go to 4b with R27/R31 — cost if wrong: a pool connection held until TCP gives up, on an undeployed service.
- Ruling: R34 releases name {path, id}; a re-lock issues a new id; a mismatch is 409 `changed` — a late or repeated release must not remove a newer lock; changes spec 10.2 before any client exists — cost if wrong: clients must keep ids, one more error code.
- Ruling: R35 locks.confirmed_at, refreshed on re-lock — 4b's reconcile needs it — cost if wrong: an unused column.
- Ruling: R36 events over 64 KiB become `resync`, capacity 256 — bounds memory near 16 MiB — cost if wrong: big batches cause a list instead of a live update, and their force-unlock reason is not pushed live.
- Ruling: R37 AZDO_ORGANIZATION is lower-cased, not a GUID — Azure names are case-insensitive — cost if wrong: renaming the organization needs a data update.
- Ruling: R38 forced releases seen by an offline owner: endpoint in 4b — cost if wrong: such an owner learns only from the missing lock until then.
- Ruling: R39 a release that waited while its path was released and locked anew answers 200 without that path — the newer lock stays, `released` tells the truth — cost if wrong: none.
- Ruling: R40 confirmed_at is the transaction start, up to seconds before the lock is won; 4b's reconcile must allow a margin — cost if wrong: a lock won just as a PR completes could be released by reconcile.
- Ruling: R41 a refused lock request briefly row-locks the rows in its way — accepted, bounded by the 8 s timeouts — cost if wrong: short waits for the owner's release.

### Deferred minors
- Task 1: Ctrl+C under `cargo test` leaves one run directory in `target/tmp`, no processes. Leave.
- Task 1: the Unix `process_group` branch of the test server is not compiled or tested locally. First Linux build in 4b.
- Task 3: the 50-round newer-lock test rarely hits its window; a deterministic test covers it. Leave.
- Task 4: no test for a slow key download or for concurrent requests sharing one failed fetch. When the key code next changes.
- Task 6: a stream can pass on one more event just after its token expires. Harmless.
- Task 7: no SIGTERM test. Required in 4b before deploying.
- Task 7: `free_port` in `tests/binary.rs` releases the port before the binary binds it; a rare false failure is possible.
- Final: the shutdown limit with a blocked stdout has no test.
- Final: an empty `locks` body is refused with "no paths were given". Wording only.

### What Plan 4b must take from this
- Before any deployment: everything under "Before any deployment" in `services/keeper/README.md`, and a client-side limit for a database that goes silent on the network (R33).
- `AccessError` needs a variant for "sign-in or consent needed". Today every permission failure is 503.
- Release on merge needs its own audit `kind` and its own release method: only locks of the PR author, confirmed before the PR completed. Do not reuse `force_unlock`.
- `confirmed_at` is the start of the transaction, up to about 8 seconds before the lock was won. Reconcile must allow a margin (R40).
- A 5-minute permission cache plus the 5-minute stream re-check can take almost 10 minutes to notice lost access. Decide whether that is acceptable.
- Keeper accepts a lock on any valid path. The lockable check against `.gitattributes` is 4b.
- An endpoint for past forced releases, so an owner who was offline learns of them (R38).
- Check on Railway that `DELETE` with a body passes the proxy.

### What Plan 5 must take from this
- Follow "Rules for clients" in `services/keeper/README.md`. Events are hints (R30).
- Apply `unlocked` events by lock id. On an id mismatch list again: a late event can name an older lock, and a re-lock is not announced.
- A batch of 5,000 long paths can be locked in one request but may need two to release, because release bodies also carry ids and the limit is 2 MiB.
