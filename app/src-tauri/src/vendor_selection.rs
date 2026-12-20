// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wybór producentów: których pakietów presetów (`profiles/<producent>/` i ich aktualizacji
//! w pamięci producentów) używać. Wybór to `enabled_vendors` w ustawieniach aplikacji
//! (`settings.json`); brak ustawienia – wszyscy producenci (także po aktualizacji ze starszej
//! wersji). `generic` jest zawsze włączony.
//!
//! Wczytywanie ([`config::bundles::load_library_selected`]) bierze tylko włączonych producentów,
//! ale nigdy nie psuje presetów użytkownika: pakiet wyłączonego producenta, z którego dziedziczy
//! preset użytkownika albo w którym jest drukarka z „Moich drukarek”, jest wczytywany mimo to
//! (oznaczony jako „potrzebny”). Producentów bieżącego wyboru presetów (drukarka, filamenty,
//! proces – trzymanego w interfejsie) zachowuje [`set_enabled_vendors`], dopisując ich do
//! ustawienia.
//!
//! Trzeci stan obok „zainstalowany i włączony” / „zainstalowany, wyłączony” – „dostępny
//! w wydaniu presetów, niezainstalowany” (mały instalator) – obsługuje
//! [`crate::vendor_download`]: zaznaczenie takiego producenta pobiera pakiet podpisaną ścieżką
//! aktualizacji presetów i go włącza.

use crate::printer_catalog::{CatalogData, catalog_data};
use crate::{AppState, CmdResult};
use config::bundles::{self, ALWAYS_ENABLED, VendorSource};
use config::{Origin, PresetLibrary, PresetType};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tauri::State;

/// Najwięcej nazw presetów w [`VendorPackage::used_by`].
const MAX_USED_BY: usize = 20;

/// Jeden zainstalowany pakiet producenta w sekcji „Producenci” menedżera presetów.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct VendorPackage {
    pub id: String,
    /// Nazwa z `_vendor.json` (brak – identyfikator).
    pub name: String,
    pub version: Option<String>,
    /// Wybrany przez użytkownika.
    pub enabled: bool,
    /// Wczytany (włączony albo potrzebny presetom użytkownika / „Moim drukarkom”).
    pub loaded: bool,
    /// Zawsze włączony (`generic`).
    pub always: bool,
    /// Używana jest zainstalowana aktualizacja.
    pub from_cache: bool,
    /// Pakiet jest wbudowany w aplikację (inaczej pobrany z wydania presetów – mały instalator).
    pub bundled: bool,
    /// Wyłączony, a wczytany, bo potrzebują go te presety (nazwy).
    pub needed_by: Vec<String>,
    /// Presety w użyciu pochodzące z pakietu (wybór, „Moje drukarki”, presety użytkownika
    /// dziedziczące z niego) – nazwy; wyłączenie takiego producenta go nie usunie.
    pub used_by: Vec<String>,
    /// Drukarki (presety do wybrania) i modele drukarek w pakiecie.
    pub printers: usize,
    pub models: usize,
    /// Rozmiar plików pakietu (bajty).
    pub size: u64,
}

#[derive(Serialize, Debug)]
pub struct VendorPackages {
    /// Brak wyboru – wszyscy producenci.
    pub all: bool,
    pub vendors: Vec<VendorPackage>,
}

/// Rozmiar plików drzewa katalogów (bez podążania za dowiązaniami).
fn dir_size(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// Liczba drukarek do wybrania i modeli w każdym pakiecie (z biblioteki samych drukarek).
pub(crate) fn printer_counts(lib: &PresetLibrary, sources: &[VendorSource]) -> Vec<(usize, usize)> {
    let mut out = vec![(0, 0); sources.len()];
    for p in lib.iter().filter(|p| p.file.origin == Origin::System) {
        let printer = p.file.kind == PresetType::Printer && p.file.instantiable;
        let model = p.file.kind == PresetType::PrinterModel;
        if !(printer || model) {
            continue;
        }
        if let Some(i) = bundles::package_of(lib, sources, &p.file.id) {
            if printer {
                out[i].0 += 1;
            } else {
                out[i].1 += 1;
            }
        }
    }
    out
}

/// Presety w użyciu według producenta: (producent → nazwy). `ids` – wybór presetów i „Moje
/// drukarki”; do tego wszystkie presety użytkownika (dziedziczące z pakietu producenta).
pub(crate) fn usage(lib: &PresetLibrary, sources: &[VendorSource], ids: &[String]) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let user = lib.iter().filter(|p| p.file.origin == Origin::User).map(|p| &p.file.id);
    for id in ids.iter().chain(user) {
        let (Some(i), Some(p)) = (bundles::package_of(lib, sources, id), lib.get(id)) else { continue };
        let names = out.entry(sources[i].vendor.clone()).or_default();
        if names.len() < MAX_USED_BY && !names.contains(&p.file.name) {
            names.push(p.file.name.clone());
        }
    }
    out
}

