// SPDX-License-Identifier: AGPL-3.0-or-later
//! Menedżer presetów użytkownika (zmiana nazwy, kopia, usuwanie, eksport/import pakietu,
//! folder presetów) oraz stan kreatora pierwszego uruchomienia (`setup.json`).

use crate::{AppState, CmdResult};
use config::{Origin, PresetFile, PresetLibrary, PresetType, Schema, write_preset};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use tauri::State;

/// Znacznik formatu pakietu eksportu (plik `.json` z listą presetów).
const BUNDLE_FORMAT: &str = "plyline-presets";
const BUNDLE_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Bundle {
    format: String,
    version: u32,
    presets: Vec<PresetFile>,
}

#[derive(Serialize, Debug)]
pub struct UserPresetInfo {
    pub(crate) id: String,
    name: String,
    kind: PresetType,
    /// Bezpośredni rodzic (`inherits`).
    inherits: Option<String>,
    /// Najbliższy preset systemowy w łańcuchu dziedziczenia.
    base: Option<String>,
    base_name: Option<String>,
    /// Czas modyfikacji pliku (sekundy od 1970).
    modified: Option<u64>,
    path: Option<String>,
    /// Drukarki (id), z którymi preset jest zgodny; dla drukarki – ona sama.
    pub(crate) printers: Vec<String>,
    /// Liczba ustawień zapisanych w presecie (bez odziedziczonych).
    settings: usize,
    tags: Vec<String>,
}

#[derive(Serialize, Debug, Default, PartialEq)]
pub struct ImportResult {
    /// Identyfikatory dodanych presetów.
    pub(crate) imported: Vec<String>,
    /// Presety pominięte (np. identyczne z istniejącymi) z powodem.
    pub(crate) skipped: Vec<String>,
}

fn base_of(lib: &PresetLibrary, id: &str) -> Option<String> {
    let mut seen = HashSet::new();
    let mut cur = lib.get(id)?.file.inherits.clone();
    while let Some(p) = cur {
        if !seen.insert(p.clone()) {
            return None;
        }
        let preset = lib.get(&p)?;
        if preset.file.origin == Origin::System {
            return Some(p);
        }
        cur = preset.file.inherits.clone();
    }
    None
}

fn modified(path: Option<&Path>) -> Option<u64> {
    let m = std::fs::metadata(path?).ok()?.modified().ok()?;
    m.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// Presety użytkownika; zgodność filamentów i procesów liczona z drukarkami `mine` („Moje
/// drukarki” z interfejsu) i wszystkimi drukarkami użytkownika – nie z całą biblioteką
/// producentów. `None` – ze wszystkimi drukarkami.
pub(crate) fn infos(lib: &PresetLibrary, schema: &Schema, mine: Option<&[String]>) -> Vec<UserPresetInfo> {
    let mut printers: Vec<&str> = Vec::new();
    for p in lib.of_kind(PresetType::Printer).filter(|p| p.file.instantiable) {
        let wanted = mine.is_none_or(|m| m.contains(&p.file.id)) || p.file.origin == Origin::User;
        if wanted {
            printers.push(&p.file.id);
        }
    }
    let checked: Vec<&str> = lib
        .iter()
        .filter(|p| p.file.origin == Origin::User && p.file.instantiable)
        .filter(|p| matches!(p.file.kind, PresetType::Filament | PresetType::Process))
        .map(|p| p.file.id.as_str())
        .collect();
    // Zgodność presetów użytkownika z każdą drukarką (konfiguracja drukarki liczona raz).
    let mut compat: HashMap<&str, Vec<String>> = HashMap::new();
    if !checked.is_empty() {
        for pr in &printers {
            let Some(mut check) = lib.compat_checker(schema, pr) else { continue };
            for id in &checked {
                if check.matches(id) {
                    compat.entry(id).or_default().push(pr.to_string());
                }
            }
        }
    }
    let mut out: Vec<UserPresetInfo> = lib
        .iter()
        .filter(|p| p.file.origin == Origin::User && p.file.instantiable)
        .filter(|p| matches!(p.file.kind, PresetType::Printer | PresetType::Filament | PresetType::Process))
        .map(|p| {
            let base = base_of(lib, &p.file.id);
            UserPresetInfo {
                id: p.file.id.clone(),
                name: p.file.name.clone(),
                kind: p.file.kind,
                inherits: p.file.inherits.clone(),
                base_name: base.as_ref().and_then(|b| lib.get(b)).map(|b| b.file.name.clone()),
                base,
                modified: modified(p.path.as_deref()),
                path: p.path.as_ref().map(|p| p.display().to_string()),
                printers: if p.file.kind == PresetType::Printer {
                    vec![p.file.id.clone()]
                } else {
                    compat.get(p.file.id.as_str()).cloned().unwrap_or_default()
                },
                settings: p.file.settings.len() + p.file.overrides.len(),
                tags: p.file.tags.clone(),
            }
        })
        .collect();
    out.sort_by_key(|a| (a.kind, a.name.to_lowercase()));
    out
}

fn user_preset<'a>(lib: &'a PresetLibrary, id: &str) -> Result<&'a config::Preset, String> {
    let p = lib.get(id).ok_or_else(|| i18n::tr!("no preset `{id}`", id = id))?;
    if p.file.origin != Origin::User {
        return Err(i18n::tr!("“{name}” is a system preset and cannot be changed", name = p.file.name));
    }
    Ok(p)
}

