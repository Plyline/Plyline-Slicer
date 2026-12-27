// SPDX-License-Identifier: AGPL-3.0-or-later
//! Backend aplikacji desktopowej: presety (`config`), model (`mesh`), cięcie (`slicer`) i G-code (`gcode`).

mod analytics;
mod app_settings;
mod farm;
mod orca_import;
mod output;
mod plates;
mod post_process;
mod preset_git;
mod preset_manager;
mod printer_catalog;
mod printers;
mod project;
mod snapshots;
mod updater;
mod vendor_download;
mod vendor_selection;
mod vendor_updates;

use config::{
    Diagnostic, Origin, PresetLibrary, PresetType, ResolvedConfig, Schema, Selection, SettingDef, UserLayer, resolve,
    write_preset,
};
use indexmap::IndexMap;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Mutex, RwLock};
use tauri::{Manager, State};

#[derive(Default)]
struct ObjectStore {
    meshes: std::collections::HashMap<u32, mesh::TriangleMesh>,
    next_id: u32,
}

pub(crate) struct AppState {
    analytics: analytics::Analytics,
    diagnostics: std::sync::Arc<analytics::Diagnostics>,
    library: RwLock<PresetLibrary>,
    user_dir: PathBuf,
    /// Wbudowane presety systemowe (`profiles/`; mały instalator – sam `profiles/generic`).
    pub(crate) system_dir: PathBuf,
    /// Pamięć pakietów producentów zainstalowanych z aktualizacji.
    pub(crate) vendor_cache: PathBuf,
    /// Migawki konfiguracji.
    pub(crate) snapshots_dir: PathBuf,
    /// Wszystkie zainstalowane pakiety producentów przy ostatnim wczytaniu biblioteki (także
    /// wyłączone – [`config::bundles::VendorSource::loaded`] mówi, które wczytano).
    pub(crate) vendors: RwLock<Vec<config::bundles::VendorSource>>,
    /// Folder dodatkowych języków (dane aplikacji).
    lang_dir: PathBuf,
    load_diagnostics: RwLock<Vec<Diagnostic>>,
    objects: Mutex<ObjectStore>,
    /// Wyniki cięcia płyt projektu (G-code, skrypty, metadane paczek) – eksport, wysyłka
    /// i kolejka biorą wynik płyty wskazanej przez interfejs.
    pub(crate) plate_gcode: plates::PlateGcode,
    /// Wersja biblioteki presetów: rośnie przy każdej zmianie, unieważnia wyniki płyt.
    pub(crate) library_rev: std::sync::atomic::AtomicU64,
    pub(crate) settings: Mutex<app_settings::SettingsStore>,
    pub(crate) printers: printers::Store,
    uploads: tokio::sync::RwLock<()>,
    pub(crate) farm: farm::Store,
    /// Szereguje instalację aktualizacji presetów, migawki, przywracanie i automatyczne sprawdzanie.
    pub(crate) update_lock: tokio::sync::Mutex<()>,
    /// Katalog drukarek systemowych wszystkich producentów dla kreatora (liczony raz na wersję
    /// biblioteki systemowej).
    pub(crate) printer_catalog: printer_catalog::CatalogCache,
    /// Wersja biblioteki systemowej: rośnie tylko przy jej ponownym wczytaniu (aktualizacje,
    /// migawki) – klucz katalogu drukarek.
    pub(crate) system_rev: std::sync::atomic::AtomicU64,
    /// Ostatnio pobrany indeks wydania presetów z katalogiem drukarek (pakiety do pobrania).
    pub(crate) online: vendor_download::OnlineCache,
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
    /// Wersja biblioteki (część klucza wyników cięcia płyt w interfejsie).
    rev: u64,
}

#[derive(Serialize)]
struct Compatible {
    filaments: Vec<String>,
    processes: Vec<String>,
}

pub(crate) type CmdResult<T> = Result<T, String>;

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
        diagnostics: state.load_diagnostics.read().map_err(|e| e.to_string())?.clone(),
        user_dir: state.user_dir.display().to_string(),
        rev: plates::library_rev(&state),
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
    slot_changes: SlotChanges,
) -> CmdResult<ResolvedConfig> {
    let lib = state.library.read().map_err(|e| e.to_string())?;
    resolve(&lib, Schema::builtin(), &selection(printer, filaments, process, changes, &slot_changes))
        .map_err(|e| e.to_string())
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
    let parent_kind = lib.get(&parent).ok_or_else(|| i18n::tr!("no preset `{id}`", id = parent))?.file.kind;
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
    state.library_changed();
    Ok(id)
}

/// Zmiany ustawień filamentów 2., 3.… (indeks 0 = filament 2); zmiany filamentu 1 są w zmianach płyty.
type SlotChanges = Option<Vec<IndexMap<String, serde_json::Value>>>;

fn selection(
    printer: String,
    filaments: Vec<String>,
    process: Option<String>,
    changes: IndexMap<String, serde_json::Value>,
    slots: &SlotChanges,
) -> Selection {
    let multi = filaments.len() > 1;
    let mut sel = Selection { printer, filaments, process, user_layers: Vec::new() };
    // Przy kilku filamentach zmiany ustawień filamentu dotyczą tylko pierwszego.
    let schema = Schema::builtin();
    let (first, plate): (IndexMap<_, _>, IndexMap<_, _>) = changes
        .into_iter()
        .partition(|(k, _)| multi && schema.get(k).is_some_and(|d| d.per_extruder && d.owner == PresetType::Filament));
    if !plate.is_empty() {
        sel.user_layers.push(UserLayer { label: i18n::tr!("unsaved changes"), values: plate, extruder: None });
    }
    if !first.is_empty() {
        sel.user_layers.push(UserLayer {
            label: i18n::tr!("filament {n} changes", n = 1),
            values: first,
            extruder: Some(0),
        });
    }
    for (i, ch) in slots.iter().flatten().enumerate() {
        if !ch.is_empty() && i + 1 < sel.filaments.len() {
            sel.user_layers.push(UserLayer {
                label: i18n::tr!("filament {n} changes", n = i + 2),
                values: ch.clone(),
                extruder: Some(i + 1),
            });
        }
    }
    sel
}

#[derive(Serialize)]
struct LoadedObject {
    id: u32,
    name: String,
    /// Trójkąty jako płaska lista x,y,z; obiekt wyśrodkowany w XY wokół 0, dół na z = 0.
    positions: Vec<f32>,
    size: [f64; 3],
    triangles: usize,
    volume_cm3: f64,
    warnings: Vec<String>,
    /// Położenie i ustawienia zapisane w projekcie (tylko przy otwieraniu projektu tej aplikacji).
    state: Option<project::ObjectState>,
    /// Malowanie szwu i podpór z pliku 3MF (także z PrusaSlicera / Orca).
    #[serde(skip_serializing_if = "Option::is_none")]
    paint: Option<project::PaintSets>,
    /// Profil wysokości warstw z pliku 3MF PrusaSlicera / Orca (projekt tej aplikacji ma go w `state`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    layer_profile: Vec<f64>,
}