/// Lista pakietów dla interfejsu: `sources` z ostatniego wczytania, `lib` – biblioteka
/// (nazwy, użycie), `catalog` – liczby drukarek i rozmiary.
pub(crate) fn packages(
    lib: &PresetLibrary,
    sources: &[VendorSource],
    catalog: &CatalogData,
    in_use: &[String],
    all: bool,
) -> VendorPackages {
    let counts = printer_counts(&catalog.lib, &catalog.sources);
    let used = usage(lib, sources, in_use);
    let name = |id: &String| lib.get(id).map(|p| p.file.name.clone()).unwrap_or_else(|| id.clone());
    let mut vendors: Vec<VendorPackage> = sources
        .iter()
        .map(|s| {
            let ci = catalog.sources.iter().position(|c| c.vendor == s.vendor);
            let (printers, models) = ci.map(|i| counts[i]).unwrap_or_default();
            VendorPackage {
                id: s.vendor.clone(),
                name: s.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| s.vendor.clone()),
                version: s.version.clone(),
                enabled: s.enabled,
                loaded: s.loaded,
                always: s.vendor == ALWAYS_ENABLED,
                from_cache: s.from_cache,
                bundled: s.bundled_version.is_some(),
                needed_by: s.needed_by.iter().map(name).collect(),
                used_by: used.get(&s.vendor).cloned().unwrap_or_default(),
                printers,
                models,
                size: dir_size(&s.dir),
            }
        })
        .collect();
    vendors.sort_by_key(|a| (!a.always, a.name.to_lowercase()));
    VendorPackages { all, vendors }
}

/// Wybór do zapisania: poprawne identyfikatory, bez `generic` (zawsze włączony).
pub(crate) fn normalize(set: Option<BTreeSet<String>>) -> Option<BTreeSet<String>> {
    set.map(|s| s.into_iter().filter(|v| v != ALWAYS_ENABLED && bundles::valid_vendor_id(v)).collect())
}

/// Zapisuje wybór producentów i – gdy się zmienił – wczytuje bibliotekę od nowa.
pub(crate) fn store_enabled(state: &AppState, set: Option<BTreeSet<String>>) -> CmdResult<bool> {
    let set = normalize(set);
    {
        let mut s = state.settings.lock().map_err(|e| e.to_string())?;
        if s.data.enabled_vendors == set {
            return Ok(false);
        }
        // W pamięci zostaje nowy wybór tylko po udanym zapisie.
        let old = std::mem::replace(&mut s.data.enabled_vendors, set);
        if let Err(e) = s.save() {
            s.data.enabled_vendors = old;
            return Err(e);
        }
    }
    crate::reload_library(state)?;
    Ok(true)
}

/// Producenci presetów `ids`: preset wczytany do `lib` – pakiet jego (albo jego presetu
/// bazowego, dla presetu użytkownika); niewczytany – pakiet, który ma jego plik.
pub(crate) fn packages_of(lib: &PresetLibrary, sources: &[VendorSource], ids: &[String]) -> BTreeSet<String> {
    ids.iter()
        .filter_map(|id| {
            bundles::package_of(lib, sources, id)
                .or_else(|| lib.get(id).is_none().then(|| bundles::package_with_preset(sources, id, false)).flatten())
        })
        .map(|i| sources[i].vendor.clone())
        .collect()
}

pub(crate) fn packages_in_use(state: &AppState, ids: &[String]) -> CmdResult<BTreeSet<String>> {
    let lib = state.library.read().map_err(|e| e.to_string())?;
    let sources = state.vendors.read().map_err(|e| e.to_string())?;
    Ok(packages_of(&lib, &sources, ids))
}

/// Producenci drukarek `ids` – systemowych z katalogu (wszyscy producenci, także wyłączeni)
/// albo drukarek użytkownika z `lib` (producent presetu bazowego; drukarka samodzielna – żaden).
pub(crate) fn printer_packages(
    catalog: &CatalogData,
    lib: &PresetLibrary,
    sources: &[VendorSource],
    ids: &[String],
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for id in ids {
        match bundles::package_of(&catalog.lib, &catalog.sources, id) {
            Some(i) => {
                out.insert(catalog.sources[i].vendor.clone());
            }
            None => out.extend(packages_of(lib, sources, std::slice::from_ref(id))),
        }
    }
    out
}