fn name_taken(lib: &PresetLibrary, kind: PresetType, name: &str, except: Option<&str>) -> bool {
    let n = name.trim().to_lowercase();
    lib.of_kind(kind).any(|p| Some(p.file.id.as_str()) != except && p.file.name.trim().to_lowercase() == n)
}

fn slug(name: &str) -> String {
    let s = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if s.is_empty() { "preset".into() } else { s }
}

/// Wolny identyfikator: `base`, potem `base-2`, `base-3`…
fn unique_id(lib: &PresetLibrary, base: &str, reserved: &HashSet<String>) -> String {
    let free = |id: &str| lib.get(id).is_none() && !reserved.contains(id);
    if free(base) {
        return base.to_string();
    }
    (2..).map(|n| format!("{base}-{n}")).find(|id| free(id)).expect("nieskończony zakres")
}

/// Wolna nazwa: `name`, potem `name (2)`, `name (3)`…
fn unique_name(lib: &PresetLibrary, kind: PresetType, name: &str) -> String {
    if !name_taken(lib, kind, name, None) {
        return name.to_string();
    }
    (2..).map(|n| format!("{name} ({n})")).find(|n| !name_taken(lib, kind, n, None)).expect("nieskończony zakres")
}

/// Zapisuje plik presetu w jego dotychczasowym miejscu (jeśli leży w folderze użytkownika) albo w nowym.
fn store(lib: &mut PresetLibrary, user_dir: &Path, file: PresetFile, old: Option<&Path>) -> Result<PathBuf, String> {
    let path = match old.filter(|p| p.starts_with(user_dir)) {
        Some(p) => {
            // Błąd zapisu nie może wyzerować istniejącego profilu.
            let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
            let mut out = std::fs::File::create_new(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
            let result = writeln!(out, "{}", file.to_json_pretty()).and_then(|_| out.sync_all());
            drop(out);
            result.and_then(|_| std::fs::rename(&tmp, p)).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                format!("{}: {e}", p.display())
            })?;
            p.to_path_buf()
        }
        None => write_preset(user_dir, &file).map_err(|e| e.to_string())?,
    };
    lib.upsert(file, Some(path.clone()));
    Ok(path)
}

fn update_settings(
    lib: &mut PresetLibrary,
    dir: &Path,
    id: &str,
    changes: IndexMap<String, serde_json::Value>,
) -> CmdResult<()> {
    let preset = user_preset(lib, id)?;
    let schema = Schema::builtin();
    let (mut file, path) = (preset.file.clone(), preset.path.clone());
    if changes.is_empty() {
        return Err(i18n::tr!("No preset values change."));
    }
    for (key, raw) in changes {
        let def = schema.get(&key).ok_or_else(|| i18n::tr!("Unknown key `{key}`", key = key))?;
        if def.owner != file.kind {
            return Err(i18n::tr!("Key belongs to a preset of type {kind}", kind = def.owner));
        }
        let value = schema.coerce(def, &raw).map_err(|e| i18n::tr!("`{key}`: {err}", key = key, err = e))?;
        file.settings.insert(key, value.to_json());
    }
    store(lib, dir, file, path.as_deref()).map(|_| ())
}

#[tauri::command]
pub fn update_user_preset(
    state: State<AppState>,
    id: String,
    changes: IndexMap<String, serde_json::Value>,
) -> CmdResult<()> {
    let mut lib = state.library.write().map_err(|e| e.to_string())?;
    update_settings(&mut lib, &state.user_dir, &id, changes)?;
    state.library_changed();
    Ok(())
}

