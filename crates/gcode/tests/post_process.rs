// SPDX-License-Identifier: AGPL-3.0-or-later
//! Skrypty przetwarzania końcowego uruchamiane naprawdę (`cmd` / `sh`).

use gcode::post_process::PostProcess;
use std::path::{Path, PathBuf};
use std::time::Duration;

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Self {
        let d = std::env::temp_dir().join(format!("plyline-pp-test-{tag}-{}", std::process::id()));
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

/// Polecenie skryptu, który dopisuje komentarz z nazwą docelową i wartością ustawienia.
fn append_script(dir: &Path) -> String {
    if cfg!(windows) {
        let bat = dir.join("append.bat");
        std::fs::write(&bat, "@>> \"%~1\" echo ; post-processed for %SLIC3R_PP_HOST% %SLIC3R_LAYER_HEIGHT%\r\n")
            .unwrap();
        format!("\"{}\"", bat.display())
    } else {
        r#"sh -c 'echo "; post-processed for $SLIC3R_PP_HOST $SLIC3R_LAYER_HEIGHT" >> "$0"'"#.to_string()
    }
}

fn failing_script(dir: &Path) -> String {
    if cfg!(windows) {
        let bat = dir.join("fail.bat");
        std::fs::write(&bat, "@echo something went wrong 1>&2\r\n@exit /b 3\r\n").unwrap();
        format!("\"{}\"", bat.display())
    } else {
        r#"sh -c 'echo "something went wrong" >&2; exit 3'"#.to_string()
    }
}

fn slow_script(dir: &Path) -> String {
    if cfg!(windows) {
        let bat = dir.join("slow.bat");
        std::fs::write(&bat, "@ping -n 6 127.0.0.1 >nul\r\n").unwrap();
        format!("\"{}\"", bat.display())
    } else {
        "sh -c 'sleep 5'".to_string()
    }
}

/// Pliki tymczasowe aplikacji pozostawione w katalogu.
fn stray_files(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".plyline-pp-"))
        .collect()
}

fn env() -> Vec<(String, String)> {
    vec![("SLIC3R_LAYER_HEIGHT".into(), "0.2".into())]
}

#[test]
fn script_appends_and_export_writes_result() {
    let tmp = Tmp::new("ok");
    let pp = PostProcess::new(vec![append_script(&tmp.0), append_script(&tmp.0)], env());
    let dest = tmp.0.join("out.gcode");
    pp.export(b"G28\n", &dest).unwrap();
    let text = std::fs::read_to_string(&dest).unwrap();
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    assert_eq!(lines, ["G28", "; post-processed for File 0.2", "; post-processed for File 0.2"]);
    // Plik roboczy (obok celu) i dziennik skryptu zostały usunięte.
    assert_eq!(stray_files(&tmp.0), Vec::<String>::new());

    // Przy wysyłce: wynik w pamięci, host = rodzaj drukarki.
    let out = pp.process_bytes(b"G28\n", "cube.gcode", "Moonraker").unwrap();
    assert!(String::from_utf8(out).unwrap().contains("; post-processed for Moonraker 0.2"));
}

#[test]
fn failing_script_leaves_no_output() {
    let tmp = Tmp::new("fail");
    let pp = PostProcess::new(vec![failing_script(&tmp.0)], env());
    let dest = tmp.0.join("out.gcode");
    let err = pp.export(b"G28\n", &dest).unwrap_err();
    assert!(err.contains("3"), "{err}");
    assert!(err.contains("something went wrong"), "{err}");
    assert!(!dest.exists());
    assert_eq!(stray_files(&tmp.0), Vec::<String>::new());

    // Brak programu.
    let pp = PostProcess::new(vec!["plyline-no-such-program-xyz".into()], env());
    assert!(pp.export(b"G28\n", &dest).is_err());
    assert!(!dest.exists());
}

#[test]
fn slow_script_times_out() {
    let tmp = Tmp::new("slow");
    let mut pp = PostProcess::new(vec![slow_script(&tmp.0)], env());
    pp.timeout = Duration::from_millis(300);
    let dest = tmp.0.join("out.gcode");
    let started = std::time::Instant::now();
    let err = pp.export(b"G28\n", &dest).unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
    assert!(err.contains("timed out"), "{err}");
    assert!(!dest.exists());
}

#[test]
fn empty_post_process_just_writes() {
    let tmp = Tmp::new("empty");
    let dest = tmp.0.join("out.gcode");
    PostProcess::default().export(b"G1\n", &dest).unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"G1\n");
}
