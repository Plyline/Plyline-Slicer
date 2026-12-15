// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wyniki cięcia płyt projektu. `slice_model` zapisuje wynik od razu pod numerem płyty, a eksport,
//! wysyłka i kolejka czytają wynik płyty wskazanej przez interfejs (aktywnej) – nie ma wspólnego
//! „bieżącego” G-code, który przełączenie płyty w trakcie cięcia mogłoby podmienić.
//!
//! Każdy wynik pamięta klucz płyty (ustawienia + obiekty płyty, liczony w interfejsie) i numer
//! wersji biblioteki presetów: wynik dla innego stanu płyty albo sprzed zmiany presetów nie jest
//! zwracany („potnij ponownie”), więc do pliku nigdy nie trafia G-code innej płyty ani nieaktualny.

use crate::{AppState, CmdResult};
use gcode::package::PlateMeta;
use gcode::post_process::PostProcess;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use tauri::State;

/// Wynik cięcia płyty: G-code, skrypty przetwarzania końcowego i metadane paczek
/// (`.gcode.3mf` / `.bgcode`) – zawsze razem.
#[derive(Clone, Debug)]
pub(crate) struct PlateResult {
    /// Klucz stanu płyty w chwili cięcia.
    pub key: String,
    /// Wersja biblioteki presetów w chwili cięcia.
    pub rev: u64,
    pub gcode: String,
    pub post: PostProcess,
    pub meta: Option<PlateMeta>,
}

/// Wyniki pociętych płyt (numer płyty od 0).
#[derive(Default)]
pub(crate) struct PlateStore {
    results: HashMap<u32, PlateResult>,
}

impl PlateStore {
    pub fn insert(&mut self, plate: u32, result: PlateResult) {
        self.results.insert(plate, result);
    }

    /// Wynik płyty `plate` dla stanu `key` i wersji presetów `rev`.
    pub fn get(&self, plate: u32, key: &str, rev: u64) -> CmdResult<&PlateResult> {
        let r = self.results.get(&plate).ok_or_else(|| i18n::tr!("slice the plate first"))?;
        if r.key != key || r.rev != rev {
            return Err(i18n::tr!("the plate or its presets changed since slicing – slice the plate again"));
        }
        Ok(r)
    }

    pub fn clear(&mut self) {
        self.results.clear();
    }
}

pub(crate) type PlateGcode = Mutex<PlateStore>;

/// Wersja biblioteki presetów (zmienia się przy każdej edycji, imporcie i ponownym wczytaniu).
pub(crate) fn library_rev(state: &AppState) -> u64 {
    state.library_rev.load(Ordering::SeqCst)
}

/// Zapisuje wynik cięcia płyty.
pub(crate) fn store(state: &AppState, plate: u32, result: PlateResult) -> CmdResult<()> {
    state.plate_gcode.lock().map_err(|e| e.to_string())?.insert(plate, result);
    Ok(())
}

/// Aktualny wynik płyty `plate` (kopia) – do eksportu, wysyłki i kolejki.
pub(crate) fn result(state: &AppState, plate: u32, key: &str) -> CmdResult<PlateResult> {
    let rev = library_rev(state);
    state.plate_gcode.lock().map_err(|e| e.to_string())?.get(plate, key, rev).cloned()
}

/// Czy płyta ma aktualny wynik cięcia dla stanu `key`.
#[tauri::command]
pub fn plate_sliced(state: State<AppState>, plate: u32, key: String) -> CmdResult<bool> {
    Ok(result(&state, plate, &key).is_ok())
}

/// Zapomina wyniki wszystkich płyt (nowy projekt, usunięta płyta).
#[tauri::command]
pub fn clear_plate_gcode(state: State<AppState>) -> CmdResult<()> {
    state.plate_gcode.lock().map_err(|e| e.to_string())?.clear();
    Ok(())
}

/// Które z plików już istnieją (eksport wszystkich płyt pyta raz przed nadpisaniem).
#[tauri::command]
pub fn existing_files(paths: Vec<String>) -> Vec<String> {
    paths.into_iter().filter(|p| std::path::Path::new(p).exists()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn res(key: &str, rev: u64, text: &str) -> PlateResult {
        PlateResult { key: key.into(), rev, gcode: text.into(), post: PostProcess::default(), meta: None }
    }

    #[test]
    fn results_are_kept_per_plate() {
        let mut s = PlateStore::default();
        s.insert(0, res("a", 1, "G1 plate0"));
        s.insert(1, res("b", 1, "G1 plate1"));
        assert_eq!(s.get(0, "a", 1).unwrap().gcode, "G1 plate0");
        assert_eq!(s.get(1, "b", 1).unwrap().gcode, "G1 plate1");
        // Inna płyta nigdy nie oddaje wyniku pod cudzym kluczem.
        assert!(s.get(1, "a", 1).is_err());
        assert!(s.get(2, "a", 1).is_err());
    }

    #[test]
    fn a_late_slice_of_another_plate_does_not_replace_the_active_one() {
        // Cięcie płyty 0 kończy się po przełączeniu na płytę 1: wynik ląduje tylko pod płytą 0.
        let mut s = PlateStore::default();
        s.insert(1, res("p1", 3, "G1 plate1"));
        s.insert(0, res("p0", 3, "G1 plate0"));
        assert_eq!(s.get(1, "p1", 3).unwrap().gcode, "G1 plate1");
    }

    #[test]
    fn changed_plate_or_presets_invalidate_the_result() {
        let mut s = PlateStore::default();
        s.insert(0, res("k1", 1, "old"));
        assert!(s.get(0, "k2", 1).is_err(), "objects or settings changed");
        assert!(s.get(0, "k1", 2).is_err(), "presets edited or reloaded");
        s.insert(0, res("k2", 2, "new"));
        assert_eq!(s.get(0, "k2", 2).unwrap().gcode, "new");
        s.clear();
        assert!(s.get(0, "k2", 2).is_err());
    }

    #[test]
    fn existing_files_lists_only_present_paths() {
        let dir = std::env::temp_dir().join(format!("plyline-plates-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a_plate_1.gcode");
        std::fs::write(&a, "G28").unwrap();
        let b = dir.join("a_plate_2.gcode");
        let a = a.to_string_lossy().into_owned();
        let got = existing_files(vec![a.clone(), b.to_string_lossy().into_owned()]);
        assert_eq!(got, [a]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