#[derive(Serialize)]
struct LoadedModel {
    objects: Vec<LoadedObject>,
    /// Ustawienia projektu – gdy plik to projekt zapisany tą aplikacją.
    project: Option<project::ProjectSettings>,
    /// Płyty obcego projektu (Orca / Bambu Studio); położenie obiektów na nich jest w `state`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    plates: Vec<project::ProjectPlate>,
    /// Akcje z suwaka warstw obcego 3MF (PrusaSlicer / Orca), indeks = płyta pliku.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    layer_actions: Vec<Vec<slicer::LayerAction>>,
}

/// Wczytuje plik: siatki z nazwami, położenia i ustawienia, jeśli to nasz projekt 3MF.
/// Wczytany obiekt: nazwa, siatka, stan z projektu, malowanie, profil wysokości warstw.
type LoadedMesh = (String, mesh::TriangleMesh, Option<project::ObjectState>, mesh::paint::FacetPaint, Vec<f64>);
/// Obiekty, ustawienia projektu, ostrzeżenia dotyczące całego pliku (np. konwersji STEP)
/// płyty obcego projektu 3MF i akcje z suwaka warstw obcego 3MF (indeks = płyta pliku).
type Loaded = (
    Vec<LoadedMesh>,
    Option<project::ProjectSettings>,
    Vec<String>,
    Vec<project::ProjectPlate>,
    Vec<Vec<slicer::LayerAction>>,
);

fn read_model_file(p: &std::path::Path) -> Result<Loaded, String> {
    let is_3mf = p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("3mf"));
    if !is_3mf {
        let (objects, warnings) = mesh::load_with_warnings(p)?;
        return Ok((
            objects.into_iter().map(|(n, m)| (n, m, None, Default::default(), Vec::new())).collect(),
            None,
            warnings,
            Vec::new(),
            Vec::new(),
        ));
    }
    let bytes = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let archive = mesh::threemf::read(&bytes)?;
    if let Some((settings, objs)) = project::read_project(&archive)? {
        let meshes = archive
            .items
            .into_iter()
            .zip(objs)
            .map(|(it, o)| (o.name, it.mesh, Some(o.state), it.paint, Vec::new()))
            .collect();
        return Ok((meshes, Some(settings), Vec::new(), Vec::new(), Vec::new()));
    }
    // Obcy 3MF: transformacje elementów nałożone na siatki (położenie układa GUI, a w projekcie
    // Orca / Bambu Studio z płytami – płyta i miejsce na niej w `state`); kolejność trójkątów
    // zostaje, więc malowanie z PrusaSlicera / Orca pasuje do siatki.
    let states = project::plated_states(&archive);
    let (actions, action_warnings) = project::layer_actions_3mf(&archive);
    let plates = archive
        .plates
        .iter()
        .map(|p| project::ProjectPlate { name: p.name.clone(), locked: p.locked, origin: [0.0; 2] })
        .collect();
    Ok((
        archive
            .items
            .into_iter()
            .zip(states)
            .map(|(it, st)| {
                let m = it.placed_mesh();
                (it.name, m, st, it.paint, it.layer_profile)
            })
            .collect(),
        None,
        action_warnings,
        plates,
        actions,
    ))
}

/// Kładzie siatkę na stole, zapamiętuje ją pod nowym id i zwraca opis dla GUI.
fn register_mesh(
    objects: &mut ObjectStore,
    name: String,
    mut m: mesh::TriangleMesh,
    obj_state: Option<project::ObjectState>,
    paint: &mesh::paint::FacetPaint,
    layer_profile: Vec<f64>,
) -> Option<LoadedObject> {
    if m.is_empty() {
        return None;
    }
    m.place_on_bed((0.0, 0.0));
    let bb = m.bounding_box()?;
    // Profil z naszego projektu też bywa zmieniony ręcznie albo przez inny program.
    let obj_state = obj_state.map(|mut st| {
        st.layer_profile = slicer::layer_profile::sanitize(&st.layer_profile);
        st
    });
    let stats = m.stats();
    let mut warnings = Vec::new();
    if !stats.is_watertight() {
        warnings.push(i18n::tr!(
            "{name}: mesh is not watertight (open edges: {open}, non-manifold: {nonmanifold}, flipped: {flipped})",
            name = name,
            open = stats.open_edges,
            nonmanifold = stats.non_manifold_edges,
            flipped = stats.flipped_edges
        ));
    }
    let positions = m
        .triangles
        .iter()
        .flat_map(|t| {
            t.iter().flat_map(|&i| {
                let v = m.vertices[i as usize];
                [v.x as f32, v.y as f32, v.z as f32]
            })
        })
        .collect();
    let id = objects.next_id;
    objects.next_id += 1;
    let o = LoadedObject {
        id,
        name,
        positions,
        size: [bb.max.x - bb.min.x, bb.max.y - bb.min.y, bb.max.z - bb.min.z],
        triangles: m.triangles.len(),
        volume_cm3: m.volume().abs() / 1000.0,
        warnings,
        state: obj_state,
        paint: (!paint.is_empty()).then(|| project::PaintSets::from_facets(paint)),
        layer_profile: slicer::layer_profile::sanitize(&layer_profile),
    };
    objects.meshes.insert(id, m);
    Some(o)
}

#[derive(Serialize)]
struct CalibModel {
    kind: slicer::calib::CalibKind,
    objects: Vec<LoadedObject>,
    /// Kalibrowane ustawienie.
    key: String,
    steps: Vec<slicer::calib::CalibStep>,
    instructions: String,
}

/// Model kalibracji (wieża temperatur, przepływ, PA, retrakcja) jako obiekty płyty
/// z ustawieniami i zakresami wysokości.
#[tauri::command]
fn create_calibration(state: State<AppState>, request: slicer::calib::CalibRequest) -> CmdResult<CalibModel> {
    let c = slicer::calib::generate(&request)?;
    let mut objects = state.objects.lock().map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for o in c.objects {
        let st = project::ObjectState {
            plyline_one: c.kind == slicer::calib::CalibKind::PlylineOne,
            placement: project::ObjectPlacement { x: 0.0, y: 0.0, rot: [0.0; 3], scale: [1.0; 3] },
            changes: o.changes.into_iter().collect(),
            ranges: o
                .ranges
                .into_iter()
                .map(|r| project::RangeSettings {
                    from_z: r.from_z,
                    to_z: r.to_z,
                    changes: r.changes.into_iter().collect(),
                })
                .collect(),
            layer_profile: Vec::new(),
            plate: 0,
        };
        out.extend(register_mesh(&mut objects, o.name, o.mesh, Some(st), &o.paint, Vec::new()));
    }
    Ok(CalibModel {
        kind: c.kind,
        objects: out,
        key: c.kind.key().to_string(),
        steps: c.steps,
        instructions: c.instructions,
    })
}

