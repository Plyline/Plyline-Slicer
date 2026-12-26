// SPDX-License-Identifier: AGPL-3.0-or-later
//! Generator G-code: ścieżki z silnika cięcia + konfiguracja → tekst G-code,
//! z retrakcjami, z-hopem, chłodzeniem, przyspieszeniami i estymacją czasu.

mod accessory;
pub mod adaptive_pa;
pub mod arc;
pub mod bed;
pub mod estimate;
mod fan;
pub mod imex;
pub mod lift;
pub mod objects;
pub mod package;
pub mod post_process;
mod pressure_eq;
pub mod prusa;
pub mod small_area;
pub mod template;
pub mod thumbnail;

use config::{ResolvedConfig, Value};
use core_geom::{Point, unscaled};
use estimate::{Block, Limits, block_times};
use lift::{LiftCfg, LiftKind, TopCells};
use objects::ObjectInfo;
use serde::Serialize;
use slicer::{ExtrusionPath, LayerToolpaths, Role, SliceResult};
use std::collections::{HashMap, VecDeque};
use std::f64::consts::PI;
use std::fmt::Write as _;
use std::sync::Arc;
use template::TemplateContext;

/// Liczba z `decimals` miejscami, bez końcowych zer (`12.500` → `12.5`).
pub(crate) fn num(v: f64, decimals: usize) -> String {
    let s = format!("{v:.decimals$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if s == "-0" { "0".into() } else { s }
}

#[derive(Debug, Clone, Default)]
pub struct JobInfo {
    pub printer: String,
    pub filament: String,
    pub process: String,
    /// Obiekty płyty (nazwa + obrys XY) do etykiet `EXCLUDE_OBJECT` / `M486`.
    pub objects: Vec<ObjectInfo>,
    /// Cała płyta we współrzędnych drukarki – do miniatur.
    pub mesh: Option<Arc<mesh::TriangleMesh>>,
    /// Akcje na warstwach z suwaka warstw (pauza, zmiana koloru, własny G-code); przejścia na
    /// inny filament są już w ścieżkach (silnik cięcia, [`slicer::slice_plate`]).
    pub layer_actions: Vec<slicer::LayerAction>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PrintStats {
    pub time_s: f64,
    pub filament_mm: f64,
    pub filament_cm3: f64,
    pub filament_g: f64,
    /// Koszt całkowity: filament i czas pracy drukarki (`time_cost`).
    pub cost: f64,
    /// W tym koszt czasu pracy drukarki (Orca `time_cost` × godziny).
    pub time_cost: f64,
    pub layers: usize,
    pub layer_times: Vec<f64>,
    /// Czas i filament w podziale na typ linii (kolejność: od największego czasu).
    pub roles: Vec<RoleStat>,
    /// Czas ruchów jałowych, retrakcji i zmian Z [s].
    pub travel_s: f64,
    /// Zużycie każdego filamentu (indeks = numer filamentu od 0); puste przy jednym filamencie.
    pub extruders: Vec<ExtruderStat>,
    /// Liczba zmian filamentu.
    pub tool_changes: usize,
    /// Filament zużyty na płukanie przy zmianach (wieża, obiekty, sama drukarka).
    pub purge: PurgeStats,
    /// Zużycie w podziale na kolory, gdy wydruk ma zmiany koloru (`M600`) z suwaka warstw –
    /// kolejno dla każdego filamentu: kolor początkowy, potem po każdej zmianie.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<ColorStat>,
}

/// Zużycie jednego koloru filamentu między zmianami koloru.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ColorStat {
    /// Filament (od 0).
    pub extruder: usize,
    /// Kolor `#RRGGBB`.
    pub color: String,
    /// Numer warstwy (od 0), od której drukuje ten kolor.
    pub from_layer: usize,
    pub filament_mm: f64,
    pub filament_g: f64,
}

/// Filament zużyty na płukanie dyszy przy zmianach filamentu [mm filamentu, g].
#[derive(Debug, Clone, Default, Serialize)]
pub struct PurgeStats {
    /// Wieża czyszcząca (z rammingiem i obwodem wieży).
    pub tower_mm: f64,
    pub tower_g: f64,
    /// Wypłukane w wypełnienie, podpory i obiekty ofiarne (nie jest odpadem).
    pub objects_mm: f64,
    pub objects_g: f64,
    /// Wypłukane przez samą drukarkę w G-code zmiany (Bambu `flush_length`).
    pub nozzle_mm: f64,
    pub nozzle_g: f64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ExtruderStat {
    pub filament_mm: f64,
    pub filament_g: f64,
    pub cost: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RoleStat {
    pub role: Role,
    pub time_s: f64,
    pub filament_mm: f64,
}

#[derive(Debug, Clone)]
pub struct GcodeOutput {
    /// Pusty przy błędzie blokującym. Przed zapisem użyj `checked`.
    pub text: String,
    error: Option<String>,
    pub stats: PrintStats,
    pub warnings: Vec<String>,
    /// Rzeczywista prędkość ekstruzji każdej ścieżki [mm/s] (po spowolnieniach), warstwa po warstwie.
    pub path_speeds: Vec<Vec<f64>>,
    /// Prędkości [mm/s] odcinków ścieżek zmienionych wygładzaniem przepływu
    /// (`max_volumetric_extrusion_rate_slope`): na warstwę, na ścieżkę jedna na odcinek (pusta
    /// lista = cała ścieżka z prędkością `path_speeds`).
    pub path_seg_speeds: Vec<Vec<Vec<f32>>>,
    /// Zadana temperatura dyszy [°C] w chwili drukowania każdej ścieżki (pierwsza warstwa,
    /// filament, zakresy wysokości / wieża temperatur), warstwa po warstwie.
    pub path_temps: Vec<Vec<u16>>,
    /// Miejsca retrakcji (x, y [mm]) warstwa po warstwie – do pokazania w podglądzie.
    pub retractions: Vec<Vec<[f32; 2]>>,
    /// Prędkość typu linii z ustawień [mm/s] (przed nawisami, pierwszą warstwą, chłodzeniem
    /// i limitem przepływu) – każda ścieżka, warstwa po warstwie.
    pub path_nominal: Vec<Vec<f64>>,
    /// Co ograniczyło prędkość każdej ścieżki (ograniczenie, które obniżyło ją najbardziej).
    pub path_reasons: Vec<Vec<SlowReason>>,
    /// Spowolnienie warstw przez minimalny czas warstwy (chłodzenie).
    pub layer_slowdown: Vec<LayerSlowdown>,
    /// Temperatura stołu wydruku [°C]: (od drugiej warstwy, pierwsza warstwa) – płyta
    /// i `bed_temperature_formula` (do metadanych pakietów).
    pub bed_temps: (i64, i64),
}

impl GcodeOutput {
    /// Odrzuca niekompletny lub niewykonalny wynik przed zapisem, pakowaniem i wysyłką.
    pub fn checked(self) -> Result<Self, String> {
        match self.error {
            Some(error) => Err(error),
            None => Ok(self),
        }
    }
}

/// Powód, dla którego ścieżka drukuje się wolniej niż prędkość jej typu linii z ustawień.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum SlowReason {
    /// Prędkość z ustawień (bez ograniczeń).
    #[default]
    None = 0,
    /// Prędkość pierwszej warstwy (`initial_layer_speed`).
    FirstLayer = 1,
    /// Minimalny czas warstwy (`slow_down_layer_time`, `slow_down_min_speed`).
    LayerTime = 2,
    /// Maksymalny przepływ objętościowy filamentu (`filament_max_volumetric_speed`).
    VolumetricFlow = 3,
    /// Prędkości nawisów ścian.
    Overhang = 4,
    /// Małe obwody – pętle ścian o promieniu do `small_perimeter_threshold`
    /// (`small_perimeter_speed`).
    SmallPerimeter = 5,
    /// Omijanie pasma rezonansu zewnętrznych ścian (`resonance_avoidance`).
    Resonance = 6,
    /// Stopniowe przyspieszanie pierwszych warstw (`slow_down_layers`).
    SlowDownLayers = 7,
}

/// Spowolnienie jednej warstwy przez chłodzenie.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct LayerSlowdown {
    /// Mnożnik prędkości ekstruzji (1 = bez spowolnienia).
    pub factor: f64,
    /// Czas warstwy przy pełnej prędkości [s] (przed spowolnieniem).
    pub time_unslowed_s: f64,
    /// Najmocniejszy wentylator warstwy [%] (0–100), z wentylatorem nawisów na mostach.
    pub fan: f64,
    /// Najmocniejszy dodatkowy (boczny) wentylator warstwy [%], z podbiciem na nawisach;
    /// `None`, gdy drukarka go nie ma (`auxiliary_fan`).
    pub aux_fan: Option<f64>,
}

pub fn format_time(s: f64) -> String {
    let s = s.round() as u64;
    let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}h {m}m {sec}s")
    } else if m > 0 {
        format!("{m}m {sec}s")
    } else {
        format!("{sec}s")
    }
}

/// Krótki czas jak w nazwach plików OrcaSlicera (`short_time`): „1d2h3m”, „2h5m”, „7m”, „40s”.
pub fn short_time(s: f64) -> String {
    let s = s.max(0.0).round() as u64;
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    if d > 0 {
        format!("{d}d{h}h{m}m")
    } else if h > 0 {
        format!("{h}h{m}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{s}s")
    }
}

/// Statystyki wydruku jako zmienne szablonów (OrcaSlicer `PrintStatistics::config`):
/// dostępne w `file_start_gcode` i w szablonie nazwy pliku (`filename_format`).
pub fn print_stat_vars(stats: &PrintStats) -> Vec<(&'static str, Value)> {
    let per_g: Vec<Value> = stats.extruders.iter().map(|e| Value::Float(e.filament_g)).collect();
    // Składowe czasu jak w szablonach Flashforge/Creality z OrcaSlicera (`{print_time_day}d {print_time_hour}h…`).
    let total = stats.time_s.max(0.0).round() as i64;
    vec![
        ("print_time_total_sec", Value::Int(total)),
        ("print_time_day", Value::Int(total / 86_400)),
        ("print_time_hour", Value::Int(total % 86_400 / 3_600)),
        ("print_time_minute", Value::Int(total % 3_600 / 60)),
        ("print_time_sec", Value::Int(total % 60)),
        ("used_filament_length", Value::Float(stats.filament_mm / 1000.0)),
        ("print_time", Value::Str(short_time(stats.time_s))),
        ("normal_print_time", Value::Str(short_time(stats.time_s))),
        ("silent_print_time", Value::Str(short_time(stats.time_s))),
        ("used_filament", Value::Float(stats.filament_mm / 1000.0)),
        ("extruded_volume", Value::Float(stats.filament_cm3 * 1000.0)),
        ("total_weight", Value::Float(stats.filament_g)),
        ("total_cost", Value::Float(stats.cost)),
        ("total_toolchanges", Value::Int(stats.tool_changes as i64)),
        ("total_layer_count", Value::Int(stats.layers as i64)),
        ("total_wipe_tower_filament", Value::Float(stats.purge.tower_mm)),
        ("extruded_weight", Value::List(if per_g.is_empty() { vec![Value::Float(stats.filament_g)] } else { per_g })),
    ]
}

/// Dane do nazwy pliku G-code (`filename_format`).
#[derive(Debug, Clone, Default)]
pub struct OutputName<'a> {
    /// Nazwa pierwszego modelu z rozszerzeniem (np. „kostka.stl”).
    pub input_filename: &'a str,
    /// Numer płyty od 1 i jej nazwa (pusta, gdy bez nazwy).
    pub plate_number: usize,
    pub plate_name: &'a str,
    pub num_objects: usize,
}

/// Nazwa pliku G-code z szablonu `filename_format` (jak OrcaSlicer `Print::output_filename`):
/// zmienne `input_filename_base`, `input_filename`, `plate_number`, `plate_name`,
/// `num_objects`, `num_filaments`, `filament_name`, statystyki wydruku (`print_time`,
/// `used_filament`, `total_weight`…), ustawienia (`filament_type[initial_tool]`,
/// `layer_height`…) i data (`year`, `timestamp`…). Pusta nazwa (albo błąd w szablonie) – nazwa
/// modelu; wynik zawsze przez [`safe_file_name`]. Zwraca nazwę i błędy szablonu.
pub fn output_filename(
    cfg: &ResolvedConfig,
    result: &SliceResult,
    stats: &PrintStats,
    name: &OutputName,
) -> (String, Vec<String>) {
    let base = model_base(name.input_filename);
    let base = if base.trim().is_empty() { "plyline" } else { base };
    let tpl = cfg.get("filename_format").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let tpl = if tpl.trim().is_empty() { "{input_filename_base}.gcode".to_string() } else { tpl };
    let mut extra = orca_variables(result, cfg, zone_shift(cfg));
    let first = result.initial_extruder() as i64;
    let filament_name = cfg
        .get_for("filament_settings_id", result.initial_extruder())
        .and_then(|r| r.value.as_str().map(str::to_string))
        .unwrap_or_default();
    let n_fil = cfg.extruders.max(1) as i64;
    let vars: Vec<(&str, Value)> = vec![
        ("input_filename_base", Value::Str(base.to_string())),
        ("input_filename", Value::Str(name.input_filename.to_string())),
        ("plate_number", Value::Int(name.plate_number.max(1) as i64)),
        ("plate_name", Value::Str(name.plate_name.to_string())),
        ("num_objects", Value::Int(name.num_objects as i64)),
        ("num_instances", Value::Int(name.num_objects as i64)),
        ("num_filaments", Value::Int(n_fil)),
        ("num_extruders", Value::Int(n_fil)),
        ("initial_tool", Value::Int(first)),
        ("initial_extruder", Value::Int(first)),
        // Orca: nazwa filamentu do „@” (bez dopisku drukarki).
        ("filament_name", Value::Str(filament_name.split('@').next().unwrap_or_default().trim().to_string())),
        ("model_name", Value::Str(base.to_string())),
        // PrusaSlicer: typy używanych filamentów (`printing_filament_types`, np. „PLA,PETG”).
        ("printing_filament_types", Value::Str(filament_types(cfg, result))),
        ("version", Value::Str(env!("CARGO_PKG_VERSION").to_string())),
    ];
    for (k, v) in vars.into_iter().chain(print_stat_vars(stats)) {
        extra.insert(k.to_string(), v);
    }
    let (text, errors) = template::render(&tpl, &TemplateContext { cfg, extra });
    // Błąd w szablonie albo pusta nazwa – nazwa modelu (też oczyszczana niżej).
    let raw = if errors.is_empty() && !text.trim().is_empty() { text } else { base.to_string() };
    let out = safe_file_name(&raw);
    (out, errors)
}

/// Typy używanych filamentów bez powtórzeń, rozdzielone przecinkami.
fn filament_types(cfg: &ResolvedConfig, result: &SliceResult) -> String {
    let mut types: Vec<String> = Vec::new();
    for e in result.used_extruders() {
        if let Some(t) = cfg.get_for("filament_type", e).and_then(|r| r.value.as_str().map(str::to_string))
            && !types.contains(&t)
        {
            types.push(t);
        }
    }
    types.join(",")
}

/// Nazwa modelu bez rozszerzenia pliku modelu (`stl`, `3mf`, `obj`, `step`, `stp`, `amf`, `ply`);
/// inne kropki zostają („part_v1.2.stl” → „part_v1.2”, „part_v1.2” → „part_v1.2”).
fn model_base(name: &str) -> &str {
    const EXT: [&str; 7] = ["stl", "3mf", "obj", "step", "stp", "amf", "ply"];
    match name.rsplit_once('.') {
        Some((b, e)) if EXT.iter().any(|x| x.eq_ignore_ascii_case(e)) => b,
        _ => name,
    }
}

/// Najdłuższa nazwa pliku G-code (bez rozszerzenia) [znaki].
const MAX_FILE_STEM: usize = 200;

/// Nazwa pliku bezpieczna w Windows, macOS i Linuksie: znaki niedozwolone i sterujące → „_”,
/// bez kropek i spacji na końcu i bez kropki na początku, nazwy zarezerwowane Windows (`CON`,
/// `NUL`, `COM1`… – także z rozszerzeniem) poprzedzone „_”, najwyżej [`MAX_FILE_STEM`] znaków
/// przed rozszerzeniem; bez rozszerzenia (litery i cyfry, od litery – „0.2mm” to nie
/// rozszerzenie) dopisywane `.gcode`.
pub fn safe_file_name(raw: &str) -> String {
    let mut out: String =
        raw.trim()
            .chars()
            .map(|c| {
                if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                    '_'
                } else {
                    c
                }
            })
            .collect();
    out = out.trim_end_matches(['.', ' ']).trim_start().to_string();
    let ext_at = out.rfind('.').filter(|&i| {
        let e = &out[i + 1..];
        i > 0 && e.starts_with(|c: char| c.is_ascii_alphabetic()) && e.chars().all(|c| c.is_ascii_alphanumeric())
    });
    let (stem, ext) = match ext_at {
        Some(i) => (out[..i].to_string(), out[i..].to_string()),
        None => (out.clone(), ".gcode".to_string()),
    };
    let mut stem: String = stem.chars().take(MAX_FILE_STEM).collect();
    stem = stem.trim_end_matches(['.', ' ']).to_string();
    if stem.is_empty() {
        stem = "plyline".into();
    }
    if stem.starts_with('.') {
        stem.insert(0, '_');
    }
    // Windows: nazwa urządzenia przed pierwszą kropką, bez względu na wielkość liter.
    let device = stem.split('.').next().unwrap_or_default().trim_end().to_ascii_lowercase();
    let reserved = matches!(device.as_str(), "con" | "prn" | "aux" | "nul")
        || ((device.starts_with("com") || device.starts_with("lpt"))
            && device.len() == 4
            && device.as_bytes()[3].is_ascii_digit()
            && device.as_bytes()[3] != b'0');
    if reserved {
        stem.insert(0, '_');
    }
    stem + &ext
}

/// Polecenie pressure advance w składni oprogramowania drukarki; `tool` – konkretna głowica
/// (Orca `GCodeWriter::set_pressure_advance`: Klipper `EXTRUDER=extruderN`, RRF `M572 D`,
/// Marlin `M900 T`).
fn pa_command(flavor: &str, pa: f64, tool: Option<usize>) -> String {
    let v = num(pa, 4);
    match (flavor, tool) {
        ("klipper", None) => format!("SET_PRESSURE_ADVANCE ADVANCE={v}"),
        ("klipper", Some(0)) => format!("SET_PRESSURE_ADVANCE ADVANCE={v} EXTRUDER=extruder"),
        ("klipper", Some(t)) => format!("SET_PRESSURE_ADVANCE ADVANCE={v} EXTRUDER=extruder{t}"),
        ("reprapfirmware", t) => format!("M572 D{} S{v}", t.unwrap_or(0)),
        ("prusa", None) => format!("M572 S{v}"),
        ("prusa", Some(t)) => format!("M572 D{t} S{v}"),
        (_, Some(t)) => format!("M900 K{v} T{t}"),
        _ => format!("M900 K{v}"),
    }
}

/// Ustawienia odczytane raz z konfiguracji.
struct S {
    flavor: String,
    relative_e: bool,
    /// Przesunięcie wszystkich ruchów w Z [mm] (`z_offset`).
    z_offset: f64,
    /// Numery linii `N…` przed poleceniami (`gcode_add_line_number`).
    line_numbers: bool,
    /// Bez `M73 P… R…` (postęp i czas do końca, `disable_m73`).
    no_m73: bool,
    /// Tryb wazy: przepływ na początku warstwy przejściowej i na końcu ostatniej pętli
    /// (`spiral_starting_flow_ratio`, `spiral_finishing_flow_ratio`).
    spiral_start_flow: f64,
    spiral_finish_flow: f64,
    /// Wygładzanie spirali wazy także w XY (`spiral_mode_smooth`): największe przesunięcie
    /// punktu [mm] (`spiral_mode_max_xy_smoothing`; None = wyłączone).
    spiral_smooth: Option<(f64, f64)>,
    /// Wygładzanie zmian przepływu (`max_volumetric_extrusion_rate_slope` > 0).
    pe: Option<pressure_eq::PeConfig>,
    t_bed: i64,
    t_bed0: i64,
    /// Wentylator na nawisy i mosty włączany tyle sekund wcześniej (`fan_speedup_time`).
    fan_speedup: f64,
    /// Wcześniej włączane tylko na nawisy (`fan_speedup_overhangs`); inaczej każde podniesienie
    /// wentylatora w warstwie (warstwa łącząca podpór, prasowanie, mosty wewnętrzne).
    fan_speedup_overhangs_only: bool,
    /// Rozruch wentylatora (`fan_kickstart`) [s]: przy podniesieniu najpierw 100%, docelowa
    /// prędkość po tylu sekundach ruchów.
    fan_kickstart: f64,
    /// Stopniowe przyspieszanie od prędkości pierwszej warstwy przez tyle warstw
    /// (`slow_down_layers`).
    slow_down_layers: usize,
    /// Retrakcja w firmware (`use_firmware_retraction`): `G10` / `G11`.
    firmware_retract: bool,
    /// Dodatkowy (boczny) wentylator części (`auxiliary_fan`), wentylator wyciągowy
    /// (`support_air_filtration`) i sterowanie temperaturą komory (`support_chamber_temp_control`).
    aux: Option<accessory::FanCmd>,
    exhaust: Option<accessory::FanCmd>,
    chamber: Option<accessory::ChamberCmd>,
    /// Nazwa wentylatora komory w Klipperze (`chamber_fan_name`, do rozpoznania
    /// `SET_TEMPERATURE_FAN_TARGET` w G-code startowym).
    chamber_fan: String,
    /// Prędkość ścian nad podwiniętymi krawędziami nawisów (`overhang_4_4_speed`; 0 = połowa
    /// prędkości typu linii).
    curl_speed: f64,
    /// Z-hop: wysokość, rodzaj i warunki (filament 1).
    retract_min_travel: f64,
    retract_layer_change: bool,
    speed: HashMap<Role, f64>,
    /// Prędkości ścian według stopnia nawisu 1…5 (0 = bez zmiany; 5 = most), gdy włączone.
    overhang_speed: Option<[f64; 5]>,
    first_speed: f64,
    /// Pierwsza warstwa: linie inne niż ściany, brim i skirt (`initial_layer_infill_speed`).
    first_infill_speed: f64,
    /// Prędkość skirtu na wszystkich warstwach (`skirt_speed`, 0 = jak pierwsza warstwa).
    skirt_speed: f64,
    /// Małe obwody: (prędkość, największa długość pętli [mm]) – gdy `small_perimeter_threshold` > 0.
    small_perimeter: Option<(f64, f64)>,
    /// Omijanie rezonansu zewnętrznych ścian: (dolna, górna prędkość pasma) [mm/s].
    resonance: Option<(f64, f64)>,
    travel_speed: f64,
    /// Ruchy jałowe na pierwszej warstwie (`initial_layer_travel_speed`).
    first_travel_speed: f64,
    /// Prędkość ruchów w Z (`travel_speed_z`, 0 = `machine_max_speed_z`).
    travel_speed_z: f64,
    /// Wycieranie z prędkością ostatniej linii (`role_based_wipe_speed`).
    role_wipe: bool,
    accel_default: f64,
    accel_outer: f64,
    accel_inner: f64,
    accel_top: f64,
    accel_bridge: f64,
    accel_sparse: f64,
    accel_solid: f64,
    accel_travel: f64,
    accel_first: f64,
    /// Przyspieszenie ruchów jałowych pierwszej warstwy (`initial_layer_travel_acceleration`).
    accel_first_travel: f64,
    /// Jerk na typ linii (None = `default_jerk` 0 – bez ustawiania).
    jerk: Option<Jerk>,
    /// Klipper: `ACCEL_TO_DECEL` jako ułamek przyspieszenia (`accel_to_decel_enable`,
    /// `accel_to_decel_factor`).
    accel_to_decel: Option<f64>,
    /// Marlin: odchylenie złącza na pierwszej warstwie (`default_junction_deviation`) i limit
    /// maszyny (`machine_max_junction_deviation`) [mm].
    junction_deviation: f64,
    machine_junction_deviation: f64,
    /// Limity maszyny: przyspieszenie retrakcji (`M204 R`), min. prędkość ekstruzji i ruchów
    /// jałowych (`M205 S T`).
    machine_accel_retract: f64,
    min_extruding_rate: f64,
    min_travel_rate: f64,
    /// Mnożniki przepływu procesu (`print_flow_ratio`, …).
    flow: FlowRatios,
    /// Prędkość wycierania jako ułamek prędkości przejazdu.
    wipe_speed: f64,
    /// Limity maszyny (jerk / square corner velocity…) zapisywane na początku G-code.
    emit_limits: bool,
    square_corner_velocity: f64,
    min_cruise_ratio: f64,
    machine_accel_extrude: f64,
    machine_accel_travel: f64,
    bridge_flow: f64,
    internal_bridge_flow: f64,
    max_speed_z: f64,
    limits: Limits,
    start: String,
    end: String,
    before_layer: String,
    after_layer: String,
    /// Po ostatniej warstwie przejazd w poziomie poza obrys wydruku (przed G-code końcowym).
    end_move_away: bool,
    /// Stół: (min x, min y, max x, max y) i czy okrągły (wtedy wpisany w ten prostokąt).
    bed: ([f64; 4], bool),
    label_objects: bool,
    /// Przepływ prasowania (ułamek zwykłego).
    ironing_flow: f64,
    /// Ustawienia każdego filamentu (ekstrudera).
    tools: Vec<Tool>,
    /// Jedna dysza dla wszystkich filamentów (AMS, MMU, CFS).
    single_nozzle: bool,
    toolchange: String,
    /// G-code zmiany sam płucze dyszę (używa `flush_length`) – płukanie liczone do zużycia.
    toolchange_flushes: bool,
    /// G-code zmiany płucze odcinkami `flush_length_1` … `flush_length_4` (Bambu) – zużycie to
    /// suma odcinków (0, gdy objętość jest mniejsza niż pół odcinka).
    toolchange_segments: bool,
    /// Zapobieganie wyciekom przy osobnych dyszach: zmiana temperatury nieużywanej dyszy [°C]
    /// (PrusaSlicer / Orca `ooze_prevention`, `standby_temperature_delta`).
    ooze: Option<i64>,
    /// Czas zmiany filamentu [s] (wyładowanie + ładowanie).
    toolchange_time: f64,
    /// Dopasowanie łuków G2/G3: tolerancja [mm] (None = wyłączone).
    arc_tol: Option<f64>,
    /// Kompensacja przepływu krótkich ścieżek pełnego wypełnienia (None = wyłączona).
    small_area: Option<small_area::FlowModel>,
    /// Wyciąganie filamentu po rammingu (PrusaSlicer `cooling_tube_retraction`,
    /// `cooling_tube_length`, `parking_pos_retraction`, `extra_loading_move`) [mm].
    cooling_tube_retraction: f64,
    cooling_tube_length: f64,
    parking_pos_retraction: f64,
    extra_loading_move: f64,
    /// G-code na samym początku pliku (Orca `file_start_gcode`).
    file_start: String,
    /// G-code zdjęcia poklatkowego w każdej warstwie (Orca `time_lapse_gcode`; nie dla Bambu –
    /// tam nagrywa firmware) i czy na końcu warstwy (drukarki z ruchomym stołem, Orca `psI3`).
    timelapse: String,
    timelapse_at_end: bool,
    /// G-code między obiektami przy druku po obiekcie (Orca `printing_by_object_gcode`,
    /// PrusaSlicer `between_objects_gcode`).
    by_object: String,
    /// G-code przy każdej zmianie typu linii (Orca `change_extrusion_role_gcode`).
    role_gcode: String,
    /// Ręczna zmiana filamentu: bez poleceń `T` (Orca `manual_filament_change`).
    manual_change: bool,
    /// G-code akcji z suwaka warstw: pauza, zmiana koloru i szablon własnego G-code.
    pause: String,
    color_change: String,
    template_custom: String,
    /// Wyższy prąd silnika ekstrudera w czasie rammingu (`high_current_on_filament_swap`):
    /// polecenie ustawienia prądu (`M907 E` / `M906 E`; None = wyłączone albo Klipper).
    trimpot: Option<&'static str>,
    /// Orca `enable_tower_interface_cooldown_during_tower`: powrót do zwykłej temperatury od
    /// razu po osiągnięciu temperatury styku (wieża drukowana w czasie stygnięcia).
    tower_cooldown: bool,
    /// Drukarka IDEX/IQEX: wybrany tryb i strefy stołu (None = zwykła drukarka).
    imex: Option<ImexRun>,
    /// Głowice pomocnicze trybu równoległego IDEX: (fizyczny numer, filament) – bez zmian
    /// narzędzia, temperatury i PA ustawiane jawnie.
    imex_heads: Vec<(usize, usize)>,
    /// Przesunięcie współrzędnych G-code każdego narzędzia [mm]: −`extruder_offset` (Orca
    /// `GCode::point_to_gcode`) i −środek strefy głównej przy strefach firmware IDEX.
    shift: Vec<(f64, f64)>,
    /// Przesunięcie strefy IDEX (strefy firmware): środek strefy głównej → (0, 0); także dla
    /// `EXCLUDE_OBJECT` i zmiennych obszaru pierwszej warstwy (Orca `translate_to_print_space`).
    zone_shift: (f64, f64),
    /// Fizyczna głowica (grzałka) każdego filamentu: `physical_extruder_map` na drukarkach IDEX
    /// (Orca `imex_physical_heater_for`), inaczej ten sam numer. Polecenie `T` zostaje numerem
    /// filamentu (Orca `GCodeWriter::toolchange`); `M104/M109 T`, PA trybu równoległego
    /// i `extruder_offset` – numerem głowicy.
    heads: Vec<usize>,
    /// Ostrzeżenia z odczytu ustawień (np. nieczytelne `extruder_offset`).
    notes: Vec<String>,
    /// Nagrywanie poklatkowe (Orca `timelapse_type`): −1 brak, 0 tradycyjne, 1 płynne.
    timelapse_type: i64,
    /// Orca `farthest_point_timelapse` (tylko tradycyjne, drukarki bez ruchomego stołu): zdjęcie
    /// w najdalszym od kamery (0, 0) punkcie warstwy, w trakcie druku.
    farthest_photo: bool,
    /// Bambu Lab: skanowanie pierwszej warstwy przed drugą (`scan_first_layer`, `M976 S1 P1`).
    scan_first_layer: bool,
    /// Wznawianie po zaniku zasilania (Orca `enable_power_loss_recovery`): polecenie (`M1003` –
    /// Bambu Lab, `M413` – Marlin) i włączenie; None – zostaje ustawienie drukarki.
    power_loss: Option<(&'static str, bool)>,
    /// G-code wykrywania oblepienia dyszy (Orca `wrapping_detection_gcode` przy
    /// `enable_wrapping_detection`); pusty – wyłączone.
    wrapping: String,
    /// Wcześniejsze grzanie następnej dyszy (Orca `preheat_time`, `preheat_steps`).
    preheat: Option<Preheat>,
    /// Koszt godziny pracy drukarki (`time_cost`).
    time_cost: f64,
    /// Ograniczenie przyspieszenia Y od masy wydruku (Orca `machine_max_force_Y` [N],
    /// `machine_bed_mass_Y` [g]) i najmniejsze `machine_max_acceleration_y`.
    mass_accel: Option<(f64, f64)>,
    accel_y_limit: f64,
}

/// Wcześniejsze grzanie dyszy przed zmianą narzędzia (Orca `GCodeProcessor`, `process_line_T`):
/// czas [s], liczba kroków i Prusa XL (`M104.1` z czasem do użycia).
#[derive(Debug, Clone, Copy)]
struct Preheat {
    time: f64,
    steps: usize,
    xl: bool,
    /// RepRapFirmware: `G10 S<temp> P<głowica>` zamiast `M104` (Orca `GCodeWriter::set_temperature`).
    rrf: bool,
}

/// Tryb IDEX/IQEX wydruku.
struct ImexRun {
    imex: imex::Imex,
    active: imex::Active,
    layout: Option<imex::ZoneLayout>,
}

/// Jerk na typ linii jak w Orca (`default_jerk`, `outer_wall_jerk`, …; 0 w typie = domyślny).
#[derive(Debug, Clone, Copy)]
struct Jerk {
    default: f64,
    outer: f64,
    inner: f64,
    infill: f64,
    top: f64,
    first: f64,
    travel: f64,
    /// Limity maszyny X, Y (gdy zapisywane do G-code) – jerk nie większy; Z i E do `M205`
    /// drukarek Bambu.
    max_xy: Option<(f64, f64)>,
    ze: (f64, f64),
}

/// Mnożniki przepływu procesu jak w Orca (`GCode::extrusion_mm3_per_mm`).
#[derive(Debug, Clone)]
struct FlowRatios {
    print: f64,
    top: f64,
    bottom: f64,
    /// Mnożniki innych typów linii (`set_other_flow_ratios`).
    other: Option<OtherFlow>,
}

#[derive(Debug, Clone)]
struct OtherFlow {
    first: f64,
    outer: f64,
    inner: f64,
    overhang: f64,
    sparse: f64,
    solid: f64,
    gap: f64,
    support: f64,
    interface: f64,
}

impl FlowRatios {
    /// Mnożnik przepływu linii `role`; `first` – pierwsza warstwa (pełne wypełnienie na niej to
    /// dolna powierzchnia), `hanging` – ściana w powietrzu (nawis jak most).
    fn factor(&self, role: Role, first: bool, hanging: bool) -> f64 {
        // Wieża czyszcząca ma własny przepływ (jak w Orca – poza `extrusion_mm3_per_mm`).
        if role == Role::WipeTower {
            return 1.0;
        }
        let mut f = self.print;
        match role {
            Role::TopSolidInfill => f *= self.top,
            Role::SolidInfill if first => f *= self.bottom,
            _ => {}
        }
        if let Some(o) = &self.other {
            f *= match role {
                Role::OuterWall | Role::InnerWall if hanging => o.overhang,
                Role::OuterWall => o.outer,
                Role::InnerWall => o.inner,
                Role::SparseInfill => o.sparse,
                Role::SolidInfill if !first => o.solid,
                Role::GapFill => o.gap,
                Role::Support => o.support,
                Role::SupportInterface => o.interface,
                _ => 1.0,
            };
            if first && !matches!(role, Role::Skirt | Role::Brim) {
                f *= o.first;
            }
        }
        f
    }
}

/// Adaptacyjny pressure advance filamentu (`adaptive_pressure_advance`).
#[derive(Debug, Clone)]
struct AdaptivePa {
    model: adaptive_pa::Model,
    /// Ponowne wyliczanie przy zmianie prędkości / przepływu w obrębie typu linii (nawisy).
    overhangs: bool,
    /// Stały PA mostów (0 = z modelu jak ściany).
    bridges: f64,
}

/// Ustawienia jednego filamentu.
#[derive(Debug, Clone)]
struct Tool {
    fil_area: f64,
    flow: f64,
    density: f64,
    cost_kg: f64,
    mvs: f64,
    /// Adaptacyjny limit przepływu (`filament_adaptive_volumetric_speed`): współczynniki
    /// wielomianu `volumetric_speed_coefficients` (wysokość warstwy x, szerokość linii y).
    mvs_fit: Option<[f64; 6]>,
    /// Prasowanie tym filamentem (`filament_ironing_flow` [ułamek], `filament_ironing_speed`
    /// [mm/s]; None = ustawienie procesu).
    ironing_flow: Option<f64>,
    ironing_speed: Option<f64>,
    t_nozzle: i64,
    t_nozzle0: i64,
    pa: f64,
    retract_len: f64,
    retract_speed: f64,
    deretract_speed: f64,
    filament_start: String,
    filament_end: String,
    /// Z-hop tego filamentu (filament może nadpisać ustawienia drukarki).
    lift: LiftCfg,
    /// Wycieranie przy retrakcji: droga [mm] (0 = wyłączone) i część retrakcji przed nim.
    wipe_distance: f64,
    retract_before_wipe: f64,
    /// Ramming przed zmianą (None = bez rammingu) i ruchy wyładowania / ładowania filamentu.
    ramming: Option<slicer::params::RammingProfile>,
    unload: UnloadCfg,
    /// Dodatkowy wentylator [%]: zwykle (`additional_cooling_fan_speed`) i na nawisach
    /// (`additional_fan_overhang_speed`, 0 = bez podbicia).
    aux_fan: f64,
    aux_overhang: f64,
    /// Temperatura komory (`chamber_temperature`, gdy `activate_chamber_temp_control`; 0 = bez)
    /// i czekanie na nią (`chamber_temp_wait`).
    chamber_temp: i64,
    chamber_wait: bool,
    /// Wentylator wyciągowy [%] w trakcie i po wydruku (`activate_air_filtration` + …).
    air_filter: bool,
    exhaust_during: Option<f64>,
    exhaust_after: Option<f64>,
    /// Chłodzenie: wentylator wg czasu warstwy i spowolnienie.
    cool: Cooling,
    /// Dodatkowa długość po retrakcji (`retract_restart_extra`), retrakcja i dodatkowa długość
    /// przy zmianie narzędzia z osobnymi dyszami (`retract_length_toolchange`,
    /// `retract_restart_extra_toolchange`) [mm].
    restart_extra: f64,
    retract_toolchange: f64,
    restart_extra_toolchange: f64,
    /// Temperatura czekającej dyszy (`idle_temperature`; 0 = temperatura + `standby_temperature_delta`).
    idle_temp: i64,
    /// Bambu: długa retrakcja przed obcięciem filamentu (`long_retractions_when_cut`,
    /// `retraction_distances_when_cut`) i przy zmianie ekstrudera (H2D, `…_when_ec`).
    long_cut: bool,
    cut_distance: f64,
    long_ec: bool,
    ec_distance: f64,
    /// Temperatura [°C] i prędkość objętościowa [mm³/s] płukania w drukarce (Orca
    /// `flush_temperatures`, `flush_volumetric_speeds`).
    flush_temp: i64,
    flush_speed: f64,
    /// Adaptacyjny pressure advance (None = stała wartość `pa`).
    adaptive: Option<AdaptivePa>,
    /// Styk materiałów na wieży (Orca `enable_tower_interface_features`): temperatura styku
    /// [°C] (`filament_tower_interface_print_temp`, −1 = górna temperatura filamentu), wstępne
    /// wytłoczenie [mm filamentu] na drodze [mm] (`filament_tower_interface_pre_extrusion_*`),
    /// długość dodatkowego płukania [mm] i spadek temperatury przed wieżą [°C]
    /// (`filament_tower_interface_purge_volume`, `filament_cooling_before_tower` – zmienne G-code).
    interface_temp: i64,
    pre_dist: f64,
    pre_len: f64,
    interface_purge: f64,
    cooling_before_tower: f64,
}

impl Tool {
    /// Największy przepływ [mm³/s] linii o wysokości `h` i szerokości `w` (0 = bez limitu): przy
    /// `filament_adaptive_volumetric_speed` mniejszy z `filament_max_volumetric_speed` i wartości
    /// wielomianu (Orca `GCode::calc_max_volumetric_speed`).
    fn max_flow(&self, h: f64, w: f64) -> f64 {
        let Some(c) = self.mvs_fit else { return self.mvs };
        let fit = c[0] * h * h + c[1] * w * w + c[2] * h * w + c[3] * h + c[4] * w + c[5];
        // Wzór poza zakresem dopasowania (≤ 0, NaN): zostaje limit filamentu – Orca brałaby
        // min(limit, wzór) ≤ 0, czyli linię bez prędkości.
        match (fit.is_finite() && fit > 0.0, self.mvs > 0.0) {
            (false, _) => self.mvs,
            (true, true) => self.mvs.min(fit),
            (true, false) => fit,
        }
    }
}

/// Współczynniki `volumetric_speed_coefficients` („a b c d e f”, Orca: dokładnie 6 liczb, nie
/// wszystkie zerowe – inaczej bez ograniczenia).
fn volumetric_coefficients(text: &str) -> Option<[f64; 6]> {
    let v: Vec<f64> = text.split_whitespace().map(|w| w.parse::<f64>()).collect::<Result<_, _>>().ok()?;
    let c: [f64; 6] = v.try_into().ok()?;
    c.iter().any(|x| *x != 0.0).then_some(c)
}

/// Chłodzenie filamentu (jak `CoolingBuffer::apply_layer_cooldown` w OrcaSlicerze).
#[derive(Debug, Clone, Default)]
struct Cooling {
    fan_min: f64,
    fan_max: f64,
    fan_overhang: f64,
    /// Bez wentylatora przez tyle pierwszych warstw (`disable_fan_first_layers`).
    off_layers: usize,
    /// Pełny wentylator od tej warstwy (`full_fan_speed_layer`, 0 = bez narastania).
    full_layer: usize,
    /// Spowolnienie (`slow_down_layer_time`, `slow_down_min_speed`) i próg czasu warstwy, poniżej
    /// którego wentylator rośnie od min do maks. (`fan_cooling_layer_time`) [s].
    slow_time: f64,
    slow_min: f64,
    fan_time: f64,
    /// Wentylator nie spada poniżej min. (`reduce_fan_stop_start_freq`; inaczej 0 na długich warstwach).
    keep_min: bool,
    /// Wentylator nawisów i mostów (`enable_overhang_bridge_fan`) od stopnia nawisu (0 = każda
    /// zewnętrzna ściana, 1–5 jak stopnie nawisu; `overhang_fan_threshold`).
    overhang_on: bool,
    threshold: u8,
    /// Wentylator mostów wewnętrznych, warstwy łączącej podpór i prasowania [%] (-1 = bez zmiany;
    /// mosty wewnętrzne: -1 = jak nawisy).
    internal_bridge: f64,
    interface: f64,
    ironing: f64,
    /// Zewnętrzne ściany bez spowolnienia (`dont_slow_down_outer_wall`).
    dont_slow_outer: bool,
}

/// Wentylator jednej warstwy dla jednego filamentu [%]: zwykły i dla szczególnych linii
/// (`None` = bez zmiany).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct LayerFans {
    base: f64,
    overhang: Option<f64>,
    internal_bridge: Option<f64>,
    interface: Option<f64>,
    ironing: Option<f64>,
}

