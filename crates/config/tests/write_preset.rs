// SPDX-License-Identifier: AGPL-3.0-or-later
//! Zapis presetu do pliku: kolizje bezpiecznych nazw i dowiązania.
use config::*;
use std::path::PathBuf;

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Self {
        let d = std::env::temp_dir().join(format!("plyline-write-preset-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read_id(p: &std::path::Path) -> String {
    PresetFile::from_json(&std::fs::read_to_string(p).unwrap()).unwrap().id
}

#[test]
fn colliding_safe_names_get_numbered_files() {
    let tmp = Tmp::new("collide");
    // "user.a b" i "user.a/b" dają tę samą bezpieczną nazwę "user.a_b".
    let a = PresetFile::new("user.a b", PresetType::Filament, "A");
    let b = PresetFile::new("user.a/b", PresetType::Filament, "B");
    assert_eq!(preset_file_stem(&a.id), preset_file_stem(&b.id));
    let pa = write_preset(&tmp.0, &a).unwrap();
    let pb = write_preset(&tmp.0, &b).unwrap();
    assert_ne!(pa, pb);
    assert!(pb.ends_with("filament/user.a_b-2.json"), "{}", pb.display());
    assert_eq!(read_id(&pa), "user.a b");
    assert_eq!(read_id(&pb), "user.a/b");
    // Ponowny zapis tego samego presetu nadpisuje jego własny plik.
    assert_eq!(write_preset(&tmp.0, &a).unwrap(), pa);
    assert_eq!(write_preset(&tmp.0, &b).unwrap(), pb);
    // Obcy plik (nie preset) pod tą nazwą nie jest nadpisywany.
    let c = PresetFile::new("user.c", PresetType::Filament, "C");
    let foreign = tmp.0.join("filament").join("user.c.json");
    std::fs::write(&foreign, "not a preset").unwrap();
    let pc = write_preset(&tmp.0, &c).unwrap();
    assert_ne!(pc, foreign);
    assert_eq!(std::fs::read_to_string(&foreign).unwrap(), "not a preset");
}

#[cfg(unix)]
#[test]
fn symlinked_preset_file_is_not_followed() {
    let tmp = Tmp::new("symlink");
    let outside = tmp.0.join("outside.txt");
    std::fs::write(&outside, "keep").unwrap();
    std::fs::create_dir_all(tmp.0.join("filament")).unwrap();
    std::os::unix::fs::symlink(&outside, tmp.0.join("filament").join("user.x.json")).unwrap();
    let p = write_preset(&tmp.0, &PresetFile::new("user.x", PresetType::Filament, "X")).unwrap();
    assert!(p.ends_with("filament/user.x-2.json"));
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "keep");
}
