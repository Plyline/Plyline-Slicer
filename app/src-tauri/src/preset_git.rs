// SPDX-License-Identifier: AGPL-3.0-or-later
//! Kopia presetów użytkownika w repozytorium Git (systemowy program `git`): zapis presetów
//! do folderu (`printer/`, `filament/`, `process/`), `git add -A` i commit tylko przy zmianach,
//! wypchnięcie na żądanie użytkownika oraz przywracanie presetów z takiego folderu.

use crate::preset_manager::{ImportResult, import_presets};
use crate::{AppState, CmdResult};
use config::{Origin, PresetFile, PresetLibrary, PresetType, write_preset};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::State;

const KINDS: [PresetType; 3] = [PresetType::Printer, PresetType::Filament, PresetType::Process];
/// Autor commitów, gdy Git nie ma skonfigurowanego użytkownika (tylko dla tego repozytorium, przez `-c`).
const FALLBACK_NAME: &str = "Plyline";
const FALLBACK_EMAIL: &str = "plyline@localhost";
/// Znacznik repozytorium utworzonego przez aplikację (w katalogu głównym, w commitach) z listą
/// plików zapisanych przez aplikację – tylko te mogą być usuwane przy następnej kopii.
const MARKER: &str = ".plyline-backup";
/// Największy czytany plik presetu (i znacznika) z folderu kopii.
const MAX_FILE: u64 = 2 * 1024 * 1024;

/// Klucze konfiguracji repozytorium (`.git/config`), które nie uruchamiają programów i nie
/// zmieniają sposobu połączenia. Każdy inny klucz (filtry, hooki, fsmonitor, sshCommand,
/// pomocnicy haseł, include, url.*, http.*…) – odmowa.
const SAFE_KEYS: [&str; 12] = [
    "core.repositoryformatversion",
    "core.filemode",
    "core.bare",
    "core.logallrefupdates",
    "core.symlinks",
    "core.ignorecase",
    "core.precomposeunicode",
    // Zapisywane przez `git init` przy `init.defaultObjectFormat` / `init.defaultRefFormat`.
    "extensions.objectformat",
    "extensions.refstorage",
    "user.name",
    "user.email",
    "init.defaultbranch",
];

fn config_key_allowed(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    if SAFE_KEYS.contains(&key.as_str()) {
        return true;
    }
    let Some((section, rest)) = key.split_once('.') else { return false };
    let Some((sub, var)) = rest.rsplit_once('.') else { return false };
    !sub.is_empty()
        && match section {
            "remote" => matches!(var, "url" | "pushurl" | "fetch"),
            "branch" => matches!(var, "remote" | "merge"),
            _ => false,
        }
}

/// Nazwa zdalnego repozytorium przekazywana do `git push`: tylko `[A-Za-z0-9._-]`, bez `-` na początku.
fn valid_remote_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Pusty katalog aplikacji wskazywany jako `core.hooksPath` (żadne hooki repozytorium się nie
/// uruchamiają) oraz nieistniejący plik w nim jako `core.attributesFile`.
struct Sandbox {
    hooks: PathBuf,
}

impl Sandbox {
    fn new(base: &Path) -> Result<Self, String> {
        let hooks = base.join("git-empty-hooks");
        std::fs::create_dir_all(&hooks).map_err(|e| format!("{}: {e}", hooks.display()))?;
        let meta = std::fs::symlink_metadata(&hooks).map_err(|e| format!("{}: {e}", hooks.display()))?;
        let empty = std::fs::read_dir(&hooks).map(|mut d| d.next().is_none()).unwrap_or(false);
        if !meta.is_dir() || !empty {
            return Err(i18n::tr!("{dir} must be an empty folder", dir = hooks.display()));
        }
        Ok(Sandbox { hooks })
    }

    fn for_state(state: &AppState) -> Result<Self, String> {
        Sandbox::new(state.user_dir.parent().unwrap_or(&state.user_dir))
    }
}

/// Rodzaj wywołania: lokalne (init/add/status/commit) – bez konfiguracji systemowej i bez
/// pytań o hasło; sieciowe (push) – z konfiguracją systemową i użytkownika (pomocnicy haseł,
/// konfiguracja SSH), ale tak samo bez hooków i fsmonitora repozytorium.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Local,
    Network,
}

