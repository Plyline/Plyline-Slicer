// SPDX-License-Identifier: AGPL-3.0-or-later
//! Import z PrusaSlicera: paczki producentów (`[vendor]`, `[printer_model:…]`,
//! `[print:…]`, `[filament:…]`, `[printer:…]`), presety użytkownika (płaskie `.ini`
//! w `print/`, `filament/`, `printer/`), eksportowane paczki konfiguracji i pojedyncze
//! pliki konfiguracji. Klucze są tłumaczone na nazewnictwo Orca, dalej działa
//! wspólny import (dziedziczenie, zgodność, mapowanie na nasze ustawienia).

use super::{App, Kind, OrcaLibrary, OrcaPreset};
use indexmap::IndexMap;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Nazwy kluczy PrusaSlicera → Orca albo bezpośrednio nasze.
const KEYS: &[(&str, &str)] = &[
    // proces
    ("perimeters", "wall_loops"),
    ("top_solid_layers", "top_shell_layers"),
    ("bottom_solid_layers", "bottom_shell_layers"),
    ("fill_density", "sparse_infill_density"),
    ("fill_pattern", "sparse_infill_pattern"),
    ("fill_angle", "infill_direction"),
    ("top_fill_pattern", "top_surface_pattern"),
    ("bottom_fill_pattern", "bottom_surface_pattern"),
    ("first_layer_height", "initial_layer_height"),
    ("infill_overlap", "infill_wall_overlap"),
    ("solid_infill_below_area", "minimum_sparse_infill_area"),
    ("extrusion_width", "line_width"),
    ("perimeter_extrusion_width", "inner_wall_line_width"),
    ("external_perimeter_extrusion_width", "outer_wall_line_width"),
    ("infill_extrusion_width", "infill_line_width"),
    ("top_infill_extrusion_width", "top_surface_line_width"),
    ("solid_infill_extrusion_width", "internal_solid_infill_line_width"),
    ("first_layer_extrusion_width", "initial_layer_line_width"),
    ("support_material_extrusion_width", "support_line_width"),
    ("perimeter_speed", "inner_wall_speed"),
    ("external_perimeter_speed", "outer_wall_speed"),
    ("infill_speed", "sparse_infill_speed"),
    ("solid_infill_speed", "solid_infill_speed"),
    ("top_solid_infill_speed", "top_surface_speed"),
    ("support_material_speed", "support_speed"),
    ("support_material_interface_speed", "support_interface_speed"),
    ("first_layer_speed", "initial_layer_speed"),
    ("first_layer_infill_speed", "initial_layer_infill_speed"),
    ("external_perimeter_acceleration", "outer_wall_acceleration"),
    ("first_layer_acceleration", "initial_layer_acceleration"),
    ("bridge_flow_ratio", "bridge_flow"),
    ("ironing_flowrate", "ironing_flow"),
    ("thin_walls", "detect_thin_wall"),
    ("gap_fill_enabled", "gap_fill"),
    ("perimeter_generator", "wall_generator"),
    ("spiral_vase", "spiral_mode"),
    ("avoid_crossing_perimeters", "reduce_crossing_wall"),
    ("avoid_crossing_perimeters_max_detour", "max_travel_detour_distance"),
    ("perimeter_acceleration", "inner_wall_acceleration"),
    ("top_solid_infill_acceleration", "top_surface_acceleration"),
    ("infill_acceleration", "sparse_infill_acceleration"),
    ("solid_infill_acceleration", "internal_solid_infill_acceleration"),
    ("skirts", "skirt_loops"),
    ("infill_first", "is_infill_first"),
    ("seam_gap_distance", "seam_gap"),
    ("support_material", "enable_support"),
    ("support_material_style", "support_type"),
    ("support_material_threshold", "support_threshold_angle"),
    ("support_material_contact_distance", "support_top_z_distance"),
    ("support_material_bottom_contact_distance", "support_bottom_z_distance"),
    ("support_material_interface_layers", "support_interface_layers"),
    ("support_material_spacing", "support_base_pattern_spacing"),
    ("support_material_interface_spacing", "support_interface_spacing"),
    ("support_material_buildplate_only", "support_on_build_plate_only"),
    ("support_material_xy_spacing", "support_object_xy_distance"),
    ("support_tree_branch_angle", "tree_support_branch_angle"),
    ("support_tree_branch_distance", "tree_support_branch_distance"),
    ("support_tree_tip_diameter", "tree_support_tip_diameter"),
    ("support_tree_branch_diameter", "tree_support_branch_diameter"),
    ("support_tree_branch_diameter_angle", "tree_support_branch_diameter_angle"),
    ("support_material_angle", "support_angle"),
    ("support_material_pattern", "support_base_pattern"),
    ("support_material_interface_pattern", "support_interface_pattern"),
    ("support_material_interface_contact_loops", "support_interface_loop_pattern"),
    ("support_material_bottom_interface_layers", "support_interface_bottom_layers"),
    ("support_material_enforce_layers", "enforce_support_layers"),
    ("dont_support_bridges", "bridge_no_support"),
    ("brim_separation", "brim_object_gap"),
    // wiele filamentów
    ("output_filename_format", "filename_format"),
    ("wipe_tower", "enable_prime_tower"),
    ("wipe_tower_width", "prime_tower_width"),
    ("wipe_tower_brim_width", "prime_tower_brim_width"),
    ("wipe_tower_extruder", "wipe_tower_filament"),
    ("support_material_extruder", "support_filament"),
    ("support_material_interface_extruder", "support_interface_filament"),
    // płukanie przy zmianie (Orca: `flush_*`)
    ("wipe_into_infill", "flush_into_infill"),
    ("wipe_into_objects", "flush_into_objects"),
    ("wiping_volumes_matrix", "flush_volumes_matrix"),
    // filament
    ("temperature", "nozzle_temperature"),
    ("first_layer_temperature", "nozzle_temperature_initial_layer"),
    ("first_layer_bed_temperature", "bed_temperature_initial_layer"),
    ("extrusion_multiplier", "filament_flow_ratio"),
    ("min_fan_speed", "fan_min_speed"),
    ("max_fan_speed", "fan_max_speed"),
    ("bridge_fan_speed", "overhang_fan_speed"),
    ("slowdown_below_layer_time", "slow_down_layer_time"),
    ("fan_below_layer_time", "fan_cooling_layer_time"),
    ("fan_always_on", "reduce_fan_stop_start_freq"),
    ("min_print_speed", "slow_down_min_speed"),
    ("start_filament_gcode", "filament_start_gcode"),
    ("end_filament_gcode", "filament_end_gcode"),
    ("filament_retract_length", "filament_retraction_length"),
    ("filament_retract_speed", "filament_retraction_speed"),
    ("filament_deretract_speed", "filament_deretraction_speed"),
    ("filament_retract_lift", "filament_z_hop"),
    ("filament_retract_before_travel", "filament_retraction_minimum_travel"),
    ("filament_retract_layer_change", "filament_retract_when_changing_layer"),
    // drukarka
    ("bed_shape", "printable_area"),
    ("retract_length", "retraction_length"),
    ("retract_speed", "retraction_speed"),
    ("deretract_speed", "deretraction_speed"),
    ("retract_lift", "z_hop"),
    ("retract_before_travel", "retract_before_travel"),
    ("retract_layer_change", "retract_on_layer_change"),
    ("before_layer_gcode", "before_layer_change_gcode"),
    ("layer_gcode", "layer_change_gcode"),
    ("pause_print_gcode", "pause_gcode"),
    // druk po obiekcie (`complete_objects`): jedna wysokość głowicy = do prowadnicy (Orca)
    ("extruder_clearance_height", "extruder_clearance_height_to_rod"),
    ("between_objects_gcode", "printing_by_object_gcode"),
    ("machine_max_feedrate_x", "machine_max_speed_x"),
    ("machine_max_feedrate_y", "machine_max_speed_y"),
    ("machine_max_feedrate_z", "machine_max_speed_z"),
    ("machine_max_feedrate_e", "machine_max_speed_e"),
];