/// Wczytuje plik STL, OBJ, 3MF albo STEP (3MF i STEP mogą dać kilka obiektów).
#[tauri::command]
async fn load_model(state: State<'_, AppState>, path: String) -> CmdResult<LoadedModel> {
    state.diagnostics.stage("import");
    let p = PathBuf::from(&path);
    let (loaded, project, file_warnings, plates, layer_actions) =
        tauri::async_runtime::spawn_blocking(move || read_model_file(&p))
            .await
            .map_err(|e| e.to_string())?
            .inspect_err(|_| state.diagnostics.error("import"))?;
    let mut objects = state.objects.lock().map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (name, m, obj_state, paint, profile) in loaded {
        if let Some(o) = register_mesh(&mut objects, name, m, obj_state, &paint, profile) {
            out.push(o);
        }
    }
    if out.is_empty() {
        state.diagnostics.error("empty");
        return Err(i18n::tr!("the file contains no triangles"));
    }
    // Ostrzeżenia całego pliku pokazujemy raz, przy pierwszym obiekcie.
    out[0].warnings.splice(0..0, file_warnings);
    state.diagnostics.stage("ready");
    Ok(LoadedModel { objects: out, project, plates, layer_actions })
}

/// Kopia obiektu (np. „Kopiuj” w GUI) – ta sama siatka pod nowym id.
#[tauri::command]
fn duplicate_object(state: State<AppState>, id: u32) -> CmdResult<u32> {
    let mut objects = state.objects.lock().map_err(|e| e.to_string())?;
    let m = objects.meshes.get(&id).cloned().ok_or_else(|| i18n::tr!("no such object"))?;
    let new_id = objects.next_id;
    objects.next_id += 1;
    objects.meshes.insert(new_id, m);
    Ok(new_id)
}

