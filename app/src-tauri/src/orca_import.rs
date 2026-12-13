// SPDX-License-Identifier: AGPL-3.0-or-later
//! Import presetów z OrcaSlicera i PrusaSlicera: wykrycie instalacji, lista drukarek,
//! import zestawu (drukarka + pasujące filamenty i procesy) do katalogu presetów użytkownika.

use crate::{AppState, CmdResult};
use config::{Origin, Schema, write_preset};
use profiles_io::orca::{self, ImportOptions, ImportReport, OrcaLibrary, PresetRef, PrinterEntry, UserPresetEntry};
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use tauri::State;

#[derive(Serialize)]
pub struct OrcaScan {
    /// Przeszukane katalogi profili systemowych.
    system_dirs: Vec<String>,
    user_dir: Option<String>,
    /// Katalog danych PrusaSlicera (presety użytkownika).
    prusa_data: Option<String>,
    /// Producenci z wersjami profili.
    vendors: Vec<(String, String)>,
    printers: Vec<PrinterEntry>,
    /// Własne filamenty i procesy (z Orca i z plików).
    user_presets: Vec<UserPresetEntry>,
    /// Liczba filamentów włączonych w Orca.
    selected_filaments: usize,
    errors: Vec<String>,
}

#[derive(Serialize)]
pub struct OrcaImported {
    /// Identyfikatory zaimportowanych drukarek.
    printers: Vec<String>,
    report: ImportReport,
}

/// Źródła: wskazany katalog (profile + ewentualnie `user/`) albo instalacja w systemie.
fn locations(dir: Option<&str>) -> (Vec<PathBuf>, Option<PathBuf>) {
    match dir.filter(|d| !d.trim().is_empty()) {
        Some(d) => {
            let p = PathBuf::from(d);
            let mut system = vec![p.clone()];
            // Katalog danych Orca (z `system/` i `user/`) albo katalog instalacji (z `resources/profiles`).
            for sub in ["system", "resources/profiles", "profiles"] {
                if p.join(sub).is_dir() {
                    system.push(p.join(sub));
                }
            }
            let user = Some(p.join("user")).filter(|u| u.is_dir());
            (system, user)
        }
        None => orca::default_locations(),
    }
}

struct Loaded {
    lib: OrcaLibrary,
    system: Vec<PathBuf>,
    user: Option<PathBuf>,
    prusa_data: Option<PathBuf>,
}

fn load(dir: Option<&str>, files: &[String]) -> Loaded {
    let (mut system, user) = locations(dir);
    let mut lib = OrcaLibrary::load(&system, user.as_deref());
    // PrusaSlicer: wskazany katalog (paczki producentów albo dane z presetami) lub instalacja.
    let (prusa_system, prusa_data) = match dir.filter(|d| !d.trim().is_empty()).map(PathBuf::from) {
        Some(d) if orca::prusa::looks_like(&d) => (vec![d.clone()], Some(d)),
        Some(_) => (Vec::new(), None),
        None => orca::prusa::default_locations(),
    };
    lib.load_prusa(&prusa_system, prusa_data.as_deref());
    system.extend(prusa_system);
    system.dedup();
    lib.load_files(&files.iter().map(PathBuf::from).collect::<Vec<_>>());
    Loaded { lib, system, user, prusa_data }
}

#[tauri::command]
pub async fn orca_scan(dir: Option<String>, files: Vec<String>) -> CmdResult<OrcaScan> {
    tauri::async_runtime::spawn_blocking(move || {
        let Loaded { lib, system, user, prusa_data } = load(dir.as_deref(), &files);
        OrcaScan {
            system_dirs: system.iter().map(|p| p.display().to_string()).collect(),
            user_dir: user.map(|p| p.display().to_string()),
            prusa_data: prusa_data.map(|p| p.display().to_string()),
            vendors: lib.vendors.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            printers: lib.printers(),
            user_presets: lib.user_presets(),
            selected_filaments: orca::selected_filaments().len(),
            errors: lib.errors.clone(),
        }
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn orca_import(
    state: State<'_, AppState>,
    dir: Option<String>,
    files: Vec<String>,
    printers: Vec<String>,
    include_library: bool,
    user_presets: Vec<PresetRef>,
) -> CmdResult<OrcaImported> {
    let lib = tauri::async_runtime::spawn_blocking(move || load(dir.as_deref(), &files).lib)
        .await
        .map_err(|e| e.to_string())?;
    if lib.is_empty() {
        return Err("nie znaleziono profili OrcaSlicera ani PrusaSlicera".into());
    }
    let schema = Schema::builtin();
    let mut library = state.library.write().map_err(|e| e.to_string())?;
    let existing: HashMap<String, Option<String>> = library
        .iter()
        .filter(|p| p.file.id.starts_with("orca.") || p.file.id.starts_with("prusa."))
        .map(|p| (p.file.id.clone(), p.file.compatible.clone()))
        .collect();
    let opts = ImportOptions {
        printers,
        include_library,
        selected_filaments: orca::selected_filaments(),
        user_presets: Some(user_presets),
    };
    let result = orca::import(&lib, schema, &opts, &existing);
    let mut imported = Vec::new();
    for file in result.presets {
        // Nie nadpisujemy presetów systemowych ani cudzych presetów użytkownika o tym samym id.
        if library.get(&file.id).is_some_and(|p| p.file.origin != Origin::User) {
            continue;
        }
        let path = write_preset(&state.user_dir, &file).map_err(|e| e.to_string())?;
        if file.kind == config::PresetType::Printer {
            imported.push(file.id.clone());
        }
        library.upsert(file, Some(path));
    }
    Ok(OrcaImported { printers: imported, report: result.report })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_dir_finds_subfolders() {
        let tmp = std::env::temp_dir().join(format!("orca-loc-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("system")).unwrap();
        std::fs::create_dir_all(tmp.join("user/default/machine")).unwrap();
        let (system, user) = locations(Some(tmp.to_str().unwrap()));
        assert_eq!(system.len(), 2);
        assert_eq!(user, Some(tmp.join("user")));
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn prusa_data_dir_is_recognised() {
        let tmp = std::env::temp_dir().join(format!("prusa-loc-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("filament")).unwrap();
        std::fs::write(
            tmp.join("filament").join("Mój PETG.ini"),
            "filament_type = PETG\ntemperature = 240\nfirst_layer_temperature = 235\n",
        )
        .unwrap();
        let l = load(Some(tmp.to_str().unwrap()), &[]);
        let presets = l.lib.user_presets();
        assert_eq!(presets.len(), 1, "{:?}", l.lib.errors);
        assert_eq!(presets[0].name, "Mój PETG");
        assert_eq!(presets[0].app, orca::App::Prusa);
        assert_eq!(l.prusa_data, Some(tmp.clone()));
        std::fs::remove_dir_all(&tmp).ok();
    }
}