/// Czas warstwy przed spowolnieniem [s] i jej minimalny czas (`slow_down_layer_time`
/// najdłuższy z filamentów warstwy – ten sam, co przy spowolnieniu).
#[derive(Debug, Clone, Copy)]
struct Clock {
    time: f64,
    slow: f64,
}

impl Clock {
    /// Bez czasu warstwy (przebieg próbny): zwykły wentylator, bez spowolnienia.
    const NONE: Clock = Clock { time: f64::INFINITY, slow: 0.0 };
}

impl Cooling {
    /// Wentylator warstwy `li` – jak Orca `CoolingBuffer::apply_layer_cooldown`: maks. na
    /// warstwie krótszej niż jej minimalny czas, liniowo od maks. do min. do
    /// `fan_cooling_layer_time`, potem min. (albo 0 bez `reduce_fan_stop_start_freq`);
    /// narastanie od `disable_fan_first_layers` do `full_fan_speed_layer`.
    fn fans(&self, li: usize, clock: Clock) -> LayerFans {
        if li < self.off_layers {
            return LayerFans::default();
        }
        let mut base = if self.keep_min { self.fan_min } else { 0.0 };
        let slow = clock.slow.max(self.slow_time);
        if clock.time < slow {
            base = self.fan_max;
        } else if clock.time < self.fan_time {
            let t = (clock.time - slow) / (self.fan_time - slow);
            base = (t * self.fan_min + (1.0 - t) * self.fan_max + 0.5).floor();
        }
        let mut over = self.fan_overhang;
        if self.full_layer > 0 && li + 1 < self.full_layer {
            let f = (li + 1 - self.off_layers) as f64 / (self.full_layer - self.off_layers) as f64;
            base = (base * f + 0.5).floor();
            over = (over * f + 0.5).floor();
        }
        let pick = |v: f64| (v >= 0.0).then(|| v.clamp(0.0, 100.0));
        let overhang = (self.overhang_on && over > base).then_some(over.clamp(0.0, 100.0));
        let internal_bridge = if !self.overhang_on {
            None
        } else if self.internal_bridge >= 0.0 {
            pick(self.internal_bridge)
        } else {
            overhang
        };
        LayerFans {
            base: base.clamp(0.0, 100.0),
            overhang,
            internal_bridge,
            interface: pick(self.interface),
            ironing: pick(self.ironing),
        }
    }

    /// Czy ścieżka włącza wentylator nawisów: mosty, krótkie nawisy drukowane jak mosty i ściany
    /// (albo linie pojedyncze) od stopnia nawisu `threshold` (Orca `overhang_fan_threshold`;
    /// 0% – każda zewnętrzna ściana).
    fn boosts(&self, path: &ExtrusionPath) -> bool {
        let wall = matches!(path.role, Role::OuterWall | Role::InnerWall | Role::GapFill);
        path.role == Role::BridgeInfill
            || (wall && (path.bridge || path.overhang >= self.threshold.max(1)))
            || (self.threshold == 0 && path.role == Role::OuterWall)
    }
}

/// Ustawienia wyładowania i ładowania filamentu przy rammingu (jak w PrusaSlicerze).
#[derive(Debug, Clone, Default)]
struct UnloadCfg {
    /// Prędkości [mm/s].
    unloading_speed: f64,
    unloading_speed_start: f64,
    loading_speed: f64,
    loading_speed_start: f64,
    cooling_moves: usize,
    cooling_initial_speed: f64,
    cooling_final_speed: f64,
    /// Czekanie po wyładowaniu [s].
    delay: f64,
    /// „Stemplowanie” między ruchami chłodzącymi (Orca `filament_stamping_distance` [mm od
    /// środka rurki chłodzącej], `filament_stamping_loading_speed` [mm/s]); 0 = bez.
    stamping_distance: f64,
    stamping_speed: f64,
}

impl Tool {
    fn new(cfg: &ResolvedConfig, e: usize) -> Tool {
        let f = |k: &str| cfg.get_for(k, e).and_then(|r| r.value.as_f64()).unwrap_or(0.0);
        let s = |k: &str| cfg.get_for(k, e).and_then(|r| r.value.as_str().map(str::to_string)).unwrap_or_default();
        let b = |k: &str| cfg.get_for(k, e).and_then(|r| r.value.as_bool()).unwrap_or(false);
        let wipe = b("wipe");
        let filter = b("activate_air_filtration");
        // Orca: drukarka na granulat – „średnica filamentu” z współczynnika przepływu granulatu
        // (`pellet_flow_coefficient`, `PrintConfig::handle_legacy`: d = √(4·k/π)).
        let d = if b("pellet_modded_printer") && f("pellet_flow_coefficient") > 0.0 {
            (4.0 * f("pellet_flow_coefficient") / PI).sqrt()
        } else {
            f("filament_diameter")
        };
        let retract_speed = f("retraction_speed");
        Tool {
            fil_area: PI * (d / 2.0).powi(2),
            flow: f("filament_flow_ratio"),
            density: f("filament_density"),
            cost_kg: f("filament_cost"),
            mvs: f("filament_max_volumetric_speed"),
            mvs_fit: b("filament_adaptive_volumetric_speed")
                .then(|| volumetric_coefficients(&s("volumetric_speed_coefficients")))
                .flatten(),
            ironing_flow: cfg
                .get_for("filament_ironing_flow", e)
                .and_then(|r| r.value.as_f64())
                .filter(|v| *v >= 0.0)
                .map(|v| v / 100.0),
            ironing_speed: cfg.get_for("filament_ironing_speed", e).and_then(|r| r.value.as_f64()).filter(|v| *v > 0.0),
            t_nozzle: f("nozzle_temperature").round() as i64,
            t_nozzle0: f("nozzle_temperature_initial_layer").round() as i64,
            pa: f("pressure_advance"),
            retract_len: f("retraction_length"),
            retract_speed,
            deretract_speed: if f("deretraction_speed") > 0.0 { f("deretraction_speed") } else { retract_speed },
            filament_start: s("filament_start_gcode"),
            filament_end: s("filament_end_gcode"),
            lift: LiftCfg {
                height: f("z_hop"),
                kind: LiftKind::parse(&s("z_hop_types")),
                enforce: lift::Enforce::parse(&s("retract_lift_enforce")),
                above: f("retract_lift_above"),
                below: f("retract_lift_below"),
                slope_deg: f("travel_slope"),
            },
            wipe_distance: if wipe { f("wipe_distance").max(0.0) } else { 0.0 },
            retract_before_wipe: (f("retract_before_wipe") / 100.0).clamp(0.0, 1.0),
            ramming: slicer::params::tool_ramming(cfg, e),
            unload: UnloadCfg {
                unloading_speed: f("filament_unloading_speed").max(1.0),
                unloading_speed_start: f("filament_unloading_speed_start").max(1.0),
                loading_speed: f("filament_loading_speed").max(1.0),
                loading_speed_start: f("filament_loading_speed_start").max(1.0),
                cooling_moves: f("filament_cooling_moves").max(0.0).round() as usize,
                cooling_initial_speed: f("filament_cooling_initial_speed").max(0.1),
                cooling_final_speed: f("filament_cooling_final_speed").max(0.1),
                delay: f("filament_toolchange_delay").max(0.0),
                stamping_distance: f("filament_stamping_distance").max(0.0),
                stamping_speed: f("filament_stamping_loading_speed").max(0.0),
            },
            aux_fan: f("additional_cooling_fan_speed").clamp(0.0, 100.0),
            aux_overhang: f("additional_fan_overhang_speed").clamp(0.0, 100.0),
            chamber_temp: if b("activate_chamber_temp_control") {
                f("chamber_temperature").round().max(0.0) as i64
            } else {
                0
            },
            chamber_wait: b("chamber_temp_wait"),
            air_filter: filter,
            exhaust_during: (filter && b("activate_air_filtration_during_print"))
                .then(|| f("during_print_exhaust_fan_speed")),
            exhaust_after: (filter && b("activate_air_filtration_on_completion"))
                .then(|| f("complete_print_exhaust_fan_speed")),
            cool: Cooling {
                fan_min: f("fan_min_speed"),
                fan_max: f("fan_max_speed"),
                fan_overhang: f("overhang_fan_speed"),
                off_layers: f("disable_fan_first_layers").max(0.0) as usize,
                full_layer: f("full_fan_speed_layer").max(0.0) as usize,
                slow_time: f("slow_down_layer_time"),
                slow_min: f("slow_down_min_speed"),
                fan_time: f("fan_cooling_layer_time"),
                // Brak ustawienia (stare konfiguracje) = jak dotąd: zawsze co najmniej min.
                keep_min: cfg.get_for("reduce_fan_stop_start_freq", e).and_then(|r| r.value.as_bool()).unwrap_or(true),
                overhang_on: cfg
                    .get_for("enable_overhang_bridge_fan", e)
                    .and_then(|r| r.value.as_bool())
                    .unwrap_or(true),
                threshold: match s("overhang_fan_threshold").as_str() {
                    "0%" => 0,
                    "10%" => 1,
                    "25%" => 2,
                    "50%" => 3,
                    "75%" => 4,
                    _ => 5,
                },
                internal_bridge: cfg
                    .get_for("internal_bridge_fan_speed", e)
                    .and_then(|r| r.value.as_f64())
                    .unwrap_or(-1.0),
                interface: cfg
                    .get_for("support_material_interface_fan_speed", e)
                    .and_then(|r| r.value.as_f64())
                    .unwrap_or(-1.0),
                ironing: cfg.get_for("ironing_fan_speed", e).and_then(|r| r.value.as_f64()).unwrap_or(-1.0),
                dont_slow_outer: b("dont_slow_down_outer_wall"),
            },
            restart_extra: f("retract_restart_extra"),
            retract_toolchange: f("retract_length_toolchange").max(0.0),
            restart_extra_toolchange: f("retract_restart_extra_toolchange"),
            idle_temp: f("idle_temperature").round().max(0.0) as i64,
            long_cut: b("long_retractions_when_cut"),
            cut_distance: f("retraction_distances_when_cut"),
            long_ec: b("long_retractions_when_ec"),
            ec_distance: f("retraction_distances_when_ec"),
            // Orca: `filament_flush_temp`, 0 = górna temperatura filamentu
            // (`nozzle_temperature_range_high`, gdy jest takie ustawienie), inaczej temperatura druku.
            flush_temp: if f("filament_flush_temp") > 0.0 {
                f("filament_flush_temp").round() as i64
            } else if f("nozzle_temperature_range_high") > 0.0 {
                f("nozzle_temperature_range_high").round() as i64
            } else {
                f("nozzle_temperature").round() as i64
            },
            // Orca: `filament_flush_volumetric_speed`, 0 = maksymalna prędkość objętościowa.
            flush_speed: if f("filament_flush_volumetric_speed") > 0.0 {
                f("filament_flush_volumetric_speed")
            } else {
                f("filament_max_volumetric_speed")
            },
            adaptive: b("adaptive_pressure_advance").then(|| AdaptivePa {
                model: adaptive_pa::Model::parse(&s("adaptive_pressure_advance_model")),
                overhangs: b("adaptive_pressure_advance_overhangs"),
                bridges: f("adaptive_pressure_advance_bridges").max(0.0),
            }),
            // Orca `WipeTower2::set_extruder`: −1 = `nozzle_temperature_range_high`.
            interface_temp: match f("filament_tower_interface_print_temp").round() as i64 {
                // Nie wyżej niż górna temperatura filamentu (gdy podana).
                t if t >= 0 && f("nozzle_temperature_range_high") > 0.0 => {
                    t.min(f("nozzle_temperature_range_high").round() as i64)
                }
                t if t >= 0 => t,
                _ if f("nozzle_temperature_range_high") > 0.0 => f("nozzle_temperature_range_high").round() as i64,
                _ => f("nozzle_temperature").round() as i64,
            },
            pre_dist: f("filament_tower_interface_pre_extrusion_dist").max(0.0),
            pre_len: f("filament_tower_interface_pre_extrusion_length").max(0.0),
            interface_purge: f("filament_tower_interface_purge_volume").max(0.0),
            cooling_before_tower: f("filament_cooling_before_tower").max(0.0),
        }
    }
}

impl S {
    fn new(cfg: &ResolvedConfig) -> S {
        let mut s = S::base(cfg);
        s.imex = imex_run(cfg, s.bed.0);
        let base = s.imex.as_ref().map(|r| imex::slice_offset(&r.imex, r.layout.as_ref())).unwrap_or((0.0, 0.0));
        s.zone_shift = (-base.0, -base.1);
        if s.imex.is_some() {
            s.heads = (0..s.tools.len()).map(|e| imex::physical_head(cfg, e)).collect();
        }
        let mut bad = Vec::new();
        s.shift = (0..s.tools.len())
            .map(|e| {
                let h = s.heads[e];
                let text = cfg.get_for("extruder_offset", h).and_then(|r| r.value.as_str().map(str::to_string));
                let text = text.unwrap_or_default();
                let (ox, oy) = match point(&text) {
                    Some(p) => p,
                    None => {
                        if !text.trim().is_empty() && !bad.contains(&h) {
                            bad.push(h);
                        }
                        (0.0, 0.0)
                    }
                };
                (-ox - base.0, -oy - base.1)
            })
            .collect();
        for h in bad {
            s.notes.push(i18n::tr!(
                "The extruder offset of nozzle {n} (extruder_offset) is not in the form XxY – no offset is applied.",
                n = h + 1
            ));
        }
        s
    }

    fn base(cfg: &ResolvedConfig) -> S {
        let f = |k: &str| cfg.f64(k).unwrap_or(0.0);
        let i = |k: &str| f(k).round() as i64;
        let b = |k: &str| cfg.get_for(k, 0).and_then(|r| r.value.as_bool()).unwrap_or(false);
        let s = |k: &str| cfg.get_for(k, 0).and_then(|r| r.value.as_str().map(str::to_string)).unwrap_or_default();
        let speed = HashMap::from([
            (Role::Skirt, if f("skirt_speed") > 0.0 { f("skirt_speed") } else { f("initial_layer_speed") }),
            (Role::Brim, f("initial_layer_speed")),
            (Role::OuterWall, f("outer_wall_speed")),
            (Role::InnerWall, f("inner_wall_speed")),
            (Role::GapFill, f("gap_fill_speed")),
            (Role::SparseInfill, f("sparse_infill_speed")),
            (Role::SolidInfill, f("solid_infill_speed")),
            (Role::TopSolidInfill, f("top_surface_speed")),
            (Role::BridgeInfill, f("bridge_speed")),
            (Role::InternalBridgeInfill, f("internal_bridge_speed")),
            (Role::Support, f("support_speed")),
            (Role::SupportInterface, f("support_interface_speed")),
            (Role::Ironing, f("ironing_speed")),
            // Orca `wipe_tower_max_purge_speed`: wieża nie szybciej niż ta prędkość.
            (Role::WipeTower, {
                let max = f("wipe_tower_max_purge_speed");
                if max > 0.0 { f("sparse_infill_speed").min(max) } else { f("sparse_infill_speed") }
            }),
        ]);
        S {
            flavor: s("gcode_flavor"),
            relative_e: b("use_relative_e"),
            z_offset: f("z_offset"),
            line_numbers: b("gcode_add_line_number"),
            no_m73: b("disable_m73"),
            spiral_start_flow: f("spiral_starting_flow_ratio").clamp(0.0, 1.0),
            spiral_finish_flow: f("spiral_finishing_flow_ratio").clamp(0.0, 1.0),
            // Orca `SpiralVase`: „mm albo %” średnicy dyszy (domyślnie 200%).
            spiral_smooth: b("spiral_mode_smooth")
                .then(|| {
                    let raw = s("spiral_mode_max_xy_smoothing");
                    let nozzle = cfg.get_for("nozzle_diameter", 0).and_then(|r| r.value.as_f64()).unwrap_or(0.4);
                    match raw.trim().strip_suffix('%') {
                        Some(p) => p.trim().parse::<f64>().unwrap_or(200.0) / 100.0 * nozzle,
                        None => raw.trim().parse::<f64>().unwrap_or(2.0 * nozzle),
                    }
                    .max(0.0)
                })
                // Krótsze ruchy pomijane (Orca: 2 × `resolution`).
                .map(|d| (d, (2.0 * f("resolution")).max(1e-4))),
            pe: (f("max_volumetric_extrusion_rate_slope") > 0.0).then(|| pressure_eq::PeConfig {
                slope: f("max_volumetric_extrusion_rate_slope"),
                segment: f("max_volumetric_extrusion_rate_slope_segment_length").clamp(0.5, 5.0),
                external_only: b("extrusion_rate_smoothing_external_perimeter_only"),
                relative_e: b("use_relative_e"),
                fil_area: (0..cfg.extruders.max(1))
                    .map(|e| {
                        let d = cfg.get_for("filament_diameter", e).and_then(|r| r.value.as_f64()).unwrap_or(1.75);
                        PI * (d / 2.0).powi(2)
                    })
                    .collect(),
            }),
            t_bed: bed::filament_temps(cfg, 0).0,
            t_bed0: bed::filament_temps(cfg, 0).1,
            fan_speedup: f("fan_speedup_time").max(0.0),
            fan_speedup_overhangs_only: cfg
                .get_for("fan_speedup_overhangs", 0)
                .and_then(|r| r.value.as_bool())
                .unwrap_or(true),
            fan_kickstart: f("fan_kickstart").max(0.0),
            slow_down_layers: f("slow_down_layers").max(0.0) as usize,
            firmware_retract: b("use_firmware_retraction"),
            aux: b("auxiliary_fan").then(|| {
                accessory::FanCmd::parse(
                    &s("auxiliary_fan_command"),
                    &s("auxiliary_fan_name"),
                    2,
                    s("gcode_flavor") == "klipper",
                )
            }),
            exhaust: b("support_air_filtration").then(|| {
                accessory::FanCmd::parse(
                    &s("exhaust_fan_command"),
                    &s("exhaust_fan_name"),
                    3,
                    s("gcode_flavor") == "klipper",
                )
            }),
            chamber: b("support_chamber_temp_control").then(|| {
                accessory::ChamberCmd::parse(
                    &s("chamber_temp_command"),
                    &s("chamber_fan_name"),
                    s("gcode_flavor") == "klipper",
                )
            }),
            chamber_fan: accessory::valid_name(&s("chamber_fan_name")).unwrap_or("chamber_fan").to_string(),
            curl_speed: f("overhang_4_4_speed"),
            retract_min_travel: f("retract_before_travel"),
            retract_layer_change: b("retract_on_layer_change"),
            speed,
            overhang_speed: b("enable_overhang_speed").then(|| {
                [
                    f("overhang_1_4_speed"),
                    f("overhang_2_4_speed"),
                    f("overhang_3_4_speed"),
                    f("overhang_4_4_speed"),
                    f("bridge_speed"),
                ]
            }),
            first_speed: f("initial_layer_speed"),
            first_infill_speed: f("initial_layer_infill_speed"),
            skirt_speed: f("skirt_speed"),
            small_perimeter: (f("small_perimeter_threshold") > 0.0)
                .then(|| (f("small_perimeter_speed"), f("small_perimeter_threshold") * 2.0 * PI)),
            resonance: b("resonance_avoidance")
                .then(|| (f("min_resonance_avoidance_speed"), f("max_resonance_avoidance_speed")))
                .filter(|(lo, hi)| *hi > 0.0 && lo <= hi),
            travel_speed: f("travel_speed"),
            first_travel_speed: f("initial_layer_travel_speed"),
            travel_speed_z: f("travel_speed_z").max(0.0),
            role_wipe: b("role_based_wipe_speed"),
            accel_default: f("default_acceleration"),
            accel_outer: f("outer_wall_acceleration"),
            accel_inner: f("inner_wall_acceleration"),
            accel_top: f("top_surface_acceleration"),
            accel_bridge: f("bridge_acceleration"),
            accel_sparse: f("sparse_infill_acceleration"),
            accel_solid: f("internal_solid_infill_acceleration"),
            accel_travel: f("travel_acceleration"),
            wipe_speed: f("wipe_speed") / 100.0,
            emit_limits: b("emit_machine_limits_to_gcode"),
            square_corner_velocity: f("machine_square_corner_velocity"),
            min_cruise_ratio: f("machine_min_cruise_ratio") / 100.0,
            accel_first: f("initial_layer_acceleration"),
            accel_first_travel: f("initial_layer_travel_acceleration"),
            jerk: (f("default_jerk") > 0.0).then(|| Jerk {
                default: f("default_jerk"),
                outer: f("outer_wall_jerk"),
                inner: f("inner_wall_jerk"),
                infill: f("infill_jerk"),
                top: f("top_surface_jerk"),
                first: f("initial_layer_jerk"),
                travel: f("travel_jerk"),
                max_xy: b("emit_machine_limits_to_gcode").then(|| (f("machine_max_jerk_x"), f("machine_max_jerk_y"))),
                ze: (f("machine_max_jerk_z"), f("machine_max_jerk_e")),
            }),
            accel_to_decel: b("accel_to_decel_enable").then(|| (f("accel_to_decel_factor") / 100.0).clamp(0.01, 1.0)),
            junction_deviation: f("default_junction_deviation"),
            machine_junction_deviation: f("machine_max_junction_deviation"),
            machine_accel_retract: f("machine_max_acceleration_retracting"),
            min_extruding_rate: f("machine_min_extruding_rate"),
            min_travel_rate: f("machine_min_travel_rate"),
            flow: FlowRatios {
                print: f("print_flow_ratio"),
                top: f("top_solid_infill_flow_ratio"),
                bottom: f("bottom_solid_infill_flow_ratio"),
                other: b("set_other_flow_ratios").then(|| OtherFlow {
                    first: f("first_layer_flow_ratio"),
                    outer: f("outer_wall_flow_ratio"),
                    inner: f("inner_wall_flow_ratio"),
                    overhang: f("overhang_flow_ratio"),
                    sparse: f("sparse_infill_flow_ratio"),
                    solid: f("internal_solid_infill_flow_ratio"),
                    gap: f("gap_fill_flow_ratio"),
                    support: f("support_flow_ratio"),
                    interface: f("support_interface_flow_ratio"),
                }),
            },
            machine_accel_extrude: f("machine_max_acceleration_extruding"),
            machine_accel_travel: f("machine_max_acceleration_travel"),
            bridge_flow: f("bridge_flow"),
            internal_bridge_flow: f("internal_bridge_flow"),
            max_speed_z: f("machine_max_speed_z"),
            limits: Limits {
                max_speed: [
                    f("machine_max_speed_x"),
                    f("machine_max_speed_y"),
                    f("machine_max_speed_z"),
                    f("machine_max_speed_e"),
                ],
                max_accel: [
                    f("machine_max_acceleration_x"),
                    f("machine_max_acceleration_y"),
                    f("machine_max_acceleration_z"),
                    f("machine_max_acceleration_e"),
                ],
                jerk: [
                    f("machine_max_jerk_x"),
                    f("machine_max_jerk_y"),
                    f("machine_max_jerk_z"),
                    f("machine_max_jerk_e"),
                ],
                // Klipper: złącza z square_corner_velocity zamiast jerku.
                klipper: (s("gcode_flavor") == "klipper").then(|| estimate::KlipperLimits {
                    scv: f("machine_square_corner_velocity"),
                    // `ACCEL_TO_DECEL` z G-code zastępuje `minimum_cruise_ratio` z printer.cfg.
                    min_cruise_ratio: if b("accel_to_decel_enable") {
                        1.0 - (f("accel_to_decel_factor") / 100.0).clamp(0.01, 1.0)
                    } else {
                        f("machine_min_cruise_ratio") / 100.0
                    },
                }),
            },
            start: s("start_gcode"),
            end: s("end_gcode"),
            before_layer: s("before_layer_change_gcode"),
            after_layer: s("layer_change_gcode"),
            end_move_away: b("end_move_away"),
            bed: {
                let (bx, by) = (f("bed_size_x"), f("bed_size_y"));
                let (ox, oy) = if s("bed_origin") == "center" { (-bx / 2.0, -by / 2.0) } else { (0.0, 0.0) };
                ([ox, oy, ox + bx, oy + by], s("bed_shape") == "circle")
            },
            label_objects: b("label_objects"),
            ironing_flow: f("ironing_flow") / 100.0,
            tools: (0..cfg.extruders.max(1)).map(|e| Tool::new(cfg, e)).collect(),
            single_nozzle: b("single_extruder_multi_material"),
            cooling_tube_retraction: f("cooling_tube_retraction"),
            cooling_tube_length: f("cooling_tube_length"),
            parking_pos_retraction: f("parking_pos_retraction"),
            extra_loading_move: f("extra_loading_move"),
            toolchange: s("toolchange_gcode"),
            toolchange_flushes: s("toolchange_gcode").contains("flush_length"),
            toolchange_segments: s("toolchange_gcode").contains("flush_length_"),
            ooze: (!b("single_extruder_multi_material") && b("ooze_prevention") && cfg.extruders > 1)
                .then(|| i("standby_temperature_delta")),
            // Orca (`GCodeProcessor::process_filament_change`): przy zmianie filamentu w tej samej
            // dyszy – wyładowanie + ładowanie, przy zmianie dyszy / głowicy – `machine_tool_change_time`.
            toolchange_time: if b("single_extruder_multi_material") {
                f("machine_load_filament_time") + f("machine_unload_filament_time")
            } else {
                f("machine_tool_change_time").max(0.0)
            },
            // Orca: wygładzanie zmian przepływu wyłącza dopasowanie łuków.
            arc_tol: (b("enable_arc_fitting") && f("max_volumetric_extrusion_rate_slope") <= 0.0)
                .then(|| f("resolution").max(0.0125)),
            small_area: if b("small_area_infill_flow_compensation") {
                small_area::FlowModel::parse(&s("small_area_infill_flow_compensation_model"))
            } else {
                None
            },
            file_start: s("file_start_gcode"),
            // Bambu Lab: tylko przy włączonym nagrywaniu (`timelapse_type`) – zdjęcie robi firmware,
            // gdy drukarka ma włączone nagrywanie (`M1002 judge_flag timelapse_record_flag`).
            timelapse: if s("gcode_flavor") == "bambu" && s("timelapse_type") == "none" {
                String::new()
            } else {
                s("time_lapse_gcode")
            },
            timelapse_at_end: !b("spiral_mode") && matches!(s("kinematics").as_str(), "cartesian" | ""),
            by_object: s("printing_by_object_gcode"),
            role_gcode: s("change_extrusion_role_gcode"),
            manual_change: b("manual_filament_change"),
            pause: action_gcode(cfg, "pause_gcode"),
            color_change: action_gcode(cfg, "color_change_gcode"),
            template_custom: s("template_custom_gcode"),
            tower_cooldown: b("enable_tower_interface_cooldown_during_tower"),
            trimpot: match s("gcode_flavor").as_str() {
                _ if !b("high_current_on_filament_swap") => None,
                "klipper" => None,
                "reprapfirmware" => Some("M906 E"),
                _ => Some("M907 E"),
            },
            imex: None,
            imex_heads: Vec::new(),
            shift: Vec::new(),
            zone_shift: (0.0, 0.0),
            heads: (0..cfg.extruders.max(1)).collect(),
            notes: Vec::new(),
            timelapse_type: match s("timelapse_type").as_str() {
                "traditional" => 0,
                "smooth" => 1,
                _ => -1,
            },
            // Orca `GCode::process_layer`: tylko tradycyjne i nie drukarki z ruchomym stołem (`psI3`).
            // Zdjęcie w trakcie ściany bez odjazdu – tylko firmware Bambu Lab (`M971` w miejscu).
            farthest_photo: b("farthest_point_timelapse")
                && s("gcode_flavor") == "bambu"
                && s("timelapse_type") == "traditional"
                && !matches!(s("kinematics").as_str(), "cartesian" | ""),
            scan_first_layer: s("gcode_flavor") == "bambu" && b("scan_first_layer"),
            // Orca `GCodeWriter::enable_power_loss_recovery`: drukarki Bambu Lab `M1003`, Marlin 2
            // `M413`, pozostałe (także Prusa – własny power panic) – nic.
            power_loss: {
                let cmd = match s("gcode_flavor").as_str() {
                    "bambu" => Some("M1003"),
                    "marlin2" => Some("M413"),
                    _ => None,
                };
                match s("enable_power_loss_recovery").as_str() {
                    "enable" => cmd.map(|c| (c, true)),
                    "disable" => cmd.map(|c| (c, false)),
                    _ => None,
                }
            },
            wrapping: if b("enable_wrapping_detection") { s("wrapping_detection_gcode") } else { String::new() },
            // Orca: `ooze_prevention && preheat_time > 0 && (Prusa XL || osobne dysze, kilka filamentów)`.
            preheat: (!b("single_extruder_multi_material")
                && b("ooze_prevention")
                && cfg.extruders > 1
                && f("preheat_time") > 0.0)
                .then(|| Preheat {
                    time: f("preheat_time").min(120.0),
                    steps: (f("preheat_steps").round() as usize).clamp(1, 10),
                    xl: {
                        let notes = s("printer_notes");
                        notes.contains("PRINTER_VENDOR_PRUSA3D") && notes.contains("PRINTER_MODEL_XL")
                    },
                    rrf: s("gcode_flavor") == "reprapfirmware",
                }),
            time_cost: f("time_cost").max(0.0),
            mass_accel: (f("machine_max_force_Y") > 0.0 && f("machine_bed_mass_Y") > 0.0)
                .then(|| (f("machine_max_force_Y"), f("machine_bed_mass_Y"))),
            accel_y_limit: f("machine_max_acceleration_y"),
        }
    }

    /// Głowica (grzałka) filamentu `f`.
    fn head(&self, f: usize) -> usize {
        self.heads.get(f).copied().unwrap_or(f)
    }

    /// Tryb równoległy IDEX/IQEX (kopia, lustro…).
    fn parallel(&self) -> bool {
        self.imex.as_ref().is_some_and(|r| r.active.parallel())
    }

    /// Przesunięcie współrzędnych G-code narzędzia `tool`.
    fn shift_of(&self, tool: usize) -> (f64, f64) {
        self.shift.get(tool).copied().unwrap_or((0.0, 0.0))
    }

    fn tool_at(&self, tool: usize) -> &Tool {
        &self.tools[tool.min(self.tools.len() - 1)]
    }

    /// Wentylator warstwy `li` (czas warstwy `clock`) dla filamentu `tool`.
    fn fans_for(&self, li: usize, tool: usize, clock: Clock) -> LayerFans {
        self.tool_at(tool).cool.fans(li, clock)
    }

    /// Minimalny czas warstwy: najdłuższy z filamentów warstwy (Orca: `slow_down_layer`).
    fn layer_slow_time(&self, layer: &LayerToolpaths) -> f64 {
        let t = layer
            .paths
            .iter()
            .filter(|p| p.points.len() >= 2)
            .map(|p| self.tool_at(p.extruder).cool.slow_time)
            .fold(f64::NAN, f64::max);
        if t.is_nan() { self.tools[0].cool.slow_time } else { t }
    }

    /// Wentylator szczególnej linii [%] i czy to nawis (z podbiciem bocznego nadmuchu i zawsze
    /// z wyprzedzeniem `fan_speedup_time`); `None` – zwykły wentylator warstwy.
    fn path_fan(&self, path: &ExtrusionPath, li: usize, clock: Clock) -> Option<(f64, bool)> {
        let c = &self.tool_at(path.extruder).cool;
        if li < c.off_layers {
            return None;
        }
        let f = c.fans(li, clock);
        if c.boosts(path) {
            // Wentylator części nie wyżej niż zwykły (Orca: bez zmiany) – i tak nawis: boczny
            // nadmuch dostaje podbicie (`additional_fan_overhang_speed`).
            return c.overhang_on.then(|| (f.overhang.unwrap_or(f.base), true));
        }
        match path.role {
            Role::InternalBridgeInfill => f.internal_bridge,
            Role::SupportInterface => f.interface,
            Role::Ironing => f.ironing,
            _ => None,
        }
        .map(|v| (v, false))
    }

    /// Przyspieszenie ścieżki (0 w ustawieniu = domyślne). Nawis całą szerokością w powietrzu
    /// i mosty – jak w Orca – przyspieszenie mostów.
    fn path_accel(&self, role: Role, overhang: u8, first_layer: bool) -> f64 {
        let a = if first_layer {
            self.accel_first
        } else {
            match role {
                Role::OuterWall | Role::InnerWall | Role::GapFill if overhang >= 5 => self.accel_bridge,
                Role::OuterWall => self.accel_outer,
                Role::InnerWall => self.accel_inner,
                Role::TopSolidInfill => self.accel_top,
                Role::BridgeInfill | Role::InternalBridgeInfill => self.accel_bridge,
                Role::SparseInfill => self.accel_sparse,
                Role::SolidInfill => self.accel_solid,
                _ => self.accel_default,
            }
        };
        if a > 0.0 { a } else { self.accel_default }
    }

    /// Jerk linii jak w Orca (`GCode::_extrude`): pierwsza warstwa, ściany, góra, wypełnienie,
    /// reszta – domyślny; 0 – bez ustawiania.
    fn path_jerk(&self, role: Role, first_layer: bool) -> f64 {
        let Some(j) = &self.jerk else { return 0.0 };
        let own = |v: f64| if v > 0.0 { v } else { j.default };
        if first_layer && j.first > 0.0 {
            return j.first;
        }
        match role {
            Role::OuterWall => own(j.outer),
            Role::InnerWall => own(j.inner),
            Role::TopSolidInfill => own(j.top),
            Role::SparseInfill
            | Role::SolidInfill
            | Role::BridgeInfill
            | Role::InternalBridgeInfill
            | Role::Ironing => own(j.infill),
            _ => j.default,
        }
    }

    /// Jerk przejazdu jak w Orca (`GCode::travel_to`): krótki przejazd (krótszy niż
    /// `retract_before_travel`) do zewnętrznej ściany – jerk ściany, inaczej jerk ruchów jałowych.
    fn travel_jerk(&self, first_layer: bool, short: bool, to: Option<Role>) -> f64 {
        let Some(j) = &self.jerk else { return 0.0 };
        if !first_layer && short && to == Some(Role::OuterWall) && j.outer > 0.0 { j.outer } else { j.travel }
    }

    /// Prędkość ruchów w osi Z [mm/s].
    fn z_speed(&self) -> f64 {
        if self.travel_speed_z > 0.0 { self.travel_speed_z } else { self.max_speed_z.max(1.0) }
    }

    /// Pole przekroju linii [mm²]: prostokąt z zaokrąglonymi bokami, a dla linii węższych
    /// niż wysokość warstwy (cienkie ściany, szczeliny) – elipsa (ciągłe przy w = h).
    fn area(w: f64, h: f64) -> f64 {
        if w >= h { (w - h) * h + PI * h * h / 4.0 } else { PI * w * h / 4.0 }
    }
}