#[tauri::command]
fn remove_objects(state: State<AppState>, ids: Vec<u32>) -> CmdResult<()> {
    let mut objects = state.objects.lock().map_err(|e| e.to_string())?;
    for id in ids {
        objects.meshes.remove(&id);
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct PlacedObject {
    id: u32,
    #[serde(default)]
    plyline_one: bool,
    /// Nazwa do etykiet obiektów w G-code (anulowanie, KAMP).
    #[serde(default)]
    name: String,
    /// Macierz 4×4 kolumnami (jak `Matrix4.elements` w Three.js).
    matrix: [f64; 16],
    /// Ustawienia obiektu (nadpisują ustawienia płyty).
    #[serde(default)]
    changes: IndexMap<String, serde_json::Value>,
    /// Zakresy wysokości z innymi ustawieniami.
    #[serde(default)]
    ranges: Vec<project::RangeSettings>,
    /// Malowanie szwu i podpór (numery trójkątów siatki).
    #[serde(default)]
    paint: project::PaintSets,
    /// Ręczny profil wysokości warstw `[z0, h0, …]` (z od dołu obiektu).
    #[serde(default)]
    layer_profile: Vec<f64>,
}

#[derive(Serialize)]
struct PreviewPath {
    role: slicer::Role,
    /// Szerokość linii [mm].
    width: f32,
    /// Prędkość ekstruzji [mm/s] po spowolnieniach.
    speed: f32,
    /// x,y kolejnych punktów [mm]; dla zamkniętych pierwszy punkt powtórzony na końcu.
    points: Vec<f32>,
    /// x,y punktów pośrednich przejazdu do tej ścieżki [mm] (objazd wewnątrz modelu).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    via: Vec<f32>,
    /// Filament (od 0).
    extruder: usize,
    /// Zadana temperatura dyszy [°C] podczas drukowania ścieżki.
    temp: u16,
    /// Prędkość typu linii z ustawień [mm/s] (przed ograniczeniami).
    nominal: f32,
    /// Prędkość każdego odcinka [mm/s] po wygładzaniu przepływu (pusta = `speed` na całej ścieżce).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    seg_speeds: Vec<f32>,
    /// Co ograniczyło prędkość: 0 nic, 1 pierwsza warstwa, 2 czas warstwy (chłodzenie),
    /// 3 przepływ objętościowy, 4 nawis (`gcode::SlowReason`).
    reason: u8,
    /// Płukanie przy zmianie filamentu w wypełnienie / podpory / obiekt ofiarny.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    purge: bool,
}

#[derive(Serialize)]
struct PreviewLayer {
    z: f64,
    height: f64,
    time_s: f64,
    /// Mnożnik prędkości przez minimalny czas warstwy (1 = bez spowolnienia).
    slow_factor: f64,
    /// Czas warstwy bez spowolnienia chłodzeniem [s].
    time_unslowed_s: f64,
    /// Najmocniejszy wentylator warstwy [%] (z wentylatorem nawisów na mostach).
    fan: f64,
    /// Najmocniejszy dodatkowy (boczny) wentylator warstwy [%]; brak, gdy drukarka go nie ma.
    #[serde(skip_serializing_if = "Option::is_none")]
    aux_fan: Option<f64>,
    paths: Vec<PreviewPath>,
    /// Miejsca retrakcji x,y… [mm].
    retracts: Vec<f32>,
    /// Druk po obiekcie: nazwa obiektu, którego jest warstwa.
    #[serde(skip_serializing_if = "Option::is_none")]
    object: Option<String>,
}

#[derive(Serialize)]
struct SliceSummary {
    stats: gcode::PrintStats,
    warnings: Vec<String>,
    layers: Vec<PreviewLayer>,
    /// Nazwa pliku G-code z szablonu `filename_format` (None = szablon domyślny – nazwę
    /// składa interfejs z nazw obiektów płyty).
    file_name: Option<String>,
}

fn placed_mesh(m: &mesh::TriangleMesh, e: &[f64; 16]) -> mesh::TriangleMesh {
    let mut out = m.clone();
    for v in &mut out.vertices {
        let (x, y, z) = (v.x, v.y, v.z);
        v.x = e[0] * x + e[4] * y + e[8] * z + e[12];
        v.y = e[1] * x + e[5] * y + e[9] * z + e[13];
        v.z = e[2] * x + e[6] * y + e[10] * z + e[14];
    }
    // Odbicie lustrzane (ujemny wyznacznik) odwraca orientację trójkątów.
    let det =
        e[0] * (e[5] * e[10] - e[9] * e[6]) - e[4] * (e[1] * e[10] - e[9] * e[2]) + e[8] * (e[1] * e[6] - e[5] * e[2]);
    if det < 0.0 {
        for t in &mut out.triangles {
            t.swap(1, 2);
        }
    }
    // Każdy obiekt stoi na stole.
    if let Some(bb) = out.bounding_box() {
        out.translate(core_geom::Vec3::new(0.0, 0.0, -bb.min.z));
    }
    out
}

/// Modyfikujemy tylko kopię do cięcia. PA z zakresów i kompensacje z profilu pozostają aktywne.
fn prepare_calibration(
    objects: &mut [PlacedObject],
    changes: &mut IndexMap<String, serde_json::Value>,
) -> CmdResult<()> {
    if !objects.iter().any(|o| o.plyline_one) {
        return Ok(());
    }
    let [one] = objects else {
        return Err(i18n::tr!("Print Plyline One on a separate plate. Pressure advance affects the entire layer."));
    };
    // Starszy projekt może mieć niepełny zestaw ustawień lub sprzeczne modyfikatory.
    let fixed = slicer::calib::plyline_one_settings();
    one.changes.retain(|key, _| !fixed.contains_key(key));
    for r in &mut one.ranges {
        r.changes.retain(|key, _| !fixed.contains_key(key));
    }
    changes.extend(fixed);
    one.layer_profile.clear();
    // Zachowaj szwy z modelu 3MF na przedniej stronie belki, z dala od szczęk suwmiarki.
    one.paint = project::PaintSets {
        seam: std::mem::take(&mut one.paint.seam),
        seam_split: std::mem::take(&mut one.paint.seam_split),
        ..Default::default()
    };
    Ok(())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // argumenty komendy Tauri
async fn slice_model(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    plate: u32,
    key: String,
    printer: String,
    filaments: Vec<String>,
    process: Option<String>,
    changes: IndexMap<String, serde_json::Value>,
    objects: Vec<PlacedObject>,
    slot_changes: SlotChanges,
    // Akcje z suwaka warstw płyty (pauza, zmiana koloru, filamentu, własny G-code).
    actions: Option<Vec<slicer::LayerAction>>,
) -> CmdResult<SliceSummary> {
    state.diagnostics.stage("prepare");
    let actions = actions.unwrap_or_default();
    let mut changes = changes;
    let mut objects = objects;
    prepare_calibration(&mut objects, &mut changes)?;
    // Konfiguracje obiektów i zakresów: ustawienia płyty + obiektu (+ zakresu).
    struct ObjCfg {
        /// Wspólna dla obiektów bez własnych ustawień obróconych o ten sam kąt (wyrównanie
        /// kierunków do modelu) – takie obiekty slicer tnie razem.
        config: Option<std::sync::Arc<ResolvedConfig>>,
        ranges: Vec<(f64, f64, ResolvedConfig)>,
    }
    let (cfg, mut job, obj_cfgs, rev, mut event) = {
        let lib = state.library.read().map_err(|e| e.to_string())?;
        // Wersja biblioteki, z której powstanie wynik (odczytana pod blokadą biblioteki).
        let rev = plates::library_rev(&state);
        let resolve_with = |extra: &[&IndexMap<String, serde_json::Value>]| -> CmdResult<ResolvedConfig> {
            let mut ch = changes.clone();
            for e in extra {
                ch.extend(e.iter().map(|(k, v)| (k.clone(), v.clone())));
            }
            let c = resolve(
                &lib,
                Schema::builtin(),
                &selection(printer.clone(), filaments.clone(), process.clone(), ch, &slot_changes),
            )
            .map_err(|e| e.to_string())?;
            if c.has_errors() {
                let msgs: Vec<String> = c.diagnostics.iter().map(|d| d.to_string()).collect();
                return Err(i18n::tr!("object settings contain errors: {errors}", errors = msgs.join("; ")));
            }
            Ok(c)
        };
        // Konfiguracja płyty (błędy zgłaszane niżej, jak wcześniej).
        let cfg = resolve(
            &lib,
            Schema::builtin(),
            &selection(printer.clone(), filaments.clone(), process.clone(), changes.clone(), &slot_changes),
        )
        .map_err(|e| e.to_string())?;
        // Kierunki wypełnienia obrócone razem z modelem (`align_infill_direction_to_model`):
        // ustawienia obiektu (zakresu) z kątami przesuniętymi o obrót modelu wokół osi Z.
        let aligned = |c: ResolvedConfig, extra: &[&IndexMap<String, serde_json::Value>], rot: f64| {
            let turn: IndexMap<String, serde_json::Value> =
                slicer::params::model_aligned_directions(&c, rot).into_iter().collect();
            if turn.is_empty() {
                return Ok(c);
            }
            let mut all = extra.to_vec();
            all.push(&turn);
            resolve_with(&all)
        };
        // Obiekty bez własnych ustawień obrócone o ten sam kąt dzielą jedną konfigurację.
        let mut by_rotation: Vec<(f64, std::sync::Arc<ResolvedConfig>)> = Vec::new();
        let mut obj_cfgs = Vec::new();
        for o in &objects {
            let rot = slicer::params::model_z_rotation(&o.matrix);
            let config = if !o.changes.is_empty() {
                Some(std::sync::Arc::new(aligned(resolve_with(&[&o.changes])?, &[&o.changes], rot)?))
            } else if cfg.has_errors() || slicer::params::model_aligned_directions(&cfg, rot).is_empty() {
                // Bez wyrównania (albo bez obrotu): obiekt w zwykłej grupie płyty, jak dotąd.
                None
            } else if let Some((_, c)) = by_rotation.iter().find(|(r, _)| *r == rot) {
                Some(c.clone())
            } else {
                let c = std::sync::Arc::new(aligned(cfg.clone(), &[], rot)?);
                by_rotation.push((rot, c.clone()));
                Some(c)
            };
            let mut ranges = Vec::new();
            for r in &o.ranges {
                if r.to_z > r.from_z {
                    let extra = [&o.changes, &r.changes];
                    ranges.push((r.from_z, r.to_z, aligned(resolve_with(&extra)?, &extra, rot)?));
                }
            }
            obj_cfgs.push(ObjCfg { config, ranges });
        }
        let name = |id: Option<&String>| id.and_then(|i| lib.get(i)).map(|p| p.file.name.clone()).unwrap_or_default();
        let job = gcode::JobInfo {
            printer: name(Some(&printer)),
            filament: filaments.iter().map(|f| name(Some(f))).collect::<Vec<_>>().join(";"),
            process: name(process.as_ref()),
            layer_actions: actions.clone(),
            ..Default::default()
        };
        let event = (state.analytics.enabled() || state.diagnostics.queue.enabled())
            .then(|| analytics::Action::slice(&lib, &printer, &cfg, objects.iter().any(|o| o.plyline_one)));
        (cfg, job, obj_cfgs, rev, event)
    };
    if cfg.has_errors() {
        state.diagnostics.error("settings");
        let msgs: Vec<String> = cfg.diagnostics.iter().map(|d| d.to_string()).collect();
        return Err(i18n::tr!("configuration contains errors: {errors}", errors = msgs.join("; ")));
    }
    if objects.is_empty() {
        return Err(i18n::tr!("the plate is empty – add a model"));
    }
    // Obiekty we współrzędnych drukarki; scalona siatka do miniatur.
    let mut merged = mesh::TriangleMesh::default();
    let mut placed_all = Vec::new();
    let mut paints: Vec<Option<mesh::paint::FacetPaint>> = Vec::new();
    let profiles: Vec<Vec<f64>> = objects.iter().map(|o| o.layer_profile.clone()).collect();
    {
        let store = state.objects.lock().map_err(|e| e.to_string())?;
        for o in &objects {
            let m = store.meshes.get(&o.id).ok_or_else(|| i18n::tr!("no object {id}", id = o.id))?;
            let placed = placed_mesh(m, &o.matrix);
            paints.push((!o.paint.is_empty()).then(|| o.paint.to_facets(placed.triangles.len())));
            let label = if o.name.is_empty() { format!("object_{}", o.id) } else { o.name.clone() };
            job.objects.push(gcode::objects::ObjectInfo::from_mesh(&label, &placed));
            let base = merged.vertices.len() as u32;
            merged.vertices.extend(placed.vertices.iter().copied());
            merged.triangles.extend(placed.triangles.iter().map(|t| t.map(|i| i + base)));
            placed_all.push(placed);
        }
    }

    let diagnostics = state.diagnostics.clone();
    diagnostics.update("slice", event.as_ref(), merged.triangles.len());
    let post = gcode::post_process::PostProcess::from_config(&cfg);
    let input_name = objects.first().map(|o| o.name.clone()).unwrap_or_default();
    let num_objects = objects.len();
    let merged = std::sync::Arc::new(merged);
    job.mesh = Some(merged.clone());
    let progress = SliceProgress::new(app, plate, key.clone());
    let started = std::time::Instant::now();
    let (summary, text, meta) =
        tauri::async_runtime::spawn_blocking(move || -> CmdResult<(SliceSummary, String, _)> {
            let objs: Vec<slicer::SliceObject> = placed_all
                .iter()
                .zip(&obj_cfgs)
                .zip(&paints)
                .zip(&profiles)
                .map(|(((m, c), paint), profile)| slicer::SliceObject {
                    mesh: m,
                    paint: paint.as_ref(),
                    layer_profile: (!profile.is_empty()).then_some(profile.as_slice()),
                    config: c.config.as_deref(),
                    ranges: c
                        .ranges
                        .iter()
                        .map(|(a, b, rc)| slicer::HeightRange { from_z: *a, to_z: *b, config: rc })
                        .collect(),
                })
                .collect();
            let names: Vec<&str> = job.objects.iter().map(|o| o.name.as_str()).collect();
            let result = slicer::slice_plate_named(&objs, &names, &cfg, &actions, &|stage, f| progress.stage(stage, f))
                .inspect_err(|e| {
                    diagnostics.error(match e {
                        slicer::SliceError::EmptyMesh => "empty",
                        slicer::SliceError::OutsideBed(_) => "outside",
                        slicer::SliceError::BadParams(_) => "settings",
                        slicer::SliceError::Sequential(_) => "collision",
                    })
                })
                .map_err(|e| e.to_string())?;
            // Wydruk, którego drukarka nie może bezpiecznie wykonać (strefy / głowice IDEX) – błąd.
            diagnostics.stage("validate");
            gcode::validate(&result, &cfg, &job).inspect_err(|_| diagnostics.error("validation"))?;
            diagnostics.stage("gcode");
            let out = gcode::generate_with_progress(&result, &cfg, &job, &|f| progress.report("gcode", 0.86, 0.98, f))
                .checked()
                .inspect_err(|_| diagnostics.error("generation"))?;
            diagnostics.stage("preview");
            let meta = gcode::package::PlateMeta::new(&cfg, &out, &job);
            let (file_name, name_errors) = custom_file_name(&cfg, &result, &out.stats, &input_name, plate, num_objects);
            let layers = result
                .layers
                .iter()
                .zip(&out.stats.layer_times)
                .zip(&out.path_speeds)
                .zip(&out.path_temps)
                .zip(&out.retractions)
                .zip(out.path_nominal.iter().zip(&out.path_reasons))
                .zip(&out.layer_slowdown)
                .enumerate()
                .map(|(li, ((((((l, &time_s), speeds), temps), retracts), (nominal, reasons)), slow))| PreviewLayer {
                    z: l.z,
                    height: l.height,
                    time_s,
                    slow_factor: slow.factor,
                    time_unslowed_s: slow.time_unslowed_s,
                    fan: slow.fan,
                    aux_fan: slow.aux_fan,
                    retracts: retracts.iter().flatten().copied().collect(),
                    object: l.object.and_then(|i| job.objects.get(i)).map(|o| o.name.clone()),
                    paths: l
                        .paths
                        .iter()
                        .zip(speeds)
                        .zip(temps)
                        .zip(nominal.iter().zip(reasons))
                        .enumerate()
                        .map(|(pi, (((p, &speed), &temp), (&nominal, &reason)))| {
                            let mut pts: Vec<f32> = p
                                .points
                                .iter()
                                .flat_map(|q| [core_geom::unscaled(q.x) as f32, core_geom::unscaled(q.y) as f32])
                                .collect();
                            if p.closed && p.points.len() > 1 {
                                pts.extend_from_within(..2);
                            }
                            let via = p
                                .travel_via
                                .iter()
                                .flat_map(|q| [core_geom::unscaled(q.x) as f32, core_geom::unscaled(q.y) as f32])
                                .collect();
                            PreviewPath {
                                role: p.role,
                                width: p.width as f32,
                                speed: speed as f32,
                                points: pts,
                                via,
                                extruder: p.extruder,
                                temp,
                                nominal: nominal as f32,
                                seg_speeds: out
                                    .path_seg_speeds
                                    .get(li)
                                    .and_then(|l| l.get(pi))
                                    .cloned()
                                    .unwrap_or_default(),
                                reason: reason as u8,
                                purge: p.purge,
                            }
                        })
                        .collect(),
                })
                .collect();
            progress.report("preview", 0.98, 1.0, 1.0);
            let mut warnings = result.warnings;
            warnings.extend(out.warnings);
            warnings.extend(
                name_errors.into_iter().map(|e| i18n::tr!("file name template (filename_format): {error}", error = e)),
            );
            Ok((SliceSummary { stats: out.stats, warnings, layers, file_name }, out.text, meta))
        })
        .await
        .map_err(|e| e.to_string())?
        .inspect_err(|_| {
            if event.is_some() {
                state.analytics.record(analytics::Action::Failed);
            }
        })?;
    // Wynik od razu pod numerem płyty: przełączenie płyty w trakcie cięcia nie podmienia
    // G-code innej płyty (interfejs może wyniku nie pokazać, ale zostaje przy swojej płycie).
    plates::store(&state, plate, plates::PlateResult { key, rev, gcode: text, post, meta: Some(meta) })?;
    if let Some(analytics::Action::Slice { ms, grams, .. }) = &mut event {
        *ms = started.elapsed().as_millis().min(u32::MAX as u128) as u32;
        *grams = summary.stats.filament_g.round() as u32;
    }
    if let Some(action) = event {
        state.analytics.record(action);
    }
    state.diagnostics.stage("ready");
    Ok(summary)
}

/// Wynik kontroli druku po obiekcie (widok płyty).
#[derive(Serialize)]
struct SequentialCheck {
    /// Nazwy obiektów w kolejności druku.
    order: Vec<String>,
    /// Kolizje – płyta nie da się pociąć.
    errors: Vec<String>,
    warnings: Vec<String>,
}

/// Kontrola kolizji przy druku po obiekcie (`print_sequence = by_object`) dla widoku płyty –
/// te same reguły co przy cięciu; `None` przy druku warstwami albo jednym obiekcie.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // argumenty komendy Tauri
async fn sequential_check(
    state: State<'_, AppState>,
    printer: String,
    filaments: Vec<String>,
    process: Option<String>,
    changes: IndexMap<String, serde_json::Value>,
    objects: Vec<PlacedObject>,
    slot_changes: SlotChanges,
) -> CmdResult<Option<SequentialCheck>> {
    if objects.len() < 2 {
        return Ok(None);
    }
    let (cfg, obj_cfgs) = {
        let lib = state.library.read().map_err(|e| e.to_string())?;
        // Ustawienia obiektu (brim, tratwa) zmieniają jego obrys na stole.
        let mut obj_cfgs: Vec<Option<ResolvedConfig>> = Vec::with_capacity(objects.len());
        for o in &objects {
            obj_cfgs.push(if o.changes.is_empty() {
                None
            } else {
                let mut ch = changes.clone();
                ch.extend(o.changes.iter().map(|(k, v)| (k.clone(), v.clone())));
                let sel = selection(printer.clone(), filaments.clone(), process.clone(), ch, &slot_changes);
                Some(resolve(&lib, Schema::builtin(), &sel).map_err(|e| e.to_string())?)
            });
        }
        let cfg = resolve(&lib, Schema::builtin(), &selection(printer, filaments, process, changes, &slot_changes))
            .map_err(|e| e.to_string())?;
        (cfg, obj_cfgs)
    };
    let placed: Vec<(String, mesh::TriangleMesh, Option<ResolvedConfig>)> = {
        let store = state.objects.lock().map_err(|e| e.to_string())?;
        objects
            .iter()
            .zip(obj_cfgs)
            .filter_map(|(o, oc)| {
                let m = store.meshes.get(&o.id)?;
                let label = if o.name.is_empty() { format!("object_{}", o.id) } else { o.name.clone() };
                Some((label, placed_mesh(m, &o.matrix), oc))
            })
            .collect()
    };
    tauri::async_runtime::spawn_blocking(move || {
        let list: Vec<(&str, &mesh::TriangleMesh, Option<&ResolvedConfig>)> =
            placed.iter().map(|(n, m, c)| (n.as_str(), m, c.as_ref())).collect();
        slicer::sequential::check(&list, &cfg).map(|plan| SequentialCheck {
            order: plan.order.iter().filter_map(|&i| list.get(i)).map(|(n, _, _)| n.to_string()).collect(),
            errors: plan.errors,
            warnings: plan.warnings,
        })
    })
    .await
    .map_err(|e| e.to_string())
}

/// Nazwa pliku z szablonu `filename_format` (OrcaSlicer); None przy szablonie domyślnym
/// (`{input_filename_base}.gcode` – wtedy interfejs nazywa plik jak dotąd, z nazw obiektów).
fn custom_file_name(
    cfg: &config::ResolvedConfig,
    result: &slicer::SliceResult,
    stats: &gcode::PrintStats,
    input: &str,
    plate: u32,
    num_objects: usize,
) -> (Option<String>, Vec<String>) {
    let tpl = cfg.get("filename_format").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    if matches!(tpl.trim(), "" | "{input_filename_base}.gcode") {
        return (None, Vec::new());
    }
    let name =
        gcode::OutputName { input_filename: input, plate_number: plate as usize + 1, plate_name: "", num_objects };
    let (file, errors) = gcode::output_filename(cfg, result, stats, &name);
    (Some(file), errors)
}

/// Postęp cięcia płyty dla interfejsu: zdarzenie `slice-progress` z etapem i procentem całości.
/// Powiadomienia tylko przy wzroście procentu (silnik zgłasza postęp co warstwę z wielu wątków).
struct SliceProgress {
    app: tauri::AppHandle,
    plate: u32,
    key: String,
    last: std::sync::atomic::AtomicU32,
}

#[derive(Clone, Serialize)]
struct SliceProgressEvent<'a> {
    plate: u32,
    key: &'a str,
    stage: &'a str,
    /// Procent całości 0–100.
    percent: u32,
}

impl SliceProgress {
    fn new(app: tauri::AppHandle, plate: u32, key: String) -> Self {
        SliceProgress { app, plate, key, last: std::sync::atomic::AtomicU32::new(0) }
    }

    /// Etap silnika: część jego udziału w całości (udziały z typowych pomiarów czasu).
    fn stage(&self, stage: slicer::Stage, f: f32) {
        use slicer::Stage::*;
        let (name, from, to) = match stage {
            Prepare => ("prepare", 0.0, 0.03),
            Slice => ("slice", 0.03, 0.12),
            Walls => ("walls", 0.12, 0.42),
            Surfaces => ("surfaces", 0.42, 0.50),
            Infill => ("infill", 0.50, 0.72),
            Supports => ("supports", 0.72, 0.78),
            Ordering => ("ordering", 0.78, 0.86),
        };
        // Koniec etapu przygotowania zgłaszany jest też między etapami – nie cofa postępu.
        self.report(name, from, to, f);
    }

    fn report(&self, stage: &'static str, from: f32, to: f32, f: f32) {
        use std::sync::atomic::Ordering;
        let percent = ((from + (to - from) * f.clamp(0.0, 1.0)) * 100.0).round() as u32;
        let previous = self.last.fetch_max(percent, Ordering::Relaxed);
        if previous >= percent {
            return;
        }
        if previous <= (from * 100.).round() as u32 && !matches!(stage, "prepare" | "gcode" | "preview") {
            self.app.state::<AppState>().diagnostics.stage(stage);
        }
        let ev = SliceProgressEvent { plate: self.plate, key: &self.key, stage, percent };
        let _ = tauri::Emitter::emit(&self.app, "slice-progress", ev);
    }
}

/// Automatyczny profil wysokości warstw obiektu (przycisk „Adaptive” edytora zmiennej
/// wysokości warstw): `[z0, h0, …]` od dołu obiektu ustawionego macierzą `matrix`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn adaptive_layer_profile(
    state: State<'_, AppState>,
    id: u32,
    matrix: [f64; 16],
    layer_height: f64,
    first_layer_height: f64,
    min_height: f64,
    max_height: f64,
    quality: f64,
) -> CmdResult<Vec<f64>> {
    let placed = {
        let store = state.objects.lock().map_err(|e| e.to_string())?;
        let m = store.meshes.get(&id).ok_or_else(|| i18n::tr!("no object {id}", id = id))?;
        placed_mesh(m, &matrix)
    };
    let p = slicer::adaptive::AdaptiveParams { quality: quality.clamp(0.0, 1.0), min_height, max_height };
    tauri::async_runtime::spawn_blocking(move || {
        slicer::layer_profile::adaptive_profile(&placed, layer_height, first_layer_height, &p)
    })
    .await
    .map_err(|e| e.to_string())
}

/// Zapisuje G-code płyty `plate` w stanie `key` (po skryptach przetwarzania końcowego, jeśli
/// są) w formacie z rozszerzenia: `.gcode`, `.bgcode` (Prusa) albo `.gcode.3mf` (Bambu Lab).
#[tauri::command]
async fn save_gcode(state: State<'_, AppState>, plate: u32, key: String, path: String) -> CmdResult<()> {
    let r = plates::result(&state, plate, &key)?;
    let pp = post_process::approved(&state, r.post)?;
    state.diagnostics.stage("export");
    let (text, meta) = (r.gcode, r.meta);
    tauri::async_runtime::spawn_blocking(move || output::save(&text, meta, &pp, &path))
        .await
        .map_err(|e| e.to_string())?
        .inspect_err(|_| state.diagnostics.error("export"))?;
    state.diagnostics.stage("ready");
    state.analytics.record(analytics::Action::Export);
    Ok(())
}

#[derive(Serialize)]
struct StartupArgs {
    /// Modele podane w linii poleceń (np. „Otwórz za pomocą”).
    files: Vec<String>,
    /// `--slice`: od razu potnij wczytaną płytę.
    slice: bool,
    /// `--device`: otwórz zakładkę Urządzenie.
    device: bool,
    /// `--help=<klucz|#temat>`: otwórz pomoc (F1) na danym opisie.
    help: Option<String>,
}

#[tauri::command]
fn startup_args() -> StartupArgs {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let files = args
        .iter()
        .filter(|a| {
            let l = a.to_lowercase();
            mesh::MODEL_EXTENSIONS.iter().any(|e| l.ends_with(&format!(".{e}")))
        })
        .cloned()
        .collect();
    StartupArgs {
        files,
        slice: args.iter().any(|a| a == "--slice"),
        device: args.iter().any(|a| a == "--device"),
        help: args.iter().find_map(|a| a.strip_prefix("--help=").map(str::to_string)),
    }
}

impl AppState {
    /// Biblioteka presetów się zmieniła: wyniki cięcia sprzed zmiany są nieaktualne.
    pub(crate) fn library_changed(&self) {
        self.library_rev.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    pub(crate) fn snapshot_paths(&self) -> snapshots::Paths<'_> {
        snapshots::Paths { snapshots: &self.snapshots_dir, user_dir: &self.user_dir, vendor_cache: &self.vendor_cache }
    }
}

/// Presety systemowe (wbudowane albo nowsze z pamięci producentów) włączonych producentów
/// (`enabled`, `None` – wszyscy) i presety użytkownika. Pakiety wyłączonych producentów, od
/// których zależą presety użytkownika albo „Moje drukarki”, są wczytywane mimo to
/// ([`config::bundles::load_library_selected`]).
fn load_library(
    system: &std::path::Path,
    cache: &std::path::Path,
    user: &std::path::Path,
    enabled: Option<&std::collections::BTreeSet<String>>,
) -> (PresetLibrary, Vec<config::bundles::VendorSource>, Vec<Diagnostic>) {
    let required = preset_manager::my_printers(user);
    config::bundles::load_library_selected(system, Some(cache), Some(user), enabled, &required)
}

/// Wczytuje bibliotekę od nowa (po instalacji aktualizacji presetów, przywróceniu migawki albo
/// zmianie wyboru producentów).
pub(crate) fn reload_library(state: &AppState) -> CmdResult<()> {
    let enabled = state.settings.lock().map_err(|e| e.to_string())?.data.enabled_vendors.clone();
    let (lib, vendors, diags) = load_library(&state.system_dir, &state.vendor_cache, &state.user_dir, enabled.as_ref());
    // Wszystkie trzy blokady naraz (w kolejności używanej też przez czytelników: biblioteka,
    // pakiety) – nikt nie zobaczy nowej biblioteki ze starą listą pakietów.
    let mut lib_w = state.library.write().map_err(|e| e.to_string())?;
    let mut vendors_w = state.vendors.write().map_err(|e| e.to_string())?;
    let mut diags_w = state.load_diagnostics.write().map_err(|e| e.to_string())?;
    *lib_w = lib;
    *vendors_w = vendors;
    *diags_w = diags;
    drop((lib_w, vendors_w, diags_w));
    state.system_rev.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    state.library_changed();
    Ok(())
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

const EXAMPLE_LANG: &str = include_str!("../../../lang/example.json");

#[derive(Serialize)]
struct LangFile {
    path: String,
    content: serde_json::Value,
}

/// Folder dodatkowych języków i pliki `*.json` z niego oraz z folderu `lang` obok programu.
#[derive(Serialize)]
struct Languages {
    dir: String,
    files: Vec<LangFile>,
    errors: Vec<String>,
}

/// Słownik języka dla komunikatów backendu (silnik, drukarki); `None` – angielski.
#[tauri::command]
fn set_language(dict: Option<std::collections::HashMap<String, serde_json::Value>>) {
    let map = dict.map(|d| d.into_iter().filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string()))).collect());
    i18n::set_dictionary(map);
}