/// Klucz i wartość PrusaSlicera w nazewnictwie Orca; `None` – pominąć.
fn translate(key: &str, v: Value) -> Option<(String, Value)> {
    let s = |v: &Value| super::first_str(Some(v));
    let flag = |v: &Value| s(v) == "1";
    let text = |t: &str| Value::String(t.to_string());
    Some(match key {
        "external_perimeters_first" => {
            ("wall_sequence".into(), text(if flag(&v) { "outer wall/inner wall" } else { "inner wall/outer wall" }))
        }
        "complete_objects" => ("print_sequence".into(), text(if flag(&v) { "by object" } else { "by layer" })),
        "gcode_label_objects" => {
            let on = !matches!(s(&v).as_str(), "disabled" | "0" | "");
            ("exclude_object".into(), text(if on { "1" } else { "0" }))
        }
        // Obrys stołu zawsze jako lista punktów (paczki bywają z literówkami, np. `235-0`).
        "bed_shape" => {
            let pts = match v {
                Value::String(s) => s.split(',').map(|p| Value::String(p.trim().to_string())).collect(),
                Value::Array(a) => a,
                other => vec![other],
            };
            ("printable_area".into(), Value::Array(pts))
        }
        "arc_fitting" => ("enable_arc_fitting".into(), text(if s(&v) == "disabled" { "0" } else { "1" })),
        "retract_lift_top" => {
            let t = match s(&v).as_str() {
                "Only on top" => "Top Only",
                "All surfaces" => "All Surfaces",
                // „Not on top” nie ma odpowiednika.
                _ => return None,
            };
            ("retract_lift_enforce".into(), text(t))
        }
        // Rampa przy podniesieniu (PrusaSlicer 2.7+): pochyłe podniesienie.
        "travel_ramping_lift" if flag(&v) => ("z_hop_types".into(), text("Slope Lift")),
        "travel_ramping_lift" => return None,
        // PrusaSlicer „all” = wszystkie obwody (Orca: `allwalls`).
        "fuzzy_skin" if s(&v) == "all" => ("fuzzy_skin".into(), text("allwalls")),
        "fuzzy_skin_point_dist" => ("fuzzy_skin_point_distance".into(), v),
        // Wyrównywanie ciśnienia (PrusaSlicer `PressureEqualizer`): Orca ma jedno nachylenie dla
        // wzrostu i spadku – bierzemy wzrost; sam spadek – ostrzeżenie przy imporcie (`map.rs`).
        "max_volumetric_extrusion_rate_slope_positive" => ("max_volumetric_extrusion_rate_slope".into(), v),
        // Arachne: u nas procent średnicy dyszy; wartość w mm (bez średnicy dyszy) – pominięta.
        "min_bead_width" | "min_feature_size" | "wall_transition_length" | "wall_transition_filter_deviation"
            if !s(&v).trim().ends_with('%') =>
        {
            return None;
        }
        // 0 = jak retrakcja; zostaje nasza wartość.
        "deretract_speed" | "filament_deretract_speed" if s(&v).trim() == "0" => return None,
        // PrusaSlicer < 2.7.3: objętości (wyładowanie, ładowanie) każdego ekstrudera; macierz
        // z → na = wyładowanie „z” + ładowanie „na” (jak `WipingDialog` PrusaSlicera). Tylko
        // zapasowo, gdy pliku brak `wiping_volumes_matrix` (patrz `parse_ini`).
        "wiping_volumes_extruders" => {
            let nums: Vec<f64> = match &v {
                Value::Array(a) => a.iter().filter_map(|x| x.as_str()?.trim().parse().ok()).collect(),
                other => s(other).split(',').filter_map(|x| x.trim().parse().ok()).collect(),
            };
            let n = nums.len() / 2;
            if n < 2 || nums.len() % 2 != 0 {
                return None;
            }
            let m: Vec<Value> = (0..n * n)
                .map(|k| {
                    let (i, j) = (k / n, k % n);
                    let vol = if i == j { 0.0 } else { nums[2 * i] + nums[2 * j + 1] };
                    Value::String(format!("{vol}"))
                })
                .collect();
            ("wiping_volumes_extruders".into(), Value::Array(m))
        }
        _ => {
            let k = KEYS.iter().find(|(p, _)| *p == key).map(|(_, o)| *o).unwrap_or(key);
            (k.to_string(), v)
        }
    })
}