/// Stan maszyny podczas generowania (klonowany do próbnego przebiegu warstwy).
#[derive(Clone)]
struct State {
    x: f64,
    y: f64,
    z: f64,
    /// Najwyższa dotąd warstwa [mm] (Orca `m_max_layer_z`, zmienna `max_layer_z`).
    max_z: f64,
    /// Najwyższy ruch generatora, łącznie z offsetem, przejazdami i podniesieniami między obiektami.
    max_move_z: f64,
    /// Druk po obiekcie: wierzch obiektów już wydrukowanych [mm] (`None` – druk warstwami albo
    /// pierwszy obiekt). Głowica poza obiektem przejeżdża nad nimi.
    seq_top: Option<f64>,
    /// Polecenia drugiej warstwy już wysłane (Orca `m_second_layer_things_done`: wznawianie po
    /// zaniku zasilania, skan pierwszej warstwy).
    second_layer_done: bool,
    /// Zdjęcie poklatkowe w najdalszym punkcie bieżącej warstwy (Orca `farthest_point_timelapse`):
    /// punkt [mm] i gotowy G-code; None – brak albo już zrobione.
    photo: Option<(f64, f64, String)>,
    /// Masa wydruku przy poprzedniej zmianie warstwy [g] (Orca `m_last_layer_accumulated_mass`).
    last_mass: f64,
    /// Druk po obiekcie: głowica mogła opuścić bieżący obiekt (G-code własny, zmiana narzędzia,
    /// zdjęcie) i czeka na bezpiecznej wysokości; zejście na tę wysokość warstwy [mm] dopiero
    /// po przejeździe nad następną ścieżkę.
    seq_hold: Option<f64>,
    e: f64,
    f: f64,
    retracted: bool,
    /// Długość powrotu po ostatniej retrakcji (retrakcja + `retract_restart_extra`) i sama
    /// retrakcja [mm].
    retracted_len: f64,
    retracted_amt: f64,
    /// Bieżąca długość i prędkość retrakcji (zakresy wysokości mogą je zmieniać).
    retract_len: f64,
    retract_speed: f64,
    /// Ostatnio ustawiona temperatura dyszy i pressure advance.
    nozzle: i64,
    pa: Option<f64>,
    fan: i64,
    /// Poziom dodatkowego wentylatora (`FanCmd::level`; -1 = nieznany).
    aux: i64,
    accel: f64,
    /// Ostatnio ustawiony jerk / square corner velocity (-1 = nieznany).
    jerk: f64,
    /// Adaptacyjny PA: typ linii, prędkość [mm/s] i przepływ [mm³/mm] linii, dla której ostatnio
    /// go wyliczono (None – wyliczyć przy następnej linii).
    apa_last: Option<(Role, bool, f64, f64)>,
    /// Głowice pomocnicze IDEX (kolejność `S::imex_heads`): ostatnia temperatura i PA.
    imex_t: Vec<Option<i64>>,
    imex_pa: Vec<Option<f64>>,
    /// Prędkość ostatniej ekstruzji [mm/s] (wycieranie z prędkością linii).
    last_extrude_f: f64,
    role: Option<Role>,
    width: f64,
    known_xy: bool,
    filament_mm: f64,
    /// Bieżący filament (ekstruder) i zużycie każdego [mm].
    tool: usize,
    tool_mm: Vec<f64>,
    /// Płukanie każdego filamentu [mm]: na wieży, w obiektach, w samej drukarce.
    purge_tower: Vec<f64>,
    purge_objects: Vec<f64>,
    purge_nozzle: Vec<f64>,
    tool_changes: usize,
    /// Czas zmian filamentu [s] (nie wynika z ruchów).
    extra_s: f64,
    /// Obiekt, którego ścieżki są właśnie drukowane (indeks w `Emitter::objects`).
    object: Option<usize>,
    /// Ostatnio wydrukowany odcinek drogi (do wycierania; kończy się w bieżącym punkcie)
    /// i jego długość [mm].
    wipe_path: VecDeque<(f64, f64)>,
    wipe_len: f64,
    /// Bieżąca ścieżka wisi w powietrzu – wycieranie nie wraca po niej.
    hanging: bool,
    /// Po rammingu: zakres X pasa rammingu na wieży (wyładowanie i ładowanie filamentu
    /// z ruchem wzdłuż pasa).
    rammed: Option<(f64, f64)>,
    /// Dysze ostudzone w czasie rammingu (`filament_pre_cooling_temperature`): temperatura sprzed
    /// studzenia – przy powrocie do tej dyszy zawsze `M109`.
    precooled: Vec<Option<i64>>,
    /// Ostatnia ścieżka była wieżą obniżoną poniżej warstwy (`wipe_tower_no_sparse_layers`) –
    /// przed podniesieniem dyszy retrakcja.
    low_tower: bool,
    /// Liczba rammingów uciętych, bo pas na wieży był za krótki.
    ram_cut: usize,
    /// Rozruch wentylatora w toku: docelowy poziom (0–255) i pozostały czas na 100% [s].
    kick: Option<(i64, f64)>,
    /// Wiersz docelowej prędkości zakończonego rozruchu w `out` (do bariery wentylatora).
    kick_line: Option<(usize, usize)>,
    /// Osobne dysze: filament cofnięty przy zmianie narzędzia (z dodatkową długością) – wraca
    /// przy następnym użyciu tej dyszy [mm].
    /// Para: długość powrotu i cofnięta długość (różnica – dodatkowa długość) [mm].
    tool_retract: Vec<(f64, f64)>,
    /// Prąd ekstrudera podniesiony do rammingu (`high_current_on_filament_swap`) – do przywrócenia.
    high_current: bool,
}

struct Emitter<'a> {
    s: &'a S,
    /// Obiekty do etykiet (puste = bez etykiet).
    objects: &'a [ObjectInfo],
    /// Głowica drukująca w największej liczbie warstw (Orca `ToolOrdering::cal_most_used_extruder`,
    /// przy remisie wyższy numer) – robi zdjęcia poklatkowe.
    most_used: usize,
    st: State,
    out: String,
    blocks: Vec<Block>,
    /// Czy blok to ekstruzja (do obliczenia spowolnienia przy chłodzeniu).
    extruding: Vec<bool>,
    /// Typ linii bloku ekstruzji (None dla ruchów jałowych).
    block_roles: Vec<Option<Role>>,
    /// Prędkości ścieżek bieżącej warstwy.
    path_speeds: Vec<f64>,
    /// Temperatury dyszy ścieżek bieżącej warstwy.
    path_temps: Vec<u16>,
    /// Prędkości z ustawień i powody spowolnienia ścieżek bieżącej warstwy.
    path_nominal: Vec<f64>,
    path_reasons: Vec<SlowReason>,
    /// Miejsca retrakcji bieżącej warstwy.
    retract_at: Vec<[f32; 2]>,
    /// Bez retrakcji i z-hopu przy przejazdach (tryb wazy).
    no_retract: bool,
    /// Pressure advance ustawiany jawnie od pierwszej warstwy (wydruk zmienia go w zakresach).
    force_pa: bool,
    /// Górne powierzchnie bieżącej warstwy (z-hop tylko nad nimi; None = niepotrzebne).
    top: Option<TopCells>,
    /// Bieżąca warstwa to pierwsza.
    first_layer: bool,
    /// Nadpisania bieżącej warstwy (zakresy wysokości, ustawienia obiektu) – obowiązują też po
    /// zmianie narzędzia w środku warstwy.
    layer_ov: slicer::LayerOverrides,
    /// Wcześniejsze włączanie wentylatora: początek ostatniego wiersza w `out`, ruchy od ostatniej
    /// zmiany wentylatora (albo innej bariery) i miejsce tej bariery.
    line_at: usize,
    fan_moves: Vec<fan::FanMove>,
    fan_barrier: usize,
    /// Czas bieżącej warstwy (wentylator wg czasu warstwy).
    layer_time: Clock,
    /// Czy blok ekstruzji może zostać spowolniony przy chłodzeniu (bez zewnętrznych ścian
    /// przy `dont_slow_down_outer_wall`).
    slowable: Vec<bool>,
    /// Warstwa przejściowa wazy (pierwsza spiralna) i ostatnia warstwa spiralna.
    spiral_edge: (bool, bool),
    /// Akcje z suwaka warstw na początku bieżącej warstwy.
    actions: Vec<slicer::LayerAction>,
    /// Zmiany koloru: (filament, kolor, warstwa, zużycie filamentu [mm] w chwili zmiany).
    color_marks: Vec<(usize, String, usize, f64)>,
    /// Znacznik wygładzania przepływu następnego ruchu: (typ linii, ścieżka, odcinek).
    pe_tag: Option<(u8, usize, usize)>,
    /// Poprzednia warstwa spiralna (punkty G-code przed wygładzeniem XY, `spiral_mode_smooth`).
    spiral_prev: Vec<(f64, f64)>,
}

/// Stan przed warstwą dla wygładzania przepływu: koniec tekstu, liczba bloków, pozycja G-code
/// (X, Y, Z, E, F [mm/min]) i filament.
#[derive(Debug, Clone, Copy)]
struct PeFrom {
    out: usize,
    blocks: usize,
    pos: [f64; 5],
    tool: usize,
}

impl Emitter<'_> {
    fn pe_snapshot(&self) -> PeFrom {
        let (x, y) =
            if self.st.x.is_finite() && self.st.y.is_finite() { self.gpos(self.st.x, self.st.y) } else { (0.0, 0.0) };
        let z = if self.st.z.is_finite() { self.st.z + self.s.z_offset } else { 0.0 };
        PeFrom {
            out: self.out.len(),
            blocks: self.blocks.len(),
            pos: [x, y, z, self.st.e, self.st.f * 60.0],
            tool: self.st.tool,
        }
    }

    /// Wygładzanie przepływu wydrukowanej właśnie warstwy (Orca `PressureEqualizer`, po chłodzeniu):
    /// tekst warstwy zastąpiony, podzielone ruchy jako nowe bloki estymacji czasu. Zwraca
    /// prędkości odcinków zmienionych ścieżek warstwy (podgląd).
    fn equalize(&mut self, pe: &pressure_eq::PeConfig, from: PeFrom) -> Vec<Vec<f32>> {
        let res = pressure_eq::process(&self.out[from.out..], pe, from.pos, from.tool);
        self.out.truncate(from.out);
        self.out.push_str(&res.text);
        if !res.pieces.is_empty() {
            // Blok podzielony na kilka wierszy (wentylator z wyprzedzeniem): odcinki wszystkich wierszy.
            let mut by_block: HashMap<usize, Vec<pressure_eq::Piece>> = HashMap::new();
            for (b, p) in res.pieces {
                by_block.entry(b).or_default().extend(p);
            }
            let n = self.blocks.len();
            let mut blocks = Vec::with_capacity(n);
            let mut extruding = Vec::with_capacity(n);
            let mut roles = Vec::with_capacity(n);
            let mut slowable = Vec::with_capacity(n);
            for b in from.blocks..n {
                let base = self.blocks[b];
                match by_block.remove(&b) {
                    Some(pieces) => {
                        for p in pieces {
                            blocks.push(Block { dx: p.d[0], dy: p.d[1], dz: p.d[2], de: p.d[3], feed: p.feed, ..base });
                            extruding.push(self.extruding[b]);
                            roles.push(self.block_roles[b]);
                            slowable.push(self.slowable[b]);
                        }
                    }
                    None => {
                        blocks.push(base);
                        extruding.push(self.extruding[b]);
                        roles.push(self.block_roles[b]);
                        slowable.push(self.slowable[b]);
                    }
                }
            }
            self.blocks.truncate(from.blocks);
            self.blocks.extend(blocks);
            self.extruding.truncate(from.blocks);
            self.extruding.extend(extruding);
            self.block_roles.truncate(from.blocks);
            self.block_roles.extend(roles);
            self.slowable.truncate(from.blocks);
            self.slowable.extend(slowable);
        }
        // Położenia wierszy sprzed zmiany są nieaktualne – wcześniejszy wentylator nie sięga przed nią.
        self.line_at = self.out.len();
        self.fan_barrier_here();
        let mut seg: Vec<Vec<f32>> = vec![Vec::new(); self.path_speeds.len()];
        for (path, k, v) in res.seg_speeds {
            let Some(list) = seg.get_mut(path) else { continue };
            let base = self.path_speeds[path] as f32;
            if list.len() <= k {
                list.resize(k + 1, base);
            }
            list[k] = v as f32;
        }
        seg
    }
}

/// Szablon G-code: (tekst, warstwa, z, zużyty filament [mm], dodatkowe zmienne).
type RenderTpl<'a> = dyn Fn(&str, usize, f64, f64, &[(&str, Value)]) -> String + 'a;

