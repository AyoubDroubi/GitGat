# Barrage Keeper. The build context is the root of the repository:
#   docker build -f services/keeper/Dockerfile .

# The version is the one in rust-toolchain.toml, and `tests/image.rs` compares
# them. The file itself is left out: it also asks for clippy and rustfmt.
# Both base images are pinned by the digest of their index, read on 2026-12-24.
# A digest wins over its tag, so a new version needs both.
FROM rust:1.98.1-slim-trixie@sha256:4cd829461bd5c4d511c32e269da9cb8929223b666519d8004e35fc8d1d771ab7 AS build
RUN test "$RUST_VERSION" = 1.98.1
WORKDIR /src
# Keeper needs barrage-core, which takes its settings from the root manifest.
COPY Cargo.toml ./
COPY crates/barrage-core crates/barrage-core
COPY services/keeper/Cargo.toml services/keeper/Cargo.lock services/keeper/build.rs services/keeper/
COPY services/keeper/migrations services/keeper/migrations
COPY services/keeper/src services/keeper/src
RUN cargo build --release --locked --manifest-path services/keeper/Cargo.toml

# The same Debian release as above, for its glibc. Runs as uid 65532, and holds
# no shell.
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd
COPY --from=build /src/services/keeper/target/release/barrage-keeper /barrage-keeper
EXPOSE 8080
# Not through a shell, so that the service itself receives SIGTERM.
ENTRYPOINT ["/barrage-keeper"]
