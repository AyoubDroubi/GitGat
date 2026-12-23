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
