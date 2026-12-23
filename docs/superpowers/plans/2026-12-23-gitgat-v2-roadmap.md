# Barrage Gate — Plan Roadmap

Spec: `docs/superpowers/specs/2026-12-23-gitgat-rebuild-design.md`

The spec covers several independent subsystems, so it is delivered as a sequence of
plans. Each plan ends in working, tested software. Each plan is written in full only
when the previous one is done, so it can use what was actually built.

| # | Plan | Spec sections | Ends with | Depends on |
|---|---|---|---|---|
| 0 | Spikes (throwaway) | 11 phase 0 | Written findings: Azure Entra + LFS over HTTPS works through our credential helper; UE5 status benchmark numbers; Tauri 500k-row list at 60 fps | Owner's Azure test org/repo + a real UE5 project |
| 1 | **Headless engine** (DONE, 152 tests) | 8.2, 8.3 safety, 8.4, 9.1, 12 | Cargo workspace on branch `v2`: core, process, git, lfs, store crates with unit + temp-repo integration tests | — |
| 2 | Auth + Azure forge | 6, 8.2 auth/forge, 10.3 desktop side | Entra PKCE/device-code sign-in, keychain refresh tokens, git credential helper, Azure repo/PR REST client | 1, spike 0a |
| 3 | Desktop shell + core screens (3a: local repos, before Plan 2) | 8.1, 8.3 screens 1–4, 7 | Tauri 2 + Svelte app: repositories, changes, diffs, history graph, branches/sync — usable daily without locking | 1, 2, spike 0c |
| 4a | Barrage Keeper: lock core (needs nothing from the owner). Alone it protects no repository | 9.2, 9.6, 10 | axum + Postgres service, tested locally: Entra token check, lock API, SSE, audit. Refuses every repository until 4b | 1 |
| 4b | Barrage Keeper: Azure integration. Needs from the owner: an Azure test org and repo, two Entra app registrations, approval for Railway resources | 9.2, 9.5, 9.6, 10 | On-behalf-of permission checks, enrollment, service hooks, `barrage/lock-check` status, release on merge, reconcile, an endpoint that shows past forced releases so that an owner who was offline learns of them (spec 9.6), Railway staging (from `v2`) | 4a, 2 (shared auth knowledge), spike 0a |
| 5 | Locking in the client | 9.1, 9.3, 9.4, 8.3 screen 5 | Read-only management, badges, Locks screen, batch lock, stage/commit gate, one-click Submit, UE plugin detection | 3, 4b |
| 6 | Azure PRs in the client | 8.3 screen 6 | PR list/create/status incl. `barrage/lock-check` | 3, 4b |
| 7 | Ship | 11 phase 4 | Installer, auto-update, crash reporting, user docs, `production` switch (owner authorisation) | 5, 6 |
| Later | Unreal plugin, GitHub/GitLab + `LfsLockBackend`, branch-aware and soft locks | 11 "Later" | — | 7 |

Plan 0 can run in parallel with Plan 1 (it needs owner-provided Azure access).
Plan 4a needs only Plan 1, so it can run in parallel with Plans 2 and 3.
