// SPDX-License-Identifier: AGPL-3.0-or-later
//! `plyline-cli presets bundle`: archiwa producentów i indeks aktualizacji presetów.

use std::path::{Path, PathBuf};
use std::process::Command;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

/// Mała kopia wbudowanych presetów (generic + Creality) – pełna biblioteka producentów
/// to kilkadziesiąt pakietów.
fn small_profiles(base: &Path) -> PathBuf {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
    let dir = base.join("profiles");
    for v in ["generic", "creality"] {
        copy_dir(&repo.join(v), &dir.join(v));
    }
    dir
}

#[test]
fn bundle_writes_archives_and_index() {
    let base = std::env::temp_dir().join(format!("plyline-cli-bundle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let profiles = small_profiles(&base);
    let out = base.join("out");
    let status = Command::new(env!("CARGO_BIN_EXE_plyline-cli"))
        .arg("--profiles")
        .arg(&profiles)
        .args(["presets", "bundle", "--out"])
        .arg(&out)
        .env_remove("PLYLINE_UPDATE_KEY")
        .output()
        .unwrap();
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    let text = std::fs::read_to_string(out.join("profiles-index.json")).unwrap();
    let index = config::bundles::parse_index(&text).unwrap();
    assert_eq!(index.vendors.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["creality", "generic"]);
    assert!(index.generated > 1_700_000_000);
    // Bez klucza – indeks niepodpisany (ostrzeżenie).
    assert!(!out.join("profiles-index.json.sig").exists());
    for e in &index.vendors {
        let bytes = std::fs::read(out.join(&e.url)).unwrap();
        assert_eq!(config::bundles::sha256_hex(&bytes), e.sha256);
        assert_eq!(e.url, format!("{}-{}.zip", e.id, e.version));
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn keygen_and_signed_bundle() {
    let base = std::env::temp_dir().join(format!("plyline-cli-keygen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let profiles = small_profiles(&base);
    let cli = || Command::new(env!("CARGO_BIN_EXE_plyline-cli"));

    // Nie wewnątrz repozytorium Git.
    let inside = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("keygen-must-fail");
    let r = cli().args(["presets", "keygen", "--out"]).arg(&inside).output().unwrap();
    assert!(!r.status.success());
    assert!(!inside.exists());

    let keys = base.join("keys");
    let r = cli().args(["presets", "keygen", "--out"]).arg(&keys).output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    // Drugi raz nie nadpisuje.
    assert!(!cli().args(["presets", "keygen", "--out"]).arg(&keys).output().unwrap().status.success());
    let public =
        config::signing::parse_public_keys(&std::fs::read_to_string(keys.join("plyline-update.pub")).unwrap()).unwrap();
    assert_eq!(public.len(), 1);

    let out = base.join("dist");
    let r = cli()
        .arg("--profiles")
        .arg(&profiles)
        .args(["presets", "bundle", "--generated", "1700000123", "--sign-key"])
        .arg(keys.join("plyline-update.key"))
        .arg("--out")
        .arg(&out)
        .env_remove("PLYLINE_UPDATE_KEY")
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let bytes = std::fs::read(out.join("profiles-index.json")).unwrap();
    let sig = std::fs::read(out.join("profiles-index.json.sig")).unwrap();
    let index = config::bundles::verify_index(&bytes, Some(&sig), &public).unwrap();
    assert_eq!(index.generated, 1700000123);

    // Klucz z PLYLINE_UPDATE_KEY (tekst pliku klucza, jak sekret w CI).
    let out2 = base.join("dist2");
    let r = cli()
        .arg("--profiles")
        .arg(&profiles)
        .args(["presets", "bundle", "--out"])
        .arg(&out2)
        .env("PLYLINE_UPDATE_KEY", std::fs::read_to_string(keys.join("plyline-update.key")).unwrap())
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let bytes = std::fs::read(out2.join("profiles-index.json")).unwrap();
    let sig = std::fs::read(out2.join("profiles-index.json.sig")).unwrap();
    assert!(config::bundles::verify_index(&bytes, Some(&sig), &public).is_ok());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn embedded_key_file_parses() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles/update-keys.pub");
    config::signing::parse_public_keys(&std::fs::read_to_string(path).unwrap()).unwrap();
}