impl Emitter<'_> {
    fn tool(&self) -> &Tool {
        &self.s.tools[self.st.tool.min(self.s.tools.len() - 1)]
    }

    /// Współrzędna Z w G-code z przesunięciem `z_offset`.
    fn zw(&mut self, z: f64) -> String {
        let z = z + self.s.z_offset;
        self.st.max_move_z = self.st.max_move_z.max(z);
        num(z, 3)
    }

    /// Punkt modelu we współrzędnych G-code bieżącego narzędzia (`extruder_offset`, strefy IDEX).
    fn gpos(&self, x: f64, y: f64) -> (f64, f64) {
        let (dx, dy) = self.s.shift_of(self.st.tool);
        (x + dx, y + dy)
    }

    /// Słowa `X… Y…` punktu modelu.
    fn xyw(&self, x: f64, y: f64) -> String {
        let (gx, gy) = self.gpos(x, y);
        format!("X{} Y{}", num(gx, 3), num(gy, 3))
    }

    /// Druk po obiekcie: zapas nad wydrukowanymi obiektami [mm] – Z-hop, co najmniej 2 mm.
    fn seq_hop(&self) -> f64 {
        self.tool().lift.height.max(2.0)
    }

    /// Druk po obiekcie: bezpieczna wysokość przejazdu nad wydrukowanymi obiektami [mm].
    fn seq_safe(&self) -> Option<f64> {
        self.st.seq_top.map(|t| t + self.seq_hop())
    }

    /// Wysokość dla szablonów G-code wykonywanych poza obiektem (`layer_z`, `toolchange_z`):
    /// przy druku po obiekcie co najmniej bezpieczna wysokość nad wydrukowanymi obiektami.
    fn safe_template_z(&self, z: f64) -> f64 {
        self.seq_safe().map_or(z, |t| t.max(z))
    }

    /// Druk po obiekcie: podniesienie nad wydrukowane obiekty przed G-code, który może przesunąć
    /// głowicę. Zejście na `hold` (wysokość warstwy) dopiero po przejeździe nad następną ścieżkę
    /// (`travel_via`). Druk warstwami – bez zmian.
    fn seq_lift(&mut self, hold: f64) {
        let Some(safe) = self.seq_safe() else { return };
        if self.st.seq_hold.is_none() {
            self.st.seq_hold = Some(hold);
        }
        if !self.st.z.is_finite() || self.st.z < safe - 1e-6 {
            self.move_z(safe);
        }
    }

    /// Przejazd na bieżącej wysokości prosto do (x, y), bez retrakcji i podnoszenia.
    fn travel_flat(&mut self, x: f64, y: f64) {
        if self.st.known_xy && (x - self.st.x).abs() < 1e-4 && (y - self.st.y).abs() < 1e-4 {
            return;
        }
        let f = self.travel_f();
        let xy = self.xyw(x, y);
        self.line(&format!("G0 {xy} F{}", num(f * 60.0, 0)));
        self.st.f = f;
        if self.st.known_xy {
            self.push_block(x - self.st.x, y - self.st.y, 0.0, 0.0, f, false);
        }
        self.st.x = x;
        self.st.y = y;
        self.st.known_xy = true;
        self.forget_wipe_path();
    }

    /// Zmiana filamentu przed ścieżką drukowaną filamentem `next`; `flush` – objętość [mm³],
    /// którą drukarka sama płucze w G-code zmiany (Bambu `flush_length`).
    fn tool_change(&mut self, next: usize, flush: f64, li: usize, z: f64, interface: bool, render_tpl: &RenderTpl) {
        let prev = self.st.tool;
        let layer_z = z;
        // Druk po obiekcie: szablony zmiany dostają wysokość ponad wydrukowanymi obiektami.
        let z = self.safe_template_z(z);
        let rammed = self.st.rammed.take();
        match rammed {
            Some(lane) => self.unload_filament(lane),
            None if !self.s.single_nozzle => {
                self.retract();
                self.retract_toolchange();
            }
            None => self.retract(),
        }
        // Wieża bez rzadkich warstw leży niżej niż warstwa – G-code zmiany zaczyna się
        // na wysokości warstwy (po retrakcji / wyładowaniu), nie przy wieży.
        if self.st.z.is_finite() && self.st.z < layer_z - 1e-6 {
            self.move_z(layer_z);
        }
        self.st.low_tower = false;
        self.set_object(None);
        // Druk po obiekcie: G-code zmiany przesuwa głowicę (np. do zsypu) – najpierw nad obiekty.
        self.seq_lift(layer_z);
        // Osobne dysze: poprzednia czeka w niższej temperaturze (`M104 T`), nowa jest
        // dogrzewana po zmianie. `idle_temperature` > 0 – ta temperatura (jak Orca).
        if let Some(delta) = self.s.ooze {
            let idle = self.tool().idle_temp;
            // Ostudzona w czasie rammingu: czuwanie liczone od temperatury druku, nie wyższe niż
            // obecna (studzenie zostaje).
            let slot = prev.min(self.s.tools.len() - 1);
            let base = self.st.precooled[slot].unwrap_or(self.st.nozzle);
            let mut standby = if idle > 0 { idle } else { (base + delta).max(0) };
            if self.st.precooled[slot].is_some() {
                standby = standby.min(self.st.nozzle);
            }
            self.line(&format!("M104 T{} S{standby} ; {STANDBY_TAG}", self.s.head(prev)));
        }
        let fend = render_tpl(&self.tool().filament_end.clone(), li, z, self.st.filament_mm, &[]);
        if !fend.trim().is_empty() {
            self.line(fend.trim_end());
            // Własny G-code mógł zmienić przyspieszenie – następne ustawienie wysyłamy zawsze.
            self.forget_motion();
        }
        let next_tool = self.s.tools[next.min(self.s.tools.len() - 1)].clone();
        let ov = self.layer_ov.clone();
        let new_temp = if li == 0 {
            next_tool.t_nozzle0
        } else {
            ov.nozzle_temperature.map(|t| t.round() as i64).unwrap_or(next_tool.t_nozzle)
        };
        let old_temp = self.st.nozzle;
        // Płukanie w drukarce [mm filamentu] i jego podział na odcinki jak w Orca
        // (`GCode.cpp`: do 4 odcinków po ok. 135 mm³, `flush_length_1` … `flush_length_4`).
        let flush_len = flush.max(0.0) / next_tool.fil_area.max(1e-9);
        let segments = flush_segments(flush, flush_len);
        let feedrate = |t: &Tool| {
            let v = (60.0 * t.mvs / t.fil_area.max(1e-9)) as i64;
            if v == 0 { 100 } else { v }
        };
        let old_feed = feedrate(self.tool());
        let (long_cut, cut_distance, long_ec, ec_distance) = {
            let t = self.tool();
            (t.long_cut, t.cut_distance, t.long_ec, t.ec_distance)
        };
        // Orca (`GCode.cpp`, wieża typu 1): spadek temperatury przed wieżą każdego filamentu –
        // 0 na styku materiałów i na pierwszej warstwie.
        let cooling: Vec<Value> = self
            .s
            .tools
            .iter()
            .map(|t| Value::Float(if interface || li == 0 { 0.0 } else { t.cooling_before_tower }))
            .collect();
        let vars: [(&str, Value); 26] = [
            // Numer tej zmiany narzędzia (Orca `toolchange_count`, od 1).
            ("toolchange_count", Value::Int(self.st.tool_changes as i64 + 1)),
            ("previous_extruder", Value::Int(prev as i64)),
            ("next_extruder", Value::Int(next as i64)),
            ("current_extruder", Value::Int(next as i64)),
            ("toolchange_z", Value::Float(z)),
            ("new_filament_temp", Value::Int(new_temp)),
            ("old_filament_temp", Value::Int(old_temp)),
            ("flush_length", Value::Float(flush_len)),
            ("flush_length_1", Value::Float(segments[0])),
            ("flush_length_2", Value::Float(segments[1])),
            ("flush_length_3", Value::Float(segments[2])),
            ("flush_length_4", Value::Float(segments[3])),
            ("first_flush_volume", Value::Float(flush_len / 2.0)),
            ("second_flush_volume", Value::Float(flush_len / 2.0)),
            ("old_filament_e_feedrate", Value::Int(old_feed)),
            ("new_filament_e_feedrate", Value::Int(feedrate(&next_tool))),
            ("max_layer_z", Value::Float(z)),
            // Orca: zmienne obecnego (wyładowywanego) filamentu – ustawiane po poprzedniej zmianie
            // (`GCode::set_extruder`), więc w G-code zmiany dotyczą filamentu obcinanego.
            ("current_filament_id", Value::Int(prev as i64)),
            ("long_retraction_when_cut", Value::Bool(long_cut)),
            ("retraction_distance_when_cut", Value::Float(cut_distance)),
            ("long_retraction_when_ec", Value::Bool(long_ec)),
            ("retraction_distance_when_ec", Value::Float(ec_distance)),
            // Styk materiałów na wieży (Orca `enable_tower_interface_features`).
            ("is_prime_tower_interface", Value::Bool(interface)),
            ("filament_tower_interface_purge_volume", Value::Float(next_tool.interface_purge)),
            ("filament_tower_interface_print_temp", Value::Int(next_tool.interface_temp)),
            ("filament_cooling_before_tower", Value::List(cooling)),
        ];
        let tc = render_tpl(&self.s.toolchange, li, z, self.st.filament_mm, &vars);
        // Filament wypłukany przez drukarkę (G-code zmiany) – do zużycia filamentu: tyle, ile
        // G-code naprawdę wytłacza (odcinki albo cała długość).
        let flushed = if !self.s.toolchange_flushes {
            0.0
        } else if self.s.toolchange_segments {
            segments.iter().sum()
        } else {
            flush_len
        };
        if flushed > 0.0 {
            let slot = next.min(self.s.tools.len() - 1);
            self.st.filament_mm += flushed;
            self.st.tool_mm[slot] += flushed;
            self.st.purge_nozzle[slot] += flushed;
        }
        let has_t = tc.lines().any(|l| {
            let w = l.split(';').next().unwrap_or("").trim();
            w.strip_prefix('T').is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit()))
        });
        if !tc.trim().is_empty() {
            self.line(tc.trim_end());
            // Własny G-code mógł zmienić przyspieszenie – następne ustawienie wysyłamy zawsze.
            self.forget_motion();
        }
        // Retrakcja w firmware: stan `G10` zostaje w firmware po zmianie narzędzia.
        let fw_retracted = self.s.firmware_retract && rammed.is_none() && self.st.retracted;
        // Ręczna zmiana filamentu (Orca `manual_filament_change`): bez poleceń `T`.
        if !has_t && !self.s.manual_change {
            self.line(&format!("T{next}"));
        }
        self.st.tool = next;
        self.st.tool_changes += 1;
        self.st.extra_s += self.s.toolchange_time;
        // Po zmianie filament jest załadowany, położenie głowicy nieznane. Osobne dysze: filament
        // cofnięty przy poprzedniej zmianie z tej dyszy wraca przed pierwszą ścieżką.
        let slot = next.min(self.s.tools.len() - 1);
        // Retrakcja w firmware: `G11` przed pierwszą ścieżką (w Marlinie bez skutku na dyszy
        // niecofniętej), więc stan firmware i nasz są zgodne.
        let (back, amt) = std::mem::take(&mut self.st.tool_retract[slot]);
        if self.s.firmware_retract {
            self.st.retracted = fw_retracted;
        } else {
            self.st.retracted = !self.s.single_nozzle && back > 0.0;
            self.st.retracted_len = back;
            self.st.retracted_amt = amt;
        }
        self.st.known_xy = false;
        if !self.s.relative_e {
            self.line("G92 E0");
            self.st.e = 0.0;
        }
        // Dysza ostudzona przy poprzedniej zmianie z niej (`filament_pre_cooling_temperature`) –
        // zawsze dogrzanie z czekaniem.
        let next_slot = next.min(self.s.tools.len() - 1);
        let cooled = self.st.precooled[next_slot].take().is_some();
        if new_temp != self.st.nozzle || self.s.ooze.is_some() || cooled {
            // Zapobieganie wyciekom: nowa dysza czekała w niższej temperaturze – zawsze M109.
            if self.s.single_nozzle && new_temp < self.st.nozzle && !cooled {
                self.line(&format!("M104 S{new_temp}"));
            } else if self.s.manual_change && !self.s.single_nozzle {
                // Bez polecenia `T` aktywne narzędzie się nie zmienia – dysza wskazana jawnie.
                self.line(&format!("M109 T{} S{new_temp}", self.s.head(next)));
            } else {
                self.line(&format!("M109 S{new_temp}"));
            }
            self.st.nozzle = new_temp;
        }
        if let Some(lane) = rammed {
            self.load_filament(lane, (self.st.x, self.st.y), &next_tool.unload);
        }
        // Orca: G-code startowy filamentu dostaje wartości retrakcji przed cięciem nowego filamentu.
        let cut = [
            ("long_retraction_when_cut", Value::Bool(next_tool.long_cut)),
            ("retraction_distance_when_cut", Value::Float(next_tool.cut_distance)),
        ];
        let fstart = render_tpl(&next_tool.filament_start, li, z, self.st.filament_mm, &cut);
        if !fstart.trim().is_empty() {
            self.line(fstart.trim_end());
            // Własny G-code mógł zmienić przyspieszenie – następne ustawienie wysyłamy zawsze.
            self.forget_motion();
        }
        // Adaptacyjny PA nowego filamentu – wyliczany przy jego pierwszej linii.
        self.st.apa_last = None;
        let pa = ov.pressure_advance.unwrap_or(next_tool.pa);
        if (ov.pressure_advance.is_some() || next_tool.adaptive.is_none())
            && (pa > 0.0 || self.st.pa.is_some() || self.force_pa)
        {
            self.set_pa(pa);
        }
        self.st.retract_len = ov.retraction_length.unwrap_or(next_tool.retract_len);
        self.st.retract_speed = ov.retraction_speed.unwrap_or(next_tool.retract_speed);
        if self.st.z.is_finite() {
            let zz = self.zw(self.st.z);
            self.line(&format!("G1 Z{zz} F{}", num(self.s.z_speed() * 60.0, 0)));
        }
        self.fan_barrier_here();
    }

    /// Przywraca zwykły prąd ekstrudera po rammingu (`high_current_on_filament_swap`). Stała
    /// wartość 550 jak w PrusaSlicerze / Orce (`WipeTower2::tool_change`: `set_extruder_trimpot(550)`
    /// – prąd oryginalnego MMU2 na Prusie MK3); własnego prądu drukarka nie zgłasza, więc innej
    /// wartości przywrócić się nie da.
    fn restore_current(&mut self) {
        if self.st.high_current {
            if let Some(cmd) = self.s.trimpot {
                self.line(&format!("{cmd}550"));
            }
            self.st.high_current = false;
        }
    }

    /// Akcje z suwaka warstw na początku warstwy `li` (PrusaSlicer / Orca
    /// `emit_custom_gcode_per_print_z`): znacznik dla przeglądarek G-code (`;PAUSE_PRINT`,
    /// `;COLOR_CHANGE,T0,#RRGGBB`, `;CUSTOM_GCODE`; w Bambu jak Orca: `; PAUSE_PRINTING`…) i G-code
    /// z ustawień drukarki ze zmiennymi `color_change_extruder`, `layer_num`, `layer_z`,
    /// `max_layer_z`. Przed akcją retrakcja (dysza jest już na wysokości nowej warstwy, nad
    /// wydrukiem) i wyjście z etykiety obiektu; po niej położenie XY, prędkość i przyspieszenie
    /// są nieznane, a Z – jak po zdjęciu poklatkowym. Po zmianie koloru filament jest uznany za
    /// wypchnięty (PrusaSlicer: `M600` kończy się czyszczeniem dyszy, bez powrotu retrakcji).
    /// Czas pauzy nie jest doliczany (jak w Orca).
    ///
    /// Druk po obiekcie: przed akcją podniesienie nad wydrukowane obiekty (G-code pauzy czy
    /// zmiany koloru parkuje głowicę), `layer_z` szablonów co najmniej na tej wysokości, a zejście
    /// na warstwę – dopiero nad następną ścieżką (jak przy zmianie narzędzia i zdjęciu).
    fn layer_actions(&mut self, li: usize, layer_z: f64, spiral: bool, render_tpl: &RenderTpl) {
        let z = self.safe_template_z(layer_z);
        let bambu = self.s.flavor == "bambu";
        let tag = |name: &str| if bambu { format!("; {name}") } else { format!(";{name}") };
        let multi = self.s.tools.len() > 1;
        for a in std::mem::take(&mut self.actions) {
            let cur = self.st.tool;
            let (text, color) = match &a.kind {
                // Zmiana narzędzia jest już w ścieżkach warstwy.
                slicer::ActionKind::ToolChange { .. } => continue,
                slicer::ActionKind::Pause { message } => {
                    let vars = [("color_change_extruder", Value::Int(cur as i64))];
                    let mut g = tag(if bambu { "PAUSE_PRINTING" } else { "PAUSE_PRINT" }) + "\n";
                    if !message.trim().is_empty() && !bambu {
                        g += &format!("M117 {}\n", slicer::layer_actions::one_line(message));
                    }
                    g += &render_tpl(&self.s.pause, li, z, self.st.filament_mm, &vars);
                    (g, None)
                }
                slicer::ActionKind::ColorChange { extruder, color } => {
                    let e = (*extruder).min(self.s.tools.len() - 1);
                    let vars = [("color_change_extruder", Value::Int(e as i64))];
                    // Tylko `#RRGGBB` – kolor z obcego pliku nie może wstawić G-code do komentarza.
                    let color = slicer::layer_actions::valid_color(color);
                    let mut g = tag("COLOR_CHANGE") + &format!(",T{e},{color}\n");
                    if multi && e != cur {
                        // PrusaSlicer: zmiana koloru filamentu, który teraz nie drukuje – pauza
                        // z komunikatem (`M600` wymieniłby filament w bieżącej dyszy).
                        g += &render_tpl(&self.s.pause, li, z, self.st.filament_mm, &vars);
                        g += &format!("\nM117 Change filament for Extruder {e}\n");
                    } else {
                        g += &render_tpl(&self.s.color_change, li, z, self.st.filament_mm, &vars);
                    }
                    (g, Some((e, color, e == cur)))
                }
                slicer::ActionKind::Custom { gcode } => (tag("CUSTOM_GCODE") + "\n" + gcode, None),
                slicer::ActionKind::Template => {
                    let g = render_tpl(&self.s.template_custom, li, z, self.st.filament_mm, &[]);
                    (tag("CUSTOM_GCODE") + "\n" + &g, None)
                }
            };
            if self.st.known_xy && !spiral {
                self.retract();
            }
            self.set_object(None);
            self.seq_lift(layer_z);
            self.emit_snippet(&text);
            self.st.known_xy = false;
            if let Some((e, color, refilled)) = color {
                let used = self.st.tool_mm.get(e).copied().unwrap_or(0.0);
                self.color_marks.push((e, color, li, used));
                if refilled {
                    self.st.retracted = false;
                    self.st.retracted_len = 0.0;
                    self.st.retracted_amt = 0.0;
                }
            }
            if self.st.seq_hold.is_some() {
                // Z po akcji nieznane albo niskie – z powrotem nad obiekty, zejście po przejeździe.
                self.st.z = f64::NAN;
                self.seq_lift(layer_z);
            } else if !self.st.z.is_finite() {
                self.move_z(layer_z);
            }
            self.fan_barrier_here();
        }
    }

    /// G-code zdjęcia poklatkowego (Orca `time_lapse_gcode`): po retrakcji (w trybie wazy bez
    /// niej – jak w Orce, gdzie waza nie dostaje retrakcji przy zdjęciu), poza obiektem. Potem
    /// położenie XY, prędkość i przyspieszenie są nieznane; Z – ostatnie bezwzględne z tego G-code,
    /// a gdy G-code przesuwa Z względnie (`G91`) albo bazuje osie (`G28`) – Z jest ustawiane od
    /// nowa na wysokość warstwy. Pozostawiony tryb względny jest wyłączany (`G90`).
    fn timelapse(&mut self, li: usize, z: f64, spiral: bool, render_tpl: &RenderTpl) {
        if self.s.timelapse.trim().is_empty() {
            return;
        }
        let g = self.render_timelapse(li, z, false, render_tpl);
        if g.trim().is_empty() {
            return;
        }
        if self.st.known_xy && !spiral {
            self.retract();
        }
        self.set_object(None);
        self.seq_lift(z);
        self.run_snippet(&g, z);
    }

    /// Zmienne wspólne zdjęcia poklatkowego i wykrywania oblepienia (Orca
    /// `generate_timelapse_gcode`, `insert_wrapping_detection_gcode`).
    fn head_vars(&self) -> [(&'static str, Value); 2] {
        [
            ("most_used_physical_extruder_id", Value::Int(self.most_used as i64)),
            ("curr_physical_extruder_id", Value::Int(self.s.head(self.st.tool) as i64)),
        ]
    }

    /// Masa wydrukowanego dotąd filamentu [g] (Orca `PrintStatistics::total_weight` przy zmianie
    /// warstwy).
    fn printed_mass(&self) -> f64 {
        self.st.tool_mm.iter().zip(&self.s.tools).map(|(mm, t)| mm * t.fil_area / 1000.0 * t.density).sum()
    }

    /// G-code zdjęcia: `inline` – w trakcie ekstruzji w najdalszym punkcie (Orca `skip_pos_pick`,
    /// `timelapse_inline_photo`).
    fn render_timelapse(&self, li: usize, z: f64, inline: bool, render_tpl: &RenderTpl) -> String {
        let [a, b] = self.head_vars();
        let vars = [
            ("timelapse_pos_x", Value::Int(0)),
            ("timelapse_pos_y", Value::Int(0)),
            ("has_timelapse_safe_pos", Value::Bool(false)),
            ("timelapse_inline_photo", Value::Bool(inline)),
            ("farthest_point_timelapse_enabled", Value::Bool(self.s.farthest_photo)),
            ("clear_to_x0", Value::Bool(false)),
            a,
            b,
        ];
        // Druk po obiekcie: `layer_z` co najmniej nad wydrukowanymi obiektami (OrcaSlicer podaje
        // wysokość warstwy – parkowanie na `layer_z + …` przecięłoby wcześniejsze obiekty).
        render_tpl(&self.s.timelapse, li, self.safe_template_z(z), self.st.filament_mm, &vars)
    }

    /// Zdjęcie w najdalszym punkcie warstwy, gdy głowica zdjęć właśnie do niego dojechała (Orca
    /// `check_and_insert_timelapse` w `_extrude`: koniec odcinka bliżej niż 0.5 mm).
    fn photo_check(&mut self) {
        let Some((px, py, _)) = &self.st.photo else { return };
        if self.s.head(self.st.tool) != self.most_used || (self.st.x - px).hypot(self.st.y - py) >= 0.5 {
            return;
        }
        let Some((_, _, g)) = self.st.photo.take() else { return };
        let z = self.st.z;
        self.emit_snippet(&g);
        if !self.st.z.is_finite() && z.is_finite() {
            self.move_z(z);
        }
    }

    /// Własny G-code poza obiektem (zdjęcie, wykrywanie oblepienia): potem położenie XY, prędkość
    /// i przyspieszenie są nieznane, Z jak w [`Emitter::timelapse`].
    fn run_snippet(&mut self, g: &str, z: f64) {
        self.emit_snippet(g);
        self.st.known_xy = false;
        if self.st.seq_hold.is_some() {
            // Z po zdjęciu nieznane albo niskie – z powrotem nad obiekty, zejście po przejeździe.
            self.st.z = f64::NAN;
            self.seq_lift(z);
        } else if !self.st.z.is_finite() {
            self.move_z(z);
        }
        self.fan_barrier_here();
    }

    /// Filament ścieżki (zużyty od `before`) liczony do płukania: wieża albo obiekty.
    fn note_purge(&mut self, path: &ExtrusionPath, before: f64) {
        let d = self.st.filament_mm - before;
        let slot = self.st.tool.min(self.s.tools.len() - 1);
        if path.role == Role::WipeTower {
            self.st.purge_tower[slot] += d;
        } else if path.purge {
            self.st.purge_objects[slot] += d;
        }
    }

    /// Ruch E [mm] w miejscu (ujemny = wyciąganie) z prędkością `speed` [mm/s].
    fn e_move(&mut self, de: f64, speed: f64) {
        if de.abs() < 1e-6 {
            return;
        }
        let e = self.e_word(de);
        self.line(&format!("G1 E{e} F{}", num(speed * 60.0, 0)));
        self.st.f = speed;
        self.push_block(0.0, 0.0, 0.0, de, speed, false);
    }

    /// Ruch E [mm] z prędkością filamentu `speed` [mm/s] połączony z ruchem w X w stronę
    /// `toward` (bez kropli w jednym miejscu); droga X skrócona, by X nie przekroczył 50 mm/s
    /// (PrusaSlicer `load_move_x_advanced`).
    fn e_move_x(&mut self, toward: f64, de: f64, speed: f64) {
        if de.abs() < 1e-6 {
            return;
        }
        let time = de.abs() / speed.max(0.01);
        let mut dist = (toward - self.st.x).abs();
        if dist / time > 50.0 {
            dist = 50.0 * time;
        }
        if dist < 1e-3 {
            self.e_move(de, speed);
            return;
        }
        let x = self.st.x + dist * (toward - self.st.x).signum();
        let e = self.e_word(de);
        let f = dist / time;
        self.line(&format!("G1 X{} E{e} F{}", num(self.gpos(x, 0.0).0, 3), num(f * 60.0, 0)));
        self.st.f = f;
        self.push_block(x - self.st.x, 0.0, 0.0, de, f, false);
        self.st.x = x;
    }

    /// Ruch E o `de` [mm] trwający `time` [s] połączony z ruchem w X dokładnie do `x`.
    fn e_move_timed_x(&mut self, x: f64, de: f64, time: f64) {
        if de.abs() < 1e-6 {
            return;
        }
        let time = time.max(1e-3);
        let dist = (x - self.st.x).abs();
        if dist < 1e-3 {
            self.e_move(de, de.abs() / time);
            return;
        }
        let e = self.e_word(de);
        let f = dist / time;
        self.line(&format!("G1 X{} E{e} F{}", num(self.gpos(x, 0.0).0, 3), num(f * 60.0, 0)));
        self.st.f = f;
        self.push_block(x - self.st.x, 0.0, 0.0, de, f, false);
        self.st.x = x;
    }

    /// Ramming na pasie wieży: stary filament wyciskany odcinkami po 0,25 s z prędkościami
    /// objętościowymi profilu (`filament_ramming_parameters`), wzdłuż punktów ścieżki.
    fn ram(&mut self, path: &ExtrusionPath) {
        let Some(profile) = self.tool().ramming.clone() else { return };
        let pts: Vec<(f64, f64)> = path.points.iter().map(|p| (unscaled(p.x), unscaled(p.y))).collect();
        let (xl, xr) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)));
        let area = S::area(path.width, path.height);
        let per_mm = area / self.tool().fil_area;
        // PrusaSlicer / Orca (`WipeTower2::set_extruder_trimpot`): wyższy prąd silnika ekstrudera
        // na ramming, przywracany po płukaniu nowego filamentu (tylko jedna dysza – MMU).
        if profile.unload
            && let Some(cmd) = self.s.trimpot
        {
            self.line(&format!("{cmd}750"));
            self.st.high_current = true;
        }
        self.line("; CP TOOLCHANGE UNLOAD (ramming)");
        // Orca (wieża typu 1, zmiana ekstrudera): dysza stygnie do `filament_pre_cooling_temperature`
        // już w czasie rammingu.
        if profile.pre_cool > 0 && profile.pre_cool < self.st.nozzle {
            self.line(&format!("M104 S{}", profile.pre_cool));
            let slot = self.st.tool.min(self.s.tools.len() - 1);
            self.st.precooled[slot] = Some(self.st.nozzle);
            self.st.nozzle = profile.pre_cool;
        }
        let mut next = 1;
        'steps: for &v in &profile.speeds {
            if v <= 0.0 {
                continue;
            }
            let speed = v / area;
            let mut left = v * profile.step_s / area;
            while left > 1e-6 {
                let Some(&(tx, ty)) = pts.get(next) else {
                    // Pas za krótki na profil rammingu – reszta pominięta.
                    self.st.ram_cut += 1;
                    break 'steps;
                };
                let d = ((tx - self.st.x).powi(2) + (ty - self.st.y).powi(2)).sqrt();
                if d <= left + 1e-9 {
                    self.extrude_to(tx, ty, per_mm, speed);
                    left -= d;
                    next += 1;
                } else {
                    let k = left / d;
                    let (x, y) = (self.st.x + (tx - self.st.x) * k, self.st.y + (ty - self.st.y) * k);
                    self.extrude_to(x, y, per_mm, speed);
                    left = 0.0;
                }
            }
        }
        // Orca `filament_ramming_travel_time`: ruch wsteczny bez wytłaczania po rammingu
        // (z prędkością przejazdu, najwyżej do początku pasa).
        if profile.reverse_s > 0.0
            && let Some(&(x0, y0)) = pts.first()
        {
            let d = (x0 - self.st.x).hypot(y0 - self.st.y);
            let f = self.s.travel_speed.max(1.0);
            let k = (profile.reverse_s * f / d.max(1e-9)).min(1.0);
            if d > 1e-3 {
                let (x, y) = (self.st.x + (x0 - self.st.x) * k, self.st.y + (y0 - self.st.y) * k);
                self.line(&format!("G1 {} F{}", self.xyw(x, y), num(f * 60.0, 0)));
                self.st.f = f;
                self.push_block(x - self.st.x, y - self.st.y, 0.0, 0.0, f, false);
                self.st.x = x;
                self.st.y = y;
            }
        }
        // Wyładowanie do rurki chłodzącej tylko przy jednej dyszy (MMU); osobne dysze – zwykła
        // retrakcja przy zmianie.
        if profile.unload {
            self.st.rammed = Some((xl, xr));
        }
    }

    /// Po rammingu: szybkie wyciągnięcie do rurki chłodzącej, ruchy chłodzące i odstawienie
    /// filamentu w pozycji parkowania (PrusaSlicer `WipeTower::toolchange_Unload`).
    fn unload_filament(&mut self, (xl, xr): (f64, f64)) {
        let u = self.tool().unload.clone();
        let (ctr, ctl, park) =
            (self.s.cooling_tube_retraction, self.s.cooling_tube_length, self.s.parking_pos_retraction);
        self.forget_wipe_path();
        // Ile filamentu już wyciągnięto (do rurki chłodzącej); ruchy chłodzące wracają na to samo.
        let mut withdrawn = 0.0;
        if ctr != 0.0 || ctl != 0.0 {
            // 15 mm na początku (koniec rammingu), reszta coraz wolniej.
            let total = ctr + ctl / 2.0 - 15.0;
            self.e_move(-15.0, u.unloading_speed_start);
            self.e_move(-0.7 * total, u.unloading_speed);
            self.e_move(-0.2 * total, 0.5 * u.unloading_speed);
            self.e_move(-0.1 * total, 0.3 * u.unloading_speed);
            withdrawn = ctr + ctl / 2.0;
        }
        if u.cooling_moves > 0 && ctl > 0.0 {
            let x0 = self.st.x;
            let turn = if xr - x0 > x0 - xl { xr } else { xl };
            let inc = (u.cooling_final_speed - u.cooling_initial_speed) / (2.0 * u.cooling_moves as f64 - 1.0).max(1.0);
            for i in 0..u.cooling_moves {
                let speed = (u.cooling_initial_speed + inc * 2.0 * i as f64).max(0.01);
                let back = (speed + inc).max(0.01);
                // Ruch tam i z powrotem na tę samą odległość (X najwyżej 50 mm/s w obu), więc
                // głowica wraca dokładnie do x0.
                let (t1, t2) = (ctl / speed, ctl / back);
                let dist = (turn - x0).abs().min(50.0 * t1.min(t2));
                let x1 = x0 + dist * (turn - x0).signum();
                // Orca (`WipeTower2::toolchange_Unload`, `filament_stamping_distance`):
                // między ruchami chłodzącymi końcówka filamentu „stemplowana” – wsuwana
                // w stronę dyszy i wyciągana z powrotem.
                if i > 0 && u.stamping_distance > 0.0 {
                    self.stamp(&u, (xl, xr));
                }
                self.e_move_timed_x(x1, ctl, t1);
                self.e_move_timed_x(x0, -ctl, t2);
            }
        }
        if u.delay > 0.0 {
            self.line(&format!("G4 S{}", num(u.delay, 0)));
            self.st.extra_s += u.delay;
        }
        // Do pozycji parkowania: łącznie (z wyciągnięciem powyżej) `parking_pos_retraction`
        // (PrusaSlicer: `retract(-cooling_tube_length/2 + parking_pos_retraction - cooling_tube_retraction)`).
        self.e_move(withdrawn - park, 2000.0 / 60.0);
        self.st.retracted = true;
        self.st.retracted_len = 0.0;
    }

    /// Początek płukania na styku materiałów (Orca `WipeTower2::tool_change`, interface layer):
    /// `M109` do temperatury styku, przy chłodzeniu w trakcie wieży od razu `M104` zwykłej,
    /// wstępne wytłoczenie `filament_tower_interface_pre_extrusion_length` mm na drodze
    /// `…_dist` mm (F600). Zwraca temperaturę do przywrócenia po pasie (None = nic).
    fn tower_interface_start(&mut self, toward: (f64, f64)) -> Option<i64> {
        let (temp, pre_dist, pre_len) = (self.tool().interface_temp, self.tool().pre_dist, self.tool().pre_len);
        let base = self.st.nozzle;
        let mut restore = None;
        if temp > 0 && temp != base {
            self.line(&format!("M109 S{temp} ; tower interface"));
            self.st.nozzle = temp;
            if self.s.tower_cooldown {
                self.line(&format!("M104 S{base}"));
                self.st.nozzle = base;
            } else {
                restore = Some(base);
            }
        }
        // Orca: `target_x = x + pre_dist` przycięte do pola płukania – tu wzdłuż pierwszego
        // odcinka pasa (oś wieży, także obróconej), najwyżej do jego końca.
        let (dx, dy) = (toward.0 - self.st.x, toward.1 - self.st.y);
        let len = dx.hypot(dy);
        if pre_dist > 0.0 && pre_len > 0.0 && self.st.known_xy && len > 1e-6 {
            let d = pre_dist.min(len);
            let (x, y) = (self.st.x + dx / len * d, self.st.y + dy / len * d);
            let e = self.e_word(pre_len);
            self.line(&format!("G1 {} E{e} F600", self.xyw(x, y)));
            self.st.f = 10.0;
            self.push_block(x - self.st.x, y - self.st.y, 0.0, pre_len, 10.0, false);
            self.st.x = x;
            self.st.y = y;
            self.st.filament_mm += pre_len;
        }
        restore
    }

    /// Stemplowanie końcówki filamentu (Orca `WipeTower2::toolchange_Unload`): filament wsuwany
    /// o `filament_stamping_distance` + połowę rurki chłodzącej (ostatnie 5 mm szybko, z
    /// ruchem do punktu zwrotnego najwyżej 20 mm od miejsca) i wyciągany z prędkością
    /// wyładowania.
    fn stamp(&mut self, u: &UnloadCfg, (xl, xr): (f64, f64)) {
        let dist = u.stamping_distance + self.s.cooling_tube_length / 2.0;
        let x0 = self.st.x;
        let turn = if xr - x0 > x0 - xl { (x0 + 20.0).min(xr) } else { (x0 - 20.0).max(xl) };
        let speed = if u.stamping_speed > 0.0 { u.stamping_speed } else { u.loading_speed };
        if dist > 5.0 {
            self.e_move_x(turn, dist - 5.0, speed);
            self.e_move_x(x0, 5.0, self.s.travel_speed.max(speed));
        } else {
            self.e_move_x(turn, dist / 2.0, speed);
            self.e_move_x(x0, dist / 2.0, speed);
        }
        self.e_move(-dist, u.unloading_speed.max(0.01));
    }

    /// Ładowanie nowego filamentu z pozycji parkowania po zmianie: na pasie rammingu
    /// (`at` – miejsce przed zmianą), jak PrusaSlicer `WipeTower::toolchange_Load`.
    fn load_filament(&mut self, (xl, xr): (f64, f64), at: (f64, f64), u: &UnloadCfg) {
        let edist = self.s.parking_pos_retraction + self.s.extra_loading_move;
        if edist.abs() < 1e-6 {
            self.st.retracted = false;
            return;
        }
        // Zmiana mogła przesunąć głowicę (własny G-code) – powrót na pas.
        let f = self.s.travel_speed;
        self.line(&format!("G1 {} F{}", self.xyw(at.0, at.1), num(f * 60.0, 0)));
        self.st.f = f;
        self.st.x = at.0;
        self.st.y = at.1;
        self.st.known_xy = true;
        self.line("; CP TOOLCHANGE LOAD");
        let x0 = at.0;
        let turn = if x0 - xl < xr - x0 { xr } else { xl };
        self.e_move(0.2 * edist, u.loading_speed_start);
        self.e_move_x(turn, 0.7 * edist, u.loading_speed);
        self.e_move_x(x0, 0.1 * edist, 0.1 * u.loading_speed);
        self.st.retracted = false;
    }

    /// Bieżąca zadana temperatura dyszy dla podglądu.
    fn nozzle_u16(&self) -> u16 {
        self.st.nozzle.clamp(0, u16::MAX as i64) as u16
    }

    fn line(&mut self, l: &str) {
        self.line_at = self.out.len();
        self.out.push_str(l);
        self.out.push('\n');
    }

    /// Przełącza etykietę obiektu (Klipper: `EXCLUDE_OBJECT_START/END`, inne: `M486`).
    fn set_object(&mut self, obj: Option<usize>) {
        if self.st.object == obj {
            return;
        }
        let klipper = self.s.flavor == "klipper";
        if let Some(prev) = self.st.object {
            let l = if klipper {
                format!("EXCLUDE_OBJECT_END NAME={}", self.objects[prev].name)
            } else {
                "M486 S-1".into()
            };
            self.line(&l);
        }
        if let Some(o) = obj {
            let l = if klipper {
                format!("EXCLUDE_OBJECT_START NAME={}", self.objects[o].name)
            } else {
                format!("M486 S{o}")
            };
            self.line(&l);
        }
        self.st.object = obj;
    }

    /// Własny G-code mógł zmienić przyspieszenie i jerk – następne ustawienia wysyłamy zawsze.
    fn forget_motion(&mut self) {
        self.st.accel = -1.0;
        self.st.jerk = -1.0;
    }

    /// Przywróć tryby generatora przed następnym ruchem (także retrakcją przed zmianą warstwy).
    fn emit_snippet(&mut self, g: &str) {
        self.line(g.trim_end());
        self.forget_motion();
        self.st.f = -1.0;
        let effect = snippet_effect(g, self.st.z + self.s.z_offset);
        self.st.max_move_z = self.st.max_move_z.max(effect.max_z);
        if effect.relative_at_end {
            self.line("G90");
        }
        // W części firmware G90 zmienia też interpretację E.
        if effect.changed_mode {
            self.line(if self.s.relative_e { "M83" } else { "M82" });
        }
        if effect.touched_e && !self.s.relative_e {
            if !effect.zeroed_e {
                self.line("G92 E0");
            }
            self.st.e = 0.0;
        }
        if effect.moved_xy {
            self.st.known_xy = false;
            self.forget_wipe_path();
        }
        match effect.z {
            SnippetZ::Untouched => {}
            SnippetZ::Absolute(at) => self.st.z = at - self.s.z_offset,
            SnippetZ::Unknown => self.st.z = f64::NAN,
        }
    }

    fn layer_snippet(&mut self, g: &str) {
        if g.trim().is_empty() {
            return;
        }
        let z = self.st.z;
        self.emit_snippet(g);
        if z.is_finite() && (!self.st.z.is_finite() || (self.st.z - z).abs() > 1e-6) {
            self.move_z(z);
        }
    }

    /// Przyspieszenie `a` (0 = bez zmiany) i jerk `jerk` (0 = bez zmiany) jak w Orca
    /// (`GCodeWriter::set_accel_and_jerk` – Klipper jednym `SET_VELOCITY_LIMIT`,
    /// `set_print_acceleration` + `set_jerk_xy` – inne: `M204` i `M205 X Y`).
    fn set_accel_jerk(&mut self, a: f64, jerk: f64) {
        let s = self.s;
        let set_a = s.accel_default > 0.0 && a > 0.0 && (a - self.st.accel).abs() >= 0.5;
        let (jx, jy) = match &s.jerk {
            Some(j) if jerk >= 0.01 => {
                let cap = |v: f64, m: f64| if m > 0.0 { v.min(m) } else { v };
                let (mx, my) = j.max_xy.unwrap_or((0.0, 0.0));
                (cap(jerk, mx), cap(jerk, my))
            }
            _ => (0.0, 0.0),
        };
        let set_j = jx > 0.0 && (jx.min(jy) - self.st.jerk).abs() > 1e-6;
        if !set_a && !set_j {
            return;
        }
        let v = num(a, 0);
        if s.flavor == "klipper" {
            let mut l = String::from("SET_VELOCITY_LIMIT");
            if set_a {
                let _ = write!(l, " ACCEL={v}");
                if let Some(f) = s.accel_to_decel {
                    let _ = write!(l, " ACCEL_TO_DECEL={} MINIMUM_CRUISE_RATIO={}", num(a * f, 0), num(1.0 - f, 2));
                }
            }
            if set_j {
                let _ = write!(l, " SQUARE_CORNER_VELOCITY={}", num(jx.min(jy), 2));
            }
            self.line(&l);
        } else {
            if set_a {
                let l = match s.flavor.as_str() {
                    "reprapfirmware" => format!("M204 P{v} T{v}"),
                    _ => format!("M204 S{v}"),
                };
                self.line(&l);
            }
            if set_j {
                let mut l = format!("M205 X{} Y{}", num(jx, 2), num(jy, 2));
                // Bambu: jerk Z i E z limitów maszyny (jak Orca dla drukarek BBL).
                if s.flavor == "bambu"
                    && let Some(j) = &s.jerk
                {
                    let _ = write!(l, " Z{} E{}", num(j.ze.0, 2), num(j.ze.1, 2));
                }
                self.line(&l);
            }
        }
        if set_a {
            self.st.accel = a;
        }
        if set_j {
            self.st.jerk = jx.min(jy);
        }
    }

    /// Jerk zadany ruchom do estymacji czasu (0 = z limitów maszyny).
    fn block_jerk(&self) -> f64 {
        if self.s.jerk.is_some() && self.st.jerk > 0.0 { self.st.jerk } else { 0.0 }
    }

    fn block_accel(&self, extruding: bool) -> f64 {
        if self.s.accel_default > 0.0 {
            self.st.accel
        } else if extruding {
            self.s.machine_accel_extrude
        } else {
            self.s.machine_accel_travel
        }
    }

    fn set_fan(&mut self, percent: f64) {
        let v = (percent.clamp(0.0, 100.0) * 2.55).round() as i64;
        if v == self.st.fan {
            return;
        }
        // Rozruch (`fan_kickstart`, jak FanMover w Orca bez wyprzedzenia): przy podniesieniu
        // o ponad 10% najpierw 100%, docelowa prędkość po `fan_kickstart` × wzrost / 100%
        // sekund ruchów (`push_block`).
        let kick = if v < 255 { self.kick_time(v, 26) } else { 0.0 };
        self.st.kick = None;
        self.st.fan = v;
        if v == 0 {
            self.line("M107")
        } else if kick > 0.0 {
            self.line("M106 S255");
            self.st.kick = Some((v, kick));
        } else {
            self.line(&format!("M106 S{v}"))
        }
        self.fan_barrier_here();
    }

    /// Czas rozruchu [s] przy podniesieniu wentylatora do `v` (0–255) o co najmniej `min`
    /// (Orca FanMover: `fan_kickstart` × wzrost / 100%); 0 = bez rozruchu.
    fn kick_time(&self, v: i64, min: i64) -> f64 {
        let up = v - self.st.fan.max(0);
        if self.s.fan_kickstart <= 0.0 || up <= 0 || up < min {
            return 0.0;
        }
        self.s.fan_kickstart * up as f64 / 255.0
    }

    /// Koniec rozruchu wentylatora po ruchu trwającym `t` [s]. Bez bariery: późniejsze nawisy
    /// nadal mogą włączać wentylator wcześniej (wiersz docelowej prędkości jest wtedy usuwany).
    fn kick_progress(&mut self, t: f64) {
        let Some((v, left)) = self.st.kick else { return };
        if t + 1e-9 >= left {
            self.st.kick = None;
            let at = self.out.len();
            self.line(&format!("M106 S{v}"));
            self.st.kick_line = Some((at, self.out.len()));
        } else {
            self.st.kick = Some((v, left - t));
        }
    }

    /// Dodatkowy (boczny) wentylator części [%] – tylko w drukarkach, które go mają
    /// (`auxiliary_fan`); bez powtarzania tej samej wartości.
    fn set_aux(&mut self, percent: f64) {
        let s = self.s;
        let Some(cmd) = &s.aux else { return };
        let v = cmd.level(percent);
        if v == self.st.aux {
            return;
        }
        let l = cmd.line(v);
        self.st.aux = v;
        self.line(&l);
        self.fan_barrier_here();
    }

    /// Dodatkowy wentylator warstwy `li` dla bieżącego filamentu (zob. [`Self::aux_base_for`]).
    fn aux_base(&self, li: usize) -> f64 {
        self.aux_base_for(li, self.st.tool)
    }

    /// Dodatkowy wentylator warstwy `li` dla filamentu `tool`: 0 przez pierwsze warstwy bez
    /// wentylatora (`disable_fan_first_layers`), potem `additional_cooling_fan_speed`.
    fn aux_base_for(&self, li: usize, tool: usize) -> f64 {
        let t = self.s.tools.get(tool.min(self.s.tools.len().saturating_sub(1)));
        t.map_or(0.0, |t| if li < t.cool.off_layers { 0.0 } else { t.aux_fan })
    }

    /// Wentylator warstwy `li` dla filamentu `tool` (czas warstwy z `layer_time`).
    fn fans_for(&self, li: usize, tool: usize) -> LayerFans {
        self.s.fans_for(li, tool, self.layer_time)
    }

    fn e_word(&mut self, de: f64) -> String {
        self.st.e += de;
        if self.s.relative_e { num(de, 5) } else { num(self.st.e, 5) }
    }

    fn push_block(&mut self, dx: f64, dy: f64, dz: f64, de: f64, feed: f64, extruding: bool) {
        self.note_fan_move(dx, dy, dz, de, feed);
        let accel = self.block_accel(extruding);
        let jerk = self.block_jerk();
        self.blocks.push(Block { dx, dy, dz, de, feed, accel, jerk });
        self.extruding.push(extruding);
        self.block_roles.push(if extruding { self.st.role } else { None });
        let fixed = self.st.role == Some(Role::OuterWall) && self.tool().cool.dont_slow_outer;
        self.slowable.push(extruding && !fixed);
        if self.st.kick.is_some() && feed > 0.0 {
            let d = (dx * dx + dy * dy + dz * dz).sqrt();
            self.kick_progress(if d > 1e-9 { d / feed } else { de.abs() / feed });
        }
    }

    fn retract(&mut self) {
        let len = self.st.retract_len;
        let fw = self.s.firmware_retract;
        if self.st.retracted || (len <= 0.0 && !fw) {
            self.forget_wipe_path();
            return;
        }
        if self.st.known_xy {
            self.retract_at.push([self.st.x as f32, self.st.y as f32]);
        }
        if fw {
            // Retrakcja w firmware (Orca `GCodeWriter::_retract`): `G10`, bez wycierania;
            // długość z ustawień tylko do szacowania czasu.
            self.firmware_retraction(len);
            self.forget_wipe_path();
            return;
        }
        let (dist, before) = (self.tool().wipe_distance, self.tool().retract_before_wipe);
        if dist > 0.0 && self.st.known_xy && self.st.wipe_path.len() >= 2 {
            // Wycieranie: część retrakcji w miejscu, reszta w trakcie ruchu wstecz po ostatniej
            // ścieżce (jak w PrusaSlicer/Orca); gdy ścieżka krótsza niż droga – reszta na końcu.
            let first = len * before;
            self.retract_e(first);
            let left = self.wipe(dist, len - first);
            self.retract_e(left);
        } else {
            self.retract_e(len);
        }
        self.st.retracted = true;
        self.st.retracted_amt = len;
        // Powrót o retrakcję i `retract_restart_extra` (ujemna – mniej niż retrakcja).
        self.st.retracted_len = (len + self.tool().restart_extra).max(0.0);
        self.forget_wipe_path();
    }

    /// `G10` (retrakcja w firmware); `len` [mm] – do szacowania czasu.
    fn firmware_retraction(&mut self, len: f64) {
        self.line("G10 ; retract");
        if len > 0.0 {
            let f = self.st.retract_speed;
            self.push_block(0.0, 0.0, 0.0, -len, f, false);
        }
        self.st.retracted = true;
        self.st.retracted_amt = len;
        self.st.retracted_len = len;
    }

    /// Retrakcja przed zmianą narzędzia z osobnymi dyszami (`retract_length_toolchange`, jak
    /// PrusaSlicer/Orca `retract_for_toolchange`: cofa tyle, ile brakuje do tej długości).
    /// Filament wraca (z `retract_restart_extra_toolchange`) przy następnym użyciu tej dyszy.
    fn retract_toolchange(&mut self) {
        let t = self.tool();
        let (len, extra) = (t.retract_toolchange, t.restart_extra_toolchange);
        let slot = self.st.tool.min(self.s.tools.len() - 1);
        if self.s.firmware_retract {
            // Orca `_retract`: z retrakcją w firmware zawsze jeden `G10` (długość ustawia firmware).
            if !self.st.retracted {
                self.firmware_retraction(len);
            }
            self.forget_wipe_path();
            return;
        }
        let done = if self.st.retracted { self.st.retracted_amt } else { 0.0 };
        let normal_extra = if self.st.retracted { self.st.retracted_len - self.st.retracted_amt } else { 0.0 };
        let more = (len - done).max(0.0);
        if more > 1e-6 {
            if self.st.known_xy {
                self.retract_at.push([self.st.x as f32, self.st.y as f32]);
            }
            self.retract_e(more);
        }
        let total = done + more;
        let back = total + if more > 1e-6 { extra } else { normal_extra };
        self.st.tool_retract[slot] = if total > 1e-6 { (back.max(0.0), total) } else { (0.0, 0.0) };
        self.st.retracted = total > 1e-6;
        self.forget_wipe_path();
    }

    /// Retrakcja w miejscu o `len` [mm].
    fn retract_e(&mut self, len: f64) {
        if len <= 1e-6 {
            return;
        }
        let e = self.e_word(-len);
        let f = self.st.retract_speed;
        self.line(&format!("G1 E{e} F{}", num(f * 60.0, 0)));
        self.st.f = f;
        self.push_block(0.0, 0.0, 0.0, -len, f, false);
    }

    /// Ruch wstecz po ostatnio wydrukowanej drodze o `dist` [mm] z retrakcją `amount` [mm]
    /// rozłożoną równo na drogę. Zwraca część retrakcji niewykonaną (za krótka droga).
    fn wipe(&mut self, dist: f64, amount: f64) -> f64 {
        // Orca `role_based_wipe_speed`: prędkość ostatnio drukowanej linii.
        let travel = if self.s.role_wipe && self.st.last_extrude_f > 0.0 {
            self.st.last_extrude_f
        } else {
            self.s.travel_speed * self.s.wipe_speed
        };
        // Bez szybszego cofania filamentu niż prędkość retrakcji.
        let e_rate_cap = if amount > 1e-9 { self.st.retract_speed * dist / amount } else { f64::INFINITY };
        let f = travel.min(e_rate_cap).max(1.0);
        let per_mm = amount / dist;
        let mut left = dist;
        let mut done_e = 0.0;
        let pts: Vec<(f64, f64)> = self.st.wipe_path.iter().rev().skip(1).copied().collect();
        self.line(";WIPE_START");
        let mut first = true;
        for (px, py) in pts {
            if left <= 1e-6 {
                break;
            }
            let (dx, dy) = (px - self.st.x, py - self.st.y);
            let seg = dx.hypot(dy);
            if seg < 1e-6 {
                continue;
            }
            let t = (left / seg).min(1.0);
            let (x, y) = (self.st.x + dx * t, self.st.y + dy * t);
            let step = seg * t;
            let de = step * per_mm;
            let mut l = format!("G1 {}", self.xyw(x, y));
            if de > 1e-9 {
                let e = self.e_word(-de);
                let _ = write!(l, " E{e}");
            }
            if first {
                let _ = write!(l, " F{}", num(f * 60.0, 0));
                first = false;
            }
            self.line(&l);
            self.st.f = f;
            self.push_block(x - self.st.x, y - self.st.y, 0.0, -de, f, false);
            self.st.x = x;
            self.st.y = y;
            left -= step;
            done_e += de;
        }
        self.line(";WIPE_END");
        (amount - done_e).max(0.0)
    }

    /// Zapamiętuje wydrukowany odcinek do (x, y) – droga do wycierania (tylko ostatnie
    /// `wipe_distance` mm).
    fn note_extrusion(&mut self, x: f64, y: f64) {
        let dist = self.tool().wipe_distance;
        if dist <= 0.0 {
            return;
        }
        if self.st.hanging {
            // Wycieranie nie wraca na nawis (zatrzymuje się na jego początku).
            self.forget_wipe_path();
            return;
        }
        let st = &mut self.st;
        if st.wipe_path.is_empty() {
            st.wipe_path.push_back((st.x, st.y));
        }
        let last = *st.wipe_path.back().unwrap();
        st.wipe_len += (x - last.0).hypot(y - last.1);
        st.wipe_path.push_back((x, y));
        while st.wipe_path.len() > 2 {
            let (a, b) = (st.wipe_path[0], st.wipe_path[1]);
            let first = (b.0 - a.0).hypot(b.1 - a.1);
            if st.wipe_len - first < dist {
                break;
            }
            st.wipe_len -= first;
            st.wipe_path.pop_front();
        }
    }

    fn forget_wipe_path(&mut self) {
        self.st.wipe_path.clear();
        self.st.wipe_len = 0.0;
    }

    fn deretract(&mut self) {
        if !self.st.retracted {
            return;
        }
        let len = self.st.retracted_len;
        let f = self.tool().deretract_speed;
        self.st.retracted = false;
        if self.s.firmware_retract {
            self.line("G11 ; unretract");
            if len > 1e-3 {
                self.push_block(0.0, 0.0, 0.0, len, f, false);
            }
            return;
        }
        if len <= 1e-9 {
            return;
        }
        // Dodatkowa długość (`retract_restart_extra`) to zużyty filament.
        let extra = len - self.st.retracted_amt;
        if extra.abs() > 1e-9 {
            let slot = self.st.tool.min(self.s.tools.len() - 1);
            self.st.filament_mm += extra;
            self.st.tool_mm[slot] += extra;
        }
        let e = self.e_word(len);
        self.line(&format!("G1 E{e} F{}", num(f * 60.0, 0)));
        self.st.f = f;
        self.push_block(0.0, 0.0, 0.0, len, f, false);
    }

    /// Adaptacyjny pressure advance (Orca `adaptive_pressure_advance`) przed linią `role`:
    /// wyliczany przy zmianie typu linii (jak znacznik `PA_CHANGE` Orca), a z
    /// `adaptive_pressure_advance_overhangs` także przy zmianie prędkości lub przepływu w jego
    /// obrębie. Mosty i ściany w powietrzu – stały PA mostów, gdy > 0. Bez danych w modelu – stała
    /// wartość filamentu. Nie działa w warstwach, którym zakres wysokości / kalibracja ustawia PA.
    fn adaptive_pa(&mut self, role: Role, speed: f64, mm3_per_mm: f64, accel: f64, bridge: bool) {
        let s = self.s;
        let tool = &s.tools[self.st.tool.min(s.tools.len() - 1)];
        let Some(apa) = &tool.adaptive else { return };
        if self.layer_ov.pressure_advance.is_some() || mm3_per_mm <= 0.0 {
            return;
        }
        let evaluate = match self.st.apa_last {
            None => true,
            Some((r, b, v, m)) => {
                r != role
                    || b != (bridge && apa.bridges > 0.0)
                    || (apa.overhangs && ((v - speed).abs() > 1e-3 || (m - mm3_per_mm).abs() > 1e-9))
            }
        };
        if !evaluate {
            return;
        }
        self.st.apa_last = Some((role, bridge && apa.bridges > 0.0, speed, mm3_per_mm));
        let accel = if accel > 0.0 { accel } else { s.machine_accel_extrude };
        let pa = if bridge && apa.bridges > 0.0 {
            apa.bridges
        } else {
            apa.model.eval(mm3_per_mm * speed, accel).unwrap_or(tool.pa)
        };
        if pa > 0.0 || self.st.pa.is_some() {
            self.set_pa(pa);
        }
    }

    /// Pressure advance w składni oprogramowania drukarki.
    fn set_pa(&mut self, pa: f64) {
        if self.st.pa.is_some_and(|c| (c - pa).abs() < 1e-6) {
            return;
        }
        // Tryb równoległy IDEX: PA z numerem głowicy (Orca `imex_pem_tool_for`).
        let tool = self.s.parallel().then(|| self.s.head(self.st.tool));
        let cmd = pa_command(&self.s.flavor, pa, tool);
        self.line(&cmd);
        self.st.pa = Some(pa);
        self.sync_imex_pa();
    }

    /// PA głowic pomocniczych trybu równoległego: ich filament albo PA warstwy (zakres wysokości,
    /// kalibracja) – jak głowica główna, bo drukują tę samą warstwę.
    fn sync_imex_pa(&mut self) {
        let s = self.s;
        for (k, &(h, f)) in s.imex_heads.iter().enumerate() {
            let pa = self.layer_ov.pressure_advance.unwrap_or(s.tools[f].pa);
            let last = self.st.imex_pa.get(k).copied().flatten();
            if last.is_some_and(|l| (l - pa).abs() < 1e-6) || (last.is_none() && pa <= 0.0 && !self.force_pa) {
                continue;
            }
            self.line(&pa_command(&s.flavor, pa, Some(h)));
            if let Some(v) = self.st.imex_pa.get_mut(k) {
                *v = Some(pa);
            }
        }
    }

    /// Temperatura głowic pomocniczych od drugiej warstwy: ich filament albo temperatura warstwy
    /// (zakres wysokości, wieża temperatur), przy każdej zmianie (Orca: przejście do drugiej
    /// warstwy, `set IMEX tool temperature`).
    fn sync_imex_temps(&mut self, li: usize) {
        let s = self.s;
        for (k, &(h, f)) in s.imex_heads.iter().enumerate() {
            let t = self.layer_ov.nozzle_temperature.map(|t| t.round() as i64).unwrap_or(s.tools[f].t_nozzle);
            let last = self.st.imex_t.get(k).copied().flatten();
            if li == 1 || last != Some(t) {
                self.line(&format!("M104 T{h} S{t} ; set IMEX tool temperature"));
                if let Some(v) = self.st.imex_t.get_mut(k) {
                    *v = Some(t);
                }
            }
        }
    }

    fn move_z(&mut self, z: f64) {
        let f = self.s.z_speed();
        let dz = if self.st.z.is_finite() { z - self.st.z } else { 0.0 };
        let zw = self.zw(z);
        self.line(&format!("G1 Z{zw} F{}", num(f * 60.0, 0)));
        self.st.f = f;
        self.push_block(0.0, 0.0, dz, 0.0, f, false);
        self.st.z = z;
        self.forget_wipe_path();
    }

    /// Przejazd przez punkty pośrednie `via` [mm]; `may_retract = false` – przejazd w obrębie
    /// wyspy, bez retrakcji i podnoszenia dyszy.
    /// `curled` – przejazd nad podwiniętą krawędzią nawisu: zawsze z retrakcją i podniesieniem
    /// dyszy według ustawień Z-hopu (wysokość, zakres Z, rodzaj powierzchni); bez Z-hopu – tylko
    /// retrakcja. `to` – typ linii na końcu przejazdu (jerk krótkich przejazdów).
    #[allow(clippy::too_many_arguments)]
    fn travel_via(
        &mut self,
        via: &[(f64, f64)],
        x: f64,
        y: f64,
        may_retract: bool,
        inside: bool,
        curled: bool,
        to: Option<Role>,
    ) {
        // Druk po obiekcie, głowica poza obiektem: przejazd na bezpiecznej wysokości prosto nad
        // cel, dopiero tam zejście na wysokość warstwy.
        if let Some(hold) = self.st.seq_hold.take() {
            self.retract();
            if let Some(safe) = self.seq_safe()
                && (!self.st.z.is_finite() || self.st.z < safe - 1e-6)
            {
                self.move_z(safe);
            }
            let s = self.s;
            let accel = if s.accel_travel > 0.0 { s.accel_travel } else { s.accel_default };
            self.set_accel_jerk(accel, s.travel_jerk(self.first_layer, false, to));
            self.travel_flat(x, y);
            self.move_z(hold);
            return;
        }
        let start = (self.st.x, self.st.y);
        let dist = if self.st.known_xy { ((x - self.st.x).powi(2) + (y - self.st.y).powi(2)).sqrt() } else { f64::MAX };
        if dist < 1e-4 {
            return;
        }
        let route: Vec<(f64, f64)> =
            std::iter::once((self.st.x, self.st.y)).chain(via.iter().copied()).chain([(x, y)]).collect();
        // Nad górną powierzchnią: przejazd z górnego wypełnienia/prasowania albo nad nim.
        let over_top = |em: &Self| {
            matches!(em.st.role, Some(Role::TopSolidInfill | Role::Ironing))
                || em.top.as_ref().is_some_and(|t| t.crossed(&route))
        };
        let curled = curled && !self.no_retract && self.st.known_xy;
        let hop = if curled
            || (may_retract
                && !self.no_retract
                && self.st.known_xy
                && dist >= self.s.retract_min_travel
                // Retrakcja w firmware zawsze (Orca `_retract`: długość z firmware, także przy 0).
                && (self.st.retract_len > 0.0 || self.s.firmware_retract))
        {
            self.retract();
            self.tool().lift.height_at(self.st.z, self.first_layer, || over_top(self))
        } else {
            0.0
        };
        let kind = match self.tool().lift.kind {
            LiftKind::Auto if over_top(self) => LiftKind::Slope,
            LiftKind::Auto => LiftKind::Normal,
            k => k,
        };
        // Wycieranie przy retrakcji przesuwa dyszę – trasa zaczyna się w nowym miejscu. Trasa
        // sprawdzona w obrębie wyspy (omijanie ścian) wraca najpierw do punktu, od którego ją
        // sprawdzono: prosta od miejsca po wycieraniu mogłaby przeciąć otwór albo ścianę.
        let wiped = self.st.known_xy && ((self.st.x - start.0).abs() > 1e-6 || (self.st.y - start.1).abs() > 1e-6);
        let back = (inside && wiped).then_some(start);
        let route: Vec<(f64, f64)> =
            std::iter::once((self.st.x, self.st.y)).chain(back).chain(via.iter().copied()).chain([(x, y)]).collect();
        let z = self.st.z;
        if hop > 0.0 {
            match kind {
                LiftKind::Spiral => self.spiral_lift(z + hop, route[1]),
                LiftKind::Slope => {}
                _ => self.move_z(z + hop),
            }
        }
        let s = self.s;
        let accel = if self.first_layer && s.accel_first_travel > 0.0 {
            s.accel_first_travel
        } else if s.accel_travel > 0.0 {
            s.accel_travel
        } else {
            s.accel_default
        };
        let jerk = s.travel_jerk(self.first_layer, dist < s.retract_min_travel, to);
        self.set_accel_jerk(accel, jerk);
        let f = self.travel_f();
        if hop > 0.0 && kind == LiftKind::Slope {
            self.slope_travel(&route, z, hop, f);
        } else {
            for &(px, py) in &route[1..] {
                self.line(&format!("G0 {} F{}", self.xyw(px, py), num(f * 60.0, 0)));
                self.st.f = f;
                if self.st.known_xy {
                    self.push_block(px - self.st.x, py - self.st.y, 0.0, 0.0, f, false);
                }
                self.st.x = px;
                self.st.y = py;
                self.st.known_xy = true;
            }
        }
        if hop > 0.0 {
            self.move_z(z);
        }
        self.forget_wipe_path();
    }

    /// Przejazd z podniesieniem pochyłym: Z rośnie pod kątem `travel_slope` od początku trasy aż
    /// do `z + hop` (krótka trasa – na całej długości), dalej na tej wysokości.
    fn slope_travel(&mut self, route: &[(f64, f64)], z: f64, hop: f64, f: f64) {
        let total: f64 = route.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum();
        let ramp = (hop / self.tool().lift.slope_tan()).min(total).max(1e-6);
        let mut done = 0.0;
        for w in route.windows(2) {
            let (a, b) = (w[0], w[1]);
            let len = (b.0 - a.0).hypot(b.1 - a.1);
            let mut targets: Vec<(f64, f64, f64)> = Vec::with_capacity(2);
            if done < ramp && done + len > ramp + 1e-6 {
                // Koniec rampy w środku odcinka.
                let t = (ramp - done) / len;
                targets.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, z + hop));
            }
            done += len;
            targets.push((b.0, b.1, z + hop * (done / ramp).min(1.0)));
            for (px, py, pz) in targets {
                let zw = self.zw(pz);
                self.line(&format!("G1 {} Z{zw} F{}", self.xyw(px, py), num(f * 60.0, 0)));
                self.st.f = f;
                self.push_block(px - self.st.x, py - self.st.y, pz - self.st.z, 0.0, f, false);
                self.st.x = px;
                self.st.y = py;
                self.st.z = pz;
            }
        }
    }

    /// Podniesienie spiralne: jeden pełny obrót helisy (G2 z ruchem Z) w bieżącym punkcie,
    /// promień z kąta `travel_slope`; okrąg styczny do kierunku przejazdu (do `toward`).
    fn spiral_lift(&mut self, to_z: f64, toward: (f64, f64)) {
        let dz = to_z - self.st.z;
        let r = (dz / (2.0 * PI * self.tool().lift.slope_tan())).clamp(0.05, 5.0);
        let (dx, dy) = (toward.0 - self.st.x, toward.1 - self.st.y);
        let d = dx.hypot(dy);
        let (ux, uy) = if d > 1e-9 { (dx / d, dy / d) } else { (1.0, 0.0) };
        // Środek po prawej stronie kierunku (G2 – zgodnie z ruchem wskazówek zegara).
        let (i, j) = (uy * r, -ux * r);
        let f = self.travel_f();
        let zw = self.zw(to_z);
        self.line(&format!("G2 Z{zw} I{} J{} F{}", num(i, 3), num(j, 3), num(f * 60.0, 0)));
        self.st.f = f;
        let c = 2.0 * PI * r;
        self.push_block(ux * c, uy * c, dz, 0.0, f, false);
        self.st.z = to_z;
    }

    /// Prędkość ruchów jałowych [mm/s] (na pierwszej warstwie `initial_layer_travel_speed`).
    fn travel_f(&self) -> f64 {
        if self.first_layer && self.s.first_travel_speed > 0.0 {
            self.s.first_travel_speed
        } else {
            self.s.travel_speed
        }
    }

    fn extrude_to(&mut self, x: f64, y: f64, mm_per_mm: f64, speed: f64) {
        let len = ((x - self.st.x).powi(2) + (y - self.st.y).powi(2)).sqrt();
        if len < 1e-4 {
            return;
        }
        let de = len * mm_per_mm;
        let e = self.e_word(de);
        self.st.filament_mm += de;
        self.st.tool_mm[self.st.tool] += de;
        let mut l = format!("G1 {} E{e}", self.xyw(x, y));
        if (speed - self.st.f).abs() > 1e-3 {
            let _ = write!(l, " F{}", num(speed * 60.0, 0));
            self.st.f = speed;
        }
        if let Some((role, path, seg)) = self.pe_tag {
            let _ = write!(l, "{}{} {role} {} {path} {seg}", pressure_eq::TAG, self.blocks.len(), self.st.tool);
        }
        self.line(&l);
        self.push_block(x - self.st.x, y - self.st.y, 0.0, de, speed, true);
        self.note_extrusion(x, y);
        self.st.x = x;
        self.st.y = y;
        if self.st.photo.is_some() {
            self.photo_check();
        }
    }

    /// Ekstruzja przez punkty `pts` [mm] z dopasowaniem łuków G2/G3 (`enable_arc_fitting`).
    /// Łuki liczone na współrzędnych zaokrąglonych jak w G-code; E z długości łuku. Do estymacji
    /// czasu łuk to jego pierwotne odcinki przeskalowane do długości łuku.
    fn extrude_arcs(&mut self, pts: &[(f64, f64)], tol: f64, mm_per_mm: f64, speed: f64) {
        let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
        let raw: Vec<(f64, f64)> = std::iter::once((self.st.x, self.st.y)).chain(pts.iter().copied()).collect();
        let rounded: Vec<(f64, f64)> = raw.iter().map(|&(x, y)| (r3(x), r3(y))).collect();
        let mut k = 0;
        for a in arc::fit_arcs(&rounded, tol) {
            while k < a.start {
                k += 1;
                self.extrude_to(raw[k].0, raw[k].1, mm_per_mm, speed);
            }
            let (sx, sy) = rounded[a.start];
            let (ex, ey) = rounded[a.end];
            let len = a.length();
            let de = len * mm_per_mm;
            let e = self.e_word(de);
            self.st.filament_mm += de;
            self.st.tool_mm[self.st.tool] += de;
            let mut l = format!(
                "{} {} I{} J{} E{e}",
                if a.ccw { "G3" } else { "G2" },
                self.xyw(ex, ey),
                num(a.cx - sx, 3),
                num(a.cy - sy, 3)
            );
            if (speed - self.st.f).abs() > 1e-3 {
                let _ = write!(l, " F{}", num(speed * 60.0, 0));
                self.st.f = speed;
            }
            self.line(&l);
            let chords: f64 =
                rounded[a.start..=a.end].windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum();
            let scale = len / chords.max(1e-9);
            for w in rounded[a.start..=a.end].windows(2) {
                let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
                let part = dx.hypot(dy) * scale;
                self.push_block(dx * scale, dy * scale, 0.0, de * part / len.max(1e-9), speed, true);
            }
            for &(x, y) in &raw[a.start + 1..=a.end] {
                self.note_extrusion(x, y);
                (self.st.x, self.st.y) = (x, y);
            }
            self.st.x = raw[a.end].0;
            self.st.y = raw[a.end].1;
            k = a.end;
        }
        while k + 1 < raw.len() {
            k += 1;
            self.extrude_to(raw[k].0, raw[k].1, mm_per_mm, speed);
        }
    }

    /// Ekstruzja z jednoczesnym ruchem w Z (tryb wazy).
    fn extrude_to_z(&mut self, x: f64, y: f64, z: f64, mm_per_mm: f64, speed: f64) {
        let len = ((x - self.st.x).powi(2) + (y - self.st.y).powi(2)).sqrt();
        if len < 1e-4 {
            return;
        }
        let de = len * mm_per_mm;
        let e = self.e_word(de);
        self.st.filament_mm += de;
        self.st.tool_mm[self.st.tool] += de;
        let mut l = format!("G1 {} Z{} E{e}", self.xyw(x, y), self.zw(z));
        if (speed - self.st.f).abs() > 1e-3 {
            let _ = write!(l, " F{}", num(speed * 60.0, 0));
            self.st.f = speed;
        }
        self.line(&l);
        let dz = z - self.st.z;
        self.push_block(x - self.st.x, y - self.st.y, dz, de, speed, true);
        self.note_extrusion(x, y);
        self.st.x = x;
        self.st.y = y;
        self.st.z = z;
    }

    /// Druk po obiekcie – przejście do następnego obiektu (jak Orca `GCode::_do_export`):
    /// retrakcja, podniesienie dyszy nad wydrukowane obiekty (`top_z` + Z-hop, co najmniej 2 mm),
    /// przejazd nad początek pierwszej ścieżki obiektu (bez niej – nad środek jego pierwszej
    /// warstwy), temperatury pierwszej warstwy i G-code między obiektami. Po niepustym G-code
    /// zawsze `G90`, znowu bezpieczna wysokość i przejazd nad obiekt. Zejście na pierwszą warstwę
    /// dopiero przy przejeździe nad pierwszą ścieżkę (`travel_via`).
    fn next_object(&mut self, layer: &LayerToolpaths, layer_no: usize, k: usize, top_z: f64, render_tpl: &RenderTpl) {
        let s = self.s;
        self.set_object(None);
        self.retract();
        self.st.seq_top = Some(top_z);
        self.st.seq_hold = Some(layer.z);
        let safe = top_z + self.seq_hop();
        self.line(";PRINT_NEXT_OBJECT");
        if !self.st.z.is_finite() || self.st.z < safe - 1e-6 {
            self.move_z(safe);
        }
        let target = layer
            .paths
            .iter()
            .find(|p| p.points.len() >= 2)
            .map(|p| {
                let q = p.approach.unwrap_or(p.points[0]);
                (unscaled(q.x), unscaled(q.y))
            })
            .or_else(|| {
                // Bez ścieżki do druku – środek obrysu punktów warstwy.
                let pts = layer.paths.iter().flat_map(|p| &p.points);
                let b = pts.fold(None::<(f64, f64, f64, f64)>, |b, q| {
                    let (x, y) = (unscaled(q.x), unscaled(q.y));
                    Some(b.map_or((x, y, x, y), |b| (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y))))
                });
                b.map(|b| ((b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0))
            });
        if let Some((x, y)) = target {
            self.travel_flat(x, y);
        }
        let vars = [("current_object_idx", Value::Int(k as i64)), ("max_layer_z", Value::Float(top_z))];
        let g = render_tpl(&s.by_object, layer_no, top_z, self.st.filament_mm, &vars);
        // Temperatury pierwszej warstwy nowego obiektu (wraca do zwykłych od drugiej warstwy).
        // Wzrost o więcej niż 5 °C – z czekaniem (Orca nie czeka; zimniejsza dysza albo stół
        // przy pierwszej warstwie to gorsza przyczepność).
        if s.t_bed != s.t_bed0 && !has_command(&g, &["M140", "M190"]) {
            let cmd = if s.t_bed0 > s.t_bed + 5 { "M190" } else { "M140" };
            self.line(&format!("{cmd} S{}", s.t_bed0));
        }
        let t0 = self.tool().t_nozzle0;
        if t0 > 0 && t0 != self.st.nozzle && !has_command(&g, &["M104", "M109"]) {
            let cmd = if t0 > self.st.nozzle + 5 { "M109" } else { "M104" };
            self.line(&format!("{cmd} S{t0}"));
        }
        self.st.nozzle = t0;
        if !g.trim().is_empty() {
            self.line(g.trim_end());
            self.forget_motion();
            // Własny G-code (także makra) mógł przesunąć głowicę – zawsze z powrotem nad obiekt.
            self.st.f = -1.0;
            self.st.known_xy = false;
            self.st.z = f64::NAN;
            self.line("G90");
            self.move_z(safe);
            if let Some((x, y)) = target {
                self.travel_flat(x, y);
            }
        }
    }

    /// Warstwa `layer`; `layer_no` – numer warstwy w całym wydruku (przy druku po obiekcie
    /// `layer.index` liczy warstwy obiektu, a szablony dostają numer w całym wydruku, jak Orca).
    fn layer(
        &mut self,
        layer: &LayerToolpaths,
        layer_no: usize,
        factor: f64,
        layer_time: Clock,
        render_tpl: &RenderTpl,
    ) {
        let s = self.s;
        let li = layer.index;
        let base = if layer.object.is_some() { layer_no.saturating_sub(li) } else { 0 };
        // `max_layer_z` – najwyższa dotąd warstwa (Orca `m_max_layer_z`), nie wierzch całego wydruku.
        self.st.max_z = self.st.max_z.max(layer.z);
        let max_z = self.st.max_z;
        let shifted = |tpl: &str, l: usize, z: f64, f: f64, v: &[(&str, Value)]| {
            let mut all = vec![("max_layer_z", Value::Float(max_z))];
            all.extend_from_slice(v);
            render_tpl(tpl, l + base, z, f, &all)
        };
        let render_tpl: &RenderTpl = &shifted;
        self.layer_time = layer_time;
        // Jak PrusaSlicer: starsze Moonrakery liczą z tego wysokość obiektu (bez z-hopu).
        self.line(";BEFORE_LAYER_CHANGE");
        self.line(&format!(";{}", num(layer.z, 3)));
        self.line(";LAYER_CHANGE");
        self.line(&format!(";Z:{}", num(layer.z, 3)));
        self.line(&format!(";HEIGHT:{}", num(layer.height, 3)));
        let before = render_tpl(&s.before_layer, li, layer.z, self.st.filament_mm, &[]);
        self.layer_snippet(&before);
        let spiral = layer.spiral && self.st.z.is_finite();
        if !layer.spiral {
            self.spiral_prev.clear();
        }
        if s.retract_layer_change && self.st.known_xy && !spiral {
            self.retract();
        }
        if !s.relative_e {
            self.line("G92 E0");
            self.st.e = 0.0;
        }
        // Tryb wazy: Z rośnie płynnie w trakcie obwodu (od poprzedniej warstwy do `layer.z`).
        let spiral_from = self.st.z;
        if let Some(hold) = self.st.seq_hold.as_mut() {
            // Głowica poza obiektem – zejście na nową warstwę dopiero nad pierwszą ścieżką.
            *hold = layer.z;
        } else if !spiral {
            self.move_z(layer.z);
        }
        if s.flavor == "klipper" {
            self.line(&format!("SET_PRINT_STATS_INFO CURRENT_LAYER={}", li + base + 1));
        }
        // Orca `farthest_point_timelapse`: zdjęcie w najdalszym od kamery punkcie warstwy, gdy
        // drukuje go głowica zdjęć (w trakcie ekstruzji, z `timelapse_inline_photo`); gdy nie
        // dojedzie – na końcu warstwy.
        self.st.photo = None;
        if s.farthest_photo
            && !spiral
            && !s.timelapse.trim().is_empty()
            && let Some((at, e)) = farthest_point(layer, |e| s.shift_of(e))
            && (s.tools.len() <= 1 || s.head(e) == self.most_used)
        {
            let g = self.render_timelapse(li, layer.z, true, render_tpl);
            if !g.trim().is_empty() {
                self.st.photo = Some((at.0, at.1, g));
            }
        }
        // Orca: zdjęcie poklatkowe przy zmianie warstwy, przed G-code po zmianie warstwy (drukarki
        // z ruchomym stołem – na końcu warstwy).
        if (!s.timelapse_at_end || spiral) && self.st.photo.is_none() {
            self.timelapse(li, layer.z, spiral, render_tpl);
        }
        // Orca `process_layer_change_gcode`: masa wydruku i ograniczenie przyspieszenia Y od niej
        // (`machine_max_force_Y`, `machine_bed_mass_Y` – drukarki z ruchomym stołem, np. Anycubic A2L).
        let mass = self.printed_mass();
        let layer_mass = (mass - self.st.last_mass).max(0.0);
        self.st.last_mass = mass;
        let y_limit = match s.mass_accel {
            Some((force, bed)) if mass > 1e-9 => (force * 1e6 / (bed + mass)).min(s.accel_y_limit),
            _ => s.accel_y_limit,
        };
        let mass_vars = [
            ("curr_y_acceleration_limit", Value::Float(y_limit)),
            ("curr_accumulated_mass", Value::Float(mass)),
            ("previous_layer_mass", Value::Float(layer_mass)),
            ("curr_layer_mass", Value::Float(layer_mass)),
            self.head_vars()[0].clone(),
        ];
        let after = render_tpl(&s.after_layer, li, layer.z, self.st.filament_mm, &mass_vars);
        self.layer_snippet(&after);
        // Zakresy wysokości / kalibracje: temperatura, PA i retrakcja tej warstwy.
        let ov = &layer.overrides;
        self.layer_ov = ov.clone();
        if li >= 1 {
            let target = ov.nozzle_temperature.map(|t| t.round() as i64).unwrap_or(self.tool().t_nozzle);
            if target != self.st.nozzle {
                self.line(&format!("M104 S{target}"));
                self.st.nozzle = target;
            }
            // IDEX/IQEX: głowice pomocnicze nie dostają zmian narzędzia – temperatura jawnie.
            self.sync_imex_temps(li);
            if li == 1 && s.t_bed != s.t_bed0 {
                self.line(&format!("M140 S{}", s.t_bed));
            }
        }
        // Orca: raz, na początku drugiej warstwy – wznawianie po zaniku zasilania i (Bambu Lab)
        // skan pierwszej warstwy po retrakcji.
        if li >= 1 && !self.st.second_layer_done {
            self.st.second_layer_done = true;
            if let Some((cmd, on)) = s.power_loss {
                self.line(&format!("{cmd} S{} ; set Power-loss Recovery", u8::from(on)));
            }
            if s.scan_first_layer {
                if self.st.known_xy {
                    self.retract();
                }
                self.line("M976 S1 P1 ; scan model before printing 2nd layer");
                self.line("M400 P100");
            }
        }
        // Akcje z suwaka warstw (jak `emit_custom_gcode_per_print_z` w Orca / PrusaSlicer: po zmianie
        // warstwy i temperaturach, przed pierwszą ścieżką).
        if !self.actions.is_empty() {
            self.layer_actions(li, layer.z, spiral, render_tpl);
        }
        // Orca `insert_wrapping_detection_gcode`: wykrywanie oblepienia dyszy raz na warstwę, po
        // retrakcji, przed pierwszą ścieżką (zmianą narzędzia) warstwy.
        if !s.wrapping.trim().is_empty() && !spiral {
            let [a, b] = self.head_vars();
            let g = render_tpl(&s.wrapping, li, self.safe_template_z(layer.z), self.st.filament_mm, &[a, b]);
            if !g.trim().is_empty() {
                if self.st.known_xy {
                    self.retract();
                }
                self.set_object(None);
                self.seq_lift(layer.z);
                self.run_snippet(&g, layer.z);
            }
        }
        // Adaptacyjny PA zastępuje stałą wartość (chyba że zakres wysokości / kalibracja ustawia
        // PA warstwy); po stałej wartości adaptacyjny jest wyliczany od nowa.
        if ov.pressure_advance.is_some() || self.tool().adaptive.is_none() {
            let pa = ov.pressure_advance.unwrap_or(self.tool().pa);
            if pa > 0.0 || self.st.pa.is_some() || self.force_pa {
                self.set_pa(pa);
            }
            self.st.apa_last = None;
        }
        // Głowice pomocnicze IDEX: PA warstwy także przy adaptacyjnym PA głowicy głównej.
        self.sync_imex_pa();
        // Marlin: odchylenie złącza na początku pierwszej warstwy (Orca `default_junction_deviation`,
        // nie większe niż limit maszyny – zapisywany tylko z limitami maszyny).
        if li == 0
            && s.flavor == "marlin2"
            && s.emit_limits
            && s.junction_deviation > 0.0
            && s.machine_junction_deviation > 0.0
        {
            self.line(&format!("M205 J{}", num(s.junction_deviation.min(s.machine_junction_deviation), 3)));
        }
        self.st.retract_len = ov.retraction_length.unwrap_or(self.tool().retract_len);
        self.st.retract_speed = ov.retraction_speed.unwrap_or(self.tool().retract_speed);
        // Wentylator i dodatkowy wentylator dla pierwszego filamentu warstwy (nie poprzedniego,
        // gdy warstwa zaczyna się zmianą filamentu).
        let first_tool = layer.paths.iter().find(|p| p.points.len() >= 2).map_or(self.st.tool, |p| p.extruder);
        self.set_fan(self.fans_for(li, first_tool).base);
        self.set_aux(self.aux_base_for(li, first_tool));
        self.fan_barrier_here();
        // Wentylator szczególnych linii (nawisy, mosty wewnętrzne, warstwa łącząca podpór,
        // prasowanie) – wraca do zwykłego przed inną ścieżką.
        let mut boosted: Option<f64> = None;
        self.first_layer = li == 0;
        let need_top = s
            .tools
            .iter()
            .any(|t| t.lift.height > 0.0 && (t.lift.enforce.needs_top() || t.lift.kind == LiftKind::Auto));
        self.top = need_top.then(|| TopCells::from_layer(layer));

        for (k, path) in layer.paths.iter().enumerate() {
            // Ściany i linie pojedyncze (cienkie ściany, szczeliny) – nawisy, krótkie mosty,
            // podwinięte krawędzie.
            let wall = matches!(path.role, Role::OuterWall | Role::InnerWall | Role::GapFill);
            // Wentylator szczególnej linii: nawisy (mosty, krótkie nawisy jak mosty i ściany od
            // stopnia `overhang_fan_threshold`), mosty wewnętrzne, warstwa łącząca podpór,
            // prasowanie (jak `CoolingBuffer` w Orce).
            let want = (path.points.len() >= 2).then(|| s.path_fan(path, li, layer_time)).flatten();
            // Krótka przerwa między takimi liniami (np. ściana na przemian 4 i 5 stopnia) –
            // wentylator zostaje podniesiony, bez przełączania i ponownego rozpędzania.
            if let Some(cur) = boosted
                && want.is_none()
                && !boost_resumes_soon(&layer.paths[k..], &s.speed, s.fan_speedup, |p| {
                    s.path_fan(p, li, layer_time).map(|w| w.0) == Some(cur)
                })
            {
                let tool = if path.points.len() >= 2 { path.extruder } else { self.st.tool };
                self.set_fan(self.fans_for(li, tool).base);
                self.set_aux(self.aux_base(li));
                boosted = None;
            }
            if path.points.len() < 2 {
                self.path_speeds.push(0.0);
                self.path_temps.push(self.nozzle_u16());
                self.path_nominal.push(0.0);
                self.path_reasons.push(SlowReason::None);
                continue;
            }
            let p0 = path.first();
            if path.extruder != self.st.tool {
                self.tool_change(path.extruder, path.flush, li, layer.z, path.tower_interface, render_tpl);
                // Zakresy wysokości nadpisują retrakcję także po zmianie.
                if let Some(r) = ov.retraction_length {
                    self.st.retract_len = r;
                }
                if let Some(r) = ov.retraction_speed {
                    self.st.retract_speed = r;
                }
                // Wentylator i dodatkowy wentylator nowego filamentu (Orca: `change_extruder_set_fan`).
                if boosted.is_none() {
                    self.set_fan(self.fans_for(li, path.extruder).base);
                }
                self.set_aux(self.aux_base(li));
            }
            // Zwykły prąd ekstrudera po płukaniu nowego filamentu na wieży.
            if self.st.high_current && path.role != Role::WipeTower {
                self.restore_current();
            }
            self.no_retract = spiral;
            // Po rampie szwu szalowego dysza może być niżej niż góra warstwy.
            let moves = !self.st.known_xy
                || (unscaled(p0.x) - self.st.x).abs() > 1e-4
                || (unscaled(p0.y) - self.st.y).abs() > 1e-4;
            // Między ścieżkami obniżonej wieży przejazd na jej wysokości (jak ciągły G-code wieży).
            let tower_z = (self.st.low_tower && path.role == Role::WipeTower)
                .then(|| path.attrs.first().map(|a| layer.z + a.dz))
                .flatten()
                .filter(|z| (z - self.st.z).abs() < 1e-6);
            if !spiral && moves && tower_z.is_none() && self.st.z.is_finite() && self.st.z < layer.z - 1e-6 {
                // Zjazd z obniżonej wieży: najpierw retrakcja, żeby dysza nie ciekła w czasie podnoszenia.
                if self.st.low_tower && path.retract {
                    self.retract();
                }
                self.move_z(layer.z);
            }
            if !self.objects.is_empty() {
                let obj = objects::object_of(self.objects, path.role, unscaled(p0.x), unscaled(p0.y));
                self.set_object(obj);
            }
            let via: Vec<(f64, f64)> = path.travel_via.iter().map(|p| (unscaled(p.x), unscaled(p.y))).collect();
            // Dojazd do szwu od środka (`wipe_before_external_loop`): przejazd kończy się obok
            // szwu, tam powrót filamentu, dalej ruch bez wytłaczania na początek ściany.
            let approach = path.approach.filter(|_| !spiral).map(|a| (unscaled(a.x), unscaled(a.y)));
            let (tx, ty) = approach.unwrap_or((unscaled(p0.x), unscaled(p0.y)));
            self.travel_via(&via, tx, ty, path.retract, path.travel_inside, path.hop, Some(path.role));
            if self.st.role != Some(path.role) {
                let last = self.st.role;
                self.line(&format!(";TYPE:{}", path.role.gcode_name()));
                self.st.role = Some(path.role);
                // Orca `change_extrusion_role_gcode`: przy każdej zmianie typu linii.
                if !s.role_gcode.trim().is_empty() {
                    let vars = [
                        ("extrusion_role", Value::Str(orca_role(path.role, li == 0).into())),
                        ("last_extrusion_role", Value::Str(last.map_or("Mixed", |r| orca_role(r, li == 0)).into())),
                    ];
                    let g = render_tpl(&s.role_gcode, li + 1, layer.z, self.st.filament_mm, &vars);
                    self.layer_snippet(&g);
                }
            }
            if (self.st.width - path.width).abs() > 1e-6 {
                self.line(&format!(";WIDTH:{}", num(path.width, 3)));
                self.st.width = path.width;
            }
            let accel = s.path_accel(path.role, if path.bridge { 5 } else { path.overhang }, li == 0);
            self.set_accel_jerk(accel, s.path_jerk(path.role, li == 0));
            if let Some((v, overhang)) = want
                && boosted != Some(v)
            {
                // Nawisy: boczny nadmuch max(zwykły, podbicie na nawisach) – z tym samym
                // wyprzedzeniem; inne linie z wyprzedzeniem tylko bez `fan_speedup_overhangs`.
                let aux = if overhang { self.aux_base(li).max(self.tool().aux_overhang) } else { self.aux_base(li) };
                if overhang || !s.fan_speedup_overhangs_only {
                    self.fan_up_early(v, aux);
                } else {
                    self.set_fan(v);
                    self.set_aux(aux);
                }
                boosted = Some(v);
            }
            self.st.hanging = wall && (path.bridge || path.overhang >= slicer::overhang::HANGING);
            // Dojazd od środka: powrót filamentu obok szwu (na wysokości warstwy), potem ruch
            // bez wytłaczania na początek ściany (Orca `wipe_before_external_loop`).
            if approach.is_some() {
                self.deretract();
                self.travel_via(&[], unscaled(p0.x), unscaled(p0.y), false, true, false, Some(path.role));
            }
            // Przyspieszenie ściany dopiero po przejazdach (przejazd ustawia własne).
            let accel = s.path_accel(path.role, if path.bridge { 5 } else { path.overhang }, li == 0);
            self.set_accel_jerk(accel, s.path_jerk(path.role, li == 0));
            // Początek rampy szwu szalowego – zejście w dół po przejeździe.
            let start_z = layer.z + path.attrs.first().map_or(0.0, |a| a.dz);
            if !spiral && self.st.z.is_finite() && (self.st.z - start_z).abs() > 1e-6 {
                self.move_z(start_z);
            }
            self.deretract();
            // Orca `enable_tower_interface_features` (`WipeTower2::tool_change`): płukanie na
            // styku materiałów w temperaturze styku, z wstępnym wytłoczeniem; potem powrót do
            // zwykłej temperatury (od razu przy `enable_tower_interface_cooldown_during_tower`).
            let interface_base = match path.points.get(1) {
                Some(q) if path.tower_interface => self.tower_interface_start((unscaled(q.x), unscaled(q.y))),
                _ => None,
            };
            let used_before = self.st.filament_mm;
            if path.ramming {
                self.path_speeds.push(0.0);
                self.path_temps.push(self.nozzle_u16());
                self.path_nominal.push(0.0);
                self.path_reasons.push(SlowReason::None);
                self.ram(path);
                self.note_purge(path, used_before);
                continue;
            }

            let area = S::area(path.width, path.height);
            let mut speed = s.speed.get(&path.role).copied().unwrap_or(s.first_speed);
            // Orca: prędkość prasowania filamentu (`filament_ironing_speed`) przed ustawieniem procesu.
            if path.role == Role::Ironing
                && let Some(v) = self.tool().ironing_speed
            {
                speed = v;
            }
            let nominal = speed;
            // Powód: ograniczenie, które zabrało największą część prędkości (stosunek przed / po,
            // niezależny od kolejności), np. na pierwszej warstwie z chłodzeniem – to, które
            // obniżyło ją bardziej. Docisk do `slow_down_min_speed` to nadal chłodzenie.
            let mut reason = SlowReason::None;
            let mut worst = 1.0;
            let mut limit = |speed: &mut f64, v: f64, why: SlowReason| {
                if v > 0.0 && *speed / v > worst {
                    worst = *speed / v;
                    reason = why;
                }
                *speed = v;
            };
            // Ściana podparta (bez nawisu, mostu i podwiniętej krawędzi pod spodem).
            let plain_wall = matches!(path.role, Role::OuterWall | Role::InnerWall)
                && path.overhang == 0
                && !path.bridge
                && !path.curled;
            // Małe obwody (Orca `small_perimeter_speed`): pętle ścian nie dłuższe niż okrąg
            // o promieniu `small_perimeter_threshold`, bez odcinków nawisów i mostów.
            if let Some((v, max_len)) = s.small_perimeter
                && plain_wall
                && path.loop_len > 0.0
                && path.loop_len <= max_len + 1e-9
                && v > 0.0
            {
                limit(&mut speed, v, SlowReason::SmallPerimeter);
            }
            if path.overhang > 0 && wall {
                // Prędkość nawisu z ustawień obiektu (slicer), inaczej z ustawień płyty.
                let v = match path.overhang_speed {
                    Some(v) => v,
                    None => s.overhang_speed.map_or(0.0, |levels| levels[(path.overhang as usize - 1).min(4)]),
                };
                if v > 0.0 {
                    limit(&mut speed, v, SlowReason::Overhang);
                }
            }
            // Powód zwolnienia: krótki nawis drukowany jak most (`short_overhang_bridge`) –
            // prędkość mostu z ustawień obiektu (slicer), inaczej z ustawień płyty.
            if wall && path.bridge {
                let v = path
                    .overhang_speed
                    .filter(|v| *v > 0.0)
                    .unwrap_or_else(|| s.speed.get(&Role::BridgeInfill).copied().unwrap_or(speed));
                limit(&mut speed, v, SlowReason::Overhang);
            }
            // Powód zwolnienia: podwinięta krawędź nawisu warstwy poniżej
            // (`slowdown_for_curled_perimeters`).
            if wall && path.curled {
                let base = s.speed.get(&path.role).copied().unwrap_or(speed);
                let v = speed.min(if s.curl_speed > 0.0 { s.curl_speed } else { base * 0.5 });
                limit(&mut speed, v, SlowReason::Overhang);
            }
            if li == 0 {
                // Jak Orca: ściany i brim – `initial_layer_speed`, inne linie –
                // `initial_layer_infill_speed`; skirt z własną prędkością (`skirt_speed`) bez zmiany.
                let first = match path.role {
                    Role::OuterWall | Role::InnerWall | Role::Brim => s.first_speed,
                    Role::Skirt if s.skirt_speed > 0.0 => 0.0,
                    Role::Skirt => s.first_speed,
                    _ => s.first_infill_speed,
                };
                if first > 0.0 {
                    let v = speed.min(first);
                    limit(&mut speed, v, SlowReason::FirstLayer);
                }
            }
            let tool = self.tool();
            let (mvs, tflow, fil_area) = (tool.max_flow(path.height, path.width), tool.flow, tool.fil_area);
            let ironing_flow = tool.ironing_flow.unwrap_or(s.ironing_flow);
            // Omijanie rezonansu (Orca `resonance_avoidance`): zewnętrzna ściana wolniejsza niż górna
            // granica pasma – w dolnej połowie pasma zwalnia do dolnej granicy, w górnej
            // przyspiesza do górnej (o ile pozwala limit przepływu).
            if let Some((lo, hi)) = s.resonance
                && li > 0
                && path.role == Role::OuterWall
                && plain_wall
                && speed <= hi
            {
                let cap = if mvs > 0.0 { mvs / area } else { f64::INFINITY };
                let capped = speed.min(cap);
                if capped < hi {
                    let v = if hi > cap || capped < lo + (hi - lo) / 2.0 { capped.min(lo) } else { hi };
                    if v < capped - 1e-9 {
                        limit(&mut speed, v, SlowReason::Resonance);
                    } else if v > speed {
                        speed = v;
                    }
                }
            }
            // Stopniowe przyspieszanie od prędkości pierwszej warstwy (Orca `GCode::_extrude`,
            // `slow_down_layers`: ściany od `initial_layer_speed`, inne od
            // `initial_layer_infill_speed`, liniowo do warstwy `slow_down_layers`).
            let first = match path.role {
                Role::OuterWall | Role::InnerWall => s.first_speed,
                _ => s.first_infill_speed,
            };
            if li > 0 && li < s.slow_down_layers && first > 0.0 && first < speed {
                let v = first + (speed - first) * li as f64 / s.slow_down_layers as f64;
                limit(&mut speed, v, SlowReason::SlowDownLayers);
            }
            let tool = self.tool();
            if factor < 1.0 && !(path.role == Role::OuterWall && tool.cool.dont_slow_outer) {
                let v = (speed * factor).max(tool.cool.slow_min.min(speed));
                limit(&mut speed, v, SlowReason::LayerTime);
            }
            if mvs > 0.0 {
                let v = speed.min(mvs / area);
                limit(&mut speed, v, SlowReason::VolumetricFlow);
            }
            self.path_nominal.push(nominal);
            self.path_reasons.push(reason);
            // Ściana w powietrzu – w Orca linia nawisu (`erOverhangPerimeter`).
            let hanging = matches!(path.role, Role::OuterWall | Role::InnerWall)
                && (path.bridge || path.overhang >= slicer::overhang::HANGING);
            let flow = path.flow
                * s.flow.factor(path.role, li == 0, hanging)
                * match path.role {
                    _ if wall && path.bridge => tflow * s.bridge_flow,
                    Role::BridgeInfill => tflow * s.bridge_flow,
                    Role::InternalBridgeInfill => tflow * s.internal_bridge_flow,
                    Role::Ironing => tflow * ironing_flow,
                    _ => tflow,
                };
            // Krótkie ścieżki pełnego wypełnienia (małe powierzchnie) – mniejszy przepływ.
            let flow = match &s.small_area {
                Some(m) if matches!(path.role, Role::SolidInfill | Role::TopSolidInfill) => {
                    flow * m.factor(path.length_mm())
                }
                _ => flow,
            };
            // Adaptacyjny PA: przepływ objętościowy linii po wszystkich spowolnieniach.
            let bridge_like = path.role == Role::BridgeInfill || hanging;
            self.adaptive_pa(path.role, speed, area * flow, accel, bridge_like);
            self.st.last_extrude_f = speed;
            let mm_per_mm = area / fil_area * flow;
            self.path_speeds.push(speed);
            self.path_temps.push(self.nozzle_u16());

            let pts: Box<dyn Iterator<Item = &Point>> = if path.closed {
                Box::new(path.points.iter().skip(1).chain(std::iter::once(&path.points[0])))
            } else {
                Box::new(path.points.iter().skip(1))
            };
            if spiral && path.role == Role::OuterWall {
                let total = path.length_mm().max(1e-9);
                let mut done = 0.0;
                let (mut px, mut py) = (self.st.x, self.st.y);
                let pts: Vec<(f64, f64)> = pts.map(|p| (unscaled(p.x), unscaled(p.y))).collect();
                // Warstwa przejściowa: przepływ rośnie od `spiral_starting_flow_ratio` do 100%
                // (Orca `SpiralVase`, `transition_in`).
                let (first_spiral, last_spiral) = self.spiral_edge;
                let start_flow = s.spiral_start_flow;
                // Wygładzanie XY (Orca `SpiralVase::process_layer`, `smooth_spiral`): punkt
                // przesunięty ku najbliższemu punktowi poprzedniej warstwy – na początku pętli
                // prawie do niego, na końcu do własnego miejsca; bez szwu także na skosach.
                let prev = if first_spiral { Vec::new() } else { std::mem::take(&mut self.spiral_prev) };
                let mut cur = Vec::with_capacity(pts.len());
                let mut last = prev.last().copied().unwrap_or((px, py));
                // Okno szukania najbliższego punktu na poprzedniej warstwie (obie pętle biegną w tę
                // samą stronę): koszt liniowy zamiast n·m.
                let mut hint: Option<usize> = None;
                let n_pts = pts.len();
                for (pi, &(x, y)) in pts.iter().enumerate() {
                    done += ((x - px).powi(2) + (y - py).powi(2)).sqrt();
                    (px, py) = (x, y);
                    let t = (done / total).min(1.0);
                    let z = spiral_from + (layer.z - spiral_from) * t;
                    let k = if first_spiral { start_flow + t * (1.0 - start_flow) } else { 1.0 };
                    let (mut tx, mut ty) = (x, y);
                    if let Some((max_xy, min_seg)) = s.spiral_smooth {
                        cur.push((x, y));
                        if prev.len() >= 2 {
                            let near = nearest_on_polyline((x, y), &prev, hint);
                            hint = near.map(|(_, _, i)| i);
                            match near {
                                Some((n, d, _)) if d < max_xy => {
                                    let target = (n.0 * (1.0 - t) + x * t, n.1 * (1.0 - t) + y * t);
                                    // Krótkie ruchy pomijane – poza ostatnim (koniec pętli na wysokości warstwy).
                                    if pi + 1 < n_pts && (target.0 - last.0).hypot(target.1 - last.1) < min_seg {
                                        continue;
                                    }
                                    (tx, ty) = target;
                                    last = target;
                                }
                                _ => last = (x, y),
                            }
                        }
                    }
                    self.extrude_to_z(tx, ty, z, mm_per_mm * k, speed);
                }
                self.spiral_prev = cur;
                // Ostatnia warstwa: płaska pętla na górze z przepływem malejącym od 100% do
                // `spiral_finishing_flow_ratio` (Orca `transition_out`) – równa krawędź.
                if last_spiral {
                    let finish = s.spiral_finish_flow;
                    let mut done = 0.0;
                    for &(x, y) in &pts {
                        done += ((x - px).powi(2) + (y - py).powi(2)).sqrt();
                        (px, py) = (x, y);
                        let t = (done / total).min(1.0);
                        self.extrude_to(x, y, mm_per_mm * (finish + (1.0 - t) * (1.0 - finish)), speed);
                    }
                }
            } else if !path.attrs.is_empty() && path.attrs.len() == path.points.len() {
                // Punkty z własnym Z i przepływem (szew szalowy).
                let n = path.points.len();
                for (k, p) in pts.enumerate() {
                    let a = path.attrs[(k + 1) % n];
                    let (x, y, z) = (unscaled(p.x), unscaled(p.y), layer.z + a.dz);
                    // Rampa szwu szalowego: własna prędkość (`scarf_joint_speed`).
                    let v = a.limit(speed);
                    if !spiral && (z - self.st.z).abs() > 1e-6 {
                        self.extrude_to_z(x, y, z, mm_per_mm * a.flow, v);
                    } else {
                        self.extrude_to(x, y, mm_per_mm * a.flow, v);
                    }
                }
            } else if let Some(tol) = s.arc_tol {
                let pts: Vec<(f64, f64)> = pts.map(|p| (unscaled(p.x), unscaled(p.y))).collect();
                self.extrude_arcs(&pts, tol, mm_per_mm, speed);
            } else {
                // Wygładzanie przepływu: ruchy ścieżki ze znacznikiem (odcinek `k`).
                let path_no = self.path_speeds.len() - 1;
                let code = pressure_eq::role_code(path.role, hanging);
                for (k, p) in pts.enumerate() {
                    self.pe_tag = s.pe.is_some().then_some((code, path_no, k));
                    self.extrude_to(unscaled(p.x), unscaled(p.y), mm_per_mm, speed);
                }
                self.pe_tag = None;
            }
            self.note_purge(path, used_before);
            if let Some(base) = interface_base
                && base != self.st.nozzle
            {
                // Temperatura styku niższa niż druku – dalej drukujemy dopiero po dogrzaniu.
                let cmd = if base > self.st.nozzle { "M109" } else { "M104" };
                self.line(&format!("{cmd} S{base}"));
                self.st.nozzle = base;
            }
            self.st.low_tower = path.role == Role::WipeTower && path.attrs.first().is_some_and(|a| a.dz < -1e-6);
            // Ruch do środka po ścianie zewnętrznej (`wipe_on_loops`).
            if let Some(q) = path.exit.filter(|_| !spiral) {
                self.travel_via(&[], unscaled(q.x), unscaled(q.y), false, true, false, None);
            }
        }
        if boosted.is_some() {
            self.set_fan(self.fans_for(li, self.st.tool).base);
            self.set_aux(self.aux_base(li));
        }
        self.restore_current();
        // Najdalszy punkt nie został osiągnięty głowicą zdjęć – zdjęcie na końcu warstwy (Orca:
        // `process_layer`, gdy `inserted_this_layer` wciąż fałsz).
        if self.st.photo.take().is_some() || (s.timelapse_at_end && !layer.spiral) {
            self.timelapse(li, layer.z, false, render_tpl);
        }
        self.set_object(None);
        self.no_retract = false;
        if spiral {
            self.st.z = layer.z;
        } else if self.st.z.is_finite() && self.st.z < layer.z - 1e-6 {
            self.move_z(layer.z);
        }
    }
}