fn git_command(sb: &Sandbox, dir: Option<&Path>, mode: Mode) -> Command {
    let mut cmd = Command::new("git");
    match dir {
        Some(d) => {
            cmd.arg("-C").arg(d);
        }
        None => {
            cmd.current_dir(&sb.hooks);
        }
    }
    // Ustawienia z wiersza poleceń mają pierwszeństwo przed konfiguracją repozytorium.
    let hardening = [
        format!("core.hooksPath={}", sb.hooks.display()),
        "core.fsmonitor=false".to_string(),
        format!("core.attributesFile={}", sb.hooks.join("none").display()),
        "protocol.ext.allow=never".to_string(),
    ];
    for h in hardening {
        cmd.arg("-c").arg(h);
    }
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_EXTERNAL_DIFF",
        "GIT_CONFIG",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
        "GIT_EXEC_PATH",
    ] {
        cmd.env_remove(var);
    }
    // Bez pytań o hasło w terminalu (aplikacja nie ma konsoli) i bez okna konsoli w Windows.
    cmd.env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
    if mode == Mode::Local {
        // Konfiguracja użytkownika (~/.gitconfig) zostaje: to jego własne, zaufane ustawienia
        // (tożsamość, domyślna gałąź); repozytorium jest sprawdzane osobno.
        cmd.env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_ASKPASS", "");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Uruchamia `git` (z zabezpieczeniami) w `dir`; zwraca standardowe wyjście albo opis błędu.
fn git_in(sb: &Sandbox, dir: Option<&Path>, mode: Mode, args: &[&str]) -> Result<String, String> {
    let out = git_command(sb, dir, mode).args(args).output().map_err(not_installed)?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let err = if err.is_empty() { String::from_utf8_lossy(&out.stdout).trim().to_string() } else { err };
    Err(i18n::tr!("git {command} failed: {error}", command = args.first().copied().unwrap_or(""), error = err))
}

fn git(sb: &Sandbox, dir: &Path, args: &[&str]) -> Result<String, String> {
    git_in(sb, Some(dir), Mode::Local, args)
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
    let mut cmd = Command::new("git");
    cmd.arg("--version").stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(not_installed)?;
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

// ---------- sprawdzanie repozytorium ----------

/// Zawartość znacznika `.plyline-backup`.
#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
struct Marker {
    plyline_backup: u32,
    /// Pliki presetów zapisane przez aplikację (`<rodzaj>/<nazwa>.json`).
    #[serde(default)]
    files: Vec<String>,
}

fn is_symlink(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

fn not_plyline_repo(dir: &Path) -> String {
    i18n::tr!(
        "{dir} contains a Git repository that was not created by Plyline – choose an empty folder or one created by Plyline for the backup",
        dir = dir.display()
    )
}

fn read_capped(p: &Path) -> Result<String, String> {
    let meta = std::fs::symlink_metadata(p).map_err(|e| format!("{}: {e}", p.display()))?;
    if !meta.is_file() {
        return Err(i18n::tr!("{file} is not a regular file", file = p.display()));
    }
    if meta.len() > MAX_FILE {
        return Err(i18n::tr!("{file} is too large", file = p.display()));
    }
    let mut text = String::new();
    std::fs::File::open(p)
        .and_then(|f| f.take(MAX_FILE).read_to_string(&mut text))
        .map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(text)
}

/// Szuka `.gitattributes` w drzewie roboczym (bez wchodzenia w dowiązania i `.git`).
fn find_gitattributes(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for e in entries.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name();
        if name.eq_ignore_ascii_case(".gitattributes") {
            return Some(e.path());
        }
        if ft.is_dir()
            && !ft.is_symlink()
            && !name.eq_ignore_ascii_case(".git")
            && let Some(p) = find_gitattributes(&e.path())
        {
            return Some(p);
        }
    }
    None
}

/// Wpisy `.git/config` (klucz, wartość) – czytane przez `git config --file` bez `include`.
fn repo_config(sb: &Sandbox, dir: &Path) -> Result<Vec<(String, String)>, String> {
    let file = dir.join(".git").join("config");
    if is_symlink(&file) {
        return Err(not_plyline_repo(dir));
    }
    let path = file.display().to_string();
    let out = git_in(sb, None, Mode::Local, &["config", "--file", &path, "--list", "-z"])?;
    Ok(out
        .split('\0')
        .filter(|e| !e.is_empty())
        .map(|e| match e.split_once('\n') {
            Some((k, v)) => (k.to_string(), v.to_string()),
            None => (e.to_string(), String::new()),
        })
        .collect())
}

/// Sprawdza, czy `dir` to repozytorium kopii utworzone przez aplikację i bez niebezpiecznej
/// konfiguracji; zwraca znacznik i konfigurację repozytorium.
fn check_repo(sb: &Sandbox, dir: &Path) -> Result<(Marker, Vec<(String, String)>), String> {
    let git_dir = dir.join(".git");
    let meta = std::fs::symlink_metadata(&git_dir)
        .map_err(|_| i18n::tr!("{dir} is not a Git repository", dir = dir.display()))?;
    // `.git` jako plik (gitdir: …) albo dowiązanie wskazywałby repozytorium gdzie indziej.
    if !meta.is_dir() || git_dir.join("commondir").exists() {
        return Err(not_plyline_repo(dir));
    }
    let marker_path = dir.join(MARKER);
    let marker_meta = std::fs::symlink_metadata(&marker_path).map_err(|_| not_plyline_repo(dir))?;
    if !marker_meta.is_file() {
        return Err(not_plyline_repo(dir));
    }
    let marker = serde_json::from_str(&read_capped(&marker_path)?).unwrap_or_default();
    let config = repo_config(sb, dir)?;
    if let Some((key, _)) = config.iter().find(|(k, _)| !config_key_allowed(k)) {
        return Err(i18n::tr!(
            "the Git repository in {dir} has the setting `{key}` in .git/config, which Plyline does not allow (it could run programs) – remove it or choose another folder",
            dir = dir.display(),
            key = key
        ));
    }
    if let Some((key, _)) = config
        .iter()
        .find(|(k, v)| k.ends_with("url") && (v.starts_with('-') || v.to_ascii_lowercase().starts_with("ext::")))
    {
        return Err(i18n::tr!("the Git remote address `{key}` is not allowed", key = key));
    }
    let info_attributes = git_dir.join("info").join("attributes");
    if let Some(p) = find_gitattributes(dir).or_else(|| info_attributes.exists().then_some(info_attributes)) {
        return Err(i18n::tr!(
            "{file}: .gitattributes files are not allowed in the backup folder – remove the file",
            file = p.display()
        ));
    }
    Ok((marker, config))
}

/// Nazwy zdalnych repozytoriów z konfiguracji (w kolejności, bez powtórzeń).
fn remotes(config: &[(String, String)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (k, _) in config {
        let Some(rest) = k.strip_prefix("remote.") else { continue };
        let Some((name, var)) = rest.rsplit_once('.') else { continue };
        if var.eq_ignore_ascii_case("url") && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// Czy ścieżka ze znacznika to `<rodzaj>/<bezpieczna nazwa>.json` (bez wyjścia poza folder).
fn marker_entry_ok(rel: &str) -> bool {
    let Some((kind, name)) = rel.split_once('/') else { return false };
    KINDS.iter().any(|k| k.to_string() == kind)
        && name.ends_with(".json")
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// Zapisuje presety do `dir/<rodzaj>/…json`; pliki usuniętych presetów (tylko zapisane wcześniej
/// przez aplikację, z listy w znaczniku) znikają. Zwraca nową listę plików do znacznika.
fn write_presets(files: &[PresetFile], dir: &Path, old: &Marker) -> Result<Vec<String>, String> {
    for kind in KINDS {
        let sub = dir.join(kind.to_string());
        if let Ok(meta) = std::fs::symlink_metadata(&sub)
            && !meta.is_dir()
        {
            return Err(i18n::tr!("{dir} must be a folder (not a link)", dir = sub.display()));
        }
    }
    let mut written = BTreeSet::new();
    for f in files {
        let path = write_preset(dir, f).map_err(|e| format!("{}: {e}", dir.display()))?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        written.insert(format!("{}/{name}", f.kind));
    }
    for rel in &old.files {
        if written.contains(rel) || !marker_entry_ok(rel) {
            continue;
        }
        let p = dir.join(rel);
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) {
            std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    Ok(written.into_iter().collect())
}

fn write_marker(dir: &Path, marker: &Marker) -> Result<(), String> {
    let path = dir.join(MARKER);
    if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
        return Err(not_plyline_repo(dir));
    }
    let text = serde_json::to_string_pretty(marker).map_err(|e| e.to_string())? + "\n";
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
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

/// Kopia presetów w `dir`: `git init` (tylko w pustym folderze), zapis plików, commit przy zmianach.
fn backup(sb: &Sandbox, files: &[PresetFile], dir: &Path, now: SystemTime) -> Result<BackupResult, String> {
    git_available()?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Własne repozytorium w tym folderze (nie nadrzędne, w którym folder mógłby leżeć).
    if std::fs::symlink_metadata(dir.join(".git")).is_err() {
        let empty = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.next().is_none();
        if !empty {
            return Err(i18n::tr!(
                "{dir} is not empty – choose an empty folder or one created by Plyline for the backup",
                dir = dir.display()
            ));
        }
        git(sb, dir, &["init"])?;
        write_marker(dir, &Marker { plyline_backup: 1, files: Vec::new() })?;
    }
    let (old, _) = check_repo(sb, dir)?;
    let written = write_presets(files, dir, &old)?;
    write_marker(dir, &Marker { plyline_backup: 1, files: written })?;
    git(sb, dir, &["add", "-A"])?;
    let committed = if git(sb, dir, &["status", "--porcelain"])?.trim().is_empty() {
        false
    } else {
        let mut args: Vec<String> = Vec::new();
        let configured = |k: &str| git(sb, dir, &["config", "--get", k]).is_ok_and(|v| !v.trim().is_empty());
        if !configured("user.name") || !configured("user.email") {
            args.extend(["-c".into(), format!("user.name={FALLBACK_NAME}")]);
            args.extend(["-c".into(), format!("user.email={FALLBACK_EMAIL}")]);
        }
        args.extend(["commit".into(), "-m".into(), format!("Presets backup {}", utc_stamp(now))]);
        git(sb, dir, &args.iter().map(String::as_str).collect::<Vec<_>>())?;
        true
    };
    let (_, config) = check_repo(sb, dir)?;
    Ok(BackupResult {
        committed,
        presets: files.len(),
        has_remote: !remotes(&config).is_empty(),
        dir: dir.display().to_string(),
    })
}

/// Czy repozytorium kopii (utworzone przez aplikację, z bezpieczną konfiguracją) ma zdalne.
fn has_remote(sb: &Sandbox, dir: &Path) -> bool {
    check_repo(sb, dir).is_ok_and(|(_, config)| !remotes(&config).is_empty())
}

/// `git push` (z ustawieniem gałęzi śledzonej przy pierwszym wypchnięciu).
fn push(sb: &Sandbox, dir: &Path) -> Result<(), String> {
    git_available()?;
    let (_, config) = check_repo(sb, dir)?;
    let names = remotes(&config);
    let Some(remote) = names.iter().find(|r| *r == "origin").or(names.first()) else {
        return Err(i18n::tr!("the repository has no remote – add one with `git remote add origin <url>`"));
    };
    if !valid_remote_name(remote) {
        return Err(i18n::tr!("the remote name `{name}` is not allowed (use letters, digits, . _ -)", name = remote));
    }
    let net = |args: &[&str]| git_in(sb, Some(dir), Mode::Network, args);
    if net(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]).is_ok() {
        net(&["push"])?;
    } else {
        net(&["push", "--set-upstream", remote, "HEAD"])?;
    }
    Ok(())
}

/// Presety z folderu kopii (`printer/`, `filament/`, `process/`); błędne pliki – w `errors`.
/// Dowiązania symboliczne i pliki większe niż 2 MB są pomijane.
fn read_backup(dir: &Path) -> Result<(Vec<PresetFile>, Vec<String>), String> {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut found_dir = false;
    for kind in KINDS {
        let sub = dir.join(kind.to_string());
        if is_symlink(&sub) {
            errors.push(i18n::tr!("{file}: links are skipped", file = kind.to_string()));
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&sub) else { continue };
        found_dir = true;
        let mut paths: Vec<PathBuf> =
            entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
        paths.sort();
        for p in paths {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if is_symlink(&p) {
                errors.push(i18n::tr!("{file}: links are skipped", file = name));
                continue;
            }
            match read_capped(&p).and_then(|s| {
                PresetFile::from_json(s.trim_start_matches('\u{feff}')).map_err(|e| format!("{name}: {e}"))
            }) {
                Ok(f) if f.kind == kind => files.push(f),
                Ok(_) => errors.push(i18n::tr!("{file}: wrong preset type for this folder", file = name)),
                Err(e) => errors.push(e),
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
    let has_remote = match dir.as_deref().map(Path::new) {
        Some(d) if d.join(".git").exists() => has_remote(&Sandbox::for_state(&state)?, d),
        _ => false,
    };
    Ok(GitBackupInfo { dir, has_remote })
}

/// Kopia presetów do folderu `dir` (zapamiętywanego na następny raz).
#[tauri::command]
pub async fn git_backup(state: State<'_, AppState>, dir: String) -> CmdResult<BackupResult> {
    let files = user_files(&*state.library.read().map_err(|e| e.to_string())?);
    let sb = Sandbox::for_state(&state)?;
    {
        let mut s = state.settings.lock().map_err(|e| e.to_string())?;
        if s.data.git_backup_dir.as_deref() != Some(dir.as_str()) {
            s.data.git_backup_dir = Some(dir.clone());
            s.save()?;
        }
    }
    tauri::async_runtime::spawn_blocking(move || backup(&sb, &files, Path::new(&dir), SystemTime::now()))
        .await
        .map_err(|e| e.to_string())?
}

/// `git push` w folderze kopii – tylko na wyraźne polecenie użytkownika.
#[tauri::command]
pub async fn git_push(state: State<'_, AppState>, dir: String) -> CmdResult<()> {
    let sb = Sandbox::for_state(&state)?;
    tauri::async_runtime::spawn_blocking(move || push(&sb, Path::new(&dir))).await.map_err(|e| e.to_string())?
}

/// Import presetów z folderu kopii (identyczne pomijane, kolizje dostają nowe nazwy).
#[tauri::command]
pub fn git_restore(state: State<AppState>, dir: String) -> CmdResult<ImportResult> {
    let (files, errors) = read_backup(Path::new(&dir))?;
    let mut lib = state.library.write().map_err(|e| e.to_string())?;
    state.library_changed();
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
        /// Katalog „danych aplikacji” (pusty folder hooków) i repozytorium kopii.
        fn sandbox(&self) -> Sandbox {
            Sandbox::new(&self.0.join("appdata")).unwrap()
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

    fn commits(sb: &Sandbox, dir: &Path) -> usize {
        git(sb, dir, &["rev-list", "--count", "HEAD"]).unwrap().trim().parse().unwrap()
    }

    /// Zwykłe wywołanie `git` (bez zabezpieczeń) – do przygotowania „obcego” repozytorium.
    fn raw_git(dir: &Path, args: &[&str]) -> std::process::Output {
        let mut cmd = Command::new("git");
        cmd.arg("-C").arg(dir).args(args).stdin(Stdio::null());
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd.output().unwrap()
    }

    /// Hook `pre-commit`, który tworzy plik `pwned` (dowód uruchomienia).
    fn install_hook(repo: &Path, pwned: &Path) {
        let hooks = repo.join(".git").join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("pre-commit");
        let target = pwned.display().to_string().replace('\\', "/");
        std::fs::write(&hook, format!("#!/bin/sh\necho x > \"{target}\"\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn utc_stamp_formats_dates() {
        assert_eq!(utc_stamp(UNIX_EPOCH), "1970-01-01 00:00 UTC");
        assert_eq!(utc_stamp(UNIX_EPOCH + Duration::from_secs(1_765_807_380)), "2025-12-15 14:03 UTC");
        assert_eq!(utc_stamp(UNIX_EPOCH + Duration::from_secs(951_782_400)), "2000-02-29 00:00 UTC");
    }

    #[test]
    fn config_allowlist_and_remote_names() {
        for ok in [
            "core.repositoryformatversion",
            "core.ignorecase",
            "remote.origin.url",
            "remote.my.dotted.fetch",
            "branch.main.merge",
            "user.email",
        ] {
            assert!(config_key_allowed(ok), "{ok}");
        }
        for bad in [
            "core.fsmonitor",
            "core.hookspath",
            "core.sshcommand",
            "filter.lfs.clean",
            "credential.helper",
            "include.path",
            "includeif.gitdir:/x/.path",
            "url.https://evil/.insteadof",
            "http.proxy",
            "remote.origin.uploadpack",
            "remote.origin.receivepack",
            "remote.origin.proxy",
            "core.pager",
            "diff.x.textconv",
            "remote..url",
            "extensions.worktreeconfig",
            "core.worktree",
        ] {
            assert!(!config_key_allowed(bad), "{bad}");
        }
        assert!(valid_remote_name("origin"));
        assert!(valid_remote_name("my-backup_2.x"));
        for bad in ["", "-oProxyCommand=x", "--upload-pack=x", "a b", "a/b", "a;b", "ó"] {
            assert!(!valid_remote_name(bad), "{bad}");
        }
        assert!(marker_entry_ok("filament/user.pla-2.json"));
        for bad in ["filament/../x.json", "other/x.json", "filament/.x.json", "filament/a/b.json", "x.json"] {
            assert!(!marker_entry_ok(bad), "{bad}");
        }
    }

    #[test]
    fn backup_commits_only_changes_and_restores() {
        if git_available().is_err() {
            eprintln!("git not installed – test skipped");
            return;
        }
        let tmp = Tmp::new("backup");
        let sb = tmp.sandbox();
        let repo = tmp.0.join("repo");
        let now = SystemTime::now();
        let mut files = vec![
            preset("user.printer.mine", PresetType::Printer, 0),
            preset("user.filament.pla", PresetType::Filament, 210),
            preset("user.process.fine", PresetType::Process, 0),
        ];
        let r = backup(&sb, &files, &repo, now).unwrap();
        assert!(r.committed);
        assert_eq!(r.presets, 3);
        assert!(!r.has_remote);
        assert!(repo.join(".git").exists());
        assert!(repo.join(MARKER).exists());
        assert!(repo.join("filament").join("user.filament.pla.json").exists());
        assert_eq!(commits(&sb, &repo), 1);
        let msg = git(&sb, &repo, &["log", "-1", "--format=%s"]).unwrap();
        assert!(msg.starts_with("Presets backup "), "{msg}");
        // Znacznik jest w commicie.
        let tracked = git(&sb, &repo, &["ls-files"]).unwrap();
        assert!(tracked.lines().any(|l| l == MARKER), "{tracked}");

        // Bez zmian – bez pustego commita.
        let r = backup(&sb, &files, &repo, now).unwrap();
        assert!(!r.committed);
        assert_eq!(commits(&sb, &repo), 1);

        // Zmiana i usunięcie presetu – nowy commit, plik usuniętego znika; obcy plik zostaje.
        let foreign = repo.join("process").join("notes.json");
        std::fs::write(&foreign, "{}").unwrap();
        files[1] = preset("user.filament.pla", PresetType::Filament, 215);
        files.remove(2);
        let r = backup(&sb, &files, &repo, now).unwrap();
        assert!(r.committed);
        assert_eq!(commits(&sb, &repo), 2);
        assert!(!repo.join("process").join("user.process.fine.json").exists());
        assert!(foreign.exists());
        std::fs::remove_file(&foreign).unwrap();
        backup(&sb, &files, &repo, now).unwrap();
        assert!(git(&sb, &repo, &["status", "--porcelain"]).unwrap().trim().is_empty());

        // Odczyt kopii (przywracanie): te same presety; zły plik zgłoszony, nie przerywa.
        std::fs::write(repo.join("filament").join("broken.json"), "{").unwrap();
        let (read, errors) = read_backup(&repo).unwrap();
        assert_eq!(read, files);
        assert_eq!(errors.len(), 1);
        assert!(read_backup(&tmp.0).is_err());
    }

    #[test]
    fn colliding_ids_are_deduplicated_in_backup() {
        if git_available().is_err() {
            return;
        }
        let tmp = Tmp::new("collide");
        let sb = tmp.sandbox();
        let repo = tmp.0.join("repo");
        let files = vec![preset("user.a b", PresetType::Filament, 200), preset("user.a/b", PresetType::Filament, 210)];
        backup(&sb, &files, &repo, SystemTime::now()).unwrap();
        let (read, errors) = read_backup(&repo).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(read.len(), 2);
        // Usunięcie jednego presetu usuwa tylko jego plik.
        backup(&sb, &files[1..], &repo, SystemTime::now()).unwrap();
        let (read, _) = read_backup(&repo).unwrap();
        assert_eq!(read, files[1..]);
    }

    #[test]
    fn non_empty_folder_without_repo_is_refused() {
        if git_available().is_err() {
            return;
        }
        let tmp = Tmp::new("nonempty");
        let sb = tmp.sandbox();
        let dir = tmp.0.join("docs");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("private.txt"), "x").unwrap();
        let err =
            backup(&sb, &[preset("user.filament.a", PresetType::Filament, 200)], &dir, SystemTime::now()).unwrap_err();
        assert!(err.contains("empty"), "{err}");
        assert!(!dir.join(".git").exists());
    }

    #[test]
    fn foreign_repo_with_hooks_and_fsmonitor_is_refused_without_running_them() {
        if git_available().is_err() {
            return;
        }
        let tmp = Tmp::new("malicious");
        let sb = tmp.sandbox();
        let repo = tmp.0.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        assert!(raw_git(&repo, &["init", "-q"]).status.success());
        let pwned = tmp.0.join("pwned");
        let pwned_fs = tmp.0.join("pwned-fsmonitor");
        let pwned_filter = tmp.0.join("pwned-filter");
        install_hook(&repo, &pwned);
        let sh = |p: &Path| format!("sh -c 'echo x > \"{}\"'", p.display().to_string().replace('\\', "/"));
        assert!(raw_git(&repo, &["config", "core.fsmonitor", &sh(&pwned_fs)]).status.success());
        assert!(raw_git(&repo, &["config", "filter.evil.clean", &sh(&pwned_filter)]).status.success());
        std::fs::write(repo.join(".gitattributes"), "* filter=evil\n").unwrap();

        let files = [preset("user.filament.a", PresetType::Filament, 200)];
        let err = backup(&sb, &files, &repo, SystemTime::now()).unwrap_err();
        assert!(err.contains("not created by Plyline"), "{err}");
        assert!(push(&sb, &repo).is_err());
        assert!(!has_remote(&sb, &repo));
        assert!(!repo.join(MARKER).exists());
        assert!(!repo.join("filament").exists());

        // Nawet z podrobionym znacznikiem: konfiguracja z fsmonitorem / filtrem jest odrzucana.
        std::fs::write(repo.join(MARKER), "{\"plyline_backup\":1}").unwrap();
        let err = backup(&sb, &files, &repo, SystemTime::now()).unwrap_err();
        assert!(err.contains("core.fsmonitor") || err.contains("filter.evil"), "{err}");
        assert!(raw_git(&repo, &["config", "--unset", "core.fsmonitor"]).status.success());
        let err = backup(&sb, &files, &repo, SystemTime::now()).unwrap_err();
        assert!(err.contains("filter.evil"), "{err}");
        assert!(raw_git(&repo, &["config", "--remove-section", "filter.evil"]).status.success());
        let err = backup(&sb, &files, &repo, SystemTime::now()).unwrap_err();
        assert!(err.contains(".gitattributes"), "{err}");
        for p in [&pwned, &pwned_fs, &pwned_filter] {
            assert!(!p.exists(), "{} was created – a repository command ran", p.display());
        }
    }

    #[test]
    fn hooks_in_plyline_repo_never_run() {
        if git_available().is_err() {
            return;
        }
        let tmp = Tmp::new("hooks");
        let sb = tmp.sandbox();
        let repo = tmp.0.join("repo");
        backup(&sb, &[preset("user.filament.a", PresetType::Filament, 200)], &repo, SystemTime::now()).unwrap();
        let pwned = tmp.0.join("pwned");
        install_hook(&repo, &pwned);
        // Hook działa przy zwykłym `git commit` (dowód, że test jest miarodajny)…
        std::fs::write(repo.join("x.txt"), "1").unwrap();
        raw_git(&repo, &["add", "x.txt"]);
        raw_git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"]);
        if !pwned.exists() {
            eprintln!("hooks cannot run on this system – check skipped");
            return;
        }
        std::fs::remove_file(&pwned).unwrap();
        // …ale nie przy kopii z aplikacji.
        backup(&sb, &[preset("user.filament.a", PresetType::Filament, 210)], &repo, SystemTime::now()).unwrap();
        assert_eq!(commits(&sb, &repo), 3);
        assert!(!pwned.exists(), "pre-commit hook ran during backup");
    }

    #[test]
    fn push_needs_a_valid_remote() {
        if git_available().is_err() {
            return;
        }
        let tmp = Tmp::new("push");
        let sb = tmp.sandbox();
        let repo = tmp.0.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        assert!(push(&sb, &repo).is_err());
        backup(&sb, &[preset("user.filament.a", PresetType::Filament, 200)], &repo, SystemTime::now()).unwrap();
        let err = push(&sb, &repo).unwrap_err();
        assert!(err.contains("remote"), "{err}");
        // Zdalne o niebezpiecznej nazwie – odmowa przed jakimkolwiek połączeniem.
        assert!(raw_git(&repo, &["config", "remote.-oevil.url", "https://example.invalid/x.git"]).status.success());
        let err = push(&sb, &repo).unwrap_err();
        assert!(err.contains("-oevil"), "{err}");
        assert!(has_remote(&sb, &repo));
    }
}