/// Rozwinięcie sekwencji jak w C (`\n`, `\t`, `\\`, `\"`).
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
}

/// Lista tekstów w cudzysłowach: `"a";"b"`.
fn quoted_list(s: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace() || *c == ';') {
            chars.next();
        }
        match chars.next() {
            None => return Some(out),
            Some('"') => {}
            Some(_) => return None,
        }
        let mut item = String::new();
        loop {
            match chars.next()? {
                '\\' => {
                    item.push('\\');
                    item.push(chars.next()?);
                }
                '"' => break,
                c => item.push(c),
            }
        }
        out.push(unescape(&item));
    }
}

/// Element listy liczb PrusaSlicera: liczba, procent, punkt `XxY`.
fn scalar_like(s: &str) -> bool {
    let s = s.trim();
    let num = |t: &str| t.trim_end_matches('%').parse::<f64>().is_ok();
    !s.is_empty() && (num(s) || s.split_once('x').is_some_and(|(a, b)| num(a) && num(b)))
}

/// Wartość z pliku `.ini` w postaci JSON jak w Orca (tekst albo lista tekstów).
fn value(raw: &str) -> Value {
    let raw = raw.trim();
    if raw.starts_with('"')
        && let Some(items) = quoted_list(raw)
    {
        return Value::Array(items.into_iter().map(Value::String).collect());
    }
    if raw.contains(',') && raw.split(',').all(scalar_like) {
        return Value::Array(raw.split(',').map(|x| Value::String(x.trim().to_string())).collect());
    }
    Value::String(unescape(raw))
}