#[tauri::command]
fn list_languages(app: tauri::AppHandle, state: State<AppState>) -> Languages {
    let mut dirs = vec![state.lang_dir.clone()];
    if let Some(exe) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("lang"))) {
        dirs.push(exe);
    }
    let (mut files, mut errors) = (updater::dictionaries(&app), Vec::new());
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut paths: Vec<PathBuf> = rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")))
            // example.json to wzór do tłumaczenia, nie język.
            .filter(|p| !p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("example.json")))
            .collect();
        paths.sort();
        for p in paths {
            match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|s| {
                serde_json::from_str::<serde_json::Value>(s.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())
            }) {
                Ok(v) if v.is_object() => files.push(LangFile { path: p.display().to_string(), content: v }),
                Ok(_) => errors.push(i18n::tr!("{path}: not a JSON object", path = p.display())),
                Err(e) => errors.push(format!("{}: {e}", p.display())),
            }
        }
    }
    Languages { dir: state.lang_dir.display().to_string(), files, errors }
}

/// Przenosi dane aplikacji sprzed zmiany identyfikatora (`dev.slicer.app` → `dev.plyline.app`):
/// presety użytkownika, drukarki, kolejka, historia, języki oraz dane WebView (ustawienia
/// interfejsu). Tylko gdy nowego folderu jeszcze nie ma; przed utworzeniem okna.
fn migrate_old_identifier() {
    const OLD: &str = "dev.slicer.app";
    const NEW: &str = "dev.plyline.app";
    let mut bases: Vec<std::path::PathBuf> = Vec::new();
    if cfg!(windows) {
        bases.extend(["APPDATA", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).map(Into::into));
    } else if cfg!(target_os = "macos") {
        if let Some(h) = std::env::var_os("HOME") {
            let h = std::path::PathBuf::from(h);
            bases.push(h.join("Library/Application Support"));
            bases.push(h.join("Library/Caches"));
        }
    } else {
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let data =
            std::env::var_os("XDG_DATA_HOME").map(Into::into).or_else(|| home.as_ref().map(|h| h.join(".local/share")));
        let config =
            std::env::var_os("XDG_CONFIG_HOME").map(Into::into).or_else(|| home.as_ref().map(|h| h.join(".config")));
        bases.extend(data);
        bases.extend(config);
    }
    for base in bases {
        let (old, new) = (base.join(OLD), base.join(NEW));
        if old.is_dir() && !new.exists() {
            let _ = std::fs::rename(&old, &new);
        }
    }
}