/// Zapisuje tylko zaznaczone pomiary. Presety systemowe pozostają rodzicami nowych kopii.
fn save_measurements(
    lib: &mut PresetLibrary,
    dir: &Path,
    filament: &str,
    process: &str,
    changes: HashMap<String, f64>,
) -> CmdResult<HashMap<PresetType, String>> {
    let mut files = Vec::new();
    let schema = Schema::builtin();
    let mut grouped = HashMap::<PresetType, Vec<_>>::new();
    for (key, value) in changes {
        let valid = matches!(
            key.as_str(),
            "pressure_advance"
                | "filament_shrink"
                | "filament_shrinkage_compensation_z"
                | "xy_contour_compensation"
                | "xy_hole_compensation"
                | "horizontal_hole_compensation"
                | "elephant_foot_compensation"
        );
        let def = schema
            .get(&key)
            .filter(|d| {
                valid && value.is_finite() && d.min.is_none_or(|v| value >= v) && d.max.is_none_or(|v| value <= v)
            })
            .ok_or_else(|| {
                i18n::tr!("Check the measurements. The result for {field} is outside the allowed range.", field = key)
            })?;
        grouped.entry(def.owner).or_default().push((key, serde_json::json!(value)));
    }
    // Sprawdź oba cele przed pierwszym zapisem.
    for (kind, id) in [(PresetType::Filament, filament), (PresetType::Process, process)] {
        let Some(values) = grouped.remove(&kind) else { continue };
        let preset = lib
            .get(id)
            .filter(|p| p.file.kind == kind && p.file.instantiable)
            .ok_or_else(|| i18n::tr!("Select a compatible preset before saving the calibration."))?;
        let (mut file, old) = if preset.file.origin == Origin::User {
            (preset.file.clone(), Some(preset.clone()))
        } else {
            let name = unique_name(lib, kind, &format!("{} · Plyline One", preset.file.name));
            let new_id = unique_id(lib, &format!("user.{kind}.{}", slug(&name)), &HashSet::new());
            let mut copy = PresetFile::new(new_id, kind, name);
            copy.inherits = Some(id.to_string());
            (copy, None)
        };
        file.settings.extend(values);
        files.push((file, old));
    }
    if files.is_empty() {
        return Err(i18n::tr!("No preset values change."));
    }
    let mut saved = HashMap::new();
    let mut first: Option<(String, PathBuf, Option<config::Preset>)> = None;
    for (file, old) in files {
        let id = file.id.clone();
        saved.insert(file.kind, id.clone());
        match store(lib, dir, file, old.as_ref().and_then(|p| p.path.as_deref())) {
            Ok(path) => first = Some((id, path, old)),
            Err(error) => {
                // Jeśli drugi zapis zawiedzie, cofnij pierwszy, również na dysku.
                if let Some((id, path, previous)) = first {
                    if let Some(p) = previous {
                        store(lib, dir, p.file, Some(&path)).map_err(|e| format!("{error}\n{e}"))?;
                    } else {
                        std::fs::remove_file(&path).map_err(|e| format!("{error}\n{}: {e}", path.display()))?;
                        lib.remove(&id);
                    }
                }
                return Err(error);
            }
        }
    }
    Ok(saved)
}

#[tauri::command]
pub fn save_calibration(
    state: State<AppState>,
    filament: String,
    process: String,
    changes: HashMap<String, f64>,
) -> CmdResult<HashMap<PresetType, String>> {
    let mut lib = state.library.write().map_err(|e| e.to_string())?;
    let saved = save_measurements(&mut lib, &state.user_dir, &filament, &process, changes)?;
    state.library_changed();
    Ok(saved)
}

/// Zmienia wyświetlaną nazwę (identyfikator zostaje – wybór i presety pochodne dalej działają).
fn rename(lib: &mut PresetLibrary, user_dir: &Path, id: &str, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(i18n::tr!("the name cannot be empty"));
    }
    let p = user_preset(lib, id)?;
    if name_taken(lib, p.file.kind, name, Some(id)) {
        return Err(i18n::tr!("a preset named “{name}” already exists", name = name));
    }
    let (mut file, path) = (p.file.clone(), p.path.clone());
    file.name = name.to_string();
    store(lib, user_dir, file, path.as_deref()).map(|_| ())
}

/// Kopia presetu użytkownika pod nową nazwą i identyfikatorem; zwraca nowy identyfikator.
fn duplicate(lib: &mut PresetLibrary, user_dir: &Path, id: &str, name: Option<&str>) -> Result<String, String> {
    let p = user_preset(lib, id)?;
    let mut file = p.file.clone();
    let wanted = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| i18n::tr!("{name} (copy)", name = file.name));
    file.name = unique_name(lib, file.kind, &wanted);
    file.id = unique_id(lib, &format!("user.{}.{}", file.kind, slug(&file.name)), &HashSet::new());
    let new_id = file.id.clone();
    store(lib, user_dir, file, None)?;
    Ok(new_id)
}

