//! The container image is not built here, only checked against the repository.

use std::fs;

#[test]
fn the_image_uses_the_rust_version_of_the_repository() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let toolchain = fs::read_to_string(format!("{root}/rust-toolchain.toml")).unwrap();
    let version = toolchain
        .lines()
        .find_map(|line| line.strip_prefix("channel = \"")?.strip_suffix('"'))
        .expect("no channel");
    let dockerfile = fs::read_to_string(format!("{root}/services/keeper/Dockerfile")).unwrap();
    let image = format!("FROM rust:{version}-slim-");
    assert!(dockerfile.contains(&image), "the image is not {image}*");
}