#[tauri::command]
async fn wait_for_startup(ready: State<'_, tokio::sync::watch::Receiver<bool>>) -> CmdResult<()> {
    let mut ready = ready.inner().clone();
    ready.wait_for(|done| *done).await.map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if updater::native::run_helper() {
        return;
    }
    migrate_old_identifier();
    let (context, updates) = updater::configure(tauri::generate_context!());
    tauri::Builder::default()
        .manage(updates)
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            updater::setup(app)?;
            let system = system_profiles_dir(app);
            let data_dir = app.path().app_data_dir()?;
            let user_dir = data_dir.join("profiles");
            let fresh =
                !user_dir.exists() && !data_dir.join("settings.json").exists() && !data_dir.join("setup.json").exists();
            std::fs::create_dir_all(&user_dir)?;
            let lang_dir = data_dir.join("lang");
            std::fs::create_dir_all(&lang_dir)?;
            // Wzór pliku tłumaczenia – zawsze aktualny (nie jest wczytywany jako język).
            let _ = std::fs::write(lang_dir.join("example.json"), EXAMPLE_LANG);
            let vendor_cache = data_dir.join("vendor-cache");
            // WebView może od razu wyświetlić ekran startowy, także z pełną biblioteką.
            let (ready, receiver) = tokio::sync::watch::channel(false);
            app.manage(receiver);
            let diagnostics = analytics::Diagnostics::start(data_dir.join("diagnostics.json"));
            app.manage(diagnostics.clone());
            let app = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                config::bundles::clean_cache(&vendor_cache);
                let settings = app_settings::SettingsStore::load(data_dir.join("settings.json"));
                let (lib, vendors, diags) =
                    load_library(&system, &vendor_cache, &user_dir, settings.data.enabled_vendors.as_ref());
                app.manage(AppState {
                    diagnostics,
                    analytics: analytics::Analytics::load(data_dir.join("analytics.json"), fresh),
                    library: RwLock::new(lib),
                    user_dir,
                    system_dir: system,
                    vendor_cache,
                    snapshots_dir: data_dir.join("snapshots"),
                    vendors: RwLock::new(vendors),
                    lang_dir,
                    load_diagnostics: RwLock::new(diags),
                    objects: Mutex::new(ObjectStore::default()),
                    plate_gcode: Default::default(),
                    library_rev: Default::default(),
                    settings: Mutex::new(settings),
                    uploads: Default::default(),
                    printers: Mutex::new(printers::PrinterStore::load(data_dir.join("printers.json"))),
                    farm: Mutex::new(farm::Farm::load(data_dir.clone())),
                    update_lock: tokio::sync::Mutex::new(()),
                    printer_catalog: Default::default(),
                    system_rev: Default::default(),
                    online: Default::default(),
                });
                analytics::start(app.clone());
                farm::start(app);
                ready.send_replace(true);
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            wait_for_startup,
            analytics::analytics_consent,
            analytics::diagnostics::ui_diagnostic,
            get_schema,
            list_presets,
            compatible_presets,
            resolve_config,
            save_user_preset,
            preset_manager::update_user_preset,
            startup_args,
            load_model,
            duplicate_object,
            project::save_project,
            orca_import::orca_scan,
            orca_import::orca_import,
            preset_manager::user_presets,
            preset_manager::save_calibration,
            preset_manager::rename_preset,
            preset_manager::duplicate_preset,
            preset_manager::delete_presets,
            preset_manager::export_presets,
            preset_manager::import_presets_file,
            preset_manager::reveal_presets_folder,
            preset_manager::setup_state,
            preset_manager::finish_setup,
            vendor_selection::vendor_packages,
            vendor_selection::set_enabled_vendors,
            vendor_selection::enable_printer_vendors,
            vendor_selection::setup_preview,
            printer_catalog::printer_catalog,
            printer_catalog::printer_cover,
            preset_git::git_backup_info,
            preset_git::git_backup,
            preset_git::git_push,
            preset_git::git_restore,
            post_process::post_process_check,
            post_process::approve_post_process,
            post_process::approve_post_process_edit,
            create_calibration,
            list_languages,
            set_language,
            updater::check_update,
            updater::download_update,
            updater::install_update,
            updater::update_session,
            updater::finish_update,
            vendor_updates::preset_updates_info,
            vendor_updates::preset_updates_settings,
            vendor_updates::check_preset_updates,
            vendor_updates::preview_preset_updates,
            vendor_updates::install_preset_updates,
            vendor_updates::reset_vendor_presets,
            vendor_download::online_vendors,
            vendor_download::install_vendor_packages,
            vendor_download::missing_vendor_packages,
            snapshots::list_snapshots,
            snapshots::take_snapshot,
            snapshots::restore_snapshot,
            remove_objects,
            slice_model,
            sequential_check,
            adaptive_layer_profile,
            save_gcode,
            plates::plate_sliced,
            plates::clear_plate_gcode,
            plates::existing_files,
            output::export_formats,
            output::config_export_formats,
            printers::list_printers,
            printers::save_printer,
            printers::remove_printer,
            printers::test_printer,
            printers::printer_status,
            printers::send_to_printer,
            printers::printer_limits,
            printers::printer_command,
            printers::printer_gcode,
            printers::printer_console,
            printers::printer_files,
            printers::printer_start_file,
            printers::printer_delete_file,
            printers::printer_macros,
            printers::printer_history,
            printers::printer_webcams,
            printers::printer_filaments,
            printers::discover_printers,
            farm::farm_state,
            farm::farm_enqueue,
            farm::farm_job,
            farm::farm_settings,
            farm::farm_bed_cleared,
            farm::farm_history,
            farm::farm_clear_history
        ])
        .build(context)
        .expect("error while running the application")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit)
                && let Some(d) = app.try_state::<std::sync::Arc<analytics::Diagnostics>>()
            {
                d.finish();
            }
        });
}