pub(crate) fn packages_of_printers(state: &AppState, ids: &[String]) -> CmdResult<BTreeSet<String>> {
    let data = catalog_data(state)?;
    let lib = state.library.read().map_err(|e| e.to_string())?;
    let sources = state.vendors.read().map_err(|e| e.to_string())?;
    Ok(printer_packages(&data, &lib, &sources, ids))
}

/// Wybór producentów po zakończeniu kreatora: producenci wybranych drukarek i presetów
/// `in_use` (wybór, który kreator ustawi). `None` – bez zmian: nie wybrano żadnej drukarki
/// producenta (np. tylko drukarki zaimportowane, samodzielne albo oparte na wspólnych presetach
/// bazowych `generic`) – zawężenie do samego `generic` zabrałoby wszystko.
pub(crate) fn setup_selection(
    catalog: &CatalogData,
    lib: &PresetLibrary,
    sources: &[VendorSource],
    printers: &[String],
    in_use: &[String],
) -> Option<BTreeSet<String>> {
    let mut set = printer_packages(catalog, lib, sources, printers);
    set.remove(ALWAYS_ENABLED);
    if set.is_empty() {
        return None;
    }
    set.extend(packages_of(lib, sources, in_use));
    Some(set)
}

/// Kreator zakończony: zapisuje wybór producentów według [`setup_selection`] i wczytuje
/// bibliotekę od nowa. Wywoływane z blokadą `update_lock`.
pub(crate) fn finish_setup_vendors(state: &AppState, printers: &[String], in_use: &[String]) -> CmdResult<bool> {
    let data = catalog_data(state)?;
    let set = {
        let lib = state.library.read().map_err(|e| e.to_string())?;
        let sources = state.vendors.read().map_err(|e| e.to_string())?;
        setup_selection(&data, &lib, &sources, printers, in_use)
    };
    match set {
        Some(set) => store_enabled(state, Some(set)),
        None => Ok(false),
    }
}

/// Preset w podglądzie kreatora.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct PresetBrief {
    pub id: String,
    pub name: String,
    pub origin: Origin,
}

/// Podgląd kreatora dla drukarki: zgodne filamenty i procesy.
#[derive(Serialize, Debug)]
pub struct SetupPreview {
    pub filaments: Vec<PresetBrief>,
    pub processes: Vec<PresetBrief>,
}

fn preview_of(lib: &PresetLibrary, printer: &str) -> SetupPreview {
    let schema = config::Schema::builtin();
    let list = |kind| {
        let mut v: Vec<PresetBrief> = lib
            .compatible_presets(schema, kind, printer)
            .iter()
            .map(|p| PresetBrief { id: p.file.id.clone(), name: p.file.name.clone(), origin: p.file.origin })
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    };
    SetupPreview { filaments: list(PresetType::Filament), processes: list(PresetType::Process) }
}

