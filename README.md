# GitGat v2

GitGat v2 is a native desktop version-control client, written in Rust, for teams that work with unmergeable binary files (Unreal Engine `.uasset` / `.umap`, `.psd`, `.blend`, `.fbx`). It makes exclusive file locking a first-class, enforced workflow inside a light, modern Git client, so two people never silently overwrite each other's binary work. Scope is version control only: Git operations, visualisation, locking, and the forge features needed to get a change merged. Design: `docs/superpowers/specs/2026-12-23-gitgat-rebuild-design.md`.

## Develop

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Requires Rust 1.98.1 (pinned by `rust-toolchain.toml`) and Git 2.45 or newer. There are no GitHub Actions; verify locally.