/// Najbliższy punkt łamanej `pts` (odcinki między kolejnymi punktami) i odległość od niego
/// (Orca `SpiralVaseHelpers::nearest_point_on_lines`).
/// `hint` – odcinek najbliższy poprzedniemu punktowi: szukanie tylko w oknie
/// [`SPIRAL_WINDOW`] odcinków wokół niego (bez – cała linia). Zwraca punkt, odległość i odcinek.
fn nearest_on_polyline(p: (f64, f64), pts: &[(f64, f64)], hint: Option<usize>) -> Option<((f64, f64), f64, usize)> {
    let segs = pts.len().checked_sub(1).filter(|&n| n > 0)?;
    let range: Box<dyn Iterator<Item = usize>> = match hint {
        Some(h) if segs > 2 * SPIRAL_WINDOW => {
            Box::new((0..=2 * SPIRAL_WINDOW).map(move |k| (h + segs + k - SPIRAL_WINDOW) % segs))
        }
        _ => Box::new(0..segs),
    };
    let mut best: Option<((f64, f64), f64, usize)> = None;
    for i in range {
        let (a, b) = (pts[i], pts[i + 1]);
        let (abx, aby) = (b.0 - a.0, b.1 - a.1);
        let l2 = abx * abx + aby * aby;
        let t = if l2 > 0.0 { (((p.0 - a.0) * abx + (p.1 - a.1) * aby) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let c = (a.0 + abx * t, a.1 + aby * t);
        let d = (p.0 - c.0).hypot(p.1 - c.1);
        if best.is_none_or(|(_, bd, _)| d < bd) {
            best = Some((c, d, i));
        }
    }
    best
}

/// Połowa okna szukania najbliższego punktu przy wygładzaniu spirali [odcinki].
const SPIRAL_WINDOW: usize = 48;

/// Prostokąt (x0, y0, x1, y1) i wielokąt mają część wspólną (wierzchołek w środku drugiego albo
/// przecięcie krawędzi).
fn rect_meets_polygon(r: (f64, f64, f64, f64), poly: &[(f64, f64)]) -> bool {
    let inside_rect = |&(x, y): &(f64, f64)| x >= r.0 && x <= r.2 && y >= r.1 && y <= r.3;
    let corners = [(r.0, r.1), (r.2, r.1), (r.2, r.3), (r.0, r.3)];
    let inside_poly = |&(x, y): &(f64, f64)| {
        let mut c = false;
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            if (a.1 > y) != (b.1 > y) && x < a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0) {
                c = !c;
            }
        }
        c
    };
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let meet =
        |p1, p2, q1, q2| cross(p1, p2, q1) * cross(p1, p2, q2) <= 0.0 && cross(q1, q2, p1) * cross(q1, q2, p2) <= 0.0;
    poly.iter().any(inside_rect)
        || corners.iter().any(inside_poly)
        || (0..4).any(|i| {
            (0..poly.len()).any(|j| meet(corners[i], corners[(i + 1) % 4], poly[j], poly[(j + 1) % poly.len()]))
        })
}

