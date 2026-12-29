# Handover: Barrage Gate and Barrage Keeper

State on 2026-12-28. Start here, then read the documents linked below.

## What exists

| Part | Where | State |
|---|---|---|
| Engine | `crates/barrage-{core,process,git,lfs,store}` | Works on local repositories and ordinary remotes |
| Comparing in Unreal | `crates/barrage-unreal` | Finds the project and its engine, writes both versions of an asset and starts Unreal Editor with them. Used by `barrage compare`; the window has no button for it yet |
| Command line | `crates/barrage-cli` (`barrage`) | Everything that `barrage describe` lists. `locks`, `lock` and `unlock` are written and hidden: nothing can be linked or signed in to, so they answer `not_linked` |
| Barrage Gate | `apps/desktop` (Tauri 2, Svelte 5) | Changes, History, Branches, Assets, Repository files, Settings. Combine for two sides with new commits. Installer for Windows |
| Client of Keeper | `crates/barrage-locks`, tested against a real Keeper by `services/keeper-contract` | Lists, takes and releases locks, knows who holds a file and which files are read-only. Only the hidden lock commands use it |
| Barrage Keeper | `services/keeper` (axum, Postgres) | Lock service, deployed on Railway. Refuses every repository until plan 4b |

**File locking does not protect anything yet.** Gate and Keeper are not connected, and nothing blocks a merge.

## Next steps, in order

1. **Plan 0, Azure DevOps trial.** Needs from the owner: an organisation name, a test repository, and someone who can register two Microsoft Entra applications.
2. **Plan 4b, Keeper on Azure.** Check repository access, block merges that touch files locked by someone else, release locks after a merge.
3. **Plan 5, locking in Gate and the command line.** Sign-in, Lock and Unlock, read-only files, who holds what. The part without Azure is `superpowers/plans/2026-12-24-plan-5a-locking-in-the-client.md`. The owner has not approved it yet, and nothing more of it is built before that.
4. **Plans 2, 6 and 7.** Azure connector, updates and signing, other forges.

The design of the link between Gate and Keeper is in `superpowers/specs/2026-12-24-link-assets-cli-design.md`. The owner has not reviewed it yet.

## Known gaps

- Committing leftover files needs a second confirmation in Gate, or `--with-left-over` in the command line, but is not blocked. Whether to block it is the owner's decision.
- A Barrage Gate process can stay after its window closes while a program that git started, such as gpg-agent, still runs.
- A long pull or push goes on without progress or Cancel once another repository is open.
- An SSH server that accepts a connection and stays silent is ended only by the overall time limit or by cancelling.
- Killing `barrage` and `barrage-guard` in the same moment lets the running git finish without its lock.
- A merge in which your version wins for every file has nothing staged, so the window cannot finish it. `barrage commit` and git can.
- The installer is not signed, so Windows SmartScreen warns. There are no automatic updates.
- Not tried: a real Unreal Editor or project, a very large repository, Azure DevOps, macOS and Linux clients.

## Working on it

- Checks: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`, at the root and again in `services/keeper` and `services/keeper-contract`. In `apps/desktop/ui`: `npm test`, `npm run check`, `npm run build`.
- There are no GitHub Actions; verify locally. `main` is the old v1 and `production` is reserved.
- Never try git commands inside a real working copy. Use a throwaway repository: a `git reset --hard` in the wrong folder has already lost uncommitted work once.
- Decisions and deferred items: `superpowers/2026-12-23-execution-rulings.md`. Design: `superpowers/specs/2026-12-23-gitgat-rebuild-design.md`. Keeper settings: `../services/keeper/README.md`.