/// Rodzaj presetu płaskiego pliku po kluczach charakterystycznych.
fn kinds_of(cfg: &IndexMap<String, Value>) -> Vec<Kind> {
    let has = |k: &str| cfg.contains_key(k);
    let mut out = Vec::new();
    if has("printable_area") || has("printer_model") || has("printer_technology") {
        out.push(Kind::Machine);
    }
    if has("filament_type") || has("nozzle_temperature") {
        out.push(Kind::Filament);
    }
    if has("wall_loops") || has("layer_height") && has("sparse_infill_density") {
        out.push(Kind::Process);
    }
    out
}

fn preset(kind: Kind, name: &str, vendor: &str, user: bool, mut cfg: IndexMap<String, Value>) -> OrcaPreset {
    let (inherits, includes) = match cfg.shift_remove("inherits") {
        Some(v) => {
            let parents: Vec<String> =
                super::first_str(Some(&v)).split(';').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
            let mut it = parents.into_iter();
            (it.next(), it.collect())
        }
        None => (None, Vec::new()),
    };
    // Abstrakcyjne części paczek producentów: `*nazwa*`.
    let instantiable = !(name.starts_with('*') && name.ends_with('*'));
    OrcaPreset {
        app: App::Prusa,
        kind,
        name: name.to_string(),
        inherits,
        includes,
        instantiable,
        vendor: vendor.to_string(),
        user,
        renamed_from: Vec::new(),
        config: cfg,
    }
}

/// Producent paczki: (nazwa, wersja).
pub type VendorInfo = Option<(String, String)>;

/// Plik `.ini` PrusaSlicera. Z sekcjami – paczka producenta albo eksport paczki
/// konfiguracji; bez sekcji – jeden preset (`kind`) albo pełna konfiguracja (wszystkie
/// rodzaje, nazwane `stem`). `vendor` – opis źródła, gdy plik nie ma sekcji `[vendor]`.
pub fn parse_ini(
    text: &str,
    vendor: &str,
    user: bool,
    kind: Option<Kind>,
    stem: &str,
) -> Result<(VendorInfo, Vec<OrcaPreset>), String> {
    let mut sections: Vec<(String, IndexMap<String, Value>)> = Vec::new();
    let mut flat: IndexMap<String, Value> = IndexMap::new();
    for line in text.lines() {
        let line = line.trim_start_matches('\u{feff}');
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || t.starts_with(';') {
            continue;
        }
        if t.starts_with('[') && t.ends_with(']') {
            sections.push((t[1..t.len() - 1].trim().to_string(), IndexMap::new()));
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let Some((key, val)) = translate(k.trim(), value(v)) else { continue };
        // PrusaSlicer zawsze robi ramming przy jednej dyszy dla wielu filamentów (MMU).
        // PrusaSlicer ma jedną wysokość głowicy (`extruder_clearance_height`): tylko ostatni obiekt
        // może być wyższy – u nas ta sama wysokość prowadnicy i pokrywy.
        let ram = match key.as_str() {
            "single_extruder_multi_material" => Some(("enable_filament_ramming".to_string(), val.clone())),
            "extruder_clearance_height_to_rod" if k.trim() == "extruder_clearance_height" => {
                Some(("extruder_clearance_height_to_lid".to_string(), val.clone()))
            }
            _ => None,
        };
        let m = match sections.last_mut() {
            Some((_, m)) => m,
            None => &mut flat,
        };
        m.insert(key, val);
        if let Some((k, v)) = ram {
            m.insert(k, v);
        }
    }
    // PrusaSlicer 2.7.3+: bez własnej macierzy (`wiping_volumes_use_custom_matrix` = 0) zapisana
    // macierz to tylko wartości domyślne – nie przenosimy jej (u nas zostaje `prime_volume`).
    // Macierz z objętości ekstruderów (< 2.7.3) tylko, gdy nie ma zapisanej macierzy.
    for m in sections.iter_mut().map(|(_, m)| m).chain(std::iter::once(&mut flat)) {
        if m.shift_remove("wiping_volumes_use_custom_matrix").is_some_and(|v| super::first_str(Some(&v)).trim() == "0")
        {
            m.shift_remove("flush_volumes_matrix");
        }
        if let Some(legacy) = m.shift_remove("wiping_volumes_extruders")
            && !m.contains_key("flush_volumes_matrix")
        {
            m.insert("flush_volumes_matrix".into(), legacy);
        }
    }

    let mut vendor_info = None;
    let mut out = Vec::new();
    if sections.is_empty() {
        if flat.is_empty() {
            return Err(i18n::tr!("the file contains no PrusaSlicer settings"));
        }
        let kinds = match kind {
            Some(k) => vec![k],
            None => kinds_of(&flat),
        };
        if kinds.is_empty() {
            return Err(i18n::tr!("unrecognized settings type (printer, filament, print)"));
        }
        // Pełna konfiguracja: te same ustawienia w każdym rodzaju (mapowanie bierze swoje).
        for k in kinds {
            out.push(preset(k, stem, vendor, user, flat.clone()));
        }
        return Ok((vendor_info, out));
    }

    let vendor_name = sections
        .iter()
        .find(|(s, _)| s == "vendor")
        .and_then(|(_, m)| m.get("name").map(|v| super::first_str(Some(v))))
        .filter(|n| !n.is_empty());
    if let Some(n) = &vendor_name {
        let version = sections
            .iter()
            .find(|(s, _)| s == "vendor")
            .and_then(|(_, m)| m.get("config_version").map(|v| super::first_str(Some(v))))
            .unwrap_or_default();
        vendor_info = Some((n.clone(), version));
    }
    let label = vendor_name.as_deref().unwrap_or(vendor);
    for (section, cfg) in sections {
        let Some((ty, name)) = section.split_once(':') else { continue };
        let kind = match ty.trim() {
            "print" => Kind::Process,
            "filament" => Kind::Filament,
            "printer" => Kind::Machine,
            _ => continue,
        };
        out.push(preset(kind, name.trim(), label, user, cfg));
    }
    Ok((vendor_info, out))
}

/// Domyślne położenia PrusaSlicera: katalogi paczek producentów (instalacja, potem
/// zaktualizowane w danych użytkownika) i katalog danych z presetami użytkownika.
pub fn default_locations() -> (Vec<PathBuf>, Option<PathBuf>) {
    let mut system = Vec::new();
    #[cfg(windows)]
    for var in ["ProgramFiles", "ProgramW6432"] {
        if let Some(pf) = std::env::var_os(var) {
            for dir in ["Prusa3D\\PrusaSlicer", "PrusaSlicer"] {
                system.push(PathBuf::from(&pf).join(dir).join("resources").join("profiles"));
            }
        }
    }
    #[cfg(target_os = "macos")]
    system.push(PathBuf::from("/Applications/PrusaSlicer.app/Contents/Resources/profiles"));
    #[cfg(target_os = "linux")]
    system.push(PathBuf::from("/usr/share/PrusaSlicer/profiles"));
    let data = data_dir();
    if let Some(d) = &data {
        system.push(d.join("vendor"));
    }
    system.retain(|p| p.is_dir());
    system.dedup();
    (system, data)
}

fn data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    let base = base?;
    ["PrusaSlicer", "PrusaSlicer-alpha", "PrusaSlicer-beta"].iter().map(|n| base.join(n)).find(|p| p.is_dir())
}

