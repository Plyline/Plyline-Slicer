// SPDX-License-Identifier: AGPL-3.0-or-later
//! Kopia presetów użytkownika w repozytorium Git (systemowy program `git`): zapis presetów
//! do folderu (`printer/`, `filament/`, `process/`), `git add -A` i commit tylko przy zmianach,
//! wypchnięcie na żądanie użytkownika oraz przywracanie presetów z takiego folderu.

use crate::preset_manager::{ImportResult, import_presets};
use crate::{AppState, CmdResult};
use config::{Origin, PresetFile, PresetLibrary, PresetType, write_preset};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::State;

const KINDS: [PresetType; 3] = [PresetType::Printer, PresetType::Filament, PresetType::Process];
/// Autor commitów, gdy Git nie ma skonfigurowanego użytkownika (tylko dla tego repozytorium, przez `-c`).
const FALLBACK_NAME: &str = "Plyline";
const FALLBACK_EMAIL: &str = "plyline@localhost";

fn git_command(dir: Option<&Path>) -> Command {
    let mut cmd = Command::new("git");
    if let Some(d) = dir {
        cmd.arg("-C").arg(d);
    }
    // Bez pytań o hasło w terminalu (aplikacja nie ma konsoli) i bez okna konsoli w Windows.
    cmd.env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Uruchamia `git` w `dir`; zwraca standardowe wyjście albo opis błędu.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = git_command(Some(dir)).args(args).output().map_err(not_installed)?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let err = if err.is_empty() { String::from_utf8_lossy(&out.stdout).trim().to_string() } else { err };
    Err(i18n::tr!("git {command} failed: {error}", command = args.first().copied().unwrap_or(""), error = err))
}

fn not_installed(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        i18n::tr!("Git is not installed (or not on PATH). Install it from https://git-scm.com and try again.")
    } else {
        format!("git: {e}")
    }
}

/// Czy program `git` jest dostępny.
pub(crate) fn git_available() -> Result<(), String> {
    let out = git_command(None).arg("--version").output().map_err(not_installed)?;
    if out.status.success() { Ok(()) } else { Err(i18n::tr!("git does not work")) }
}

/// Data i godzina UTC (`2026-12-15 14:03 UTC`) – bez zależności od strefy czasowej.
fn utc_stamp(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Algorytm „days from civil” (H. Hinnant) w odwrotną stronę.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", rem / 3600, rem % 3600 / 60)
}

/// Presety użytkownika (drukarki, filamenty, procesy) do kopii.
fn user_files(lib: &PresetLibrary) -> Vec<PresetFile> {
    let mut files: Vec<PresetFile> = lib
        .iter()
        .filter(|p| p.file.origin == Origin::User && KINDS.contains(&p.file.kind))
        .map(|p| p.file.clone())
        .collect();
    files.sort_by(|a, b| a.id.cmp(&b.id));
    files
}

/// Zapisuje presety do `dir/<rodzaj>/<id>.json`; pliki `.json` usuniętych presetów znikają.
fn write_presets(files: &[PresetFile], dir: &Path) -> Result<(), String> {
    let mut written = HashSet::new();
    for f in files {
        let path = write_preset(dir, f).map_err(|e| format!("{}: {e}", dir.display()))?;
        written.insert(path);
    }
    for kind in KINDS {
        let sub = dir.join(kind.to_string());
        let Ok(entries) = std::fs::read_dir(&sub) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "json") && !written.contains(&p) {
                std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            }
        }
    }
    Ok(())
}

#[derive(Serialize, Debug, PartialEq)]
pub struct BackupResult {
    /// Czy powstał nowy commit (bez zmian – nie).
    committed: bool,
    /// Liczba presetów w kopii.
    presets: usize,
    /// Repozytorium ma zdalne (można wypchnąć).
    has_remote: bool,
    dir: String,
}

