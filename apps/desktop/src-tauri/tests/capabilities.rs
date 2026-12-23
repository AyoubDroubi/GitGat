//! The main window's capabilities are exactly what the UI uses.
//!
//! App commands registered with `generate_handler!` need no capability entry:
//! Tauri 2 checks the ACL for them only when the app ships an app manifest
//! (`tauri_build::Attributes::app_manifest`), which this app does not
//! (tauri 2.13 `webview/mod.rs`: plugin commands, an app ACL manifest or a
//! remote origin trigger the check). Plugin commands do: the UI calls
//! `listen`/`unlisten` (`plugin:event|…`, see `api.ts::onRepoChanged`) and the
//! dialog plugin's `open` (`api.ts::pickFolder`), nothing else.

use std::path::Path;

use serde_json::Value;

fn read(rel: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

const USED: [&str; 3] = [
    "core:event:allow-listen",
    "core:event:allow-unlisten",
    "dialog:allow-open",
];

#[test]
fn the_default_capability_grants_only_what_the_ui_uses() {
    let caps = read("capabilities/default.json");
    let granted: Vec<&str> = caps["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert_eq!(granted, USED);
    assert_eq!(caps["windows"], serde_json::json!(["main"]));
}

#[test]
fn every_granted_permission_exists_in_the_generated_acl() {
    // Written by tauri-build (build.rs) before the tests compile.
    let acl = read("gen/schemas/acl-manifests.json");
    for id in USED {
        let (plugin, permission) = id.rsplit_once(':').unwrap();
        assert!(
            acl[plugin]["permissions"][permission].is_object(),
            "{id} is not a permission tauri knows"
        );
    }
}
