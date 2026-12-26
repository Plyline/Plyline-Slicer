// SPDX-License-Identifier: AGPL-3.0-or-later
use super::*;
use std::io::{Cursor, Write};

fn archive(name: &str, data: &[u8]) -> (Package, Vec<u8>) {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(data).unwrap();
    let data = z.finish().unwrap().into_inner();
    (Package { revision: 3, sha256: bundles::sha256_hex(&data), size: data.len() as u64 }, data)
}

fn manifest(p: Package) -> Manifest {
    Manifest {
        backend: VERSION.into(),
        notes: String::new(),
        frontend: Some(p.clone()),
        languages: Some(p),
        windows_x64: None,
    }
}

#[test]
fn exact_backend_and_newer_components_only() {
    let mut m = manifest(archive("index.html", b"<script></script>").0);
    let mut state = Updates::default();
    assert_eq!(offer(&m, &state).unwrap().kind, Kind::Frontend);
    state.frontend.revision = 3;
    assert_eq!(offer(&m, &state).unwrap().kind, Kind::Languages);
    state.languages.revision = 4;
    assert!(offer(&m, &state).is_none());
    m.backend = "0.0.1".into();
    assert!(offer(&m, &Updates::default()).is_none());
    m.backend = "900.0.0".into();
    let info = offer(&m, &state).unwrap();
    assert_eq!(info.kind, Kind::WindowsX64);
    assert!(!info.supported);
    m.windows_x64 = m.frontend.clone();
    assert_eq!(offer(&m, &state).unwrap().supported, cfg!(all(windows, target_arch = "x86_64")));
}

#[test]
fn cache_is_authenticated_and_committed_only_after_boot() {
    let key = signing::SecretKey::from_seed(&[4; 32]);
    let keys = key.public().to_line("test");
    let (p, bytes) = archive("index.html", b"<style></style><script></script>");
    let json = serde_json::to_string(&manifest(p.clone())).unwrap();
    let mut signed = Signed { signature: key.sign(json.as_bytes()), json };
    assert!(signed.verify(KEYS).is_err());
    let dir = std::env::temp_dir().join(format!("plyline-cache-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join(&p.sha256);
    write_atomic(&file, &bytes).unwrap();
    let read = || read_component(&dir, Kind::Frontend, &keys);
    assert!(read().is_err());
    commit(&dir, Kind::Frontend, &signed).unwrap();
    let ui = read().unwrap();
    assert_eq!(ui.revision, 3);
    let html = std::str::from_utf8(&ui.files["/index.html"]).unwrap();
    assert!(html.contains(tauri::utils::assets::SCRIPT_NONCE_TOKEN));
    assert!(html.contains(tauri::utils::assets::STYLE_NONCE_TOKEN));
    let mut corrupted = bytes.clone();
    corrupted[0] ^= 1;
    write_atomic(&file, &corrupted).unwrap();
    assert!(read().is_err());
    write_atomic(&file, &bytes).unwrap();
    signed.json.push(' ');
    commit(&dir, Kind::Frontend, &signed).unwrap();
    assert!(read().is_err());
    fs::remove_file(file).unwrap();
    fs::remove_file(dir.join("frontend.zip.json")).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn archive_contents_are_scoped_to_component() {
    for (name, data, kind) in [
        ("../index.html", "<script>", Kind::Frontend),
        ("index.html", "bad", Kind::Frontend),
        ("plyline.exe", "wrong", Kind::WindowsX64),
        ("other.exe", "MZ", Kind::WindowsX64),
        ("pl.json", "{}", Kind::Languages),
    ] {
        let (p, bytes) = archive(name, data.as_bytes());
        assert!(unpack(kind, &p, &bytes).is_err(), "{name}");
    }
    let (p, bytes) = archive("pl.json", br#"{"en":"pl","name":"Polski"}"#);
    assert!(unpack(Kind::Languages, &p, &bytes).is_ok());
}
