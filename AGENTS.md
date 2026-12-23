# Barrage repository instructions

Barrage is the project: **Barrage Gate** (desktop Git client, Rust/Tauri) and **Barrage Keeper** (lock service, Railway + Postgres). The GitHub repository is still named GitGat until the owner renames it.

- `v2` is the active branch: the Rust rebuild as a Cargo workspace (`crates/barrage-*`).
- `main` holds the v1 (egui) implementation until v2 replaces it. Do not modify it for v2 work.
- `production` is reserved. Never change it without explicit authorization in the current conversation.
- Spec: `docs/superpowers/specs/2026-12-23-gitgat-rebuild-design.md`. Roadmap: `docs/superpowers/plans/2026-12-23-gitgat-v2-roadmap.md`.
- `docs/LOCKING-ARCHITECTURE.md` and `docs/SECURITY-THREAT-MODEL.md` are v1 documents kept for history. Where they disagree with the v2 spec, the v2 spec wins (e.g. v2 sets `lfs.setlockablereadonly=false` and applies read-only flags itself).
- Git is the source of repository truth; SQLite stores Barrage Gate metadata only.
- Commits need the owner's explicit approval. Nothing is pushed without authorization.
- A TODO can be marked DONE only with build/test evidence.

## Safety invariants

- No shell: processes are spawned with separate arguments only. Every git invocation sets `GIT_TERMINAL_PROMPT=0` and never blocks on input.
- Pull is fast-forward only. No force push exists anywhere. Branch delete uses `-d` only.
- Discard never deletes untracked files. A dirty worktree (tracked changes) blocks branch switching.
- Lockability is resolved from the default branch tree, never the working tree. `lfs.setlockablereadonly` is `false`; Barrage Gate manages read-only flags itself.
- Lock path comparison is case-insensitive; original case is kept for display.
- No tokens, PATs, or secrets in code, config, tests, or SQLite.
- Every change passes `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, both at the repository root and in `services/keeper`, which is its own workspace.

## No GitHub Actions (mandatory)

GitHub Actions is prohibited in this repository (owner decision, 2026-10-28).

- Never create, restore, or edit files under `.github/workflows/`, and never trigger or rely on workflow runs.
- Never propose GitHub Actions as a CI/CD solution. Deployment goes through the Railway (backend) and Cloudflare Workers/Pages (frontend) Git integrations from the production branch.
- Verify locally (build and tests) before pushing. A broken production deploy gets fixed and redeployed; that is acceptable.
