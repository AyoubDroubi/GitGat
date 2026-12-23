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

Requires Rust 1.98.1 (pinned by `rust-toolchain.toml`) and Git 2.45 or newer. There are no GitHub Actions; verify locally.