/// Kopia presetów w `dir`: `git init` (gdy trzeba), zapis plików, commit przy zmianach.
fn backup(files: &[PresetFile], dir: &Path, now: SystemTime) -> Result<BackupResult, String> {
    git_available()?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Własne repozytorium w tym folderze (nie nadrzędne, w którym folder mógłby leżeć).
    if !dir.join(".git").exists() {
        git(dir, &["init"])?;
    }
    write_presets(files, dir)?;
    git(dir, &["add", "-A"])?;
    let committed = if git(dir, &["status", "--porcelain"])?.trim().is_empty() {
        false
    } else {
        let mut args: Vec<String> = Vec::new();
        let configured = |k: &str| git(dir, &["config", "--get", k]).is_ok_and(|v| !v.trim().is_empty());
        if !configured("user.name") || !configured("user.email") {
            args.extend(["-c".into(), format!("user.name={FALLBACK_NAME}")]);
            args.extend(["-c".into(), format!("user.email={FALLBACK_EMAIL}")]);
        }
        args.extend(["commit".into(), "-m".into(), format!("Presets backup {}", utc_stamp(now))]);
        git(dir, &args.iter().map(String::as_str).collect::<Vec<_>>())?;
        true
    };
    Ok(BackupResult { committed, presets: files.len(), has_remote: has_remote(dir), dir: dir.display().to_string() })
}

fn has_remote(dir: &Path) -> bool {
    git(dir, &["remote"]).is_ok_and(|r| !r.trim().is_empty())
}

/// `git push` (z ustawieniem gałęzi śledzonej przy pierwszym wypchnięciu).
fn push(dir: &Path) -> Result<(), String> {
    git_available()?;
    if !dir.join(".git").exists() {
        return Err(i18n::tr!("{dir} is not a Git repository", dir = dir.display()));
    }
    let remotes = git(dir, &["remote"])?;
    let Some(remote) = remotes.lines().map(str::trim).find(|r| !r.is_empty()) else {
        return Err(i18n::tr!("the repository has no remote – add one with `git remote add origin <url>`"));
    };
    if git(dir, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]).is_ok() {
        git(dir, &["push"])?;
    } else {
        git(dir, &["push", "--set-upstream", remote, "HEAD"])?;
    }
    Ok(())
}

/// Presety z folderu kopii (`printer/`, `filament/`, `process/`); błędne pliki – w `errors`.
fn read_backup(dir: &Path) -> Result<(Vec<PresetFile>, Vec<String>), String> {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut found_dir = false;
    for kind in KINDS {
        let sub = dir.join(kind.to_string());
        let Ok(entries) = std::fs::read_dir(&sub) else { continue };
        found_dir = true;
        let mut paths: Vec<PathBuf> =
            entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
        paths.sort();
        for p in paths {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match std::fs::read_to_string(&p)
                .map_err(|e| e.to_string())
                .and_then(|s| PresetFile::from_json(s.trim_start_matches('\u{feff}')).map_err(|e| e.to_string()))
            {
                Ok(f) if f.kind == kind => files.push(f),
                Ok(_) => errors.push(i18n::tr!("{file}: wrong preset type for this folder", file = name)),
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
    }
    if !found_dir {
        return Err(i18n::tr!("{dir} has no printer/, filament/ or process/ folder", dir = dir.display()));
    }
    Ok((files, errors))
}

// ---------- komendy ----------

#[derive(Serialize)]
pub struct GitBackupInfo {
    /// Zapamiętany folder kopii.
    dir: Option<String>,
    has_remote: bool,
}

#[tauri::command]
pub fn git_backup_info(state: State<AppState>) -> CmdResult<GitBackupInfo> {
    let dir = state.settings.lock().map_err(|e| e.to_string())?.data.git_backup_dir.clone();
    let has_remote = dir.as_deref().map(Path::new).is_some_and(|d| d.join(".git").exists() && has_remote(d));
    Ok(GitBackupInfo { dir, has_remote })
}

/// Kopia presetów do folderu `dir` (zapamiętywanego na następny raz).
#[tauri::command]
pub async fn git_backup(state: State<'_, AppState>, dir: String) -> CmdResult<BackupResult> {
    let files = user_files(&*state.library.read().map_err(|e| e.to_string())?);
    {
        let mut s = state.settings.lock().map_err(|e| e.to_string())?;
        if s.data.git_backup_dir.as_deref() != Some(dir.as_str()) {
            s.data.git_backup_dir = Some(dir.clone());
            s.save()?;
        }
    }
    tauri::async_runtime::spawn_blocking(move || backup(&files, Path::new(&dir), SystemTime::now()))
        .await
        .map_err(|e| e.to_string())?
}

/// `git push` w folderze kopii – tylko na wyraźne polecenie użytkownika.
#[tauri::command]
pub async fn git_push(dir: String) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || push(Path::new(&dir))).await.map_err(|e| e.to_string())?
}

