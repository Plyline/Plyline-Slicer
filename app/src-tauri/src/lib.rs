// SPDX-License-Identifier: AGPL-3.0-or-later
//! Backend aplikacji desktopowej: presety (`config`), model (`mesh`), cięcie (`slicer`) i G-code (`gcode`).

use config::{
    Diagnostic, Origin, PresetLibrary, PresetType, ResolvedConfig, Schema, Selection, SettingDef, UserLayer, resolve,
    write_preset,
};
use indexmap::IndexMap;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Mutex, RwLock};
use tauri::{Manager, State};

struct AppState {
    library: RwLock<PresetLibrary>,
    user_dir: PathBuf,
    load_diagnostics: Vec<Diagnostic>,
    model: Mutex<Option<mesh::TriangleMesh>>,
    gcode: Mutex<Option<String>>,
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
    resolve(&lib, Schema::builtin(), &selection(printer, filaments, process, changes)).map_err(|e| e.to_string())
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

fn selection(
    printer: String,
    filaments: Vec<String>,
    process: Option<String>,
    changes: IndexMap<String, serde_json::Value>,
) -> Selection {
    let mut sel = Selection { printer, filaments, process, user_layers: Vec::new() };
    if !changes.is_empty() {
        sel.user_layers.push(UserLayer { label: "niezapisane zmiany".into(), values: changes });
    }
    sel
}

#[derive(Serialize)]
struct ModelInfo {
    name: String,
    /// Trójkąty jako płaska lista x,y,z; model wyśrodkowany w XY wokół 0, dół na z = 0.
    positions: Vec<f32>,
    size: [f64; 3],
    triangles: usize,
    volume_cm3: f64,
    warnings: Vec<String>,
}

#[tauri::command]
fn load_model(state: State<AppState>, path: String) -> CmdResult<ModelInfo> {
    let p = PathBuf::from(&path);
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if ext != "stl" {
        return Err(format!("nieobsługiwany format `.{ext}` – na razie tylko STL (3MF i OBJ w kolejnych fazach)"));
    }
    let bytes = std::fs::read(&p).map_err(|e| format!("{path}: {e}"))?;
    let mut m = mesh::stl::parse(&bytes).map_err(|e| e.to_string())?;
    if m.is_empty() {
        return Err("plik nie zawiera trójkątów".into());
    }
    m.place_on_bed((0.0, 0.0));
    let bb = m.bounding_box().ok_or("pusty model")?;
    let stats = m.stats();
    let mut warnings = Vec::new();
    if !stats.is_watertight() {
        warnings.push(format!(
            "siatka nie jest szczelna (otwarte krawędzie: {}, niemanifoldowe: {}, odwrócone: {})",
            stats.open_edges, stats.non_manifold_edges, stats.flipped_edges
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
    let info = ModelInfo {
        name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        positions,
        size: [bb.max.x - bb.min.x, bb.max.y - bb.min.y, bb.max.z - bb.min.z],
        triangles: m.triangles.len(),
        volume_cm3: m.volume().abs() / 1000.0,
        warnings,
    };
    *state.model.lock().map_err(|e| e.to_string())? = Some(m);
    *state.gcode.lock().map_err(|e| e.to_string())? = None;
    Ok(info)
}

#[derive(Serialize)]
struct PreviewPath {
    role: slicer::Role,
    /// Szerokość linii [mm].
    width: f32,
    /// x,y kolejnych punktów [mm]; dla zamkniętych pierwszy punkt powtórzony na końcu.
    points: Vec<f32>,
}

#[derive(Serialize)]
struct PreviewLayer {
    z: f64,
    height: f64,
    time_s: f64,
    paths: Vec<PreviewPath>,
}

#[derive(Serialize)]
struct SliceSummary {
    stats: gcode::PrintStats,
    warnings: Vec<String>,
    layers: Vec<PreviewLayer>,
    /// Gdzie na stole stoi środek modelu (współrzędne drukarki).
    center: [f64; 2],
}

#[tauri::command]
async fn slice_model(
    state: State<'_, AppState>,
    printer: String,
    filaments: Vec<String>,
    process: Option<String>,
    changes: IndexMap<String, serde_json::Value>,
) -> CmdResult<SliceSummary> {
    let (cfg, job) = {
        let lib = state.library.read().map_err(|e| e.to_string())?;
        let name = |id: Option<&String>| id.and_then(|i| lib.get(i)).map(|p| p.file.name.clone()).unwrap_or_default();
        let job = gcode::JobInfo {
            printer: name(Some(&printer)),
            filament: name(filaments.first()),
            process: name(process.as_ref()),
        };
        let cfg = resolve(&lib, Schema::builtin(), &selection(printer, filaments, process, changes))
            .map_err(|e| e.to_string())?;
        (cfg, job)
    };
    if cfg.has_errors() {
        let msgs: Vec<String> = cfg.diagnostics.iter().map(|d| d.to_string()).collect();
        return Err(format!("konfiguracja zawiera błędy: {}", msgs.join("; ")));
    }
    let mut m = state.model.lock().map_err(|e| e.to_string())?.clone().ok_or("najpierw dodaj model")?;
    let bx = cfg.f64("bed_size_x").unwrap_or(0.0);
    let by = cfg.f64("bed_size_y").unwrap_or(0.0);
    let centered = cfg.get("bed_origin").and_then(|v| v.as_str().map(|s| s == "center")).unwrap_or(false)
        || cfg.get("bed_shape").and_then(|v| v.as_str().map(|s| s == "circle")).unwrap_or(false);
    let center = if centered { (0.0, 0.0) } else { (bx / 2.0, by / 2.0) };
    m.place_on_bed(center);

    let (summary, text) = tauri::async_runtime::spawn_blocking(move || -> CmdResult<(SliceSummary, String)> {
        let result = slicer::slice(&m, &cfg).map_err(|e| e.to_string())?;
        let out = gcode::generate(&result, &cfg, &job);
        let layers = result
            .layers
            .iter()
            .zip(&out.stats.layer_times)
            .map(|(l, &time_s)| PreviewLayer {
                z: l.z,
                height: l.height,
                time_s,
                paths: l
                    .paths
                    .iter()
                    .map(|p| {
                        let mut pts: Vec<f32> = p
                            .points
                            .iter()
                            .flat_map(|q| [core_geom::unscaled(q.x) as f32, core_geom::unscaled(q.y) as f32])
                            .collect();
                        if p.closed && p.points.len() > 1 {
                            pts.extend_from_within(..2);
                        }
                        PreviewPath { role: p.role, width: p.width as f32, points: pts }
                    })
                    .collect(),
            })
            .collect();
        let mut warnings = result.warnings;
        warnings.extend(out.warnings);
        Ok((SliceSummary { stats: out.stats, warnings, layers, center: [center.0, center.1] }, out.text))
    })
    .await
    .map_err(|e| e.to_string())??;
    *state.gcode.lock().map_err(|e| e.to_string())? = Some(text);
    Ok(summary)
}

#[tauri::command]
fn save_gcode(state: State<AppState>, path: String) -> CmdResult<()> {
    let g = state.gcode.lock().map_err(|e| e.to_string())?;
    let text = g.as_ref().ok_or("najpierw potnij model")?;
    std::fs::write(&path, text).map_err(|e| format!("{path}: {e}"))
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
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let system = system_profiles_dir(app);
            let user_dir = app.path().app_data_dir()?.join("profiles");
            std::fs::create_dir_all(&user_dir)?;
            let mut lib = PresetLibrary::new();
            let mut diags = lib.load_dir(&system, Origin::System);
            diags.extend(lib.load_dir(&user_dir, Origin::User));
            app.manage(AppState {
                library: RwLock::new(lib),
                user_dir,
                load_diagnostics: diags,
                model: Mutex::new(None),
                gcode: Mutex::new(None),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_schema,
            list_presets,
            compatible_presets,
            resolve_config,
            save_user_preset,
            load_model,
            slice_model,
            save_gcode
        ])
        .run(tauri::generate_context!())
        .expect("błąd uruchamiania aplikacji");
}