#[test]
fn plyline_one_isolates_plate_settings_and_keeps_measurement_baseline() {
    use serde_json::json;
    let object = |one: bool| -> PlacedObject {
        serde_json::from_value(json!({
            "id": 1, "matrix": vec![0.; 16], "plyline_one": one,
            "changes": {"enable_support": true, "fuzzy_skin": "all"},
            "ranges": [{"from_z": 20, "to_z": 22, "changes": {"pressure_advance": 0, "layer_height": 0.3}}],
            "paint": {"enforce": [1]}, "layer_profile": [0, 0.3]
        }))
        .unwrap()
    };
    let baseline = IndexMap::from([
        ("filament_shrink".to_string(), json!(99.4)),
        ("xy_hole_compensation".to_string(), json!(0.08)),
        ("pressure_advance".to_string(), json!(0.035)),
        ("nozzle_temperature".to_string(), json!(225)),
        ("filament_flow_ratio".to_string(), json!(0.97)),
        ("filament_max_volumetric_speed".to_string(), json!(12)),
    ]);
    let mut changes = baseline.clone();
    changes.insert("slicing_mode".into(), json!("close_holes"));
    changes.insert("adaptive_pressure_advance".into(), json!(true));
    let original = changes.clone();
    let mut ordinary = [object(false)];
    prepare_calibration(&mut ordinary, &mut changes).unwrap();
    assert_eq!(changes, original);
    assert_eq!(ordinary[0].changes["enable_support"], true);
    assert!(prepare_calibration(&mut [object(false), object(true)], &mut changes).is_err());
    let mut plate = [object(true)];
    prepare_calibration(&mut plate, &mut changes).unwrap();
    for (key, value) in baseline {
        assert_eq!(changes[&key], value);
    }
    assert_eq!(changes["slicing_mode"], "regular");
    assert_eq!(changes["adaptive_pressure_advance"], false);
    assert_eq!(changes["fuzzy_skin"], "none");
    assert_eq!(changes["enable_support"], false);
    assert_eq!(changes["layer_height"], 0.2);
    assert!(plate[0].changes.is_empty() && plate[0].paint.is_empty() && plate[0].layer_profile.is_empty());
    assert_eq!(plate[0].ranges[0].changes.len(), 1);
    assert_eq!(plate[0].ranges[0].changes["pressure_advance"], 0);
}
