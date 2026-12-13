// SPDX-License-Identifier: AGPL-3.0-or-later
//! Backend aplikacji desktopowej: komendy Tauri nad crate'em `config`.

use config::{
    Diagnostic, Origin, PresetLibrary, PresetType, ResolvedConfig, Schema, Selection, SettingDef, UserLayer, resolve,
    write_preset,
};
use indexmap::IndexMap;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::RwLock;
use tauri::{Manager, State};

struct AppState {
    library: RwLock<PresetLibrary>,
    user_dir: PathBuf,
    load_diagnostics: Vec<Diagnostic>,
}

#[derive(Serialize)]
struct PresetSummary {
    id: String,
    name: String,
    kind: PresetType,
    origin: Origin,
    inherits: Option<String>,
    tags: Vec<String>,
    verified: bool,
}

#[derive(Serialize)]
struct LibraryInfo {
    presets: Vec<PresetSummary>,
    diagnostics: Vec<Diagnostic>,
    user_dir: String,
}

#[derive(Serialize)]
struct Compatible {
    filaments: Vec<String>,
    processes: Vec<String>,
}

type CmdResult<T> = Result<T, String>;

#[tauri::command]
fn get_schema() -> Vec<SettingDef> {
    Schema::builtin().iter().cloned().collect()
}

#[tauri::command]
fn list_presets(state: State<AppState>) -> CmdResult<LibraryInfo> {
    let lib = state.library.read().map_err(|e| e.to_string())?;
    let mut presets: Vec<PresetSummary> = lib
        .iter()
        .filter(|p| p.file.instantiable)
        .map(|p| PresetSummary {
            id: p.file.id.clone(),
            name: p.file.name.clone(),
            kind: p.file.kind,
            origin: p.file.origin,
            inherits: p.file.inherits.clone(),
            tags: p.file.tags.clone(),
            verified: p.file.verified,
        })
        .collect();
    presets.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
    Ok(LibraryInfo {
        presets,
        diagnostics: state.load_diagnostics.clone(),
        user_dir: state.user_dir.display().to_string(),
    })
}

#[tauri::command]
fn compatible_presets(state: State<AppState>, printer: String) -> CmdResult<Compatible> {
    let lib = state.library.read().map_err(|e| e.to_string())?;
    let schema = Schema::builtin();
    let ids = |kind| lib.compatible_presets(schema, kind, &printer).iter().map(|p| p.file.id.clone()).collect();
    Ok(Compatible { filaments: ids(PresetType::Filament), processes: ids(PresetType::Process) })
}

#[tauri::command]
fn resolve_config(
    state: State<AppState>,
    printer: String,
    filaments: Vec<String>,
    process: Option<String>,
    changes: IndexMap<String, serde_json::Value>,
) -> CmdResult<ResolvedConfig> {
    let lib = state.library.read().map_err(|e| e.to_string())?;
    let mut sel = Selection { printer, filaments, process, user_layers: Vec::new() };
    if !changes.is_empty() {
        sel.user_layers.push(UserLayer { label: "niezapisane zmiany".into(), values: changes });
    }
    resolve(&lib, Schema::builtin(), &sel).map_err(|e| e.to_string())
}

/// Zapisuje zmiany jako nowy preset użytkownika dziedziczący po `parent`.
#[tauri::command]
fn save_user_preset(
    state: State<AppState>,
    parent: String,
    name: String,
    changes: IndexMap<String, serde_json::Value>,
) -> CmdResult<String> {
    let schema = Schema::builtin();
    let mut lib = state.library.write().map_err(|e| e.to_string())?;
    let parent_kind = lib.get(&parent).ok_or_else(|| format!("nie ma presetu `{parent}`"))?.file.kind;
    // Zapisujemy tylko klucze należące do typu presetu (np. zmiany filamentu do filamentu).
    let relevant: IndexMap<_, _> =
        changes.into_iter().filter(|(k, _)| schema.get(k).is_some_and(|d| d.owner == parent_kind)).collect();
    let slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let mut id = format!("user.{parent_kind}.{slug}");
    let mut n = 2;
    while lib.get(&id).is_some() {
        id = format!("user.{parent_kind}.{slug}-{n}");
        n += 1;
    }
    let file = lib.derive_user_preset(schema, &parent, &id, &name, &relevant)?;
    let path = write_preset(&state.user_dir, &file).map_err(|e| e.to_string())?;
    lib.add(file, Some(path)).map_err(|e| e.to_string())?;
    Ok(id)
}

fn system_profiles_dir(app: &tauri::App) -> PathBuf {
    if let Some(dir) = std::env::var_os("SLICER_PROFILES") {
        return dir.into();
    }
    if cfg!(debug_assertions) {
        // W trybie deweloperskim czytamy presety prosto z repo.
        return PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
    }
    app.path().resource_dir().map(|d| d.join("profiles")).unwrap_or_else(|_| PathBuf::from("profiles"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let system = system_profiles_dir(app);
            let user_dir = app.path().app_data_dir()?.join("profiles");
            std::fs::create_dir_all(&user_dir)?;
            let mut lib = PresetLibrary::new();
            let mut diags = lib.load_dir(&system, Origin::System);
            diags.extend(lib.load_dir(&user_dir, Origin::User));
            app.manage(AppState { library: RwLock::new(lib), user_dir, load_diagnostics: diags });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_schema,
            list_presets,
            compatible_presets,
            resolve_config,
            save_user_preset
        ])
        .run(tauri::generate_context!())
        .expect("błąd uruchamiania aplikacji");
}