/// Import presetów z folderu kopii (identyczne pomijane, kolizje dostają nowe nazwy).
#[tauri::command]
pub fn git_restore(state: State<AppState>, dir: String) -> CmdResult<ImportResult> {
    let (files, errors) = read_backup(Path::new(&dir))?;
    let mut lib = state.library.write().map_err(|e| e.to_string())?;
    let mut result = import_presets(&mut lib, &state.user_dir, files)?;
    result.skipped.extend(errors);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use indexmap::IndexMap;
    use std::time::Duration;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let d = std::env::temp_dir().join(format!("plyline-git-{tag}-{}", std::process::id()));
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

    fn preset(id: &str, kind: PresetType, temp: i64) -> PresetFile {
        let mut f = PresetFile::new(id, kind, id);
        f.settings = IndexMap::from([("nozzle_temperature".to_string(), serde_json::json!(temp))]);
        f
    }

    fn commits(dir: &Path) -> usize {
        git(dir, &["rev-list", "--count", "HEAD"]).unwrap().trim().parse().unwrap()
    }

    #[test]
    fn utc_stamp_formats_dates() {
        assert_eq!(utc_stamp(UNIX_EPOCH), "1970-01-01 00:00 UTC");
        assert_eq!(utc_stamp(UNIX_EPOCH + Duration::from_secs(1_765_807_380)), "2025-12-15 14:03 UTC");
        assert_eq!(utc_stamp(UNIX_EPOCH + Duration::from_secs(951_782_400)), "2000-02-29 00:00 UTC");
    }

    #[test]
    fn backup_commits_only_changes_and_restores() {
        if git_available().is_err() {
            eprintln!("git not installed – test skipped");
            return;
        }
        let tmp = Tmp::new("backup");
        let repo = tmp.0.join("repo");
        let now = SystemTime::now();
        let mut files = vec![
            preset("user.printer.mine", PresetType::Printer, 0),
            preset("user.filament.pla", PresetType::Filament, 210),
            preset("user.process.fine", PresetType::Process, 0),
        ];
        let r = backup(&files, &repo, now).unwrap();
        assert!(r.committed);
        assert_eq!(r.presets, 3);
        assert!(!r.has_remote);
        assert!(repo.join(".git").exists());
        assert!(repo.join("filament").join("user.filament.pla.json").exists());
        assert_eq!(commits(&repo), 1);
        let msg = git(&repo, &["log", "-1", "--format=%s"]).unwrap();
        assert!(msg.starts_with("Presets backup "), "{msg}");

        // Bez zmian – bez pustego commita.
        let r = backup(&files, &repo, now).unwrap();
        assert!(!r.committed);
        assert_eq!(commits(&repo), 1);

        // Zmiana i usunięcie presetu – nowy commit, plik usuniętego znika.
        files[1] = preset("user.filament.pla", PresetType::Filament, 215);
        files.remove(2);
        let r = backup(&files, &repo, now).unwrap();
        assert!(r.committed);
        assert_eq!(commits(&repo), 2);
        assert!(!repo.join("process").join("user.process.fine.json").exists());
        assert!(git(&repo, &["status", "--porcelain"]).unwrap().trim().is_empty());

        // Odczyt kopii (przywracanie): te same presety; zły plik zgłoszony, nie przerywa.
        std::fs::write(repo.join("filament").join("broken.json"), "{").unwrap();
        let (read, errors) = read_backup(&repo).unwrap();
        assert_eq!(read, files);
        assert_eq!(errors.len(), 1);
        assert!(read_backup(&tmp.0).is_err());
    }

    #[test]
    fn push_without_remote_is_an_error() {
        if git_available().is_err() {
            return;
        }
        let tmp = Tmp::new("push");
        assert!(push(&tmp.0).is_err());
        backup(&[preset("user.filament.a", PresetType::Filament, 200)], &tmp.0, SystemTime::now()).unwrap();
        let err = push(&tmp.0).unwrap_err();
        assert!(err.contains("remote"), "{err}");
    }
}
