# Barrage

Barrage is a family of tools for teams that work with unmergeable binary files (Unreal Engine `.uasset` / `.umap`, `.psd`, `.blend`, `.fbx`):

- **Barrage Gate**: the native desktop version-control client (Rust/Tauri). It makes exclusive file locking a first-class, enforced workflow inside a light, modern Git client, so two people never silently overwrite each other's binary work. Scope is version control only: Git operations, visualisation, locking, and the forge features needed to get a change merged.
- **Barrage Keeper**: the lock service (`services/keeper`, Railway + Postgres). It is not connected to Gate yet, so file locking does not protect anything today.

This repository holds the engine and command line (`crates/barrage-*`), the desktop app (`apps/desktop`) and the lock service (`services/keeper`). Start with `docs/HANDOVER.md`. Design: `docs/superpowers/specs/2026-12-23-gitgat-rebuild-design.md`.

## Command line

`barrage` is the same engine without a window, for people, scripts and AI agents. Build it with `cargo build --release -p barrage-cli`; the program is `target/release/barrage`. On Windows keep `barrage.exe` and `barrage-guard.exe` in the same folder: without the second one, programs that git leaves running end with each command.

```
barrage status | assets | diff | log | branches | rules      read only
barrage stage | unstage | commit | switch | branch           local changes
barrage fetch | pull | push                                  network
barrage doctor                                               checks git, git-lfs, the remote and the rules
barrage describe [command]                                   every command, argument and error code, as JSON
barrage skill --install | --remove                           teaches Claude Code to use it
```

- `--json` prints exactly one document on stdout: `{"ok":true,"data":...}` or `{"ok":false,"error":{"code","message","hint"}}`. An error about certain files also lists all of them in `files`.
- Exit codes: 0 done, 1 failed, 2 wrong usage, 3 refused by a safety rule, 4 network or service unavailable. `doctor` exits 0 whenever it could look; read `healthy`.
- It never prompts. Pull is fast-forward only, nothing is ever forced, and there is no `discard`.
- Killing `barrage` also stops the git it started (Windows, Linux). A stopped write can leave an `index.lock`; `status` names it, and the next write says `index_locked`.
- After a stopped `switch` or `pull`, `status` lists the leftover files. `unknown` ones may be half written: look at them first. Unstage a staged leftover before you restore or delete it. `commit` refuses leftovers unless you pass `--with-left-over`.
- A switch or pull that stops half way (a file is open in another program, an LFS download fails) leaves files that look like your changes. The error is `files_in_use` or `partly_updated`, and `status` lists them under `unfinished` until they are restored or deleted. Never commit them.
- `commit` answers `"detached": true` when no branch holds the new commit. `switch` refuses to leave such a commit behind.
- Paths start at the root of the repository, wherever the command runs. `--repo <path>` selects the repository.
- Lists stop at `--limit` (0 means all) and then say `"truncated": true`.

Claude Code learns it with `barrage skill --install`; run that again after an update. Another AI agent needs one instruction, "run `barrage describe` first", and then works like this:

```
barrage status --json
barrage assets --kind blueprint --search hero --json
barrage stage Content/BP_Hero.uasset --json
barrage commit -m "Raise the hero's jump height" --json
barrage push --json        # exit 3, "rejected_non_fast_forward": pull first
```

## Develop

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Desktop app (Tauri + Svelte), from `apps/desktop` (the Tauri CLI must run in the folder that contains `src-tauri`):

Windows PowerShell (5.1 has no `&&`; use `;`):

```powershell
cd apps/desktop; npm --prefix ui install
npx --prefix ui tauri dev            # starts `npm run dev:tauri` (Vite on 1420) and the app
npm --prefix ui test                 # vitest
npm --prefix ui run check            # svelte-check
```

Git Bash / macOS / Linux:

```
cd apps/desktop
npm --prefix ui install
./ui/node_modules/.bin/tauri dev     # same as `npx --prefix ui tauri dev`
npm --prefix ui test                 # vitest
npm --prefix ui run check            # svelte-check
```

`npx --prefix ui tauri` runs the Tauri CLI installed in `ui/node_modules` while staying in `apps/desktop`, the folder the CLI searches for `src-tauri`.

`dev:tauri` passes `--bypass-lock`, so a browser preview of the same UI on another port does not stop the app from starting. Port 1420 must be free.

Requires Rust 1.98.1 (pinned by `rust-toolchain.toml`) and Git 2.45 or newer. There are no GitHub Actions; verify locally.