/// Zgodne filamenty i procesy drukarki wybranej w kreatorze – także drukarki wyłączonego
/// producenta: wtedy z tymczasowej biblioteki z jej producentem, bez zapisywania wyboru
/// (producentów włącza dopiero zakończenie kreatora).
#[tauri::command]
pub async fn setup_preview(state: State<'_, AppState>, printer: String) -> CmdResult<SetupPreview> {
    {
        let lib = state.library.read().map_err(|e| e.to_string())?;
        if lib.get(&printer).is_some() {
            return Ok(preview_of(&lib, &printer));
        }
    }
    let Some(mut set) = state.settings.lock().map_err(|e| e.to_string())?.data.enabled_vendors.clone() else {
        return Err(i18n::tr!("Unknown printer `{id}`", id = printer));
    };
    set.extend(packages_of_printers(&state, std::slice::from_ref(&printer))?);
    let (system, cache, user) = (state.system_dir.clone(), state.vendor_cache.clone(), state.user_dir.clone());
    tokio::task::spawn_blocking(move || {
        let required = crate::preset_manager::my_printers(&user);
        let (lib, ..) = bundles::load_library_selected(&system, Some(&cache), Some(&user), Some(&set), &required);
        if lib.get(&printer).is_none() {
            return Err(i18n::tr!("Unknown printer `{id}`", id = printer));
        }
        Ok(preview_of(&lib, &printer))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn current_packages(state: &AppState, in_use: &[String]) -> CmdResult<VendorPackages> {
    let catalog = catalog_data(state)?;
    let all = state.settings.lock().map_err(|e| e.to_string())?.data.enabled_vendors.is_none();
    let mut ids = in_use.to_vec();
    ids.extend(crate::preset_manager::my_printers(&state.user_dir));
    let lib = state.library.read().map_err(|e| e.to_string())?;
    let sources = state.vendors.read().map_err(|e| e.to_string())?;
    Ok(packages(&lib, &sources, &catalog, &ids, all))
}

/// Zainstalowane pakiety producentów z wyborem, użyciem, liczbą drukarek i rozmiarem.
/// `in_use` – bieżący wybór presetów w oknie głównym.
#[tauri::command]
pub fn vendor_packages(state: State<AppState>, in_use: Vec<String>) -> CmdResult<VendorPackages> {
    current_packages(&state, &in_use)
}

/// Zapisuje wybór producentów (`None` – wszyscy) i wczytuje bibliotekę od nowa. Producenci
/// presetów `in_use` (bieżący wybór w oknie głównym) zostają włączeni; producentów presetów
/// użytkownika i „Moich drukarek” biblioteka wczytuje i tak.
#[tauri::command]
pub async fn set_enabled_vendors(
    state: State<'_, AppState>,
    vendors: Option<Vec<String>>,
    in_use: Vec<String>,
) -> CmdResult<VendorPackages> {
    let _busy = state.update_lock.lock().await;
    let set = match vendors {
        None => None,
        Some(v) => {
            let mut set: BTreeSet<String> = v.into_iter().collect();
            set.extend(packages_in_use(&state, &in_use)?);
            Some(set)
        }
    };
    store_enabled(&state, set)?;
    current_packages(&state, &in_use)
}

/// Włącza producentów drukarek `printers` wybranych w kreatorze albo w „Moich drukarkach”
/// (tylko dopisuje; bez wyboru producentów – wszyscy są już włączeni). `true` – biblioteka
/// została wczytana od nowa.
#[tauri::command]
pub async fn enable_printer_vendors(state: State<'_, AppState>, printers: Vec<String>) -> CmdResult<bool> {
    let _busy = state.update_lock.lock().await;
    let Some(mut set) = state.settings.lock().map_err(|e| e.to_string())?.data.enabled_vendors.clone() else {
        return Ok(false);
    };
    set.extend(packages_of_printers(&state, &printers)?);
    store_enabled(&state, Some(set))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::printer_catalog::catalog_for;
    use std::path::PathBuf;
    use std::time::Instant;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let d = std::env::temp_dir().join(format!("plyline-vsel-{tag}-{}", std::process::id()));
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

    fn set(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn normalize_drops_generic_and_bad_ids() {
        assert_eq!(normalize(None), None);
        assert_eq!(normalize(Some(set(&["generic", "prusa", "../x", ""]))), Some(set(&["prusa"])));
    }

    #[test]
    fn packages_list_all_vendors_with_counts_usage_and_needs() {
        let tmp = Tmp::new("pkgs");
        let root = tmp.0.join("profiles");
        crate::printer_catalog::tests::synthetic_profiles(&root, 3, 2);
        let user = tmp.0.join("user");
        let mut mine = config::PresetFile::new("user.fil", PresetType::Filament, "My PLA");
        mine.inherits = Some("vendor02.filament.f01".into());
        config::write_preset(&user, &mine).unwrap();
        let enabled = set(&["vendor00"]);
        let (lib, sources, diags) =
            bundles::load_library_selected(&root, None, Some(&user), Some(&enabled), &["vendor01.m00.0.4".into()]);
        assert!(diags.iter().all(|d| d.severity != config::Severity::Error), "{diags:?}");
        let catalog = catalog_for(&root, sources.clone(), 0);
        // Katalog obejmuje wszystkich producentów, także wyłączonych – taki sam jak z pełnej biblioteki.
        assert_eq!(catalog.vendors.len(), 3);
        let mut full = PresetLibrary::new();
        let (all_sources, _) = bundles::load_system(&mut full, &root, None);
        assert_eq!(*catalog.vendors, crate::printer_catalog::build(&full, &all_sources));
        let list = packages(&lib, &sources, &catalog, &["vendor00.m01.0.6".into()], false);
        let ids: Vec<&str> = list.vendors.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, ["generic", "vendor00", "vendor01", "vendor02"]);
        let v = |id: &str| list.vendors.iter().find(|v| v.id == id).unwrap();
        assert!(v("generic").always && v("generic").enabled);
        assert_eq!((v("vendor00").printers, v("vendor00").models), (8, 2));
        assert!(v("vendor00").size > 0);
        assert_eq!(v("vendor00").used_by, ["Vendor 00 Model 01 0.6 nozzle"]);
        // vendor01: wyłączony, wczytany dla „Moich drukarek”; vendor02: dla presetu użytkownika.
        assert!(!v("vendor01").enabled && v("vendor01").loaded);
        assert_eq!(v("vendor01").needed_by, ["Vendor 01 Model 00 0.4 nozzle"]);
        assert_eq!(v("vendor02").needed_by, ["My PLA"]);
        assert_eq!(v("vendor02").used_by, ["My PLA"]);
    }

    #[test]
    fn setup_never_narrows_to_nothing_and_keeps_selection_vendors() {
        let tmp = Tmp::new("setup");
        let root = tmp.0.join("profiles");
        crate::printer_catalog::tests::synthetic_profiles(&root, 3, 2);
        let user = tmp.0.join("user");
        // Drukarka zaimportowana, samodzielna (bez presetu systemowego w łańcuchu).
        let mut imported = config::PresetFile::new("user.printer.orca", PresetType::Printer, "Imported");
        imported.inherits = Some("fdm.printer.common".into());
        config::write_preset(&user, &imported).unwrap();
        let (lib, sources, _) = bundles::load_library_selected(&root, None, Some(&user), None, &[]);
        let catalog = catalog_for(&root, sources.clone(), 0);
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // Tylko drukarka zaimportowana – bez zmian (nie zawężamy do samego generic).
        assert_eq!(setup_selection(&catalog, &lib, &sources, &s(&["user.printer.orca"]), &[]), None);
        assert_eq!(setup_selection(&catalog, &lib, &sources, &[], &s(&["vendor01.m00.0.4"])), None);
        // Producent drukarki i producenci wyboru, który kreator ustawi.
        assert_eq!(
            setup_selection(
                &catalog,
                &lib,
                &sources,
                &s(&["vendor00.m00.0.4", "user.printer.orca"]),
                &s(&["vendor00.m00.0.4", "vendor02.filament.f01", "generic.process.0.20.0.4"])
            ),
            Some(set(&["generic", "vendor00", "vendor02"]))
        );
        // Wybór presetu spoza wczytanej biblioteki – po pliku w pakiecie.
        let enabled = set(&["vendor00"]);
        let (small, sources, _) = bundles::load_library_selected(&root, None, Some(&user), Some(&enabled), &[]);
        assert_eq!(packages_of(&small, &sources, &s(&["vendor01.filament.f00"])), set(&["vendor01"]));
        assert_eq!(normalize(Some(set(&["generic", "vendor00"]))), Some(set(&["vendor00"])));
    }

    /// Czas startu: biblioteka z wszystkimi producentami i z kilkoma (wbudowane `profiles/`)
    /// oraz katalog drukarek z samych plików drukarek. Pomiar – w trybie release:
    /// `cargo test -p plyline --release vendor_selection_timing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn vendor_selection_timing() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
        let empty = std::env::temp_dir().join(format!("plyline-vsel-empty-{}", std::process::id()));
        std::fs::create_dir_all(&empty).unwrap();
        let measure = |label: &str, enabled: Option<&BTreeSet<String>>| {
            let mut best = u128::MAX;
            let mut n = 0;
            for _ in 0..3 {
                let t = Instant::now();
                let (lib, ..) = bundles::load_library_selected(&root, None, Some(&empty), enabled, &[]);
                best = best.min(t.elapsed().as_millis());
                n = lib.len();
            }
            eprintln!("{label}: {n} presets, best of 3: {best} ms");
        };
        measure("all vendors", None);
        measure("prusa + bambu + creality", Some(&set(&["prusa", "bambu", "creality"])));
        measure("prusa", Some(&set(&["prusa"])));
        let sources = bundles::system_sources(&root, None);
        let t = Instant::now();
        let catalog = catalog_for(&root, sources.clone(), 0);
        eprintln!(
            "printer catalog from printer files only: {} vendors, {} presets, {} ms",
            catalog.vendors.len(),
            catalog.lib.len(),
            t.elapsed().as_millis()
        );
        let t = Instant::now();
        let sizes: u64 = sources.iter().map(|s| dir_size(&s.dir)).sum();
        eprintln!("package sizes ({} MB): {} ms", sizes / 1_000_000, t.elapsed().as_millis());
        let _ = std::fs::remove_dir_all(&empty);
    }
}