/// Głowica drukująca w największej liczbie warstw (Orca `ToolOrdering::cal_most_used_extruder`:
/// każda warstwa liczona raz na głowicę, przy remisie wyższy numer).
fn most_used_head(result: &SliceResult, s: &S) -> usize {
    let heads = s.heads.iter().copied().max().unwrap_or(0) + 1;
    let mut count = vec![0usize; heads];
    for layer in &result.layers {
        let mut seen = vec![false; heads];
        for p in layer.paths.iter().filter(|p| p.points.len() >= 2) {
            seen[s.head(p.extruder).min(heads - 1)] = true;
        }
        for (c, on) in count.iter_mut().zip(seen) {
            *c += usize::from(on);
        }
    }
    (1..heads).fold(0, |best, h| if count[h] >= count[best] { h } else { best })
}

/// Najdalszy od (0, 0) – kamery – punkt ekstruzji warstwy (Orca `GCode::compute_farthest_point`):
/// najpierw ściany zewnętrzne, gdy ich brak – wypełnienie i podpory; z filamentem tego punktu.
/// Odległość liczona w układzie G-code (`shift` – przesunięcie filamentu), punkt – w układzie ścieżek.
fn farthest_point(layer: &LayerToolpaths, shift: impl Fn(usize) -> (f64, f64)) -> Option<((f64, f64), usize)> {
    /// Kwadrat odległości, punkt i filament.
    type Far = Option<(f64, (f64, f64), usize)>;
    let mut best: [Far; 2] = [None, None];
    for p in layer.paths.iter().filter(|p| p.points.len() >= 2) {
        let slot = match p.role {
            Role::OuterWall => 0,
            Role::SparseInfill | Role::SolidInfill | Role::Support | Role::SupportInterface => 1,
            _ => continue,
        };
        let (dx, dy) = shift(p.extruder);
        for q in &p.points {
            let (x, y) = (unscaled(q.x), unscaled(q.y));
            let d = (x + dx).powi(2) + (y + dy).powi(2);
            if best[slot].is_none_or(|(b, _, _)| d > b) {
                best[slot] = Some((d, (x, y), p.extruder));
            }
        }
    }
    best[0].or(best[1]).filter(|(d, _, _)| *d > 0.0).map(|(_, at, e)| (at, e))
}

/// Nazwa typu linii w zmiennych `extrusion_role` / `last_extrusion_role` OrcaSlicera
/// (`GCode::extrusion_role_to_string_for_parser`); pełne wypełnienie pierwszej warstwy to spód.
fn orca_role(role: Role, first_layer: bool) -> &'static str {
    match role {
        Role::OuterWall => "ExternalPerimeter",
        Role::InnerWall => "Perimeter",
        Role::GapFill => "GapFill",
        Role::SparseInfill => "InternalInfill",
        Role::SolidInfill if first_layer => "BottomSurface",
        Role::SolidInfill => "SolidInfill",
        Role::TopSolidInfill => "TopSolidInfill",
        Role::BridgeInfill | Role::InternalBridgeInfill => "BridgeInfill",
        Role::Ironing => "Ironing",
        Role::Skirt => "Skirt",
        Role::Brim => "Brim",
        Role::Support => "SupportMaterial",
        Role::SupportInterface => "SupportMaterialInterface",
        Role::WipeTower => "WipeTower",
    }
}

/// Wpływ własnego G-code na Z.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SnippetZ {
    /// Bez ruchu w Z.
    Untouched,
    /// Ostatni ruch w Z bezwzględny – na tę wysokość.
    Absolute(f64),
    /// Z względne (`G91`) albo bazowanie (`G28`) – wysokość nieznana.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SnippetEffect {
    z: SnippetZ,
    max_z: f64,
    changed_mode: bool,
    touched_e: bool,
    zeroed_e: bool,
    moved_xy: bool,
    /// G-code kończy w trybie względnym (`G91` bez `G90`).
    relative_at_end: bool,
}

/// Z po własnym G-code (Orca `GCodeProcessor::get_last_z_from_gcode` – tu z trybem `G90`/`G91`
/// i bazowaniem `G28`, żeby nie wziąć przesunięcia względnego za wysokość).
fn snippet_effect(gcode: &str, mut at_z: f64) -> SnippetEffect {
    let mut relative = false;
    let mut z = SnippetZ::Untouched;
    let mut max_z = 0.0_f64;
    let mut changed_mode = false;
    let mut touched_e = false;
    let mut zeroed_e = false;
    let mut moved_xy = false;
    for l in gcode.lines() {
        let (cmd, args) = command(l);
        let cmd = cmd.to_ascii_uppercase();
        match cmd.as_str() {
            "G90" | "G91" => {
                relative = cmd == "G91";
                changed_mode = true;
            }
            "M82" | "M83" => changed_mode = true,
            "G28" => {
                moved_xy = true;
                z = SnippetZ::Unknown;
                at_z = f64::NAN;
            }
            "G0" | "G1" | "G2" | "G3" | "G92" => {
                let args = args.to_ascii_uppercase();
                let arg = |key| {
                    args.split_once(key).map(|(_, rest)| {
                        rest.trim_start()
                            .split(|c: char| c.is_ascii_alphabetic() || c.is_whitespace())
                            .next()
                            .unwrap_or("")
                    })
                };
                if let Some(e) = arg('E') {
                    touched_e = true;
                    zeroed_e = cmd == "G92" && e.parse::<f64>() == Ok(0.0);
                }
                moved_xy |= args.contains(['X', 'Y']);
                if let Some(v) = arg('Z') {
                    let value = v.parse::<f64>().unwrap_or(f64::NAN);
                    at_z = if relative && cmd != "G92" { at_z + value } else { value };
                    max_z = max_z.max(at_z);
                    z = if !relative && at_z.is_finite() { SnippetZ::Absolute(at_z) } else { SnippetZ::Unknown };
                }
            }
            _ => {}
        }
    }
    SnippetEffect { z, max_z, relative_at_end: relative, changed_mode, touched_e, zeroed_e, moved_xy }
}

/// Odcinki płukania w drukarce `flush_length_1` … `flush_length_4` [mm] z objętości [mm³]
/// i długości [mm] jak w Orca (`GCode.cpp`, `g_purge_volume_one_time` = 135 mm³,
/// `g_max_flush_count` = 4): liczba odcinków to zaokrąglony iloraz objętości przez 135 (najwyżej
/// 4); mniej niż połowa odcinka – wszystkie zero (drukarce wystarcza `prime_volume` na wieży).
pub fn flush_segments(volume: f64, length: f64) -> [f64; 4] {
    let count = ((volume / 135.0).round() as usize).min(4);
    let mut out = [0.0; 4];
    for v in out.iter_mut().take(count) {
        *v = length / count as f64;
    }
    out
}

/// Wartość ustawienia jako tekst do bloku konfiguracji.
fn value_text(v: &Value) -> String {
    match v {
        Value::Float(f) => num(*f, 4),
        other => other.as_str().map(str::to_string).unwrap_or_else(|| other.to_string()),
    }
}

/// Bieżąca data i czas UTC jako `RRRR-MM-DD at GG:MM:SS`.
fn utc_now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (days, rem) = ((secs / 86400) as i64, secs % 86400);
    // Algorytm „civil from days” (H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} at {:02}:{:02}:{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// `M204` z przyspieszeniami maszyny (druk / retrakcja / ruchy jałowe) – tylko te większe od 0
/// (0 w Marlinie znaczyłoby zerowe przyspieszenie); bez żadnego – bez polecenia.
fn m204(parts: &[(char, f64)]) -> Option<String> {
    let words: Vec<String> =
        parts.iter().filter(|(_, v)| *v > 0.0).map(|(c, v)| format!("{c}{}", num(*v, 0))).collect();
    (!words.is_empty()).then(|| format!("M204 {} ; machine accelerations [mm/s^2]", words.join(" ")))
}

/// Limity maszyny w składni firmware (`emit_machine_limits_to_gcode`): przyspieszenia,
/// prędkości i jerk (Marlin, Prusa, RepRapFirmware) albo square corner velocity i minimalny
/// udział stałej prędkości (Klipper – reszta limitów pochodzi z printer.cfg). Bambu: nic.
fn machine_limits(s: &S) -> Vec<String> {
    if !s.emit_limits {
        return Vec::new();
    }
    let l = &s.limits;
    let axes = |v: &[f64; 4], k: f64, d: usize| {
        format!("X{} Y{} Z{} E{}", num(v[0] * k, d), num(v[1] * k, d), num(v[2] * k, d), num(v[3] * k, d))
    };
    match s.flavor.as_str() {
        "klipper" => vec![format!(
            "SET_VELOCITY_LIMIT SQUARE_CORNER_VELOCITY={} MINIMUM_CRUISE_RATIO={}",
            num(s.square_corner_velocity, 2),
            num(s.min_cruise_ratio, 2)
        )],
        "marlin2" | "prusa" => {
            // Jak PrusaSlicer / Orca: przyspieszenia druku, retrakcji i ruchów jałowych (`M204 P R T`),
            // odchylenie złącza (`M205 J`, gdy > 0) i minimalne prędkości (`M205 S T`, gdy ustawione).
            let mut v = vec![
                format!("M201 {} ; max accelerations [mm/s^2]", axes(&l.max_accel, 1.0, 0)),
                format!("M203 {} ; max feedrates [mm/s]", axes(&l.max_speed, 1.0, 2)),
            ];
            v.extend(m204(&[
                ('P', s.machine_accel_extrude),
                ('R', s.machine_accel_retract),
                ('T', s.machine_accel_travel),
            ]));
            v.push(format!("M205 {} ; jerk limits [mm/s]", axes(&l.jerk, 1.0, 2)));
            if s.machine_junction_deviation > 0.0 {
                v.push(format!("M205 J{} ; junction deviation [mm]", num(s.machine_junction_deviation, 3)));
            }
            if s.min_extruding_rate > 0.0 || s.min_travel_rate > 0.0 {
                v.push(format!(
                    "M205 S{} T{} ; min extruding and travel feedrate [mm/s]",
                    num(s.min_extruding_rate, 0),
                    num(s.min_travel_rate, 0)
                ));
            }
            v
        }
        "reprapfirmware" => {
            let mut v = vec![
                format!("M201 {} ; max accelerations [mm/s^2]", axes(&l.max_accel, 1.0, 0)),
                format!("M203 {} ; max feedrates [mm/min]", axes(&l.max_speed, 60.0, 0)),
            ];
            v.extend(m204(&[('P', s.machine_accel_extrude), ('T', s.machine_accel_travel)]));
            v.push(format!("M566 {} ; jerk [mm/min]", axes(&l.jerk, 60.0, 0)));
            v
        }
        _ => Vec::new(),
    }
}

/// Pierwsze słowo wykonanej linii, również dla zapisu bez spacji (M109S210).
fn command(line: &str) -> (&str, &str) {
    let code = line.split(';').next().unwrap_or_default().trim();
    let word = code.split_whitespace().next().unwrap_or_default();
    let n = if word.starts_with(['M', 'm', 'G', 'g']) && word.as_bytes().get(1).is_some_and(u8::is_ascii_digit) {
        1 + word[1..].bytes().take_while(|c| c.is_ascii_digit() || *c == b'.').count()
    } else {
        word.len()
    };
    code.split_at(n)
}

fn has_command(gcode: &str, codes: &[&str]) -> bool {
    gcode.lines().any(|line| {
        let (cmd, _) = command(line);
        codes.iter().any(|c| cmd.eq_ignore_ascii_case(c))
    })
}

/// Zużycie filamentu w podziale na kolory przy zmianach koloru `marks` (filament, kolor,
/// warstwa, zużycie w chwili zmiany); `total` – zużycie każdego filamentu na końcu.
fn color_stats(cfg: &ResolvedConfig, s: &S, marks: &[(usize, String, usize, f64)], total: &[f64]) -> Vec<ColorStat> {
    let mut out = Vec::new();
    for (e, t) in s.tools.iter().enumerate() {
        let mine: Vec<&(usize, String, usize, f64)> = marks.iter().filter(|m| m.0 == e).collect();
        if mine.is_empty() {
            continue;
        }
        let base =
            cfg.get_for("filament_colour", e).and_then(|r| r.value.as_str().map(str::to_string)).unwrap_or_default();
        let mut from = (base, 0usize, 0.0);
        for m in mine.iter().map(|m| Some(*m)).chain([None]) {
            let at = m.map_or(total.get(e).copied().unwrap_or(0.0), |m| m.3);
            let mm = (at - from.2).max(0.0);
            out.push(ColorStat {
                extruder: e,
                color: from.0.clone(),
                from_layer: from.1,
                filament_mm: mm,
                filament_g: mm * t.fil_area / 1000.0 * t.density,
            });
            if let Some(m) = m {
                from = (m.1.clone(), m.2, m.3);
            }
        }
    }
    out
}

/// G-code pauzy / zmiany koloru zależny od firmware, gdy drukarka go nie określa (wartość
/// domyślna ustawienia albo pusta, jak `machine_pause_gcode` w wielu profilach Orca):
/// Klipper – makra `PAUSE` i `M600`, Bambu – `M400 U1` (pauza z ekranu drukarki, filament
/// wymieniany ręcznie; zmiana z AMS to przejście na inny filament), RepRapFirmware – `M226`,
/// pozostałe – jak PrusaSlicer: `M601` i `M600`.
pub fn default_action_gcode(key: &str, flavor: &str) -> &'static str {
    let color = key == "color_change_gcode";
    match flavor {
        "klipper" if color => "M600",
        "klipper" => "PAUSE",
        "bambu" => "M400 U1",
        "reprapfirmware" if !color => "M226",
        _ if color => "M600",
        _ => "M601",
    }
}

/// G-code akcji z ustawień drukarki; wartość domyślna albo pusta – [`default_action_gcode`].
fn action_gcode(cfg: &ResolvedConfig, key: &str) -> String {
    let flavor = cfg.get_for("gcode_flavor", 0).and_then(|r| r.value.as_str().map(str::to_string)).unwrap_or_default();
    match cfg.get_for(key, 0) {
        Some(r) if r.source.layer != config::Layer::Default => {
            let v = r.value.as_str().unwrap_or("").to_string();
            if v.trim().is_empty() { default_action_gcode(key, &flavor).to_string() } else { v }
        }
        _ => default_action_gcode(key, &flavor).to_string(),
    }
}