/// Usuwa presety użytkownika (pliki i wpisy w bibliotece). Odmawia, gdy inny preset
/// użytkownika (spoza usuwanych) dziedziczy po którymś z nich.
fn delete(lib: &mut PresetLibrary, user_dir: &Path, ids: &[String]) -> Result<(), String> {
    let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
    for id in ids {
        user_preset(lib, id)?;
        let deps: Vec<String> = lib
            .iter()
            .filter(|c| c.file.inherits.as_deref() == Some(id.as_str()) && !set.contains(c.file.id.as_str()))
            .map(|c| c.file.name.clone())
            .collect();
        if !deps.is_empty() {
            return Err(i18n::tr!(
                "“{name}” is the base of other presets ({list}) – delete them too or first",
                name = lib.get(id).map(|p| p.file.name.clone()).unwrap_or_default(),
                list = deps.join(", ")
            ));
        }
    }
    for id in ids {
        let Some(p) = lib.remove(id) else { continue };
        let Some(path) = p.path.clone().filter(|p| p.starts_with(user_dir)) else { continue };
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                // Plik został – przywracamy wpis, żeby lista zgadzała się z dyskiem.
                lib.upsert(p.file, p.path);
                return Err(format!("{}: {e}", path.display()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Pakiet eksportu: wybrane presety oraz ich przodkowie użytkownika (rodzice przed dziećmi).
fn export_bundle(lib: &PresetLibrary, ids: &[String]) -> Result<String, String> {
    let mut out: Vec<PresetFile> = Vec::new();
    let mut added = HashSet::new();
    for id in ids {
        let mut chain = Vec::new();
        let mut cur = Some(id.clone());
        while let Some(c) = cur {
            let p = lib.get(&c).ok_or_else(|| i18n::tr!("no preset `{id}`", id = c))?;
            if p.file.origin != Origin::User || chain.iter().any(|f: &PresetFile| f.id == c) {
                break;
            }
            chain.push(p.file.clone());
            cur = p.file.inherits.clone();
        }
        if chain.is_empty() {
            user_preset(lib, id)?;
        }
        for f in chain.into_iter().rev() {
            if added.insert(f.id.clone()) {
                out.push(f);
            }
        }
    }
    let bundle = Bundle { format: BUNDLE_FORMAT.into(), version: BUNDLE_VERSION, presets: out };
    Ok(serde_json::to_string_pretty(&bundle).map_err(|e| e.to_string())? + "\n")
}

/// Odczyt pakietu eksportu albo pojedynczego pliku presetu.
fn parse_import(src: &str) -> Result<Vec<PresetFile>, String> {
    let src = src.trim_start_matches('\u{feff}');
    let v: serde_json::Value = serde_json::from_str(src).map_err(|e| e.to_string())?;
    if v.get("format").and_then(|f| f.as_str()) == Some(BUNDLE_FORMAT) {
        let b: Bundle = serde_json::from_value(v).map_err(|e| e.to_string())?;
        if b.version > BUNDLE_VERSION {
            return Err(i18n::tr!("the file was made by a newer version of Plyline"));
        }
        return Ok(b.presets);
    }
    serde_json::from_value::<PresetFile>(v)
        .map(|p| vec![p])
        .map_err(|e| i18n::tr!("not a Plyline preset file: {error}", error = e))
}

fn same_content(a: &PresetFile, b: &PresetFile) -> bool {
    let mut a = a.clone();
    a.origin = Origin::User;
    let mut b = b.clone();
    b.origin = Origin::User;
    a == b
}

/// Dodaje presety z pakietu. Identyczne pomija, przy kolizji identyfikatora lub nazwy nadaje nowe
/// (z poprawieniem `inherits` w obrębie pakietu); preset bez dostępnego rodzica jest pomijany.
pub(crate) fn import_presets(
    lib: &mut PresetLibrary,
    user_dir: &Path,
    files: Vec<PresetFile>,
) -> Result<ImportResult, String> {
    let mut result = ImportResult::default();
    // Kolejność: rodzice z pakietu przed dziećmi.
    let ids: HashSet<String> = files.iter().map(|f| f.id.clone()).collect();
    let mut pending: Vec<PresetFile> = files;
    let mut ordered = Vec::new();
    let mut done: HashSet<String> = HashSet::new();
    while !pending.is_empty() {
        let before = pending.len();
        let (ready, rest): (Vec<_>, Vec<_>) = pending
            .into_iter()
            .partition(|f| f.inherits.as_ref().is_none_or(|p| !ids.contains(p) || done.contains(p) || p == &f.id));
        for f in &ready {
            done.insert(f.id.clone());
        }
        ordered.extend(ready);
        pending = rest;
        if pending.len() == before {
            // Cykl w pakiecie – reszta i tak nie znajdzie rodzica.
            ordered.append(&mut pending);
        }
    }
    let mut remap: HashMap<String, String> = HashMap::new();
    let mut reserved = HashSet::new();
    for mut file in ordered {
        if !matches!(file.kind, PresetType::Printer | PresetType::Filament | PresetType::Process) {
            result.skipped.push(i18n::tr!("“{name}”: only printer, filament and process presets", name = file.name));
            continue;
        }
        if let Some(parent) = file.inherits.clone() {
            let parent = remap.get(&parent).cloned().unwrap_or(parent);
            if lib.get(&parent).is_none() {
                result.skipped.push(i18n::tr!(
                    "“{name}”: base preset `{parent}` is missing",
                    name = file.name,
                    parent = parent
                ));
                continue;
            }
            file.inherits = Some(parent);
        }
        file.origin = Origin::User;
        if let Some(existing) = lib.get(&file.id) {
            if same_content(&existing.file, &file) {
                result.skipped.push(i18n::tr!("“{name}”: already present", name = file.name));
                continue;
            }
            let old = file.id.clone();
            file.id = unique_id(lib, &format!("user.{}.{}", file.kind, slug(&file.name)), &reserved);
            remap.insert(old, file.id.clone());
        }
        file.name = unique_name(lib, file.kind, &file.name);
        reserved.insert(file.id.clone());
        let id = file.id.clone();
        store(lib, user_dir, file, None)?;
        result.imported.push(id);
    }
    Ok(result)
}

// ---------- komendy ----------

#[tauri::command]
pub fn user_presets(state: State<AppState>, printers: Option<Vec<String>>) -> CmdResult<Vec<UserPresetInfo>> {
    let lib = state.library.read().map_err(|e| e.to_string())?;
    Ok(infos(&lib, Schema::builtin(), printers.as_deref()))
}

#[tauri::command]
pub fn rename_preset(state: State<AppState>, id: String, name: String) -> CmdResult<()> {
    let mut lib = state.library.write().map_err(|e| e.to_string())?;
    state.library_changed();
    rename(&mut lib, &state.user_dir, &id, &name)
}

#[tauri::command]
pub fn duplicate_preset(state: State<AppState>, id: String, name: Option<String>) -> CmdResult<String> {
    let mut lib = state.library.write().map_err(|e| e.to_string())?;
    state.library_changed();
    duplicate(&mut lib, &state.user_dir, &id, name.as_deref())
}

#[tauri::command]
pub fn delete_presets(state: State<AppState>, ids: Vec<String>) -> CmdResult<()> {
    let mut lib = state.library.write().map_err(|e| e.to_string())?;
    state.library_changed();
    delete(&mut lib, &state.user_dir, &ids)
}

#[tauri::command]
pub fn export_presets(state: State<AppState>, ids: Vec<String>, path: String) -> CmdResult<()> {
    let text = export_bundle(&*state.library.read().map_err(|e| e.to_string())?, &ids)?;
    std::fs::write(&path, text).map_err(|e| format!("{path}: {e}"))
}

#[tauri::command]
pub fn import_presets_file(state: State<AppState>, paths: Vec<String>) -> CmdResult<ImportResult> {
    let mut lib = state.library.write().map_err(|e| e.to_string())?;
    state.library_changed();
    let mut total = ImportResult::default();
    for path in paths {
        let files = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|s| parse_import(&s))
            .map_err(|e| format!("{path}: {e}"))?;
        let r = import_presets(&mut lib, &state.user_dir, files)?;
        total.imported.extend(r.imported);
        total.skipped.extend(r.skipped);
    }
    Ok(total)
}

/// Otwiera folder presetów użytkownika w menedżerze plików systemu.
#[tauri::command]
pub fn reveal_presets_folder(state: State<AppState>) -> CmdResult<()> {
    let dir = &state.user_dir;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program).arg(dir).spawn().map(|_| ()).map_err(|e| format!("{program}: {e}"))
}

// ---------- kreator pierwszego uruchomienia ----------

#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
pub struct SetupState {
    /// Kreator ukończony albo pominięty.
    #[serde(default)]
    done: bool,
    /// Drukarki wybrane w kreatorze („Moje drukarki”).
    #[serde(default)]
    printers: Vec<String>,
}

fn setup_path(user_dir: &Path) -> PathBuf {
    user_dir.parent().unwrap_or(user_dir).join("setup.json")
}

fn read_setup(path: &Path) -> SetupState {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

#[derive(Serialize)]
pub struct SetupInfo {
    #[serde(flatten)]
    state: SetupState,
    /// Liczba presetów użytkownika (kreator startuje sam tylko bez nich).
    user_presets: usize,
}

#[tauri::command]
pub fn setup_state(state: State<AppState>) -> CmdResult<SetupInfo> {
    let lib = state.library.read().map_err(|e| e.to_string())?;
    Ok(SetupInfo {
        state: read_setup(&setup_path(&state.user_dir)),
        user_presets: lib.iter().filter(|p| p.file.origin == Origin::User).count(),
    })
}

/// „Moje drukarki” zapisane w kreatorze (pakiety ich producentów są zawsze wczytywane).
pub(crate) fn my_printers(user_dir: &Path) -> Vec<String> {
    read_setup(&setup_path(user_dir)).printers
}

/// Zapisuje stan kreatora. `vendors = true` (zakończenie kreatora): włącza dokładnie
/// producentów wybranych drukarek i presetów `in_use` (wybór, który kreator ustawi; `generic`
/// zawsze) i wczytuje bibliotekę od nowa; gdy żadna drukarka nie pochodzi od producenta (np. tylko
/// zaimportowane albo żadnej), wybór producentów zostaje bez zmian.
#[tauri::command]
pub async fn finish_setup(
    state: State<'_, AppState>,
    printers: Vec<String>,
    vendors: Option<bool>,
    in_use: Option<Vec<String>>,
) -> CmdResult<()> {
    let _busy = state.update_lock.lock().await;
    let path = setup_path(&state.user_dir);
    let chosen = printers.clone();
    let s = SetupState { done: true, printers };
    std::fs::write(&path, serde_json::to_string_pretty(&s).map_err(|e| e.to_string())?)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if vendors == Some(true) {
        crate::vendor_selection::finish_setup_vendors(&state, &chosen, &in_use.unwrap_or_default())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let d = std::env::temp_dir().join(format!("plyline-pm-{tag}-{}", std::process::id()));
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

    /// Biblioteka: systemowa drukarka i filament + filament użytkownika „My PLA” zapisany w `dir`.
    fn library(dir: &Path) -> PresetLibrary {
        let mut lib = PresetLibrary::new();
        let mut printer = PresetFile::new("sys.printer", PresetType::Printer, "System printer");
        printer.origin = Origin::System;
        lib.add(printer, None).unwrap();
        let mut fil = PresetFile::new("sys.pla", PresetType::Filament, "Generic PLA");
        fil.origin = Origin::System;
        lib.add(fil, None).unwrap();
        let mut mine = PresetFile::new("user.filament.my-pla", PresetType::Filament, "My PLA");
        mine.inherits = Some("sys.pla".into());
        mine.settings = IndexMap::from([("nozzle_temperature".to_string(), serde_json::json!(215))]);
        let path = write_preset(dir, &mine).unwrap();
        lib.add(mine, Some(path)).unwrap();
        lib
    }

    #[test]
    fn update_settings_keeps_profile_identity_and_rejects_bad_edits() {
        let tmp = Tmp::new("edit");
        let mut lib = library(&tmp.0);
        let id = "user.filament.my-pla";
        let path = lib.get(id).unwrap().path.clone().unwrap();
        let edit = || IndexMap::from([("pressure_advance".into(), serde_json::json!(0.035))]);
        assert!(update_settings(&mut lib, &tmp.0, "sys.pla", edit()).is_err());
        let before = std::fs::read(&path).unwrap();
        for key in ["layer_height", "pressure_advance", "unknown"] {
            let mut invalid = edit();
            invalid.insert(key.into(), serde_json::json!(false));
            assert!(update_settings(&mut lib, &tmp.0, id, invalid).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), before);
            assert!(!lib.get(id).unwrap().file.settings.contains_key("pressure_advance"));
        }
        update_settings(&mut lib, &tmp.0, id, edit()).unwrap();
        let mut disk = PresetLibrary::new();
        assert!(disk.load_dir(&tmp.0, Origin::User).is_empty());
        assert_eq!(disk.len(), 1);
        let p = disk.get(id).unwrap();
        assert_eq!(p.path.as_ref(), Some(&path));
        assert_eq!(p.file.name, "My PLA");
        assert_eq!(p.file.inherits.as_deref(), Some("sys.pla"));
        assert_eq!(p.file.settings["nozzle_temperature"], 215);
        assert_eq!(p.file.settings["pressure_advance"], 0.035);
    }

    #[test]
    fn measurements_persist_in_the_selected_profiles() {
        let tmp = Tmp::new("measurements");
        let mut lib = library(&tmp.0);
        let mut process = PresetFile::new("sys.process", PresetType::Process, "Draft");
        process.origin = Origin::System;
        lib.add(process, None).unwrap();
        let filament = "user.filament.my-pla";
        let values = HashMap::from([("pressure_advance".into(), 0.04), ("xy_hole_compensation".into(), 0.1)]);
        let ids = save_measurements(&mut lib, &tmp.0, filament, "sys.process", values).unwrap();
        assert_eq!(ids[&PresetType::Filament], filament);
        let copy = &ids[&PresetType::Process];
        assert_ne!(copy, "sys.process");
        assert!(lib.get("sys.process").unwrap().file.settings.is_empty());

        let mut disk = PresetLibrary::new();
        assert!(disk.load_dir(&tmp.0, Origin::User).is_empty());
        let settings = &disk.get(filament).unwrap().file.settings;
        assert_eq!(settings.len(), 2);
        assert_eq!(settings["nozzle_temperature"], 215);
        assert_eq!(settings["pressure_advance"], 0.04);
        let file = &disk.get(copy).unwrap().file;
        assert_eq!(file.inherits.as_deref(), Some("sys.process"));
        assert_eq!(file.settings.len(), 1);
        assert_eq!(file.settings["xy_hole_compensation"], 0.1);

        let update = HashMap::from([("xy_hole_compensation".into(), 0.0)]);
        let ids = save_measurements(&mut lib, &tmp.0, "", copy, update).unwrap();
        assert_eq!(ids, HashMap::from([(PresetType::Process, copy.clone())]));
        assert_eq!(lib.of_kind(PresetType::Process).count(), 2);
        assert_eq!(lib.get(copy).unwrap().file.settings["xy_hole_compensation"], 0.0);
    }

    #[test]
    fn failed_measurements_leave_profiles_intact() {
        let tmp = Tmp::new("measurements-fail");
        let mut lib = library(&tmp.0);
        let id = "user.filament.my-pla";
        let path = lib.get(id).unwrap().path.clone().unwrap();
        let before = std::fs::read(&path).unwrap();
        for (key, value) in [("nozzle_temperature", 220.0), ("pressure_advance", 3.0)] {
            assert!(save_measurements(&mut lib, &tmp.0, id, "", HashMap::from([(key.into(), value)])).is_err());
        }
        let mut process = PresetFile::new("sys.process", PresetType::Process, "Draft");
        process.origin = Origin::System;
        lib.add(process, None).unwrap();
        std::fs::write(tmp.0.join("process"), "blocked").unwrap();
        for filament in [id, "sys.pla"] {
            let values = HashMap::from([("pressure_advance".into(), 0.04), ("xy_hole_compensation".into(), 0.1)]);
            assert!(save_measurements(&mut lib, &tmp.0, filament, "sys.process", values).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), before);
            assert!(!lib.get(id).unwrap().file.settings.contains_key("pressure_advance"));
            assert_eq!(lib.of_kind(PresetType::Filament).count(), 2);
            assert_eq!(std::fs::read_dir(tmp.0.join("filament")).unwrap().count(), 1);
        }
    }

    #[test]
    fn rename_keeps_id_and_rejects_collisions() {
        let tmp = Tmp::new("rename");
        let mut lib = library(&tmp.0);
        let mut other = PresetFile::new("user.filament.other", PresetType::Filament, "Other");
        other.inherits = Some("sys.pla".into());
        let p = write_preset(&tmp.0, &other).unwrap();
        lib.add(other, Some(p)).unwrap();

        // Kolizja z innym presetem (bez względu na wielkość liter) i z presetem systemowym.
        assert!(rename(&mut lib, &tmp.0, "user.filament.other", "my pla").is_err());
        assert!(rename(&mut lib, &tmp.0, "user.filament.other", "Generic PLA").is_err());
        assert!(rename(&mut lib, &tmp.0, "user.filament.other", "  ").is_err());
        // Presetu systemowego nie można zmieniać.
        assert!(rename(&mut lib, &tmp.0, "sys.pla", "X").is_err());

        rename(&mut lib, &tmp.0, "user.filament.my-pla", "Silk PLA").unwrap();
        let p = lib.get("user.filament.my-pla").unwrap();
        assert_eq!(p.file.name, "Silk PLA");
        let on_disk = PresetFile::from_json(&std::fs::read_to_string(p.path.as_ref().unwrap()).unwrap()).unwrap();
        assert_eq!(on_disk.name, "Silk PLA");
        assert_eq!(on_disk.id, "user.filament.my-pla");
        // Ta sama nazwa (zmiana wielkości liter) jest dozwolona dla tego samego presetu.
        rename(&mut lib, &tmp.0, "user.filament.my-pla", "SILK PLA").unwrap();
    }

    #[test]
    fn duplicate_makes_unique_names_and_ids() {
        let tmp = Tmp::new("dup");
        let mut lib = library(&tmp.0);
        let a = duplicate(&mut lib, &tmp.0, "user.filament.my-pla", None).unwrap();
        let b = duplicate(&mut lib, &tmp.0, "user.filament.my-pla", None).unwrap();
        assert_ne!(a, b);
        assert_eq!(lib.get(&a).unwrap().file.name, "My PLA (copy)");
        assert_eq!(lib.get(&b).unwrap().file.name, "My PLA (copy) (2)");
        assert_eq!(lib.get(&b).unwrap().file.inherits.as_deref(), Some("sys.pla"));
        assert!(lib.get(&b).unwrap().path.as_ref().unwrap().exists());
        let c = duplicate(&mut lib, &tmp.0, "user.filament.my-pla", Some("My PLA")).unwrap();
        assert_eq!(lib.get(&c).unwrap().file.name, "My PLA (2)");
    }

    #[test]
    fn delete_removes_file_and_protects_children() {
        let tmp = Tmp::new("delete");
        let mut lib = library(&tmp.0);
        let mut child = PresetFile::new("user.filament.child", PresetType::Filament, "Child");
        child.inherits = Some("user.filament.my-pla".into());
        let cp = write_preset(&tmp.0, &child).unwrap();
        lib.add(child, Some(cp.clone())).unwrap();
        let path = lib.get("user.filament.my-pla").unwrap().path.clone().unwrap();

        // Rodzic presetu użytkownika – odmowa; preset systemowy – odmowa.
        assert!(delete(&mut lib, &tmp.0, &["user.filament.my-pla".into()]).is_err());
        assert!(delete(&mut lib, &tmp.0, &["sys.pla".into()]).is_err());
        assert!(path.exists());

        delete(&mut lib, &tmp.0, &["user.filament.my-pla".into(), "user.filament.child".into()]).unwrap();
        assert!(lib.get("user.filament.my-pla").is_none());
        assert!(lib.get("user.filament.child").is_none());
        assert!(!path.exists() && !cp.exists());
    }

    #[test]
    fn export_import_roundtrip() {
        let src = Tmp::new("export");
        let mut lib = library(&src.0);
        let mut child = PresetFile::new("user.filament.child", PresetType::Filament, "Child");
        child.inherits = Some("user.filament.my-pla".into());
        child.settings = IndexMap::from([("bed_temperature".to_string(), serde_json::json!(65))]);
        let cp = write_preset(&src.0, &child).unwrap();
        lib.add(child, Some(cp)).unwrap();

        // Eksport dziecka zabiera też rodzica użytkownika (przed dzieckiem).
        let text = export_bundle(&lib, &["user.filament.child".into()]).unwrap();
        let files = parse_import(&text).unwrap();
        assert_eq!(
            files.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["user.filament.my-pla", "user.filament.child"]
        );

        // Import do czystej biblioteki (tylko presety systemowe).
        let dst = Tmp::new("import");
        let mut clean = PresetLibrary::new();
        for p in lib.iter().filter(|p| p.file.origin == Origin::System) {
            clean.add(p.file.clone(), None).unwrap();
        }
        let r = import_presets(&mut clean, &dst.0, files.clone()).unwrap();
        assert_eq!(r.imported, ["user.filament.my-pla", "user.filament.child"]);
        assert!(r.skipped.is_empty());
        for id in &r.imported {
            let (a, b) = (&lib.get(id).unwrap().file, &clean.get(id).unwrap().file);
            assert!(same_content(a, b), "{id}");
            assert!(clean.get(id).unwrap().path.as_ref().unwrap().exists());
        }
        // Wczytanie folderu od nowa daje te same presety.
        let mut reloaded = PresetLibrary::new();
        assert!(reloaded.load_dir(&dst.0, Origin::User).is_empty());
        assert_eq!(reloaded.len(), 2);

        // Ponowny import: identyczne pomijane.
        let again = import_presets(&mut clean, &dst.0, files).unwrap();
        assert!(again.imported.is_empty());
        assert_eq!(again.skipped.len(), 2);
    }

    #[test]
    fn import_renames_on_conflict_and_skips_orphans() {
        let tmp = Tmp::new("conflict");
        let mut lib = library(&tmp.0);
        // Ten sam id, inna treść → nowy id i nazwa; dziecko w pakiecie wskazuje na nowy id.
        let mut changed = lib.get("user.filament.my-pla").unwrap().file.clone();
        changed.settings.insert("nozzle_temperature".into(), serde_json::json!(225));
        let mut child = PresetFile::new("user.filament.child", PresetType::Filament, "Child");
        child.inherits = Some("user.filament.my-pla".into());
        let mut orphan = PresetFile::new("user.process.orphan", PresetType::Process, "Orphan");
        orphan.inherits = Some("missing.parent".into());
        let r = import_presets(&mut lib, &tmp.0, vec![child, changed, orphan]).unwrap();
        assert_eq!(r.imported.len(), 2);
        assert_eq!(r.skipped.len(), 1);
        let new_parent = &r.imported[0];
        assert_ne!(new_parent, "user.filament.my-pla");
        assert_eq!(lib.get(new_parent).unwrap().file.name, "My PLA (2)");
        assert_eq!(lib.get("user.filament.child").unwrap().file.inherits.as_ref(), Some(new_parent));
        // Oryginał nietknięty.
        assert_eq!(lib.get("user.filament.my-pla").unwrap().file.settings["nozzle_temperature"], 215);
    }

    #[test]
    fn single_preset_file_imports() {
        let tmp = Tmp::new("single");
        let mut lib = library(&tmp.0);
        let mut f = PresetFile::new("user.filament.petg", PresetType::Filament, "Fast PETG");
        f.inherits = Some("sys.pla".into());
        let files = parse_import(&f.to_json_pretty()).unwrap();
        let r = import_presets(&mut lib, &tmp.0, files).unwrap();
        assert_eq!(r.imported, ["user.filament.petg"]);
        assert!(parse_import("{\"foo\": 1}").is_err());
    }

    #[test]
    fn infos_report_base_and_compatibility() {
        let tmp = Tmp::new("infos");
        let lib = library(&tmp.0);
        let list = infos(&lib, Schema::builtin(), None);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].base.as_deref(), Some("sys.pla"));
        assert_eq!(list[0].base_name.as_deref(), Some("Generic PLA"));
        assert_eq!(list[0].printers, ["sys.printer"]);
        assert!(list[0].modified.is_some());
        // Tylko „Moje drukarki”: drukarka systemowa spoza listy nie jest sprawdzana.
        assert_eq!(infos(&lib, Schema::builtin(), Some(&["sys.printer".into()]))[0].printers, ["sys.printer"]);
        assert!(infos(&lib, Schema::builtin(), Some(&[]))[0].printers.is_empty());
    }

    #[test]
    fn setup_state_roundtrip() {
        let tmp = Tmp::new("setup");
        let user = tmp.0.join("profiles");
        let path = setup_path(&user);
        assert_eq!(read_setup(&path), SetupState::default());
        std::fs::write(&path, r#"{"done":true,"printers":["a"]}"#).unwrap();
        assert_eq!(read_setup(&path), SetupState { done: true, printers: vec!["a".into()] });
    }
}