/// Czy katalog wygląda na dane PrusaSlicera (presety użytkownika albo paczki producentów).
pub fn looks_like(dir: &Path) -> bool {
    ["print", "filament", "printer"].iter().any(|s| has_ini(&dir.join(s)))
        || has_ini(dir)
        || has_ini(&dir.join("vendor"))
}

fn has_ini(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|r| r.flatten().any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("ini"))))
        .unwrap_or(false)
}

/// Wersja z nazwy pliku (`2.5.19.ini`) do wyboru najnowszej.
fn version_of(path: &Path) -> Option<Vec<u32>> {
    let stem = path.file_stem()?.to_str()?;
    let parts: Option<Vec<u32>> = stem.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| p.len() >= 2)
}

impl OrcaLibrary {
    /// Wczytuje PrusaSlicera: paczki producentów z `system_dirs` (`*.ini`; w podkatalogach
    /// z plikami wersji – najnowszy) i presety użytkownika z katalogu danych.
    pub fn load_prusa(&mut self, system_dirs: &[PathBuf], data: Option<&Path>) {
        for dir in system_dirs {
            self.load_prusa_bundles(dir);
        }
        if let Some(d) = data {
            if d.join("vendor").is_dir() && !system_dirs.iter().any(|s| s == &d.join("vendor")) {
                self.load_prusa_bundles(&d.join("vendor"));
            }
            for (sub, kind) in [("printer", Kind::Machine), ("filament", Kind::Filament), ("print", Kind::Process)] {
                let Ok(entries) = std::fs::read_dir(d.join(sub)) else { continue };
                let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
                files.sort();
                for path in files.into_iter().filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ini"))) {
                    let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    match std::fs::read_to_string(&path)
                        .map_err(|e| e.to_string())
                        .and_then(|t| parse_ini(&t, &i18n::tr!("User"), true, Some(kind), &stem))
                    {
                        Ok((_, presets)) => presets.into_iter().for_each(|p| self.add(p)),
                        Err(e) => self.errors.push(format!("{}: {e}", path.display())),
                    }
                }
            }
        }
    }

    fn load_prusa_bundles(&mut self, dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        let mut bundles: Vec<PathBuf> = Vec::new();
        for path in entries {
            if path.is_dir() {
                // Repozytorium ustawień: <producent>/<wersja>.ini – tylko najnowsza.
                let newest = std::fs::read_dir(&path)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .filter_map(|p| version_of(&p).map(|v| (v, p)))
                    .filter(|(_, p)| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ini")))
                    .max_by(|a, b| a.0.cmp(&b.0));
                bundles.extend(newest.map(|(_, p)| p));
            } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("ini")) {
                bundles.push(path);
            }
        }
        for path in bundles {
            let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|t| parse_ini(&t, &stem, false, None, &stem))
            {
                Ok((vendor, presets)) => {
                    if let Some((name, version)) = vendor {
                        self.vendors.insert(name, version);
                    }
                    presets.into_iter().for_each(|p| self.add(p));
                }
                Err(e) => self.errors.push(format!("{}: {e}", path.display())),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ImportOptions, import};
    use super::*;
    use std::collections::HashMap;

    const BUNDLE: &str = r#"
# Paczka testowa
[vendor]
name = Acme3D
config_version = 1.2.3

[printer_model:ONE]
name = Acme One
variants = 0.4

[print:*common*]
perimeters = 2
fill_density = 15%
fill_pattern = gyroid
perimeter_speed = 60
external_perimeter_speed = 50%
first_layer_height = 0.2
ironing = 0
ironing_type = top
external_perimeters_first = 1
compatible_printers_condition = printer_notes=~/.*PRINTER_VENDOR_ACME.*/ and nozzle_diameter[0]==0.4

[print:0.20mm QUALITY @ACME]
inherits = *common*
layer_height = 0.2
first_layer_height = 125%
support_material_style = organic

[filament:*PLA*]
filament_type = PLA
temperature = 215
first_layer_temperature = 220
bed_temperature = 60
first_layer_bed_temperature = 65
extrusion_multiplier = 0.98
start_filament_gcode = "; PLA\nM900 K0.05"
filament_retract_length = nil
compatible_printers_condition = num_extruders==1 and printer_model=="ONE"

[filament:Acme PLA]
inherits = *PLA*
filament_vendor = Acme

[filament:Acme PLA other]
inherits = *PLA*
compatible_printers = "Someone Else"

[printer:*common*]
printer_technology = FFF
bed_shape = 0x0,250x0,250x210,0x210
max_print_height = 220
nozzle_diameter = 0.4
retract_length = 0.8
retract_lift = 0.2
gcode_flavor = marlin2
printer_notes = PRINTER_VENDOR_ACME\nPRINTER_MODEL_ONE
start_gcode = M104 S[first_layer_temperature]\nM140 S{first_layer_bed_temperature[0]}

[printer:Acme One 0.4]
inherits = *common*
printer_model = ONE
printer_variant = 0.4
"#;

    fn lib() -> OrcaLibrary {
        let mut lib = OrcaLibrary::default();
        let (v, presets) = parse_ini(BUNDLE, "x", false, None, "x").unwrap();
        assert_eq!(v, Some(("Acme3D".into(), "1.2.3".into())));
        presets.into_iter().for_each(|p| lib.add(p));
        lib
    }

    #[test]
    fn values_and_keys() {
        assert_eq!(value("0.4,0.4"), serde_json::json!(["0.4", "0.4"]));
        assert_eq!(value("0x0,250x0"), serde_json::json!(["0x0", "250x0"]));
        assert_eq!(value(r#""a";"b \"c\"""#), serde_json::json!(["a", "b \"c\""]));
        assert_eq!(value(r"G28\nG1 X0,Y0"), serde_json::json!("G28\nG1 X0,Y0"));
        assert_eq!(translate("perimeters", value("3")).unwrap().0, "wall_loops");
        assert_eq!(translate("brim_separation", value("0.1")).unwrap().0, "brim_object_gap");
        assert_eq!(translate("dont_support_bridges", value("1")).unwrap().0, "bridge_no_support");
        assert_eq!(translate("support_material_angle", value("45")).unwrap().0, "support_angle");
        assert_eq!(
            translate("support_material_bottom_interface_layers", value("-1")).unwrap().0,
            "support_interface_bottom_layers"
        );
        assert_eq!(translate("raft_layers", value("3")).unwrap().0, "raft_layers");
        // Druk po obiekcie.
        assert_eq!(translate("complete_objects", value("1")).unwrap(), ("print_sequence".into(), value("by object")));
        assert_eq!(translate("extruder_clearance_height", value("20")).unwrap().0, "extruder_clearance_height_to_rod");
        assert_eq!(translate("extruder_clearance_radius", value("45")).unwrap().0, "extruder_clearance_radius");
        assert_eq!(translate("between_objects_gcode", value("G92 E0")).unwrap().0, "printing_by_object_gcode");
        // Jedna wysokość głowicy PrusaSlicera = prowadnica i pokrywa (tylko ostatni obiekt wyższy).
        let (_, presets) =
            parse_ini("extruder_clearance_height = 20\nnozzle_diameter = 0.4\n", "v", true, Some(Kind::Machine), "p")
                .unwrap();
        assert_eq!(presets[0].config["extruder_clearance_height_to_rod"], value("20"));
        assert_eq!(presets[0].config["extruder_clearance_height_to_lid"], value("20"));
        assert_eq!(translate("pause_print_gcode", value("M601")).unwrap().0, "pause_gcode");
        assert_eq!(translate("color_change_gcode", value("M600")).unwrap().0, "color_change_gcode");
        assert_eq!(translate("template_custom_gcode", value("G4")).unwrap().0, "template_custom_gcode");
        assert_eq!(translate("wipe_into_infill", value("1")).unwrap().0, "flush_into_infill");
        assert_eq!(translate("wipe_tower_extruder", value("2")).unwrap().0, "wipe_tower_filament");
        assert_eq!(translate("wipe_into_objects", value("1")).unwrap().0, "flush_into_objects");
        assert_eq!(translate("wiping_volumes_matrix", value("0,140,140,0")).unwrap().0, "flush_volumes_matrix");
        assert_eq!(
            translate("wiping_volumes_extruders", value("70,70,40,30")).unwrap(),
            ("wiping_volumes_extruders".into(), serde_json::json!(["0", "100", "110", "0"]))
        );
        // Zapisana macierz ma pierwszeństwo przed objętościami ekstruderów (w każdej kolejności).
        for ini in [
            "wiping_volumes_extruders = 70,70,40,30\nwiping_volumes_matrix = 0,140,150,0\nlayer_height = 0.2\nwall_loops = 2\n",
            "wiping_volumes_matrix = 0,140,150,0\nwiping_volumes_extruders = 70,70,40,30\nlayer_height = 0.2\nwall_loops = 2\n",
        ] {
            let (_, presets) = parse_ini(ini, "v", true, Some(Kind::Process), "p").unwrap();
            assert_eq!(presets[0].config["flush_volumes_matrix"], serde_json::json!(["0", "140", "150", "0"]));
            assert!(!presets[0].config.contains_key("wiping_volumes_extruders"));
        }
        let (_, presets) = parse_ini(
            "wiping_volumes_extruders = 70,70,40,30\nlayer_height = 0.2\n",
            "v",
            true,
            Some(Kind::Process),
            "p",
        )
        .unwrap();
        assert_eq!(presets[0].config["flush_volumes_matrix"], serde_json::json!(["0", "100", "110", "0"]));
        // PrusaSlicer 2.7.3+ bez własnej macierzy: macierz pominięta (zostaje `prime_volume`).
        let (_, presets) = parse_ini(
            "wiping_volumes_use_custom_matrix = 0\nwiping_volumes_matrix = 0,140,140,0\nlayer_height = 0.2\n",
            "v",
            true,
            Some(Kind::Process),
            "p",
        )
        .unwrap();
        assert!(!presets[0].config.contains_key("flush_volumes_matrix"));
        assert!(translate("deretract_speed", value("0")).is_none());
        assert_eq!(translate("arc_fitting", value("emit_center")).unwrap(), ("enable_arc_fitting".into(), value("1")));
        assert_eq!(translate("retract_lift_top", value("Only on top")).unwrap().1, value("Top Only"));
        assert_eq!(translate("travel_ramping_lift", value("1")).unwrap().0, "z_hop_types");
        assert_eq!(translate("fuzzy_skin", value("all")).unwrap().1, serde_json::json!("allwalls"));
        assert_eq!(translate("fuzzy_skin_point_dist", value("0.8")).unwrap().0, "fuzzy_skin_point_distance");
        assert_eq!(
            translate("max_volumetric_extrusion_rate_slope_positive", value("200")).unwrap().0,
            "max_volumetric_extrusion_rate_slope"
        );
        assert_eq!(
            translate("max_volumetric_extrusion_rate_slope_negative", value("200")).unwrap().0,
            "max_volumetric_extrusion_rate_slope_negative"
        );
        assert_eq!(
            translate("perimeter_generator", value("arachne")).unwrap(),
            ("wall_generator".into(), value("arachne"))
        );
        assert_eq!(translate("min_bead_width", value("85%")).unwrap().0, "min_bead_width");
        assert!(translate("min_bead_width", value("0.3")).is_none());
        // Odchyłka przejść: także procent dyszy (wartość w mm byłaby 100× za duża).
        assert_eq!(
            translate("wall_transition_filter_deviation", value("25%")).unwrap().0,
            "wall_transition_filter_deviation"
        );
        assert!(translate("wall_transition_filter_deviation", value("0.1")).is_none());
    }

    #[test]
    fn bundle_import() {
        let lib = lib();
        let printers = lib.printers();
        assert_eq!(printers.len(), 1);
        assert_eq!(printers[0].app, App::Prusa);
        assert_eq!(printers[0].vendor, "Acme3D");
        assert!(lib.compatible(Kind::Filament, "Acme PLA", "Acme One 0.4"));
        assert!(!lib.compatible(Kind::Filament, "Acme PLA other", "Acme One 0.4"));
        assert!(lib.compatible(Kind::Process, "0.20mm QUALITY @ACME", "Acme One 0.4"));

        let schema = config::Schema::builtin();
        let opts = ImportOptions { printers: vec!["Acme One 0.4".into()], ..Default::default() };
        let r = import(&lib, schema, &opts, &HashMap::new());
        assert!(r.report.errors.is_empty(), "{:?}", r.report.errors);
        let ids: Vec<&str> = r.presets.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["prusa.printer.acme_one_0_4", "prusa.filament.acme_pla", "prusa.process.0_20mm_quality_acme"]);
        let pr = &r.presets[0];
        assert!(pr.tags.contains(&"source:prusaslicer".to_string()));
        assert_eq!(pr.settings["bed_size_x"], 250.0);
        assert_eq!(pr.settings["z_hop"], 0.2);
        assert_eq!(
            pr.settings["start_gcode"],
            "M104 S{first_layer_temperature}\nM140 S{first_layer_bed_temperature[0]}"
        );
        let fil = &r.presets[1];
        assert_eq!(fil.settings["nozzle_temperature"].as_f64(), Some(215.0));
        assert_eq!(fil.settings["bed_temperature_initial_layer"].as_f64(), Some(65.0));
        assert_eq!(fil.settings["filament_flow_ratio"], 0.98);
        assert_eq!(fil.settings["filament_start_gcode"], "; PLA\nM900 K0.05");
        assert!(fil.overrides.is_empty());
        assert_eq!(fil.compatible.as_deref(), Some("has_tag('prusa:acme_one_0_4')"));
        let pc = &r.presets[2];
        assert_eq!(pc.settings["wall_loops"].as_f64(), Some(2.0));
        assert_eq!(pc.settings["sparse_infill_pattern"], "gyroid");
        assert_eq!(pc.settings["outer_wall_speed"].as_f64(), Some(30.0));
        assert_eq!(pc.settings["ironing_type"], "none");
        assert_eq!(pc.settings["wall_sequence"], "outer_inner");
        assert_eq!(pc.settings["support_type"], "tree");
        assert_eq!(pc.settings["initial_layer_height"], 0.25);
        assert!(r.report.warnings.is_empty(), "{:?}", r.report.warnings);
    }

    #[test]
    fn user_files_without_vendor_bundle() {
        // Preset użytkownika: pełne ustawienia, rodzic z niezainstalowanej paczki.
        let text = "inherits = Original Prusa MK4S 0.4 nozzle\nbed_shape = 0x0,250x0,250x210,0x210\nprinter_model = MK4S\nnozzle_diameter = 0.4\nprinter_technology = FFF\n";
        let (_, p) = parse_ini(text, "Użytkownik", true, Some(Kind::Machine), "Moja MK4S").unwrap();
        let mut lib = OrcaLibrary::default();
        p.into_iter().for_each(|p| lib.add(p));
        assert_eq!(lib.printers().len(), 1);
        assert!(lib.flatten(Kind::Machine, "Moja MK4S").is_ok());

        // Pełny eksport konfiguracji: wszystkie trzy rodzaje.
        let text = "layer_height = 0.2\nperimeters = 3\nfill_density = 20%\ntemperature = 210\nfilament_type = PETG\nbed_shape = 0x0,200x0,200x200,0x200\n";
        let (_, p) = parse_ini(text, "Plik", true, None, "config").unwrap();
        let kinds: Vec<Kind> = p.iter().map(|p| p.kind).collect();
        assert_eq!(kinds, [Kind::Machine, Kind::Filament, Kind::Process]);
    }
}