/// Zmienne szablonów znane z PrusaSlicer/OrcaSlicer, liczone z wyniku cięcia
/// (obrys pierwszej warstwy do siatki poziomowania, typ płyty, prędkość objętościowa).
/// `shift` – przesunięcie układu G-code (strefy IDEX zarządzane przez firmware): obszar pierwszej
/// warstwy i siatka stołu w tym samym układzie co ruchy (Orca `translate_to_print_space`).
fn orca_variables(result: &SliceResult, cfg: &ResolvedConfig, shift: (f64, f64)) -> HashMap<String, Value> {
    let mut v = HashMap::new();
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    // Pierwsze warstwy wszystkich obiektów (druk po obiekcie: każdy ma swoją).
    for p in first_layers(result).flat_map(|l| &l.paths).flat_map(|p| &p.points) {
        let (x, y) = (unscaled(p.x) + shift.0, unscaled(p.y) + shift.1);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    if x0 <= x1 {
        let pair = |a: f64, b: f64| Value::List(vec![Value::Float(a), Value::Float(b)]);
        v.insert("first_layer_print_min".into(), pair(x0, y0));
        v.insert("first_layer_print_max".into(), pair(x1, y1));
        v.insert("first_layer_print_size".into(), pair(x1 - x0, y1 - y0));
        let c = pair((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        v.insert("first_layer_center_no_wipe_tower".into(), c);
    }
    // Orca `in_head_wrap_detect_zone`: obszar pierwszej warstwy zachodzi na strefę wykrywania
    // oblepienia głowicy (`head_wrap_detect_zone`; Orca – prostokąty obiektów i otoczka pierwszej
    // warstwy, tu – prostokąt pierwszej warstwy).
    let zone: Vec<(f64, f64)> =
        cfg.get("head_wrap_detect_zone").and_then(|v| v.as_str().map(slicer::params::parse_points)).unwrap_or_default();
    v.insert(
        "in_head_wrap_detect_zone".into(),
        Value::Bool(x0 <= x1 && zone.len() >= 3 && rect_meets_polygon((x0, y0, x1, y1), &zone)),
    );
    let top = result.layers.iter().map(|l| l.z).fold(0.0, f64::max);
    v.insert("max_layer_z".into(), Value::Float(top));
    // PrusaSlicer: obszar stołu.
    let size = |k: &str| cfg.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let (bx, by) = (size("bed_size_x"), size("bed_size_y"));
    let centered = cfg.get("bed_origin").and_then(|v| v.as_str().map(|s| s == "center")).unwrap_or(false);
    let (ox, oy) = if centered { (-bx / 2.0, -by / 2.0) } else { (0.0, 0.0) };
    let pair = |a: f64, b: f64| Value::List(vec![Value::Float(a), Value::Float(b)]);
    v.insert("print_bed_min".into(), pair(ox, oy));
    v.insert("print_bed_max".into(), pair(ox + bx, oy + by));
    v.insert("print_bed_size".into(), pair(bx, by));
    // Płyta stołu (Orca `curr_bed_type`) i temperatury stołu tej płyty: `bed_temperature`
    // i `bed_temperature_initial_layer` to wartości wybranej płyty (jak Orca `GCode.cpp`),
    // `bed_temperature_initial_layer_single` – temperatura wydruku (`bed_temperature_formula`).
    v.insert("curr_bed_type".into(), Value::Str(bed::orca_name(cfg).into()));
    let n = cfg.extruders.max(1);
    let temps: Vec<(i64, i64)> = (0..n).map(|e| bed::filament_temps(cfg, e)).collect();
    v.insert("bed_temperature".into(), Value::List(temps.iter().map(|t| Value::Int(t.0)).collect()));
    v.insert("bed_temperature_initial_layer".into(), Value::List(temps.iter().map(|t| Value::Int(t.1)).collect()));
    let first = result.initial_extruder().min(n - 1);
    let (_, single) = bed::print_temps(cfg, &first_layer_extruders(result), first);
    v.insert("bed_temperature_initial_layer_single".into(), Value::Int(single));
    // PrusaSlicer 2.8+: minimalna temperatura komory, na którą czeka G-code startowy (CORE One:
    // `M191 S{chamber_minimal_temperature[initial_tool]}`) – u nas temperatura komory filamentu,
    // gdy włączone czekanie (`chamber_temp_wait`), inaczej 0.
    let flag = |k: &str, e: usize| cfg.get_for(k, e).and_then(|r| r.value.as_bool()).unwrap_or(false);
    let minimal = (0..cfg.extruders.max(1))
        .map(|e| {
            let t = cfg.get_for("chamber_temperature", e).and_then(|r| r.value.as_f64()).unwrap_or(0.0);
            let on = flag("activate_chamber_temp_control", e) && flag("chamber_temp_wait", e);
            Value::Int(if on { t.round() as i64 } else { 0 })
        })
        .collect();
    v.insert("chamber_minimal_temperature".into(), Value::List(minimal));
    // Orca: najwyższa `chamber_temperature` filamentów wydruku – bez względu na
    // `activate_chamber_temp_control` (GCode.cpp: `max_chamber_temp` po `m_writer.extruders()`).
    let chamber = result
        .used_extruders()
        .iter()
        .filter_map(|&e| cfg.get_for("chamber_temperature", e).and_then(|r| r.value.as_f64()))
        .fold(0.0, f64::max);
    v.insert("overall_chamber_temperature".into(), Value::Int(chamber.round() as i64));
    // Orca/PrusaSlicer: użyte ekstrudery i liczba zmian narzędzia w całym wydruku.
    let used = result.used_extruders();
    let used_flags = (0..cfg.extruders.max(1)).map(|e| Value::Bool(used.contains(&e))).collect();
    v.insert("is_extruder_used".into(), Value::List(used_flags));
    let order = result.layers.iter().flat_map(|l| &l.paths).map(|p| p.extruder);
    let changes = order.fold((None, 0i64), |(prev, n), e| (Some(e), n + i64::from(prev.is_some_and(|p| p != e)))).1;
    v.insert("total_toolchanges".into(), Value::Int(changes));
    let num = |k: &str| match cfg.get(k) {
        Some(Value::List(l)) => l.first().and_then(Value::as_f64),
        Some(x) => x.as_f64(),
        None => None,
    };
    if let (Some(s), Some(w), Some(h)) = (num("outer_wall_speed"), num("outer_wall_line_width"), num("layer_height")) {
        v.insert("outer_wall_volumetric_speed".into(), Value::Float(s * w * h));
    }
    if x0 <= x1 {
        let text = |k: &str| cfg.get(k).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let klipper = text("gcode_flavor") == "klipper";
        let margin = num("adaptive_bed_mesh_margin").unwrap_or(0.0);
        let mesh = bed_mesh(
            [x0, y0, x1, y1],
            point(&text("bed_mesh_min")).unwrap_or((-99999.0, -99999.0)),
            point(&text("bed_mesh_max")).unwrap_or((99999.0, 99999.0)),
            point(&text("bed_mesh_probe_distance")).unwrap_or((50.0, 50.0)),
            margin,
            klipper,
        );
        let pair = |a: f64, b: f64| Value::List(vec![Value::Float(a), Value::Float(b)]);
        v.insert("adaptive_bed_mesh_min".into(), pair(mesh.min.0, mesh.min.1));
        v.insert("adaptive_bed_mesh_max".into(), pair(mesh.max.0, mesh.max.1));
        v.insert("bed_mesh_probe_count".into(), Value::List(vec![Value::Int(mesh.count.0), Value::Int(mesh.count.1)]));
        v.insert("bed_mesh_algo".into(), Value::Str(mesh.algo.into()));
    }
    // Orca: wartości punktów jako listy liczb (`bed_mesh_min[0]`).
    for k in ["bed_mesh_min", "bed_mesh_max", "bed_mesh_probe_distance"] {
        if let Some((a, b)) = cfg.get(k).and_then(|v| v.as_str().and_then(point)) {
            v.insert(k.into(), Value::List(vec![Value::Float(a), Value::Float(b)]));
        }
    }
    // Orca: płukanie w drukarce (Bambu) – temperatura i prędkość objętościowa każdego filamentu.
    let tools: Vec<Tool> = (0..cfg.extruders.max(1)).map(|e| Tool::new(cfg, e)).collect();
    v.insert("flush_temperatures".into(), Value::List(tools.iter().map(|t| Value::Int(t.flush_temp)).collect()));
    v.insert(
        "flush_volumetric_speeds".into(),
        Value::List(tools.iter().map(|t| Value::Float(t.flush_speed)).collect()),
    );
    // Orca: długa retrakcja przed cięciem – wartości filamentu pierwszego (w G-code zmiany:
    // filamentu wyładowywanego).
    let t0 = &tools[result.initial_extruder().min(tools.len() - 1)];
    v.insert("long_retraction_when_cut".into(), Value::Bool(t0.long_cut));
    v.insert("retraction_distance_when_cut".into(), Value::Float(t0.cut_distance));
    v.insert("long_retraction_when_ec".into(), Value::Bool(t0.long_ec));
    v.insert("retraction_distance_when_ec".into(), Value::Float(t0.ec_distance));
    // Orca (`GCode.cpp`): napełnianie wszystkich filamentów przed wydrukiem – tylko wieża typu 2.
    let flag = |k: &str| cfg.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    v.insert(
        "has_single_extruder_multi_material_priming".into(),
        Value::Bool(
            !slicer::params::tower_type1(cfg)
                && flag("enable_prime_tower")
                && cfg.extruders > 1
                && flag("single_extruder_multi_material_priming"),
        ),
    );
    v
}

/// Punkt „XxY” (format OrcaSlicera, np. `bed_mesh_min` = „-99999x-99999”).
fn point(text: &str) -> Option<(f64, f64)> {
    let (x, y) = text.trim().split_once(['x', 'X', ','])?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// Adaptacyjna siatka poziomowania stołu.
#[derive(Debug, Clone, PartialEq)]
pub struct BedMesh {
    pub min: (f64, f64),
    pub max: (f64, f64),
    pub count: (i64, i64),
    pub algo: &'static str,
}

/// Obszar i liczba punktów adaptacyjnej siatki stołu jak w OrcaSlicerze (`GCode::_do_export`):
/// obrys pierwszej warstwy `[x0, y0, x1, y1]` powiększony o margines i przycięty do
/// dozwolonego obszaru siatki (`bed_mesh_min` / `bed_mesh_max`), punkty co
/// `bed_mesh_probe_distance` (co najmniej 3 w osi); najwyżej 6 punktów – `lagrange`, inaczej
/// `bicubic` (w Klipperze co najmniej 4 w osi).
pub fn bed_mesh(
    first_layer: [f64; 4],
    allowed_min: (f64, f64),
    allowed_max: (f64, f64),
    probe_distance: (f64, f64),
    margin: f64,
    klipper: bool,
) -> BedMesh {
    let min = ((first_layer[0] - margin).max(allowed_min.0), (first_layer[1] - margin).max(allowed_min.1));
    let max = ((first_layer[2] + margin).min(allowed_max.0), (first_layer[3] + margin).min(allowed_max.1));
    let count = |size: f64, dist: f64| (((size / dist.max(1.0)).ceil() as i64) + 1).max(3);
    let (mut cx, mut cy) = (count(max.0 - min.0, probe_distance.0), count(max.1 - min.1, probe_distance.1));
    let algo = if cx * cy <= 6 {
        "lagrange"
    } else {
        if klipper {
            cx = cx.max(4);
            cy = cy.max(4);
        }
        "bicubic"
    };
    BedMesh { min, max, count: (cx, cy), algo }
}

/// Odstęp od obrysu ostatniej warstwy przy zjeździe dyszy w bok na końcu wydruku [mm].
const END_MOVE_MARGIN: f64 = 3.0;

/// Punkt poza obrysem ostatniej warstwy, do którego dysza zjeżdża w poziomie z `from` przed
/// G-code końcowym: najbliższy z czterech kierunków osi, który mieści się na stole
/// (1 mm od krawędzi). `None`, gdy warstwa pusta albo żaden kierunek nie mieści się na stole.
fn end_move_target(layer: Option<&LayerToolpaths>, from: (f64, f64), bed: ([f64; 4], bool)) -> Option<(f64, f64)> {
    let mut bb = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for q in layer?.paths.iter().flat_map(|p| &p.points) {
        let (x, y) = (unscaled(q.x), unscaled(q.y));
        bb = [bb[0].min(x), bb[1].min(y), bb[2].max(x), bb[3].max(y)];
    }
    if bb[0] > bb[2] {
        return None;
    }
    let m = END_MOVE_MARGIN;
    let (x, y) = from;
    let candidates = [(bb[0] - m, y), (bb[2] + m, y), (x, bb[1] - m), (x, bb[3] + m)];
    let ([x0, y0, x1, y1], round) = bed;
    let on_bed = |(px, py): (f64, f64)| {
        if round {
            let (cx, cy, r) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0, (x1 - x0).min(y1 - y0) / 2.0);
            (px - cx).hypot(py - cy) <= r - 1.0
        } else {
            px >= x0 + 1.0 && px <= x1 - 1.0 && py >= y0 + 1.0 && py <= y1 - 1.0
        }
    };
    candidates
        .into_iter()
        .filter(|&p| on_bed(p))
        .min_by(|a, b| (a.0 - x).hypot(a.1 - y).total_cmp(&(b.0 - x).hypot(b.1 - y)))
}

pub fn generate(result: &SliceResult, cfg: &ResolvedConfig, job: &JobInfo) -> GcodeOutput {
    generate_with_progress(result, cfg, job, &|_| {})
}

/// [`generate`] z powiadomieniem o postępie (część wykonanych warstw, 0..=1) po każdej warstwie.
pub fn generate_with_progress(
    result: &SliceResult,
    cfg: &ResolvedConfig,
    job: &JobInfo,
    progress: &dyn Fn(f32),
) -> GcodeOutput {
    let mut s = S::new(cfg);
    let mut warnings = Vec::new();
    // Orca: wygładzanie przepływu wyłącza dopasowanie łuków.
    if s.pe.is_some() && cfg.get_for("enable_arc_fitting", 0).and_then(|r| r.value.as_bool()).unwrap_or(false) {
        warnings.push(i18n::tr!("Arc fitting is off while extrusion rate smoothing is on"));
    }
    // Przesunięcie Z wpychające pierwszą warstwę w stół (Z ≤ 0).
    let mut error = None;
    if result.layers.iter().any(|l| l.z + s.z_offset < 0.0005) {
        error = Some(i18n::tr!(
            "Z offset {offset} mm puts the first layer at Z ≤ 0 – the nozzle would hit the bed",
            offset = num(s.z_offset, 3)
        ));
    }
    let total_layers = result.layers.len();
    // Akcje z suwaka warstw przypisane do warstw (pierwsza warstwa z górą na wysokości akcji).
    let mut layer_actions: Vec<Vec<slicer::LayerAction>> = vec![Vec::new(); total_layers];
    {
        // Jedna akcja na warstwę (`slicer::layer_actions::per_layer`: pierwsza wg wysokości),
        // tak samo jak przełączenia filamentu w silniku cięcia i znaczniki na suwaku. Druk po
        // obiekcie: w każdym obiekcie na jego warstwie tej wysokości (`per_object`).
        let tops: Vec<f64> = result.layers.iter().map(|l| l.z).collect();
        let objects: Vec<Option<usize>> = result.layers.iter().map(|l| l.object).collect();
        let (kept, beyond, shadowed) = slicer::layer_actions::per_object(&objects, &tops, &job.layer_actions);
        if kept.len() > 1 && kept.iter().any(|(li, _)| objects[*li] != objects[kept[0].0]) {
            warnings.push(i18n::tr!(
                "printing object by object: actions on the layer slider are applied in every object that reaches their height"
            ));
        }
        for (li, a) in kept {
            layer_actions[li].push(a);
        }
        if shadowed > 0 {
            warnings.push(i18n::trn!(
                shadowed,
                "{n} action on the layer slider falls on a layer that already has one and was skipped|{n} actions on the layer slider fall on layers that already have one and were skipped"
            ));
        }
        if beyond > 0 {
            warnings.push(i18n::trn!(
                beyond,
                "{n} action on the layer slider is above the last layer and was skipped|{n} actions on the layer slider are above the last layer and were skipped"
            ));
        }
        if s.template_custom.trim().is_empty()
            && job.layer_actions.iter().any(|a| a.kind == slicer::ActionKind::Template)
        {
            warnings.push(i18n::tr!(
                "the custom G-code template is empty – template actions on the layer slider insert nothing"
            ));
        }
    }
    let labels: Vec<ObjectInfo> =
        if s.label_objects && s.flavor != "bambu" { objects::unique_names(&job.objects) } else { Vec::new() };
    // Orca `exclude_object_tolerance`: obrys w `EXCLUDE_OBJECT_DEFINE` uproszczony z tą tolerancją.
    let tolerance = cfg.f64("exclude_object_tolerance").unwrap_or(0.1);
    let labels: Vec<ObjectInfo> = labels
        .into_iter()
        .map(|o| ObjectInfo { polygon: objects::simplify_tolerance(&o.polygon, tolerance), ..o })
        .collect();
    let tpl_errors = std::cell::RefCell::new(Vec::<String>::new());
    // Zmienne `global` z makr PrusaSlicera, wspólne dla wszystkich szablonów tego G-code.
    let tpl_globals = std::cell::RefCell::new(std::collections::HashMap::new());
    let mut base_extra = orca_variables(result, cfg, s.zone_shift);
    let force_pa = result.layers.iter().any(|l| l.overrides.pressure_advance.is_some());
    let first_tool = result.initial_extruder().min(s.tools.len() - 1);
    let used = result.used_extruders();
    // Temperatura stołu: wybrana płyta (`curr_bed_type`) i `bed_temperature_formula`.
    let first_layer_tools = first_layer_extruders(result);
    (s.t_bed, s.t_bed0) = bed::print_temps(cfg, &first_layer_tools, first_tool);
    warnings.extend(filament_warnings(cfg, &used, s.single_nozzle));
    warnings.extend(printer_purge_warning(&s, cfg, result));
    // IDEX/IQEX (Orca `GCode::_do_export`): tryb wydruku, głowice pomocnicze, zmienne szablonów
    // i ostrzeżenia (modele poza strefą głównej głowicy, wielokolorowość).
    if let Some(run) = &s.imex {
        // Głowica główna trybu drukuje pierwszy filament (sprawdza `validate`), pozostałe są
        // pomocnicze; ich ustawienia – z filamentu przypisanego głowicy, inaczej pierwszego.
        let primary = s.head(first_tool);
        s.imex_heads = run
            .active
            .secondaries()
            .into_iter()
            .filter(|&(h, _)| h != primary)
            .map(|(h, _)| (h, imex::filament_for_head(cfg, h, first_tool).min(s.tools.len() - 1)))
            .collect();
        warnings.extend(run.active.warning.clone());
    }
    warnings.append(&mut s.notes);
    warnings.extend(offset_warnings(&s, result));
    for (k, v) in imex::template_vars(s.imex.as_ref().map(|r| &r.imex), s.imex.as_ref().map(|r| &r.active)) {
        base_extra.insert(k.to_string(), v);
    }
    // Orca: głowice pomocnicze trybu równoległego są „używane” (rozgrzewanie w G-code startowym).
    // Tablica jest indeksowana filamentem: głowica → pierwszy filament do niej prowadzony
    // (Orca `imex_secondary_logical_slots`), z dopełnieniem do numeru głowicy.
    if let Some(Value::List(flags)) = base_extra.get_mut("is_extruder_used") {
        for &(h, _) in &s.imex_heads {
            let slot = imex::first_filament_for_head(cfg, h);
            if flags.len() <= slot {
                flags.resize(slot + 1, Value::Bool(false));
            }
            flags[slot] = Value::Bool(true);
        }
    }
    base_extra.insert(
        "physical_extruder_map".into(),
        Value::List((0..cfg.extruders.max(1)).map(|e| Value::Int(imex::physical_head(cfg, e) as i64)).collect()),
    );
    warnings.extend(extruder_area_warnings(cfg, result, s.single_nozzle, &s.heads));
    let s = s;
    let t0 = s.tools[first_tool].clone();
    let render_tpl = |tpl: &str, layer: usize, z: f64, filament_mm: f64, vars: &[(&str, Value)]| -> String {
        if tpl.is_empty() {
            return String::new();
        }
        let mut extra = base_extra.clone();
        extra.insert("initial_extruder".to_string(), Value::Int(first_tool as i64));
        extra.insert("initial_tool".to_string(), Value::Int(first_tool as i64));
        extra.insert("current_extruder".to_string(), Value::Int(first_tool as i64));
        for (k, v) in vars {
            extra.insert((*k).to_string(), v.clone());
        }
        // PrusaSlicer: masa wytłoczonego dotąd filamentu [g] (np. w `interpolate_table`).
        let grams = filament_mm * t0.fil_area * t0.density / 1000.0;
        extra.insert("extruded_weight_total".to_string(), Value::Float(grams));
        extra.insert("layer_num".to_string(), Value::Int(layer as i64));
        extra.insert("layer_z".to_string(), Value::Float(z));
        extra.insert("total_layer_count".to_string(), Value::Int(total_layers as i64));
        let ctx = TemplateContext { cfg, extra };
        let (text, errs) = template::render_with_globals(tpl, &ctx, &tpl_globals);
        tpl_errors.borrow_mut().extend(errs);
        text
    };

    let most_used = most_used_head(result, &s);
    let mut em = Emitter {
        s: &s,
        most_used,
        st: State {
            x: 0.0,
            y: 0.0,
            z: f64::NAN,
            e: 0.0,
            f: 0.0,
            retracted: false,
            retracted_len: 0.0,
            retracted_amt: 0.0,
            retract_len: t0.retract_len,
            retract_speed: t0.retract_speed,
            nozzle: t0.t_nozzle0,
            pa: None,
            fan: -1,
            aux: -1,
            accel: -1.0,
            jerk: -1.0,
            apa_last: None,
            imex_t: vec![None; s.imex_heads.len()],
            imex_pa: vec![None; s.imex_heads.len()],
            last_extrude_f: 0.0,
            role: None,
            width: 0.0,
            known_xy: false,
            filament_mm: 0.0,
            tool: first_tool,
            tool_mm: vec![0.0; s.tools.len()],
            purge_tower: vec![0.0; s.tools.len()],
            purge_objects: vec![0.0; s.tools.len()],
            purge_nozzle: vec![0.0; s.tools.len()],
            tool_changes: 0,
            extra_s: 0.0,
            object: None,
            wipe_path: VecDeque::new(),
            wipe_len: 0.0,
            hanging: false,
            rammed: None,
            precooled: vec![None; s.tools.len()],
            low_tower: false,
            ram_cut: 0,
            kick: None,
            kick_line: None,
            tool_retract: vec![(0.0, 0.0); s.tools.len()],
            high_current: false,
            max_z: 0.0,
            max_move_z: 0.0,
            second_layer_done: false,
            photo: None,
            last_mass: 0.0,
            seq_top: None,
            seq_hold: None,
        },
        objects: &labels,
        out: String::new(),
        blocks: Vec::new(),
        extruding: Vec::new(),
        block_roles: Vec::new(),
        path_speeds: Vec::new(),
        path_temps: Vec::new(),
        path_nominal: Vec::new(),
        path_reasons: Vec::new(),
        retract_at: Vec::new(),
        no_retract: false,
        force_pa,
        top: None,
        first_layer: false,
        layer_ov: Default::default(),
        line_at: 0,
        fan_moves: Vec::new(),
        fan_barrier: 0,
        layer_time: Clock::NONE,
        slowable: Vec::new(),
        spiral_edge: (false, false),
        actions: Vec::new(),
        color_marks: Vec::new(),
        pe_tag: None,
        spiral_prev: Vec::new(),
    };

    // Prusa: sprawdzenie modelu drukarki, dyszy i firmware (`M862.x`) na samym początku, jak
    // w profilach PrusaSlicera – chyba że G-code startowy (np. zaimportowany) robi to sam.
    if s.flavor == "prusa" && !s.start.contains("M862.3") {
        let flag = |k: &str, e: usize| cfg.get_for(k, e).and_then(|r| r.value.as_bool()).unwrap_or(false);
        let nozzles: Vec<prusa::Nozzle> = (0..s.tools.len())
            .map(|e| prusa::Nozzle {
                diameter: cfg.get_for("nozzle_diameter", e).and_then(|r| r.value.as_f64()).unwrap_or(0.4),
                high_flow: flag("nozzle_high_flow", e),
                abrasive: flag("filament_abrasive", e),
            })
            .collect();
        let model = cfg.get("printer_model").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        for l in prusa::printer_check(&model, &nozzles, &used) {
            em.line(&l);
        }
    }

    // Definicje obiektów przed G-code startowym: KAMP (adaptacyjna siatka, Smart Park)
    // i anulowanie obiektów w Klipperze / M486 w Marlinie i Prusie.
    if !labels.is_empty() {
        match s.flavor.as_str() {
            "klipper" => {
                for o in &labels {
                    let (dx, dy) = s.zone_shift;
                    let moved = ObjectInfo {
                        name: o.name.clone(),
                        polygon: o.polygon.iter().map(|p| [p[0] + dx, p[1] + dy]).collect(),
                    };
                    em.line(&objects::exclude_define(&moved));
                }
            }
            "prusa" => {
                em.line(&format!("M486 T{}", labels.len()));
                for (i, o) in labels.iter().enumerate() {
                    em.line(&format!("M486 S{i} A\"{}\"", o.name));
                }
                em.line("M486 S-1");
            }
            _ => em.line(&format!("M486 T{}", labels.len())),
        }
    }
    if s.flavor == "klipper" {
        em.line(&format!("SET_PRINT_STATS_INFO TOTAL_LAYER={total_layers}"));
    }

    // Najpierw zmienne globalne trybu IDEX/IQEX, potem start. Sprawdzamy tylko wykonane gałęzie.
    let mode_gcode = s.imex.as_ref().map(|r| render_tpl(&r.active.mode.gcode, 0, 0.0, 0.0, &[])).unwrap_or_default();
    let start = render_tpl(&s.start, 0, 0.0, 0.0, &[]);
    let sets = |codes: &[&str]| has_command(&start, codes) || has_command(&mode_gcode, codes);
    if !sets(&["START_PRINT", "PRINT_START"]) {
        let bed = !sets(&["M140", "M190"]);
        let hot = !sets(&["M104", "M109"]);
        if bed {
            em.line(&format!("M140 S{}", s.t_bed0));
        }
        if hot {
            em.line(&format!("M104 S{}", t0.t_nozzle0));
            // Osobne dysze: rozgrzewamy wszystkie używane.
            if !s.single_nozzle {
                for &e in used.iter().filter(|&&e| e != first_tool && e < s.tools.len()) {
                    em.line(&format!("M104 T{} S{}", s.head(e), s.tools[e].t_nozzle0));
                }
            }
            // IDEX/IQEX: głowice pomocnicze trybu równoległego (bez zmiany narzędzia).
            let used_heads: Vec<usize> = used.iter().map(|&e| s.head(e)).collect();
            for &(h, f) in s.imex_heads.iter().filter(|(h, _)| !used_heads.contains(h)) {
                em.line(&format!("M104 T{h} S{}", s.tools[f].t_nozzle0));
            }
        }
        if bed {
            em.line(&format!("M190 S{}", s.t_bed0));
        }
        if hot {
            em.line(&format!("M109 S{}", t0.t_nozzle0));
            for &(h, f) in &s.imex_heads {
                em.line(&format!("M109 T{h} S{}", s.tools[f].t_nozzle0));
            }
        }
    }
    // Limity maszyny: przed G-code startowym (może je zmienić), w Klipperze po nim (jak Orca –
    // makro startowe nie nadpisze square corner velocity).
    let limits = machine_limits(&s);
    if s.flavor != "klipper" {
        for l in &limits {
            em.line(l);
        }
    }
    // Dodatkowy wentylator wyłączony na start (zostaje włączony po poprzednim wydruku).
    em.set_aux(0.0);
    // Temperatura komory: najwyższa z używanych filamentów, które jej wymagają – cel przed G-code
    // startowym, chyba że on sam ją ustawia (jak Orca / PrusaSlicer); czekanie dopiero po nim
    // (makro startowe może dopiero włączyć grzanie stołu). Na końcu bez wyłączania.
    let mut chamber_wait = None;
    if let Some(cmd) = &s.chamber
        && !accessory::sets_chamber(&start, &s.chamber_fan)
    {
        let tools = used.iter().filter_map(|&e| s.tools.get(e)).filter(|t| t.chamber_temp > 0);
        let (t, wait) = tools.fold((0, false), |(t, w), x| (t.max(x.chamber_temp), w || x.chamber_wait));
        if t > 0 {
            em.line(&cmd.target(t));
            if wait {
                chamber_wait = Some(cmd.wait(t));
            }
        }
    }
    if !mode_gcode.trim().is_empty() {
        em.line(mode_gcode.trim_end());
    }
    em.line(start.trim_end());
    if let Some(l) = chamber_wait {
        em.line(&l);
    }
    // Pierwszy filament, jeśli wydruk używa kilku albo zaczyna od innego niż pierwszy. W trybie
    // równoległym IDEX narzędzie wybiera G-code trybu (Orca `imex_suppresses_bare_toolchange`).
    let parallel = s.imex.as_ref().is_some_and(|r| r.active.parallel());
    if (used.len() > 1 || first_tool != 0) && !s.manual_change && !parallel {
        let want = format!("T{first_tool}");
        if !start.lines().any(|l| l.split(';').next().unwrap_or("").trim() == want) {
            em.line(&want);
        }
    }
    let fstart = render_tpl(&t0.filament_start, 0, 0.0, 0.0, &[]);
    if !fstart.trim().is_empty() {
        em.line(fstart.trim_end());
    }
    // IDEX/IQEX: PA głowic pomocniczych – nie dostają zmian narzędzia (Orca: po wyborze
    // pierwszego narzędzia, `set_pressure_advance(pa, tool)`).
    em.sync_imex_pa();
    if s.flavor == "klipper" {
        for l in &limits {
            em.line(l);
        }
    }
    // Wentylator wyciągowy w trakcie druku (Orca `during_print_exhaust_fan_speed`): najwyższa
    // prędkość z używanych filamentów z filtracją powietrza; bez filtracji – wyłączony (jak
    // dodatkowy wentylator: mógł zostać po poprzednim wydruku). Filtracja bez „w trakcie” –
    // prędkość z własnego G-code (jak Orca).
    let mut exhaust_on = false;
    if let Some(cmd) = &s.exhaust {
        let filter = used.iter().filter_map(|&e| s.tools.get(e)).any(|t| t.air_filter);
        let during = max_used(&s, &used, |t| t.exhaust_during);
        if !filter || during.is_some() {
            let level = cmd.level(during.unwrap_or(0.0));
            em.line(&cmd.line(level));
            exhaust_on = level > 0;
        }
    }
    em.line("G90");
    em.line(if s.relative_e { "M83" } else { "M82" });
    em.line("G92 E0");
    em.blocks.clear();
    em.extruding.clear();
    em.block_roles.clear();
    em.slowable.clear();
    let mut path_speeds = Vec::with_capacity(total_layers);
    let mut path_seg_speeds: Vec<Vec<Vec<f32>>> = Vec::with_capacity(total_layers);
    let mut path_temps = Vec::with_capacity(total_layers);
    let mut retractions = Vec::with_capacity(total_layers);
    let mut path_nominal = Vec::with_capacity(total_layers);
    let mut path_reasons = Vec::with_capacity(total_layers);
    let mut layer_slowdown = Vec::with_capacity(total_layers);

    let mut layer_ranges = Vec::with_capacity(total_layers);
    let mut layer_extra: Vec<f64> = Vec::with_capacity(total_layers);
    // Czas przed pierwszą warstwą (ruchy i postoje G-code startowego wliczone do czasu
    // wydruku) – od niego liczy postęp `M73`.
    let (start_blocks, start_extra) = (em.blocks.len(), em.st.extra_s);
    // Najwyższa wydrukowana dotąd warstwa (druk po obiekcie: przejazd do następnego obiektu nad nią).
    let mut top_z: f64 = 0.0;
    for (layer_no, layer) in result.layers.iter().enumerate() {
        progress(layer_no as f32 / total_layers.max(1) as f32);
        let prev = layer_no.checked_sub(1).map(|i| &result.layers[i]).filter(|l| l.object == layer.object);
        let prev_spiral = prev.is_some_and(|l| l.spiral);
        let next_spiral = result.layers.get(layer_no + 1).is_some_and(|l| l.spiral && l.object == layer.object);
        em.spiral_edge = (layer.spiral && !prev_spiral, layer.spiral && !next_spiral);
        let start = em.blocks.len();
        let extra0 = em.st.extra_s;
        // Druk po obiekcie: przejazd nad wydrukowanymi obiektami do następnego (czas doliczony
        // do jego pierwszej warstwy).
        if layer_no > 0 && layer.object.is_some() && result.layers[layer_no - 1].object != layer.object {
            let k = result.layers[..layer_no].windows(2).filter(|w| w[0].object != w[1].object).count() + 1;
            em.next_object(layer, layer_no, k, top_z, &render_tpl);
        }
        top_z = top_z.max(layer.z);
        // Próbny przebieg: czas warstwy przy pełnej prędkości.
        let mut trial = Emitter {
            s: &s,
            most_used,
            objects: &labels,
            st: em.st.clone(),
            out: String::new(),
            blocks: Vec::new(),
            extruding: Vec::new(),
            block_roles: Vec::new(),
            path_speeds: Vec::new(),
            path_temps: Vec::new(),
            path_nominal: Vec::new(),
            path_reasons: Vec::new(),
            retract_at: Vec::new(),
            no_retract: false,
            force_pa,
            top: None,
            first_layer: false,
            layer_ov: Default::default(),
            line_at: 0,
            fan_moves: Vec::new(),
            fan_barrier: 0,
            layer_time: Clock::NONE,
            slowable: Vec::new(),
            spiral_edge: em.spiral_edge,
            actions: Vec::new(),
            color_marks: Vec::new(),
            pe_tag: None,
            spiral_prev: em.spiral_prev.clone(),
        };
        trial.layer(layer, layer_no, 1.0, Clock::NONE, &|_, _, _, _, _| String::new());
        let times = block_times(&trial.blocks, &s.limits);
        let total: f64 = times.iter().sum::<f64>() + trial.st.extra_s - em.st.extra_s;
        // Spowalniana część warstwy (bez zewnętrznych ścian przy `dont_slow_down_outer_wall`).
        let extrude: f64 = times.iter().zip(&trial.slowable).filter(|(_, e)| **e).map(|(t, _)| t).sum();
        let slow_time = s.layer_slow_time(layer);
        let factor = if slow_time > 0.0 && total < slow_time && extrude > 0.0 {
            let target = extrude + (slow_time - total);
            (extrude / target).clamp(0.05, 1.0)
        } else {
            1.0
        };
        let clock = Clock { time: total, slow: slow_time };
        em.actions = std::mem::take(&mut layer_actions[layer_no]);
        let pe_from = em.pe_snapshot();
        em.layer(layer, layer_no, factor, clock, &render_tpl);
        path_seg_speeds.push(match &s.pe {
            Some(pe) => em.equalize(pe, pe_from),
            None => Vec::new(),
        });
        layer_ranges.push(start..em.blocks.len());
        layer_extra.push(em.st.extra_s - extra0);
        path_speeds.push(std::mem::take(&mut em.path_speeds));
        path_temps.push(std::mem::take(&mut em.path_temps));
        retractions.push(std::mem::take(&mut em.retract_at));
        path_nominal.push(std::mem::take(&mut em.path_nominal));
        path_reasons.push(std::mem::take(&mut em.path_reasons));
        // Najmocniejszy wentylator warstwy (zwykły i szczególnych linii, jak `Emitter::layer`).
        let layer_fan = layer_fan_peak(&s, layer, clock);
        let aux_fan = s.aux.is_some().then(|| layer_aux_fan(&s, layer, clock));
        layer_slowdown.push(LayerSlowdown {
            factor,
            time_unslowed_s: total,
            fan: layer_fan.clamp(0.0, 100.0),
            aux_fan,
        });
    }

    em.retract();
    // Druk po obiekcie: koniec nad najwyższym obiektem (G-code końcowy i odjazd przejeżdżają nad
    // wcześniejszymi obiektami, a ostatni bywa niższy).
    if result.layers.iter().any(|l| l.object.is_some()) {
        em.st.seq_hold = None;
        em.st.seq_top = Some(top_z);
        if let Some(safe) = em.seq_safe()
            && (!em.st.z.is_finite() || em.st.z < safe - 1e-6)
        {
            em.move_z(safe);
        }
    }
    // Podniesienie dyszy w G-code końcowym nad wydrukiem zostawia kropkę: najpierw w bok.
    if s.end_move_away && em.st.known_xy {
        // IDEX/IQEX w trybie kopii / lustra: zjazd tylko w strefie głównej głowicy, poza pasem
        // kolizji karetek (druga karetka powtarza ruch w swojej strefie).
        let zones = s.imex.as_ref().and_then(|r| r.layout.as_ref());
        let area = zones.map_or(s.bed, |l| (l.primary_zone, false));
        let target = end_move_target(result.layers.last(), (em.st.x, em.st.y), area)
            .filter(|&(x, y)| zones.is_none_or(|l| !imex::violates(l, [x, y, x, y])));
        if let Some((x, y)) = target {
            em.line(";END_MOVE_AWAY");
            em.travel_via(&[], x, y, false, false, false, None);
        }
    }
    em.set_fan(0.0);
    em.set_aux(0.0);
    // Zakresy zmieniały PA (kalibracja) – przywróć wartość presetu, żeby nie została
    // na następne wydruki. PA 0 w presecie = wartość z firmware, nieznana slicerowi.
    let last_tool = em.tool().clone();
    if force_pa && last_tool.pa > 0.0 {
        em.set_pa(last_tool.pa);
    }
    // Orca: wznawianie po zaniku zasilania włączone na drugiej warstwie – wyłączane po wydruku.
    if em.st.second_layer_done
        && let Some((cmd, true)) = s.power_loss
    {
        em.line(&format!("{cmd} S0 ; set Power-loss Recovery"));
    }
    // Tu trafia `M73 P100 R0` (koniec wydruku) – przed G-code końcowym.
    let mut end_at = em.out.len();
    let fend = render_tpl(&last_tool.filament_end, total_layers, em.st.z, em.st.filament_mm, &[]);
    if !fend.trim().is_empty() {
        em.line(fend.trim_end());
    }
    let end = render_tpl(&s.end, total_layers, em.st.z, em.st.filament_mm, &[]);
    em.line(end.trim_end());
    // IDEX/IQEX: głowice pomocnicze nie dostają `M104 S0` G-code końcowego (dotyczy aktywnego
    // narzędzia) – wyłączane jawnie.
    for &(h, _) in &s.imex_heads {
        em.line(&format!("M104 T{h} S0 ; turn off IMEX tool"));
    }
    // Wentylator wyciągowy po wydruku (Orca `complete_print_exhaust_fan_speed`) – po G-code
    // końcowym; włączony tylko w trakcie – wyłączony.
    if let Some(cmd) = &s.exhaust {
        match max_used(&s, &used, |t| t.exhaust_after) {
            Some(v) => em.line(&cmd.line(cmd.level(v))),
            None if exhaust_on => em.line(&cmd.line(0)),
            None => {}
        }
    }

    let times = block_times(&em.blocks, &s.limits);
    let time_s: f64 = times.iter().sum::<f64>() + em.st.extra_s;
    let mut by_role: HashMap<Role, (f64, f64)> = HashMap::new();
    let mut travel_s = 0.0;
    for ((t, role), b) in times.iter().zip(&em.block_roles).zip(&em.blocks) {
        match role {
            Some(r) => {
                let e = by_role.entry(*r).or_default();
                e.0 += t;
                e.1 += b.de.max(0.0);
            }
            None => travel_s += t,
        }
    }
    let mut roles: Vec<RoleStat> =
        by_role.into_iter().map(|(role, (time_s, filament_mm))| RoleStat { role, time_s, filament_mm }).collect();
    roles.sort_by(|a, b| b.time_s.total_cmp(&a.time_s));
    let layer_times =
        layer_ranges.iter().zip(&layer_extra).map(|(r, x)| times[r.clone()].iter().sum::<f64>() + x).collect();
    let start_s = times[..start_blocks.min(times.len())].iter().sum::<f64>() + start_extra;
    let per: Vec<ExtruderStat> = em
        .st
        .tool_mm
        .iter()
        .zip(&s.tools)
        .map(|(&mm, t)| {
            let g = mm * t.fil_area / 1000.0 * t.density;
            ExtruderStat { filament_mm: mm, filament_g: g, cost: g / 1000.0 * t.cost_kg }
        })
        .collect();
    let filament_mm = em.st.filament_mm;
    let filament_cm3: f64 = em.st.tool_mm.iter().zip(&s.tools).map(|(mm, t)| mm * t.fil_area / 1000.0).sum();
    let filament_g: f64 = per.iter().map(|p| p.filament_g).sum();
    let multi = used.len() > 1;
    let stats = PrintStats {
        time_s,
        filament_mm,
        filament_cm3,
        filament_g,
        // Orca `time_cost` (`GCode::_do_export`): koszt filamentu + koszt godziny pracy drukarki.
        cost: per.iter().map(|p| p.cost).sum::<f64>() + s.time_cost * time_s / 3600.0,
        time_cost: s.time_cost * time_s / 3600.0,
        layers: total_layers,
        layer_times,
        roles,
        travel_s,
        extruders: if multi { per.clone() } else { Vec::new() },
        tool_changes: em.st.tool_changes,
        colors: color_stats(cfg, &s, &em.color_marks, &em.st.tool_mm),
        purge: {
            let grams =
                |v: &[f64]| -> f64 { v.iter().zip(&s.tools).map(|(mm, t)| mm * t.fil_area / 1000.0 * t.density).sum() };
            let sum = |v: &[f64]| v.iter().sum::<f64>();
            PurgeStats {
                tower_mm: sum(&em.st.purge_tower),
                tower_g: grams(&em.st.purge_tower),
                objects_mm: sum(&em.st.purge_objects),
                objects_g: grams(&em.st.purge_objects),
                nozzle_mm: sum(&em.st.purge_nozzle),
                nozzle_g: grams(&em.st.purge_nozzle),
            }
        },
    };
    // Adaptacyjny PA: błędne wiersze pomiarów i model bez krzywej (PA ze stałej wartości).
    for (e, t) in s.tools.iter().enumerate().filter(|(e, _)| used.contains(e)) {
        let Some(apa) = &t.adaptive else { continue };
        if apa.model.bad_rows > 0 {
            warnings.push(i18n::trn!(
                apa.model.bad_rows,
                "Filament {f}: {n} adaptive pressure advance row is not “PA,flow,acceleration” and was skipped|Filament {f}: {n} adaptive pressure advance rows are not “PA,flow,acceleration” and were skipped",
                f = e + 1
            ));
        }
        if apa.model.is_empty() {
            warnings.push(i18n::tr!(
                "Filament {f}: adaptive pressure advance needs at least two measurements at one acceleration – the fixed pressure advance is used",
                f = e + 1
            ));
        }
    }
    warnings.extend(machine_warnings(cfg, &used, &s, &stats, result.layers.iter().any(|l| l.object.is_some())));
    if em.st.ram_cut > 0 {
        warnings.push(i18n::trn!(
            em.st.ram_cut,
            "{n} ramming was cut short – the ramming lane on the prime tower is too short|{n} rammings were cut short – the ramming lane on the prime tower is too short"
        ));
    }
    if em.st.tool_changes > 0 && s.toolchange.trim().is_empty() {
        warnings.push(i18n::trn!(
            em.st.tool_changes,
            "{n} filament change with the T command – the printer must support it (AMS, MMU, CFS or T0…T{last} macros); \
             with a different feeder, enter the tool change G-code in the printer settings|{n} filament changes with the T command – \
             the printer must support them (AMS, MMU, CFS or T0…T{last} macros); with a different feeder, enter the tool change \
             G-code in the printer settings",
            last = s.tools.len() - 1
        ));
    }

    let txt = |k: &str| cfg.get_for(k, 0).map(|r| value_text(&r.value)).unwrap_or_default();
    // Wartości wszystkich filamentów rozdzielone „;” (jak w PrusaSlicerze).
    let txt_all = |k: &str| -> String {
        (0..s.tools.len())
            .map(|e| cfg.get_for(k, e).map(|r| value_text(&r.value)).unwrap_or_default())
            .collect::<Vec<_>>()
            .join(";")
    };
    let max_z = result.layers.iter().map(|l| l.z).fold(0.0, f64::max);
    let mut header = String::new();
    // Orca `file_start_gcode`: na samym początku pliku, ze statystykami wydruku.
    let file_start = render_tpl(&s.file_start, 0, 0.0, stats.filament_mm, &print_stat_vars(&stats));
    if !file_start.trim().is_empty() {
        header.push_str(file_start.trim_end());
        header.push('\n');
    }
    // Format pierwszej linii jak w PrusaSlicerze: po nim Moonraker, OctoPrint i drukarki
    // rozpoznają metadane (czas, filament, warstwy, temperatury, miniatury).
    let now = utc_now();
    let _ = writeln!(header, "; generated by Plyline Slicer {} on {now} UTC", env!("CARGO_PKG_VERSION"));
    // Starsze Moonrakery (np. v0.9.3 w Creality K1) rozpoznają tylko znane nazwy slicerów
    // wzorcem `PrusaSlicer\s(.*)\son` – deklaracja formatu metadanych, który stosujemy. Nazwa
    // slicera jest wtedy na sztywno „PrusaSlicer”, ale wersją staje się „via Plyline Slicer X.Y.Z”.
    let _ = writeln!(
        header,
        "; metadata format: PrusaSlicer via Plyline Slicer {} on {now} UTC",
        env!("CARGO_PKG_VERSION")
    );
    let _ = writeln!(header, "; https://github.com/Plyline/Plyline-Slicer (AGPL-3.0-only)");
    header.push_str(";\n");
    if s.flavor == "bambu" {
        // Blok nagłówka czytany przez firmware Bambu Lab (jak w G-code Bambu Studio).
        let t = format_time(stats.time_s);
        let _ = writeln!(header, "; HEADER_BLOCK_START");
        let _ = writeln!(header, "; Plyline Slicer {}", env!("CARGO_PKG_VERSION"));
        let _ = writeln!(header, "; model printing time: {t}; total estimated time: {t}");
        let _ = writeln!(header, "; total layer number: {total_layers}");
        let _ = writeln!(header, "; total filament length [mm] : {:.2}", stats.filament_mm);
        let _ = writeln!(header, "; total filament volume [cm^3] : {:.2}", stats.filament_cm3);
        let _ = writeln!(header, "; total filament weight [g] : {:.2}", stats.filament_g);
        let _ = writeln!(header, "; filament_density: {}", txt_all("filament_density").replace(';', ","));
        let _ = writeln!(header, "; filament_diameter: {}", txt_all("filament_diameter").replace(';', ","));
        let _ = writeln!(header, "; max_z_height: {:.2}", max_z);
        let _ = writeln!(header, "; HEADER_BLOCK_END\n;");
    }
    let (specs, bad) = thumbnail::parse_specs(&txt("thumbnails"));
    if !bad.is_empty() {
        warnings.push(i18n::tr!(
            "thumbnails: unsupported entries {entries} (available: PNG, QOI)",
            entries = bad.join(", ")
        ));
    }
    if let Some(mesh) = job.mesh.as_deref().filter(|_| !specs.is_empty()) {
        header.push_str(&thumbnail::gcode_thumbnails(mesh, &specs, thumbnail::parse_color(&txt("filament_colour"))));
    }
    let _ = writeln!(header, "; printer: {}", job.printer);
    let _ = writeln!(header, "; filament: {}", job.filament);
    let _ = writeln!(header, "; process: {}", job.process);
    let _ = writeln!(header, "; estimated printing time (normal mode) = {}", format_time(stats.time_s));
    // Przy kilku filamentach listy jak w PrusaSlicerze („a, b”).
    let list = |f: &dyn Fn(&ExtruderStat) -> f64, total: f64| -> String {
        if multi { per.iter().map(|p| num(f(p), 2)).collect::<Vec<_>>().join(", ") } else { num(total, 2) }
    };
    let used_mm = list(&|p| p.filament_mm, stats.filament_mm);
    let used_g = list(&|p| p.filament_g, stats.filament_g);
    let used_cm3 = list(&|p| p.filament_mm, stats.filament_cm3);
    let used_cm3 = if multi {
        per.iter()
            .zip(&s.tools)
            .map(|(p, t)| num(p.filament_mm * t.fil_area / 1000.0, 2))
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        used_cm3
    };
    let used_cost = list(&|p| p.cost, stats.cost - stats.time_cost);
    let _ = writeln!(header, "; filament used [mm] = {used_mm}");
    let _ = writeln!(header, "; filament used [g] = {used_g}");
    let _ = writeln!(header, "; total layers count = {total_layers}");
    let _ = writeln!(header, "; max_z_height: {}", num(max_z, 3));
    if !labels.is_empty() {
        let _ =
            writeln!(header, "; objects: {}", labels.iter().map(|o| o.name.as_str()).collect::<Vec<_>>().join(", "));
    }
    header.push('\n');

    // Stopka w formacie bloku konfiguracji PrusaSlicera (Moonraker czyta ją z końca pliku).
    let mut footer = String::new();
    let _ = writeln!(footer, "\n; filament used [mm] = {used_mm}");
    let _ = writeln!(footer, "; filament used [cm3] = {used_cm3}");
    let _ = writeln!(footer, "; filament used [g] = {used_g}");
    let _ = writeln!(footer, "; total filament used [g] = {}", num(stats.filament_g, 2));
    let _ = writeln!(footer, "; filament cost = {used_cost}");
    if stats.tool_changes > 0 {
        let _ = writeln!(footer, "; total toolchanges = {}", stats.tool_changes);
    }
    let _ = writeln!(footer, "; total filament cost = {}", num(stats.cost - stats.time_cost, 2));
    let _ = writeln!(footer, "; total layers count = {total_layers}");
    let _ = writeln!(footer, "; estimated printing time (normal mode) = {}", format_time(stats.time_s));
    let _ = writeln!(footer, "\n; prusaslicer_config = begin");
    let pairs: [(&str, String); 18] = [
        ("bed_temperature", s.t_bed.to_string()),
        ("chamber_temperature", txt("chamber_temperature")),
        ("filament_colour", txt_all("filament_colour")),
        ("filament_density", txt_all("filament_density")),
        ("filament_diameter", txt_all("filament_diameter")),
        ("filament_settings_id", job.filament.clone()),
        ("filament_type", txt_all("filament_type")),
        ("filament_vendor", txt_all("filament_vendor")),
        ("extruder_colour", txt_all("filament_colour")),
        ("first_layer_bed_temperature", s.t_bed0.to_string()),
        ("first_layer_height", txt("initial_layer_height")),
        ("first_layer_temperature", txt_all("nozzle_temperature_initial_layer")),
        ("layer_height", txt("layer_height")),
        ("nozzle_diameter", txt("nozzle_diameter")),
        ("print_settings_id", job.process.clone()),
        ("printer_model", txt("printer_model")),
        ("printer_settings_id", job.printer.clone()),
        ("temperature", txt_all("nozzle_temperature")),
    ];
    for (k, v) in pairs {
        let _ = writeln!(footer, "; {k} = {v}");
    }
    let _ = writeln!(footer, "; prusaslicer_config = end");

    // Pełny zapis ustawień użytych do cięcia (wszystkie klucze po złożeniu presetów i zmian
    // użytkownika). Wartości per filament rozdzielone „;”, nowe linie zapisane jako „\n”.
    let _ = writeln!(footer, "\n; slicer_config = begin");
    let mut keys: Vec<&String> = cfg.entries.keys().collect();
    keys.sort();
    for k in keys {
        let v = match &cfg.entries[k] {
            config::Entry::Global(r) => value_text(&r.value),
            config::Entry::PerExtruder(rs) => rs.iter().map(|r| value_text(&r.value)).collect::<Vec<_>>().join(";"),
        };
        let v = v.replace('\\', "\\\\").replace('\r', "").replace('\n', "\\n");
        let _ = writeln!(footer, "; {k} = {v}");
    }
    let _ = writeln!(footer, "; slicer_config = end");

    if let Some(limit) = cfg.f64("max_print_height")
        && em.st.max_move_z > limit + 1e-6
    {
        error = Some(i18n::tr!(
            "Z move to {z} mm exceeds the printer limit of {limit} mm. Check the Z-hop, Z offset and model height.",
            z = num(em.st.max_move_z, 3),
            limit = num(limit, 3)
        ));
    }
    if let Some(e) = &error {
        warnings.push(e.clone());
    }
    for e in tpl_errors.into_inner() {
        let message = i18n::tr!("G-code template: {error}", error = e);
        error.get_or_insert_with(|| message.clone());
        warnings.push(message);
    }
    warnings.dedup();
    // Orca: wcześniejsze grzanie dyszy przed zmianą narzędzia (`preheat_time`).
    if let Some(p) = s.preheat {
        let temps: Vec<PreheatTool> = s
            .tools
            .iter()
            .enumerate()
            .map(|(e, t)| PreheatTool { head: s.head(e), first: t.t_nozzle0, other: t.t_nozzle })
            .collect();
        let (out, at) = insert_preheat(&em.out, end_at, &stats.layer_times, start_s, p, &temps);
        em.out = out;
        end_at = at;
    }
    let body = match s.flavor.as_str() {
        "prusa" | "bambu" if !(s.no_m73 && s.flavor == "prusa") => {
            insert_progress(&em.out, end_at, &stats.layer_times, start_s, stats.time_s, s.flavor == "bambu", !s.no_m73)
        }
        _ => std::mem::take(&mut em.out),
    };
    let body = if s.line_numbers { number_lines(&body) } else { body };
    GcodeOutput {
        text: if error.is_none() { header + &body + &footer } else { String::new() },
        error,
        stats,
        warnings,
        path_speeds,
        path_seg_speeds,
        path_temps,
        retractions,
        path_nominal,
        path_reasons,
        layer_slowdown,
        bed_temps: (s.t_bed, s.t_bed0),
    }
}

/// Postęp wydruku dla wyświetlacza drukarki (Prusa, Bambu Lab): `M73 P<procent> R<minuty>`
/// na początku każdej warstwy i `M73 P100 R0` przed G-code końcowym; w Bambu także numer
/// warstwy `M73 L<n>` (jak w G-code Bambu Studio / OrcaSlicera).
///
/// `start_s` – czas przed pierwszą warstwą (G-code startowy): postęp pierwszej warstwy już
/// go uwzględnia, a `R` ostatniej warstwy to czas tej warstwy i końcówki wydruku.
fn insert_progress(
    body: &str,
    end_at: usize,
    layer_times: &[f64],
    start_s: f64,
    total: f64,
    bambu: bool,
    percent: bool,
) -> String {
    const MARK: &str = ";BEFORE_LAYER_CHANGE\n";
    let mut out = String::with_capacity(body.len() + layer_times.len() * 32);
    let (mut last, mut layer, mut elapsed) = (0usize, 0usize, start_s.max(0.0));
    let progress = |elapsed: f64| {
        let pct = if total > 0.0 { (elapsed / total * 100.0).floor().clamp(0.0, 99.0) } else { 0.0 };
        format!("M73 P{} R{}\n", pct as u32, ((total - elapsed).max(0.0) / 60.0).ceil() as u64)
    };
    for (at, _) in body.match_indices(MARK) {
        if at > end_at || (at > 0 && body.as_bytes()[at - 1] != b'\n') {
            continue;
        }
        out.push_str(&body[last..at]);
        if percent {
            out.push_str(&progress(elapsed));
        }
        if bambu {
            out.push_str(&format!("M73 L{}\n", layer + 1));
        }
        elapsed += layer_times.get(layer).copied().unwrap_or(0.0);
        layer += 1;
        last = at;
    }
    let end_at = end_at.clamp(last, body.len());
    out.push_str(&body[last..end_at]);
    if percent {
        out.push_str("M73 P100 R0\n");
    }
    out.push_str(&body[end_at..]);
    out
}

/// Ostrzeżenia drukarki i nagrywania (Orca): płynne nagrywanie bez wieży czyszczącej
/// (`timelapse_warning_code`, `Print::validate` przy druku po obiekcie), filament nie do druku
/// w swoim ekstruderze (`filament_printable`, `PartPlate::check_filament_printable`), masa wydruku
/// ponad `machine_max_printed_mass` (bez płukania, `gcode_check_result` 1 << 11) i nieobsługiwane
/// rodzaje drukarek (taśmowe, równoległe głowice).
fn machine_warnings(cfg: &ResolvedConfig, used: &[usize], s: &S, stats: &PrintStats, by_object: bool) -> Vec<String> {
    let mut w = Vec::new();
    let b = |k: &str| cfg.get_for(k, 0).and_then(|r| r.value.as_bool()).unwrap_or(false);
    let val = |k: &str, e: usize| cfg.get_for(k, e).and_then(|r| r.value.as_f64()).unwrap_or(0.0);
    if s.timelapse_type == 1 {
        if by_object {
            w.push(i18n::tr!(
                "Smooth timelapse is not supported when printing by object – the printer may not record it."
            ));
        } else if !b("enable_prime_tower") {
            w.push(i18n::tr!(
                "Smooth timelapse is enabled, but the prime tower is off, which may cause print defects. Enable the prime tower and slice again."
            ));
        }
    }
    let heads = s.heads.iter().copied().max().unwrap_or(0) + 1;
    if heads >= 2 {
        for &e in used {
            let mask = val("filament_printable", e).round() as i64;
            let head = s.head(e);
            if head < 31 && mask & (1 << head) == 0 {
                w.push(i18n::tr!(
                    "Filament {n} cannot be printed by extruder {e} – it is marked as not printable there (filament_printable).",
                    n = e + 1,
                    e = head + 1
                ));
            }
        }
    }
    let limit = val("machine_max_printed_mass", 0);
    let on_bed = stats.filament_g - stats.purge.nozzle_g - stats.purge.tower_g;
    if limit > 0.0 && on_bed > limit {
        w.push(i18n::tr!(
            "The print weighs {mass} g – more than the printer allows on the bed ({limit} g).",
            mass = num(on_bed, 0),
            limit = num(limit, 0)
        ));
    }
    if b("belt_printer") {
        w.push(i18n::tr!(
            "Belt printers are not supported – the G-code is generated as for a flat bed and will not print correctly."
        ));
    }
    if b("support_parallel_printheads") && val("parallel_printheads_count", 0) > 1.0 {
        w.push(i18n::tr!(
            "Parallel printheads are not supported – only one copy is generated, as for a single printhead."
        ));
    }
    w
}

/// Komentarz polecenia czuwania dyszy (zapobieganie wyciekom) – po nim wcześniejsze grzanie
/// rozpoznaje własne polecenia (nie makra użytkownika).
const STANDBY_TAG: &str = "standby (ooze prevention)";

/// Filament dla wcześniejszego grzania: głowica i temperatury pierwszej / pozostałych warstw.
#[derive(Debug, Clone, Copy)]
struct PreheatTool {
    head: usize,
    first: i64,
    other: i64,
}

/// Przybliżony czas wiersza G-code [s]: ruch – droga / F (bez przyspieszeń; skalowane potem do
/// czasu warstwy z estymacji), `G4` – postój.
struct LineClock {
    pos: [f64; 4],
    relative: bool,
    relative_e: bool,
    feed: f64,
}

impl LineClock {
    fn time(&mut self, line: &str) -> f64 {
        let code = line.split(';').next().unwrap_or("").trim();
        let mut words = code.split_whitespace();
        let Some(cmd) = words.next() else { return 0.0 };
        let arg = |c: char| {
            code.split_whitespace().skip(1).find_map(|w| {
                let mut ch = w.chars();
                (ch.next()?.eq_ignore_ascii_case(&c)).then(|| ch.as_str().parse::<f64>().ok()).flatten()
            })
        };
        match cmd {
            "G90" => self.relative = false,
            "G91" => self.relative = true,
            "M82" => self.relative_e = false,
            "M83" => self.relative_e = true,
            "G92" => {
                for (k, c) in ['X', 'Y', 'Z', 'E'].into_iter().enumerate() {
                    if let Some(v) = arg(c) {
                        self.pos[k] = v;
                    }
                }
            }
            "G4" => return arg('P').map_or(0.0, |ms| ms / 1000.0) + arg('S').unwrap_or(0.0),
            "G0" | "G1" | "G2" | "G3" => {
                if let Some(f) = arg('F').filter(|f| *f > 0.0) {
                    self.feed = f / 60.0;
                }
                let mut d = [0.0; 4];
                for (k, c) in ['X', 'Y', 'Z', 'E'].into_iter().enumerate() {
                    if let Some(v) = arg(c) {
                        let rel = if k == 3 { self.relative || self.relative_e } else { self.relative };
                        let to = if rel { self.pos[k] + v } else { v };
                        d[k] = to - self.pos[k];
                        self.pos[k] = to;
                    }
                }
                let xyz = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                let dist = if xyz > 1e-9 { xyz } else { d[3].abs() };
                return if self.feed > 0.0 { dist / self.feed } else { 0.0 };
            }
            _ => {}
        }
        0.0
    }
}

/// Wcześniejsze grzanie następnej dyszy (Orca `GCodeProcessor::post_process`, `process_line_T` i
/// `ExportLines::insert_lines`): przed każdym `T<n>` – `preheat_steps` poleceń `M104 T<głowica>
/// S<temp>` co `preheat_time / preheat_steps` s wstecz (Prusa XL: `M104.1 T<n> P<s> S<temp>`).
/// Cofanie kończy się na poprzednim tym samym `T<n>` albo na bazowaniu / starcie (`G28`, `G29`,
/// `PRINT_START`, `START_PRINT`); po drodze polecenie czuwania tej dyszy (zapobieganie wyciekom)
/// jest usuwane. Czas wierszy – z drogi i prędkości, przeskalowany do czasu warstw z estymacji.
/// Zwraca tekst i nowe położenie końca wydruku (`end_at`).
fn insert_preheat(
    body: &str,
    end_at: usize,
    layer_times: &[f64],
    start_s: f64,
    p: Preheat,
    tools: &[PreheatTool],
) -> (String, usize) {
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    // Czas na końcu każdego wiersza, odcinkami między zmianami warstw skalowany do estymacji.
    let mut clock = LineClock { pos: [0.0; 4], relative: false, relative_e: false, feed: 0.0 };
    let raw: Vec<f64> = lines.iter().map(|l| clock.time(l)).collect();
    let marks: Vec<usize> =
        lines.iter().enumerate().filter(|(_, l)| l.starts_with(";LAYER_CHANGE")).map(|(i, _)| i).collect();
    let mut scale = vec![1.0; lines.len()];
    let mut layer_of = vec![0usize; lines.len()];
    for seg in 0..=marks.len() {
        let a = if seg == 0 { 0 } else { marks[seg - 1] };
        let b = marks.get(seg).copied().unwrap_or(lines.len());
        let target = if seg == 0 { start_s } else { layer_times.get(seg - 1).copied().unwrap_or(0.0) };
        let naive: f64 = raw[a..b].iter().sum();
        let k = if naive > 1e-9 && target > 0.0 && seg < layer_times.len() + 1 { target / naive } else { 1.0 };
        for i in a..b {
            scale[i] = k;
            layer_of[i] = seg;
        }
    }
    let mut t_end = Vec::with_capacity(lines.len());
    let mut t = 0.0;
    for i in 0..lines.len() {
        t += raw[i] * scale[i];
        t_end.push(t);
    }
    fn cmd_of(l: &str) -> &str {
        l.split(';').next().unwrap_or("").split_whitespace().next().unwrap_or("")
    }
    let is_start = |c: &str| ["G28", "G29", "PRINT_START", "START_PRINT"].iter().any(|s| s.eq_ignore_ascii_case(c));
    // Filament polecenia `T<n>` (None – inne polecenie albo nieznany filament).
    let t_of = |c: &str| c.strip_prefix('T').and_then(|r| r.parse::<usize>().ok()).filter(|n| *n < tools.len());
    // Polecenie czuwania dyszy wstawiane przez Plyline (zapobieganie wyciekom) – tylko te.
    let standby_of = |l: &str| -> Option<usize> {
        let (code, comment) = l.split_once(';')?;
        if comment.trim() != STANDBY_TAG {
            return None;
        }
        let mut w = code.split_whitespace();
        (w.next()? == "M104").then_some(())?;
        w.find_map(|x| x.strip_prefix('T')?.parse::<usize>().ok())
    };
    // Temperatura, którą zmiana narzędzia naprawdę ustawia (`M109 [T] S…` zaraz po `T<n>`, z
    // nadpisaniami warstwy i akcjami); bez niej – temperatura filamentu dla warstwy.
    let real_temp = |j: usize, tool: &PreheatTool| -> i64 {
        for l in lines.iter().skip(j + 1) {
            let c = cmd_of(l);
            if matches!(c, "G0" | "G1" | "G2" | "G3") || t_of(c).is_some() {
                break;
            }
            if c == "M109" || c == "M104" {
                let code = l.split(';').next().unwrap_or("");
                if code.split_whitespace().any(|w| w.starts_with('T') && w != format!("T{}", tool.head)) {
                    continue;
                }
                if let Some(t) = code.split_whitespace().find_map(|w| w.strip_prefix('S')?.parse::<f64>().ok()) {
                    return t.round() as i64;
                }
            }
        }
        if layer_of[j] > 1 { tool.other } else { tool.first }
    };
    let step = p.time / p.steps as f64;
    // Wstawki po wierszu (indeks) i wiersze usunięte.
    let mut inserts: Vec<(usize, String)> = Vec::new();
    let mut removed = vec![false; lines.len()];
    let mut current: Option<usize> = None;
    for j in 0..lines.len() {
        let Some(n) = t_of(cmd_of(lines[j])) else { continue };
        let tool = tools[n];
        let prev = current.replace(n);
        // Ten sam fizyczny ekstruder (kilka filamentów w jednej dyszy) – dysza już grzeje.
        if prev.is_none_or(|p| tools[p].head == tool.head) {
            continue;
        }
        let now = if j == 0 { 0.0 } else { t_end[j - 1] };
        let temp = real_temp(j, &tool);
        let mut r = j as isize - 1;
        let mut last_insertion = f64::NAN;
        for i in 0..p.steps {
            let threshold = now - (i + 1) as f64 * step;
            let start_r = r;
            let mut drop: Vec<usize> = Vec::new();
            let stop = |c: &str| is_start(c) || t_of(c).is_some_and(|m| tools[m].head == tool.head);
            while r >= 0 {
                let ri = r as usize;
                let c = cmd_of(lines[ri]);
                if t_end[ri] <= threshold || stop(c) {
                    break;
                }
                // Orca: czuwanie tej dyszy (`;cooldown`) w oknie grzania – zbędne.
                if standby_of(lines[ri]) == Some(tool.head) {
                    drop.push(ri);
                }
                r -= 1;
            }
            if r < 0 || stop(cmd_of(lines[r as usize])) {
                break;
            }
            let ri = r as usize;
            if r != start_r && t_end[ri] != last_insertion {
                last_insertion = t_end[ri];
                let secs = (now - t_end[ri]).round() as i64;
                let h = tool.head;
                let line = if p.xl {
                    format!("M104.1 T{h} P{secs} S{temp}\n")
                } else if p.rrf {
                    // RepRapFirmware: niewybrane narzędzie grzeje do temperatury czuwania (R).
                    format!("G10 P{h} S{temp} R{temp} ; preheat T{h} time: {secs}s\n")
                } else {
                    format!("M104 S{temp} T{h} ; preheat T{h} time: {secs}s\n")
                };
                inserts.push((ri, line));
                // Czuwanie usuwane tylko wtedy, gdy ten krok coś wstawił.
                for d in drop {
                    removed[d] = true;
                }
            }
        }
    }
    if inserts.is_empty() && !removed.contains(&true) {
        return (body.to_string(), end_at);
    }
    inserts.sort_by_key(|(i, _)| *i);
    let mut out = String::with_capacity(body.len() + inserts.len() * 48);
    let mut new_end = None;
    let mut at = 0usize;
    let mut k = 0;
    for (i, l) in lines.iter().enumerate() {
        if new_end.is_none() && at >= end_at {
            new_end = Some(out.len());
        }
        at += l.len();
        out.push_str(if removed[i] { "; removed M104\n" } else { l });
        while k < inserts.len() && inserts[k].0 == i {
            out.push_str(&inserts[k].1);
            k += 1;
        }
    }
    let end = new_end.unwrap_or(out.len());
    (out, end)
}

/// Numery linii `N1 …` przed każdym poleceniem (bez komentarzy i pustych linii), jak Orca
/// `gcode_add_line_number`.
fn number_lines(body: &str) -> String {
    let mut out = String::with_capacity(body.len() + body.len() / 6);
    let mut n = 0usize;
    for line in body.split_inclusive('\n') {
        let t = line.trim_start();
        if t.trim_end().is_empty() || t.starts_with(';') {
            out.push_str(line);
            continue;
        }
        n += 1;
        let _ = write!(out, "N{n} ");
        out.push_str(t);
    }
    out
}

/// Największa wartość `f` z używanych filamentów (`None`, gdy żaden jej nie ma).
/// Filamenty drukowane na pierwszej warstwie (dotykają stołu).
/// Pierwsza warstwa wydruku, a przy druku po obiekcie – pierwsze warstwy wszystkich obiektów.
fn first_layers(result: &SliceResult) -> impl Iterator<Item = &LayerToolpaths> {
    let seq = result.layers.first().is_some_and(|l| l.object.is_some());
    result.layers.iter().enumerate().filter(move |(i, l)| *i == 0 || (seq && l.index == 0)).map(|(_, l)| l)
}

fn first_layer_extruders(result: &SliceResult) -> Vec<usize> {
    let mut v: Vec<usize> =
        first_layers(result).flat_map(|l| &l.paths).filter(|p| p.points.len() >= 2).map(|p| p.extruder).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Ostrzeżenia o filamentach: płyta stołu, której filament nie obsługuje (temperatura 0,
/// Orca `Print::validate`), dysza za miękka na filament ścierny (`required_nozzle_HRC` /
/// `filament_abrasive` wobec `nozzle_hrc` / `nozzle_type`, jak `Print::get_hrc_by_nozzle_type`),
/// temperatura dyszy poza zalecanym zakresem i filamenty o niezgodnych zakresach temperatur
/// w jednej dyszy (Orca `check_multi_filaments_compatibility`).
/// Zalecany zakres temperatury dyszy wg typu filamentu (Orca `MaterialType.cpp`, dokładna nazwa;
/// inne typy 190–300 °C).
fn material_temp_range(kind: &str) -> (f64, f64) {
    #[rustfmt::skip]
    const TABLE: &[(&str, f64, f64)] = &[
        ("ABS", 190.0, 300.0), ("ABS-CF", 220.0, 300.0), ("ABS-GF", 240.0, 280.0), ("ASA", 220.0, 300.0),
        ("ASA-CF", 230.0, 300.0), ("ASA-GF", 240.0, 300.0), ("ASA-AERO", 240.0, 280.0), ("BVOH", 190.0, 240.0),
        ("CoPE", 190.0, 240.0), ("EVA", 175.0, 220.0), ("FLEX", 210.0, 230.0), ("HIPS", 220.0, 270.0),
        ("PA", 235.0, 280.0), ("PA-CF", 240.0, 315.0), ("PA-GF", 240.0, 290.0), ("PA6", 260.0, 300.0),
        ("PA6-CF", 230.0, 300.0), ("PA6-GF", 260.0, 300.0), ("PA11", 275.0, 295.0), ("PA11-CF", 275.0, 295.0),
        ("PA11-GF", 275.0, 295.0), ("PA12", 250.0, 270.0), ("PA12-CF", 250.0, 300.0), ("PA12-GF", 255.0, 270.0),
        ("PAHT", 260.0, 310.0), ("PAHT-CF", 270.0, 310.0), ("PAHT-GF", 270.0, 310.0), ("PC", 240.0, 300.0),
        ("PC-ABS", 230.0, 270.0), ("PC-CF", 270.0, 295.0), ("PC-PBT", 260.0, 300.0), ("PCL", 130.0, 170.0),
        ("PCTG", 220.0, 300.0), ("PE", 175.0, 260.0), ("PE-CF", 175.0, 260.0), ("PE-GF", 230.0, 270.0),
        ("PEI-1010", 370.0, 430.0), ("PEI-1010-CF", 380.0, 430.0), ("PEI-1010-GF", 380.0, 430.0),
        ("PEI-9085", 350.0, 390.0), ("PEI-9085-CF", 365.0, 390.0), ("PEI-9085-GF", 370.0, 390.0),
        ("PEEK", 350.0, 460.0), ("PEEK-CF", 380.0, 410.0), ("PEEK-GF", 375.0, 410.0), ("PEKK", 325.0, 400.0),
        ("PEKK-CF", 360.0, 400.0), ("PES", 340.0, 390.0), ("PET", 200.0, 290.0), ("PET-CF", 240.0, 320.0),
        ("PET-GF", 280.0, 320.0), ("PETG", 190.0, 260.0), ("PETG-CF", 230.0, 290.0), ("PETG-GF", 210.0, 270.0),
        ("PHA", 190.0, 250.0), ("PI", 390.0, 410.0), ("PLA", 180.0, 240.0), ("PLA-AERO", 220.0, 270.0),
        ("PLA-CF", 190.0, 250.0), ("POM", 210.0, 250.0), ("PP", 200.0, 240.0), ("PP-CF", 210.0, 250.0),
        ("PP-GF", 220.0, 260.0), ("PPA-CF", 260.0, 300.0), ("PPA-GF", 260.0, 290.0), ("PPS", 300.0, 345.0),
        ("PPS-CF", 295.0, 350.0), ("PPSU", 360.0, 420.0), ("PSU", 350.0, 380.0), ("PVA", 185.0, 250.0),
        ("PVB", 190.0, 250.0), ("PVDF", 245.0, 265.0), ("SBS", 195.0, 250.0), ("TPI", 420.0, 445.0),
        ("TPS", 230.0, 290.0), ("TPU", 175.0, 260.0),
    ];
    TABLE.iter().find(|t| t.0 == kind).map_or((190.0, 300.0), |t| (t.1, t.2))
}

/// Obrys [x0, y0, x1, y1] ścieżek wydruku spełniających `keep` (None = brak ścieżek).
fn paths_extent(result: &SliceResult, keep: impl Fn(&ExtrusionPath) -> bool) -> Option<imex::Rect> {
    let mut r = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in result.layers.iter().flat_map(|l| &l.paths).filter(|p| p.points.len() >= 2 && keep(p)) {
        for q in &p.points {
            let (x, y) = (unscaled(q.x), unscaled(q.y));
            r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
        }
    }
    (r[0] <= r[2]).then_some(r)
}

/// Obszar stołu [x0, y0, x1, y1] z ustawień.
fn bed_rect(cfg: &ResolvedConfig) -> imex::Rect {
    let f = |k: &str| cfg.f64(k).unwrap_or(0.0);
    let (bx, by) = (f("bed_size_x"), f("bed_size_y"));
    let centered = cfg.get("bed_origin").and_then(|v| v.as_str().map(|s| s == "center")).unwrap_or(false);
    let (ox, oy) = if centered { (-bx / 2.0, -by / 2.0) } else { (0.0, 0.0) };
    [ox, oy, ox + bx, oy + by]
}

/// Tryb IDEX/IQEX wydruku i strefy stołu `bed` (None = zwykła drukarka).
fn imex_run(cfg: &ResolvedConfig, bed: imex::Rect) -> Option<ImexRun> {
    imex::Imex::from_config(cfg).map(|i| {
        let mode = cfg.get("imex_parallel_mode").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let active = i.resolve(&mode);
        let layout = if active.parallel() { imex::zone_layout(&i, &active.mode.tools, bed) } else { None };
        ImexRun { imex: i, active, layout }
    })
}

/// Przesunięcie układu G-code przy strefach IDEX zarządzanych przez firmware.
fn zone_shift(cfg: &ResolvedConfig) -> (f64, f64) {
    let o = imex_run(cfg, bed_rect(cfg)).map(|r| imex::slice_offset(&r.imex, r.layout.as_ref())).unwrap_or((0.0, 0.0));
    (-o.0, -o.1)
}

/// Sprawdzenie wydruku przed zapisem G-code (Orca `Print::validate` / `PartPlate::check_outside`
/// dla IDEX/IQEX): w trybie kopii / lustra błąd, gdy modele, skirt, brim albo wieża wchodzą
/// w strefę innej głowicy lub pas kolizji karetek, gdy filament drukuje głowica, której tryb nie
/// prowadzi (wielokolorowość bez narzędzia S, MMU na jednej głowicy). Druga karetka powtarza
/// ruchy głównej, więc taki G-code mógłby zderzyć karetki – cięcie jest przerywane.
pub fn validate(result: &SliceResult, cfg: &ResolvedConfig, job: &JobInfo) -> Result<(), String> {
    let Some(run) = imex_run(cfg, bed_rect(cfg)) else { return Ok(()) };
    if !run.active.parallel() {
        return Ok(());
    }
    let used: Vec<(usize, usize)> =
        result.used_extruders().into_iter().map(|e| (e, imex::physical_head(cfg, e))).collect();
    if let Some(r) = imex::block_reason(&run.active, run.imex.tools_per_gantry, &used) {
        return Err(r);
    }
    let Some(layout) = &run.layout else { return Ok(()) };
    let rect_of = |pts: &[[f64; 2]]| -> imex::Rect {
        pts.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |r, p| {
            [r[0].min(p[0]), r[1].min(p[1]), r[2].max(p[0]), r[3].max(p[1])]
        })
    };
    let bad: Vec<&str> = job
        .objects
        .iter()
        .filter(|o| !o.polygon.is_empty() && imex::violates(layout, rect_of(&o.polygon)))
        .map(|o| o.name.as_str())
        .collect();
    let z = layout.primary_zone;
    let zone = format!("X {}–{} mm, Y {}–{} mm", num(z[0], 1), num(z[2], 1), num(z[1], 1), num(z[3], 1));
    if !bad.is_empty() {
        return Err(i18n::tr!(
            "IDEX/IQEX mode “{mode}”: {objects} reach into the zone of the other toolhead or the carriage collision strip – place the models in the primary zone ({zone}) away from the strip.",
            mode = run.active.mode.name,
            objects = bad.join(", "),
            zone = zone
        ));
    }
    // Ścieżki (skirt, brim, wieża i same modele, gdy brak obrysów obiektów).
    let paths_bad = result.layers.iter().flat_map(|l| &l.paths).filter(|p| p.points.len() >= 2).any(|p| {
        p.points.iter().any(|q| imex::violates(layout, [unscaled(q.x), unscaled(q.y), unscaled(q.x), unscaled(q.y)]))
    });
    if paths_bad {
        return Err(i18n::tr!(
            "IDEX/IQEX mode “{mode}”: the skirt, brim or prime tower reaches into the zone of the other toolhead or the carriage collision strip – keep the print in the primary zone ({zone}).",
            mode = run.active.mode.name,
            zone = zone
        ));
    }
    Ok(())
}

/// Płukanie poza wieżą (`purge_in_prime_tower` wyłączone, jedna dysza, nie Bambu): slicer nie
/// płucze, cała objętość trafia do G-code zmiany jako `flush_length`. Gdy wydruk zmienia filament,
/// a ani G-code zmiany, ani G-code początku / końca filamentu nie używa `flush_length`, nic nie
/// płucze dyszy (chyba że firmware sam) – kolory mogą się mieszać.
fn printer_purge_warning(s: &S, cfg: &ResolvedConfig, result: &SliceResult) -> Option<String> {
    if slicer::params::PurgeParams::from_config(cfg).mode != slicer::params::PurgeMode::Printer {
        return None;
    }
    let mut order = result.layers.iter().flat_map(|l| &l.paths).filter(|p| p.points.len() >= 2).map(|p| p.extruder);
    let first = order.next()?;
    if order.all(|e| e == first) {
        return None;
    }
    let uses = |t: &str| t.contains("flush_length");
    if uses(&s.toolchange) || s.tools.iter().any(|t| uses(&t.filament_start) || uses(&t.filament_end)) {
        return None;
    }
    Some(i18n::tr!(
        "colours may mix: with purging in the prime tower off the slicer does not purge – the whole flush volume is passed to the tool change G-code as flush_length, but neither the tool change G-code nor the filament start / end G-code uses it (the printer firmware must purge by itself)"
    ))
}

/// Ruchy po przesunięciu ekstrudera (`extruder_offset`) poza stołem: głowica nie dojedzie.
/// Przy strefach zarządzanych przez firmware układ G-code jest inny – bez sprawdzania.
fn offset_warnings(s: &S, result: &SliceResult) -> Vec<String> {
    let mut w = Vec::new();
    if s.zone_shift != (0.0, 0.0) {
        return w;
    }
    let b = s.bed.0;
    for e in result.used_extruders() {
        let (dx, dy) = s.shift.get(e).copied().unwrap_or((0.0, 0.0));
        if dx == 0.0 && dy == 0.0 {
            continue;
        }
        if let Some(r) = paths_extent(result, |p| p.extruder == e)
            && (r[0] + dx < b[0] - 1e-3
                || r[1] + dy < b[1] - 1e-3
                || r[2] + dx > b[2] + 1e-3
                || r[3] + dy > b[3] + 1e-3)
        {
            w.push(i18n::tr!(
                "With the extruder offset of nozzle {n} (extruder_offset) filament {f} is printed outside the bed – move the parts printed with it.",
                n = s.head(e) + 1,
                f = e + 1
            ));
        }
    }
    w
}

/// Punkty „XxY,XxY,…” wielokąta (`extruder_printable_area`, `bed_exclude_area`).
fn polygon(text: &str) -> Vec<(f64, f64)> {
    text.split(',').filter_map(point).collect()
}

/// Czy punkt leży w wielokącie (z tolerancją `eps` od krawędzi).
fn in_polygon(poly: &[(f64, f64)], p: (f64, f64), eps: f64) -> bool {
    let n = poly.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        // Na krawędzi (odległość od odcinka ≤ eps).
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
        if (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy) <= eps {
            return true;
        }
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            inside = !inside;
        }
    }
    inside
}

/// Czy odcinek a–b przecina właściwie którąś krawędź wielokąta (wychodzi poza niego).
fn crosses_polygon(poly: &[(f64, f64)], a: (f64, f64), b: (f64, f64)) -> bool {
    let cross = |o: (f64, f64), p: (f64, f64), q: (f64, f64)| (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0);
    const EPS: f64 = 1e-6;
    (0..poly.len()).any(|i| {
        let (c, d) = (poly[i], poly[(i + 1) % poly.len()]);
        let (d1, d2) = (cross(c, d, a), cross(c, d, b));
        let (d3, d4) = (cross(a, b, c), cross(a, b, d));
        ((d1 > EPS && d2 < -EPS) || (d1 < -EPS && d2 > EPS)) && ((d3 > EPS && d4 < -EPS) || (d3 < -EPS && d4 > EPS))
    })
}

/// Zasięg ekstruderów drukarek z kilkoma głowicami (Orca/Bambu `extruder_printable_area`,
/// `extruder_printable_height`, `GCodeProcessor::check_multi_extruder_gcode_valid`): ścieżki
/// filamentu muszą leżeć w obszarze i wysokości dostępnej dla jego ekstrudera.
fn extruder_area_warnings(
    cfg: &ResolvedConfig,
    result: &SliceResult,
    single_nozzle: bool,
    heads: &[usize],
) -> Vec<String> {
    let mut w = Vec::new();
    if single_nozzle || cfg.extruders < 2 {
        return w;
    }
    for e in result.used_extruders() {
        // Zasięg fizycznej dyszy filamentu (`physical_extruder_map` na drukarkach IDEX).
        let h = heads.get(e).copied().unwrap_or(e);
        let area =
            cfg.get_for("extruder_printable_area", h).and_then(|r| r.value.as_str().map(polygon)).unwrap_or_default();
        // Punkt poza obszarem albo odcinek przecinający jego krawędź (obszar wklęsły).
        let outside = || {
            result.layers.iter().flat_map(|l| &l.paths).filter(|p| p.extruder == e).any(|p| {
                let pts: Vec<(f64, f64)> = p.points.iter().map(|q| (unscaled(q.x), unscaled(q.y))).collect();
                pts.iter().any(|&q| !in_polygon(&area, q, 0.01))
                    || pts.windows(2).any(|w| crosses_polygon(&area, w[0], w[1]))
            })
        };
        if area.len() >= 3 && outside() {
            let (x0, x1) = area.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)));
            let (y0, y1) = area.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
            w.push(i18n::tr!(
                "Filament {n} is printed outside the area reachable by its extruder (X {x0}–{x1} mm, Y {y0}–{y1} mm) – move the parts printed with it or use another filament.",
                n = e + 1,
                x0 = num(x0, 1),
                x1 = num(x1, 1),
                y0 = num(y0, 1),
                y1 = num(y1, 1)
            ));
        }
        let height = cfg.get_for("extruder_printable_height", h).and_then(|r| r.value.as_f64()).unwrap_or(0.0);
        let top =
            result.layers.iter().filter(|l| l.paths.iter().any(|p| p.extruder == e)).map(|l| l.z).fold(0.0, f64::max);
        if height > 0.0 && top > height + 1e-6 {
            w.push(i18n::tr!(
                "Filament {n} is printed up to Z {z} mm, but its extruder reaches only {h} mm – lower the parts printed with it or use another filament.",
                n = e + 1,
                z = num(top, 2),
                h = num(height, 2)
            ));
        }
    }
    w
}

