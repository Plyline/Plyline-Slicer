// SPDX-License-Identifier: AGPL-3.0-or-later
//! `plyline-cli presets bundle`: archiwa producentów i indeks aktualizacji presetów.

use std::path::PathBuf;
use std::process::Command;

#[test]
fn bundle_writes_archives_and_index() {
    let profiles = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
    let out = std::env::temp_dir().join(format!("plyline-cli-bundle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let status = Command::new(env!("CARGO_BIN_EXE_plyline-cli"))
        .arg("--profiles")
        .arg(&profiles)
        .args(["presets", "bundle", "--out"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    let text = std::fs::read_to_string(out.join("profiles-index.json")).unwrap();
    let index = config::bundles::parse_index(&text).unwrap();
    assert_eq!(index.vendors.len(), 4);
    for e in &index.vendors {
        let bytes = std::fs::read(out.join(&e.url)).unwrap();
        assert_eq!(config::bundles::sha256_hex(&bytes), e.sha256);
        assert_eq!(e.url, format!("{}-{}.zip", e.id, e.version));
    }
    let _ = std::fs::remove_dir_all(&out);
}
