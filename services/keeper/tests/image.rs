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
    // The digest decides which image is used, whatever the tag says, so the
    // build checks what is in it.
    let check = format!("RUN test \"$RUST_VERSION\" = {version}");
    // Git may check the file out with Windows line endings.
    assert!(dockerfile.lines().any(|line| line == check), "no {check}");
}

#[test]
fn every_base_image_is_pinned_by_digest() {
    let dockerfile = concat!(env!("CARGO_MANIFEST_DIR"), "/Dockerfile");
    let dockerfile = fs::read_to_string(dockerfile).unwrap();
    let bases: Vec<_> = dockerfile
        .lines()
        .filter_map(|line| line.strip_prefix("FROM "))
        .collect();
    assert_eq!(bases.len(), 2);
    for base in bases {
        let digest = base.split_once("@sha256:").map(|(_, digest)| digest);
        let digest = digest.and_then(|digest| digest.split(' ').next());
        let pinned = digest.is_some_and(|digest| {
            digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        });
        assert!(pinned, "{base}");
    }
}