fn filament_warnings(cfg: &ResolvedConfig, used: &[usize], single_nozzle: bool) -> Vec<String> {
    let mut w = Vec::new();
    let num = |k: &str, e: usize| cfg.get_for(k, e).and_then(|r| r.value.as_f64()).unwrap_or(0.0);
    let text =
        |k: &str, e: usize| cfg.get_for(k, e).and_then(|r| r.value.as_str().map(str::to_string)).unwrap_or_default();
    for e in bed::unsupported(cfg, used) {
        w.push(i18n::tr!(
            "Filament {n} does not support the {plate} (bed temperature 0) – its bed temperature ({temp} °C) is used instead.",
            n = e + 1,
            plate = bed::orca_name(cfg),
            temp = num("bed_temperature", e).round()
        ));
    }
    let nozzle_hrc = num("nozzle_hrc", 0).round() as i64;
    for &e in used {
        let nozzle = if single_nozzle { 0 } else { e };
        let kind = text("nozzle_type", nozzle);
        let hrc = if nozzle_hrc > 0 { nozzle_hrc } else { hrc_of_nozzle(&kind) };
        let abrasive = cfg.get_for("filament_abrasive", e).and_then(|r| r.value.as_bool()).unwrap_or(false);
        let required = match num("required_nozzle_HRC", e).round() as i64 {
            // Profile Orca/Bambu używają wartości 0–3 dla zwykłych filamentów, także PLA.
            r if r > 3 => r,
            _ if abrasive => ABRASIVE_HRC,
            _ => 0,
        };
        if hrc > 0 && required > hrc {
            w.push(i18n::tr!(
                "Filament {n} needs a nozzle of at least {required} HRC (abrasive), but the nozzle ({kind}) has {hrc} HRC – it will wear quickly.",
                n = e + 1,
                required = required,
                kind = kind.replace('_', " "),
                hrc = hrc
            ));
        }
        let (lo, hi) = (num("nozzle_temperature_range_low", e), num("nozzle_temperature_range_high", e));
        if lo > 0.0 && hi > 0.0 {
            for k in ["nozzle_temperature", "nozzle_temperature_initial_layer"] {
                let t = num(k, e);
                if t > 0.0 && (t < lo || t > hi) {
                    w.push(i18n::tr!(
                        "Filament {n}: nozzle temperature {temp} °C is outside its recommended range {low}–{high} °C.",
                        n = e + 1,
                        temp = t.round(),
                        low = lo.round(),
                        high = hi.round()
                    ));
                    break;
                }
            }
        }
    }
    // Kilka filamentów (Orca `Print::check_multi_filaments_compatibility`): temperatura każdego
    // musi mieścić się w zalecanym zakresie każdego innego; brak zakresu (0) – z tabeli typów.
    if used.len() > 1 {
        let range = |e: usize| {
            let (dlo, dhi) = material_temp_range(&text("filament_type", e));
            let (lo, hi) = (num("nozzle_temperature_range_low", e), num("nozzle_temperature_range_high", e));
            (if lo > 0.0 { lo } else { dlo }, if hi > 0.0 { hi } else { dhi })
        };
        if let Some(&e) = used.iter().find(|&&e| range(e).0 >= range(e).1) {
            w.push(i18n::tr!(
                "Filament {n}: invalid recommended nozzle temperature range – the lower bound must be lower than the upper bound.",
                n = e + 1
            ));
        } else {
            'pairs: for (i, &a) in used.iter().enumerate() {
                for &b in &used[i + 1..] {
                    let ((alo, ahi), (blo, bhi)) = (range(a), range(b));
                    let (ta, tb) = (num("nozzle_temperature", a), num("nozzle_temperature", b));
                    if !(ta >= blo && ta <= bhi && tb >= alo && tb <= ahi) {
                        w.push(i18n::tr!(
                            "Filaments {a} and {b} have incompatible nozzle temperatures (each filament's temperature must be within the other's recommended range) – the nozzle may clog.",
                            a = a + 1,
                            b = b + 1
                        ));
                        break 'pairs;
                    }
                }
            }
        }
    }
    w
}

/// Wymagana twardość dyszy dla filamentu ściernego bez `required_nozzle_HRC` (jak w profilach
/// Bambu z włóknem węglowym / szklanym).
const ABRASIVE_HRC: i64 = 40;

/// Twardość dyszy z materiału (Orca `Print::get_hrc_by_nozzle_type`, `nozzle_info.json`);
/// 0 = nieznana (bez sprawdzania).
fn hrc_of_nozzle(kind: &str) -> i64 {
    match kind {
        "hardened_steel" => 55,
        "stainless_steel" => 20,
        "tungsten_carbide" => 85,
        "brass" => 2,
        _ => 0,
    }
}

fn max_used(s: &S, used: &[usize], f: impl Fn(&Tool) -> Option<f64>) -> Option<f64> {
    used.iter().filter_map(|&e| s.tools.get(e)).filter_map(f).reduce(f64::max)
}

/// Najmocniejszy dodatkowy wentylator warstwy [%] (do podglądu): `additional_cooling_fan_speed`
/// filamentów warstwy, a na mostach i nawisach – także ich `additional_fan_overhang_speed`
/// (jak `Emitter::layer`).
fn layer_aux_fan(s: &S, layer: &LayerToolpaths, layer_time: Clock) -> f64 {
    layer
        .paths
        .iter()
        .filter(|p| p.points.len() >= 2)
        .map(|p| {
            let t = s.tool_at(p.extruder);
            if layer.index < t.cool.off_layers {
                0.0
            } else if s.path_fan(p, layer.index, layer_time).is_some_and(|f| f.1) {
                t.aux_fan.max(t.aux_overhang)
            } else {
                t.aux_fan
            }
        })
        .fold(0.0, f64::max)
}

/// Najmocniejszy wentylator części warstwy [%] (do podglądu): zwykły każdego filamentu warstwy
/// i szczególnych linii (nawisy, mosty wewnętrzne, warstwa łącząca podpór, prasowanie).
fn layer_fan_peak(s: &S, layer: &LayerToolpaths, layer_time: Clock) -> f64 {
    layer
        .paths
        .iter()
        .filter(|p| p.points.len() >= 2)
        .map(|p| {
            let base = s.fans_for(layer.index, p.extruder, layer_time).base;
            s.path_fan(p, layer.index, layer_time).map_or(base, |f| f.0.max(base))
        })
        .fold(0.0, f64::max)
}

/// Przerwa między ścieżkami z wentylatorem nawisów, przez którą wentylator zostaje podniesiony,
/// gdy jej druk trwa dłużej niż jego rozpędzanie (`fan_speedup_time`) [mm].
const FAN_HOLD_MM: f64 = 5.0;

/// Czy przed ścieżkami `rest` (od bieżącej) kolejna ścieżka włączająca wentylator nawisów
/// zaczyna się po krótkiej przerwie: do [`FAN_HOLD_MM`] druku albo do `hold_s` s (szacowanie
/// z prędkości typów linii).
fn boost_resumes_soon(
    rest: &[ExtrusionPath],
    speed: &HashMap<Role, f64>,
    hold_s: f64,
    same: impl Fn(&ExtrusionPath) -> bool,
) -> bool {
    let (mut mm, mut t) = (0.0, 0.0);
    for p in rest {
        if p.points.len() >= 2 && same(p) {
            return true;
        }
        let l = p.length_mm();
        mm += l;
        t += l / speed.get(&p.role).copied().filter(|v| *v > 0.0).unwrap_or(50.0);
        if mm > FAN_HOLD_MM && t > hold_s {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests {

    #[test]
    fn snippet_z_tracks_absolute_and_relative_moves() {
        let e = |g: &str| super::snippet_effect(g, 0.0);
        assert_eq!(e("M400\nG1 X10").z, super::SnippetZ::Untouched);
        assert_eq!(e("G1 Z5 F600\nG1 X1 ; Z9").z, super::SnippetZ::Absolute(5.0));
        assert_eq!(e("G91\nG1 Z2\nG90").z, super::SnippetZ::Unknown);
        assert_eq!(e("G91\nG1 Z2\nG90\nG1 Z7").z, super::SnippetZ::Absolute(7.0));
        assert_eq!(e("G28 X\n").z, super::SnippetZ::Unknown);
        assert!(e("G91\nG1 Z2").relative_at_end);
        assert!(!e("G91\nG1 Z2\nG90").relative_at_end);
    }

    use super::*;

    fn square_layer(x0: f64, y0: f64, x1: f64, y1: f64) -> LayerToolpaths {
        let pts = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
            .iter()
            .map(|&(x, y)| Point::new(core_geom::scaled(x), core_geom::scaled(y)))
            .collect();
        LayerToolpaths {
            index: 0,
            z: 10.0,
            height: 0.2,
            paths: vec![ExtrusionPath::new(Role::OuterWall, pts, true, 0.45, 0.2)],
            spiral: false,
            overrides: Default::default(),
            object: None,
        }
    }

    #[test]
    fn end_move_goes_to_nearest_edge_on_the_bed() {
        let layer = square_layer(100.0, 100.0, 150.0, 150.0);
        let bed = ([0.0, 0.0, 300.0, 300.0], false);
        // Bliżej prawej krawędzi: w prawo, 3 mm za obrys.
        assert_eq!(end_move_target(Some(&layer), (140.0, 125.0), bed), Some((153.0, 125.0)));
        // Przy dolnej krawędzi: w dół.
        assert_eq!(end_move_target(Some(&layer), (120.0, 101.0), bed), Some((120.0, 97.0)));
        // Obrys przy lewej krawędzi stołu: zjazd w lewo nie mieści się na stole – w inną stronę.
        let edge = square_layer(1.0, 100.0, 50.0, 150.0);
        assert_eq!(end_move_target(Some(&edge), (2.0, 125.0), bed), Some((2.0, 97.0)));
        // Pusta warstwa / brak warstwy.
        assert_eq!(end_move_target(None, (0.0, 0.0), bed), None);
    }

    #[test]
    fn number_format() {
        assert_eq!(num(12.5, 3), "12.5");
        assert_eq!(num(12.0, 3), "12");
        assert_eq!(num(-0.0001, 3), "0");
        assert_eq!(num(0.12345678, 5), "0.12346");
    }

    /// Ruchy po 10 s (100 mm przy F600 = 10 mm/s) po `T0`; `T1` po 60 s i `M109` zmiany narzędzia.
    fn preheat_body(extra_at_5: &str) -> String {
        let mut body = String::from("G28\nT0\nG1 X0 Y0 F600\n;LAYER_CHANGE\n");
        for k in 1..=6 {
            body.push_str(&format!("G1 X{} Y0\n", k * 100));
            if k == 5 {
                body.push_str(extra_at_5);
            }
        }
        body.push_str("T1\nM109 T1 S225\nG1 X0 E1\nEND\n");
        body
    }

    #[test]
    fn preheat_goes_back_in_time_and_drops_standby_in_the_window() {
        let body = preheat_body("M104 T1 S170 ; standby (ooze prevention)\nM104 T1 S100 ; cooldown macro\n");
        let end_at = body.find("END").unwrap();
        let tools = [PreheatTool { head: 0, first: 200, other: 210 }, PreheatTool { head: 1, first: 220, other: 230 }];
        let p = Preheat { time: 30.0, steps: 2, xl: false, rrf: false };
        let (out, at) = insert_preheat(&body, end_at, &[], 0.0, p, &tools);
        let lines: Vec<&str> = out.lines().collect();
        // Kroki co 15 s: 20 s i 30 s przed zmianą, temperatura z `M109` zmiany narzędzia.
        assert_eq!(lines.iter().filter(|l| l.contains("; preheat T1")).count(), 2, "{out}");
        assert!(out.contains("M104 S225 T1 ; preheat T1 time: 20s\n"), "{out}");
        assert!(out.contains("M104 S225 T1 ; preheat T1 time: 30s\n"), "{out}");
        // Własne czuwanie dyszy 2 w oknie – usunięte; makro użytkownika („cooldown”) zostaje.
        assert!(out.contains("; removed M104\n") && !out.contains("standby (ooze"), "{out}");
        assert!(out.contains("M104 T1 S100 ; cooldown macro"));
        assert_eq!(&out[at..], "END\n");
        // Prusa XL: `M104.1` z numerem głowicy i czasem; cofanie kończy się na `G28` – bez wstawki
        // czuwanie zostaje.
        let xl = |time: f64| {
            insert_preheat(&body, end_at, &[], 0.0, Preheat { time, steps: 1, xl: true, rrf: false }, &tools).0
        };
        let out = xl(120.0);
        assert!(!out.contains("M104.1") && out.contains("standby (ooze"), "{out}");
        assert!(xl(45.0).contains("M104.1 T1 P50 S225\n"));
        // RepRapFirmware: także temperatura czuwania (R) – niewybrane narzędzie grzeje do niej.
        let (out, _) = insert_preheat(&body, end_at, &[], 0.0, Preheat { rrf: true, ..p }, &tools);
        assert!(out.contains("G10 P1 S225 R225 ; preheat T1 time: 20s\n"), "{out}");
    }

    #[test]
    fn preheat_skips_filaments_on_the_same_nozzle() {
        // Dwa filamenty w tej samej dyszy – zmiana filamentu nie grzeje „następnej” dyszy.
        let body = preheat_body("");
        let end_at = body.find("END").unwrap();
        let tools = [PreheatTool { head: 0, first: 200, other: 210 }, PreheatTool { head: 0, first: 240, other: 240 }];
        let (out, _) =
            insert_preheat(&body, end_at, &[], 0.0, Preheat { time: 30.0, steps: 1, xl: false, rrf: false }, &tools);
        assert!(!out.contains("preheat"), "{out}");
    }

    #[test]
    fn line_numbers_skip_comments() {
        let out = number_lines("G90\n; comment\n\nG1 X1 ; move\n");
        assert_eq!(out, "N1 G90\n; comment\n\nN2 G1 X1 ; move\n");
    }

    #[test]
    fn progress_without_percent_keeps_bambu_layers() {
        let body = ";BEFORE_LAYER_CHANGE\nG1\n;BEFORE_LAYER_CHANGE\nG1\nEND\n";
        let end_at = body.find("END").unwrap();
        let out = insert_progress(body, end_at, &[60.0, 60.0], 0.0, 120.0, true, false);
        assert!(!out.contains("M73 P") && out.contains("M73 L1") && out.contains("M73 L2"));
    }

    #[test]
    fn progress_counts_start_gcode_time() {
        // Start 120 s, warstwy 60 s i 180 s, koniec 30 s → razem 390 s.
        let body = ";BEFORE_LAYER_CHANGE\nG1 X1\n;BEFORE_LAYER_CHANGE\nG1 X2\nEND\n";
        let end_at = body.find("END").unwrap();
        let out = insert_progress(body, end_at, &[60.0, 180.0], 120.0, 390.0, false, true);
        let m73: Vec<&str> = out.lines().filter(|l| l.starts_with("M73")).collect();
        // Pierwsza warstwa: 120 s za nami (30%), zostało 270 s = 5 min (dawniej P0 R7).
        // Ostatnia: zostało 180 + 30 s = 3,5 min → R4 (dawniej R6).
        assert_eq!(m73, ["M73 P30 R5", "M73 P46 R4", "M73 P100 R0"]);
    }

    #[test]
    fn time_format() {
        assert_eq!(format_time(59.4), "59s");
        assert_eq!(format_time(3725.0), "1h 2m 5s");
    }
}

#[cfg(test)]
mod spiral_nearest_tests {
    use super::nearest_on_polyline;

    #[test]
    fn window_search_matches_full_search_along_the_loop() {
        // Okrąg z 400 punktów i drugi, nieco większy, obrócony: kolejne punkty z podpowiedzią.
        let circle = |r: f64, rot: f64| -> Vec<(f64, f64)> {
            (0..=400)
                .map(|k| rot + k as f64 * std::f64::consts::TAU / 400.0)
                .map(|a| (r * a.cos(), r * a.sin()))
                .collect()
        };
        let prev = circle(20.0, 0.0);
        let mut hint = None;
        for p in circle(20.3, 0.004) {
            let full = nearest_on_polyline(p, &prev, None).unwrap();
            let near = nearest_on_polyline(p, &prev, hint).unwrap();
            assert!((full.1 - near.1).abs() < 1e-9, "{p:?}: {} vs {}", full.1, near.1);
            hint = Some(near.2);
        }
    }
}
