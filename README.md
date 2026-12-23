# Barrage

Barrage is a family of tools for teams that work with unmergeable binary files (Unreal Engine `.uasset` / `.umap`, `.psd`, `.blend`, `.fbx`):

- **Barrage Gate**: the native desktop version-control client (Rust/Tauri). It makes exclusive file locking a first-class, enforced workflow inside a light, modern Git client, so two people never silently overwrite each other's binary work. Scope is version control only: Git operations, visualisation, locking, and the forge features needed to get a change merged.
- **Barrage Keeper**: the future lock service (Railway + Postgres).

This repository currently holds the Barrage Gate headless engine (`crates/barrage-*`). Design: `docs/superpowers/specs/2026-12-23-gitgat-rebuild-design.md`.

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
