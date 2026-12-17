// SPDX-License-Identifier: AGPL-3.0-or-later
//! Szablony G-code: `{wyrażenie}` jest zastępowane wartością, np.
//! `M190 S{bed_temperature_initial_layer[0]}` albo `{layer_z + 0.2}`.
//! Wyrażenia używają tego samego języka co formuły i warunki kompatybilności.

use config::expr::{self, EvalContext, ExprError};
use config::{Entry, ResolvedConfig, Value};
use regex::Regex;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::LazyLock;

/// Nazwy znane z PrusaSlicer/OrcaSlicer, żeby wklejony G-code startowy działał.
const ALIASES: &[(&str, &str)] = &[
    ("temperature", "nozzle_temperature"),
    ("first_layer_temperature", "nozzle_temperature_initial_layer"),
    ("first_layer_bed_temperature", "bed_temperature_initial_layer"),
    ("bed_temperature_initial_layer_single", "bed_temperature_initial_layer"),
    ("nozzle_temperature_initial_layer_single", "nozzle_temperature_initial_layer"),
    ("first_layer_height", "initial_layer_height"),
    ("spiral_vase", "spiral_mode"),
    ("perimeters", "wall_loops"),
    ("fill_density", "sparse_infill_density"),
    ("perimeter_speed", "inner_wall_speed"),
    ("external_perimeter_speed", "outer_wall_speed"),
    ("extrusion_width", "line_width"),
    ("external_perimeter_extrusion_width", "outer_wall_line_width"),
    ("retract_length", "retraction_length"),
    ("retract_lift", "z_hop"),
    ("extrusion_multiplier", "filament_flow_ratio"),
    ("min_fan_speed", "fan_min_speed"),
    ("max_fan_speed", "fan_max_speed"),
    // OrcaSlicer
    ("initial_layer_print_height", "initial_layer_height"),
    ("printable_height", "max_print_height"),
    ("nozzle_diameter_at_nozzle_id", "nozzle_diameter"),
    ("curr_y_acceleration_limit", "machine_max_acceleration_y"),
    ("curr_x_acceleration_limit", "machine_max_acceleration_x"),
    ("hot_plate_temp", "bed_temperature"),
    ("hot_plate_temp_initial_layer", "bed_temperature_initial_layer"),
    ("textured_plate_temp", "bed_temperature"),
    ("textured_plate_temp_initial_layer", "bed_temperature_initial_layer"),
    ("cool_plate_temp", "bed_temperature"),
    ("cool_plate_temp_initial_layer", "bed_temperature_initial_layer"),
    ("eng_plate_temp", "bed_temperature"),
    ("eng_plate_temp_initial_layer", "bed_temperature_initial_layer"),
    ("supertack_plate_temp", "bed_temperature"),
    ("supertack_plate_temp_initial_layer", "bed_temperature_initial_layer"),
    ("textured_cool_plate_temp", "bed_temperature"),
    ("textured_cool_plate_temp_initial_layer", "bed_temperature_initial_layer"),
    ("retract_length_toolchange", "retraction_length"),
    ("filament_retract_length_toolchange", "retraction_length"),
    ("retract_speed", "retraction_speed"),
    ("deretract_speed", "deretraction_speed"),
    ("retract_before_travel", "retract_before_travel"),
    ("gcode_label_objects", "label_objects"),
    ("exclude_object", "label_objects"),
    ("printer_structure", "kinematics"),
    ("machine_max_acceleration_retracting", "machine_max_acceleration_extruding"),
    ("zhop", "z_hop"),
    ("flush_temperatures", "nozzle_temperature"),
    ("flush_volumetric_speeds", "filament_max_volumetric_speed"),
    ("num_extruders", "extruder_count"),
];

/// Numery narzędzi/filamentów Orca (Bambu H2D, X2D…): w tej aplikacji filament = ekstruder,
/// więc to te same numery co `initial_extruder`, `next_extruder`…
const TOOL_ALIASES: &[(&str, &str)] = &[
    ("initial_no_support_extruder", "initial_extruder"),
    ("initial_filament_id", "initial_extruder"),
    ("initial_no_support_filament_id", "initial_extruder"),
    ("initial_nozzle_id", "initial_extruder"),
    ("current_filament_id", "current_extruder"),
    ("current_nozzle_id", "current_extruder"),
    ("current_hotend", "current_extruder"),
    ("next_filament_id", "next_extruder"),
    ("next_nozzle_id", "next_extruder"),
    ("next_hotend", "next_extruder"),
    ("previous_filament_id", "previous_extruder"),
    ("initial_no_support_hotend", "initial_extruder"),
];

pub struct TemplateContext<'a> {
    pub cfg: &'a ResolvedConfig,
    pub extra: HashMap<String, Value>,
}

impl EvalContext for TemplateContext<'_> {
    fn var(&self, name: &str) -> Result<Value, ExprError> {
        if let Some(v) = self.extra.get(name) {
            return Ok(v.clone());
        }
        // Własne ustawienie przed aliasem (np. przyszłe `machine_max_acceleration_retracting`).
        if let Some(v) = self.cfg.get(name) {
            return Ok(v);
        }
        if let Some(v) = self.cfg.get(alias_of(name)) {
            return Ok(v);
        }
        if let Some((_, k)) = TOOL_ALIASES.iter().find(|(a, _)| *a == name) {
            return self.var(k);
        }
        // Numer narzędzia z G-code Orca/PrusaSlicer – na razie zawsze pierwszy ekstruder.
        if matches!(
            name,
            "initial_extruder"
                | "initial_tool"
                | "current_extruder"
                | "filament_extruder_id"
                | "next_extruder"
                | "previous_extruder"
        ) {
            return Ok(Value::Int(0));
        }
        if let Some(v) = self.fallback(name) {
            return Ok(v);
        }
        // Orca `nazwa_single` – wartość dla pierwszego używanego ekstrudera.
        if let Some(base) = name.strip_suffix("_single")
            && let Ok(v) = self.var(base)
        {
            return Ok(match v {
                Value::List(items) => items.into_iter().next().unwrap_or(Value::Float(0.0)),
                v => v,
            });
        }
        // `nazwa_0` = `nazwa[0]` – tylko zmienne, których tak używają profile Orca (Snapmaker,
        // Pragostroj: `first_layer_print_min_0`, `nozzle_temperature_initial_layer_1`).
        if let Some((base, idx)) = name.rsplit_once('_')
            && INDEXED_NAMES.contains(&base)
            && let Ok(i) = idx.parse::<usize>()
            && let Ok(Value::List(items)) = self.var(base)
            && let Some(v) = items.get(i).or_else(|| self.lenient_index(base).then(|| items.first()).flatten())
        {
            return Ok(v.clone());
        }
        Err(ExprError::UnknownVariable(name.to_string()))
    }

    /// Indeks poza listą daje pierwszy element tylko dla wartości na ekstruder (ustawień
    /// i zmiennych Orca na ekstruder) – jak `ConfigOptionVector::get_at` w OrcaSlicerze, gdzie
    /// G-code drukarki jednoekstruderowej używa np. `nozzle_temperature[1]`.
    fn lenient_index(&self, name: &str) -> bool {
        matches!(self.cfg.entries.get(alias_of(name)).or_else(|| self.cfg.entries.get(name)), Some(Entry::PerExtruder(_)))
            || PER_EXTRUDER_VARS.contains(&name)
    }
}

fn alias_of(name: &str) -> &str {
    ALIASES.iter().find(|(a, _)| *a == name).map(|(_, k)| *k).unwrap_or(name)
}

/// Zmienne `nazwa_N` (= `nazwa[N]`) spotykane w G-code producentów.
const INDEXED_NAMES: &[&str] = &[
    "first_layer_print_min",
    "first_layer_print_max",
    "first_layer_print_size",
    "print_bed_min",
    "print_bed_max",
    "print_bed_size",
    "nozzle_temperature_initial_layer",
    "nozzle_temperature",
];

/// Zmienne Orca na ekstruder wyliczane w szablonach (indeks poza listą – pierwszy element).
const PER_EXTRUDER_VARS: &[&str] = &[
    "is_extruder_used",
    "filament_abrasive",
    "nozzle_high_flow",
    "filament_notes",
    "e_retracted",
    "e_restart_extra",
    "retract_restart_extra",
    "retract_restart_extra_toolchange",
    "filament_cooling_before_tower",
    "additional_fan_full_speed_layer",
    "close_additional_fan_first_x_layers",
    "idle_temperature",
    "filament_flush_volumetric_speed",
    "filament_pre_cooling_temperature_nc",
    "filament_minimal_purge_on_wipe_tower",
    "filament_multitool_ramming",
    "filament_ids",
    "nozzle_volume_type",
    "nozzle_volume_types",
    "retraction_distances_when_cut",
    "long_retractions_when_cut",
    "enable_pressure_advance",
    "required_nozzle_HRC",
    "nozzle_temperature_range_low",
    "nozzle_temperature_range_high",
    "temperature_vitrification",
    "filament_map",
    "physical_extruder_map",
    "filament_preset",
    "filament_settings_id",
    "extruded_volume",
    "chamber_minimal_temperature",
    "first_filaments",
    "first_non_support_filaments",
    "first_non_support_hotend",
];

impl TemplateContext<'_> {
    /// Lista wartości na każdy ekstruder.
    fn per_extruder(&self, f: impl Fn(usize) -> Value) -> Value {
        Value::List((0..self.cfg.extruders.max(1)).map(f).collect())
    }

    fn num_for(&self, key: &str, e: usize) -> f64 {
        self.cfg.get_for(key, e).and_then(|r| r.value.as_f64()).unwrap_or(0.0)
    }

    fn text_for(&self, key: &str, e: usize) -> String {
        self.cfg.get_for(key, e).and_then(|r| r.value.as_str().map(str::to_string)).unwrap_or_default()
    }

    /// Zmienne PrusaSlicera/Orca bez odpowiednika w ustawieniach – wartości domyślne tych
    /// programów albo wyliczone z naszych ustawień.
    fn fallback(&self, name: &str) -> Option<Value> {
        let zeros = || self.per_extruder(|_| Value::Float(0.0));
        Some(match name {
            "z_offset" | "adaptive_bed_mesh_margin" | "belt_slice_rotation_angle" => Value::Float(0.0),
            "filament_abrasive" => self.per_extruder(|_| Value::Bool(false)),
            "nozzle_high_flow" => Value::List(vec![Value::Bool(false)]),
            "filament_notes" => Value::List(vec![Value::Str(String::new())]),
            "has_wipe_tower" | "single_extruder_multi_material" | "has_single_extruder_multi_material_priming" => {
                Value::Bool(false)
            }
            // Stan retrakcji (PrusaSlicer `e_retracted`, `e_restart_extra`) – na starcie zero.
            "e_retracted" | "e_restart_extra" | "retract_restart_extra" | "retract_restart_extra_toolchange" => zeros(),
            "filament_cooling_before_tower"
            | "additional_fan_full_speed_layer"
            | "close_additional_fan_first_x_layers" => zeros(),
            // Temperatura czuwania narzędzia: 0 = temperatura druku + `standby_temperature_delta`.
            "idle_temperature" | "filament_flush_volumetric_speed" | "filament_pre_cooling_temperature_nc" => zeros(),
            // PrusaSlicer: minimalne przeczyszczenie na wieży [mm³], domyślnie 15.
            "filament_minimal_purge_on_wipe_tower" => self.per_extruder(|_| Value::Float(15.0)),
            // Bambu/Snapmaker: rodzaj dyszy (0 = standardowa, nie wysokoprzepływowa).
            "nozzle_volume_type" => self.per_extruder(|e| {
                let hf = self.cfg.get_for("nozzle_high_flow", e).and_then(|r| r.value.as_bool()).unwrap_or(false);
                Value::Int(i64::from(hf))
            }),
            "nozzle_volume_types" => self.per_extruder(|e| {
                let hf = self.cfg.get_for("nozzle_high_flow", e).and_then(|r| r.value.as_bool()).unwrap_or(false);
                Value::Str(if hf { "High Flow" } else { "Standard" }.into())
            }),
            "filament_retract_length_nc" | "new_extruder_retracted_length" => {
                let e = self.var("next_extruder").ok().and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
                Value::Float(self.num_for("retraction_length", e))
            }
            "wipe_avoid_perimeter" => Value::Bool(false),
            "filament_multitool_ramming" => self.per_extruder(|_| Value::Bool(false)),
            "filament_ids" => self.per_extruder(|_| Value::Str(String::new())),
            "first_non_support_hotend" => self.var("first_filaments").ok()?,
            // Funkcje drukarek Bambu/Qidi zależne od firmware lub stanu drukarki – wyłączone.
            "is_all_bbl_filament"
            | "hold_chamber_temp_for_flat_print"
            | "is_prime_tower_interface"
            | "long_retraction_when_cut"
            | "long_retraction_when_ec"
            | "scan_first_layer"
            | "wipe_tower_center_pos_valid"
            | "cooling_filter_enabled" => Value::Bool(false),
            "filament_tower_interface_purge_volume" | "toolchange_count" => Value::Int(0),
            // Orca: 0 = tradycyjny, 1 = płynny poklatkowy (Qidi: `{if timelapse_type == 1}…{elsif
            // timelapse_type == 0}…`). −1 – żadna gałąź: bez poleceń poklatkowych, dopóki
            // nagrywanie nie będzie ustawieniem drukarki.
            "timelapse_type" => Value::Int(-1),
            "print_settings_id" | "printer_settings_id" => Value::Str(String::new()),
            "has_tpu_in_first_layer" => Value::Bool(
                (0..self.cfg.extruders.max(1)).any(|e| self.text_for("filament_type", e).eq_ignore_ascii_case("TPU")),
            ),
            "min_vitrification_temperature" => {
                let Value::List(t) = self.var("temperature_vitrification").ok()? else { return None };
                t.into_iter().min_by(|a, b| a.as_f64().unwrap_or(0.0).total_cmp(&b.as_f64().unwrap_or(0.0)))?
            }
            // Bambu P2S: największa prędkość wentylatora pomocniczego z filamentów (%).
            "max_additional_fan" => match self.var("additional_cooling_fan_speed").ok()? {
                Value::List(f) => {
                    f.into_iter().max_by(|a, b| a.as_f64().unwrap_or(0.0).total_cmp(&b.as_f64().unwrap_or(0.0)))?
                }
                v => v,
            },
            "max_print_z" => self.var("max_layer_z").or_else(|_| self.var("max_print_height")).ok()?,
            "parallel_printheads_count" => Value::Int(1),
            "standby_temperature_delta" => Value::Int(-5),
            // Bambu: odcięcie filamentu – domyślne długości retrakcji z profili Bambu.
            "retraction_distances_when_cut" | "long_retractions_when_cut" => self.per_extruder(|_| Value::Float(18.0)),
            "enable_pressure_advance" => self.per_extruder(|e| Value::Bool(self.num_for("pressure_advance", e) > 0.0)),
            "required_nozzle_HRC" => self.per_extruder(|e| {
                let abrasive =
                    self.cfg.get_for("filament_abrasive", e).and_then(|r| r.value.as_bool()).unwrap_or(false);
                Value::Int(if abrasive { 40 } else { 3 })
            }),
            // Zakres temperatur filamentu (Orca: `nozzle_temperature_range_low/high`).
            // Bez danych o zakresie: ±20 °C od temperatur druku (wyższej z druku i pierwszej
            // warstwy – jej używa też płukanie przy zmianie filamentu).
            "nozzle_temperature_range_low" => self.per_extruder(|e| {
                let t = self.num_for("nozzle_temperature", e).min(self.num_for("nozzle_temperature_initial_layer", e));
                Value::Float(t - 20.0)
            }),
            "nozzle_temperature_range_high" => self.per_extruder(|e| {
                let t = self.num_for("nozzle_temperature", e).max(self.num_for("nozzle_temperature_initial_layer", e));
                Value::Float(t + 20.0)
            }),
            // Temperatura mięknięcia (Orca `temperature_vitrification`) wg rodzaju filamentu.
            "temperature_vitrification" => self.per_extruder(|e| {
                let t = self.text_for("filament_type", e).to_uppercase();
                Value::Int(match t.as_str() {
                    "PLA" | "PLA-CF" => 45,
                    "TPU" => 30,
                    "PETG" | "PET" | "PCTG" => 64,
                    "ABS" => 94,
                    "ASA" => 100,
                    "PC" => 140,
                    _ => 100,
                })
            }),
            "filament_map" => self.per_extruder(|e| Value::Int(e as i64 + 1)),
            "physical_extruder_map" => self.per_extruder(|e| Value::Int(e as i64)),
            // Posuw E przy zmianie filamentu (Bambu): z największej prędkości objętościowej.
            "old_filament_e_feedrate" | "new_filament_e_feedrate" => {
                let k = if name.starts_with("old") { "current_extruder" } else { "next_extruder" };
                let e = self.var(k).ok().and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
                let d = self.num_for("filament_diameter", e).max(1.0);
                let area = std::f64::consts::PI * d * d / 4.0;
                // Bez prędkości objętościowej (0 = bez limitu): 15 mm³/s, nigdy F0.
                let vol = Some(self.num_for("filament_max_volumetric_speed", e)).filter(|v| *v > 0.0).unwrap_or(15.0);
                Value::Int(((vol / area * 60.0).round() as i64).max(1))
            }
            "old_retract_length" | "new_retract_length" => {
                let k = if name.starts_with("old") { "current_extruder" } else { "next_extruder" };
                let e = self.var(k).ok().and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
                Value::Float(self.num_for("retraction_length", e))
            }
            // Siatka stołu (Klipper, Orca): obszar pierwszej warstwy.
            "adaptive_bed_mesh_min" | "bed_mesh_min" => self.var("first_layer_print_min").ok()?,
            "adaptive_bed_mesh_max" | "bed_mesh_max" => self.var("first_layer_print_max").ok()?,
            "bed_mesh_probe_count" => {
                let size = self.var("first_layer_print_size").ok()?;
                let n = |i: usize| match &size {
                    Value::List(l) => l.get(i).and_then(Value::as_f64).unwrap_or(0.0),
                    _ => 0.0,
                };
                // Orca: odstęp punktów 50 mm, najmniej 3 punkty w osi.
                Value::List((0..2).map(|i| Value::Int(((n(i) / 50.0).ceil() as i64 + 1).max(3))).collect())
            }
            "bed_mesh_algo" => {
                let Value::List(c) = self.var("bed_mesh_probe_count").ok()? else { return None };
                let small = c.iter().any(|v| v.as_f64().unwrap_or(0.0) < 4.0);
                Value::Str(if small { "lagrange" } else { "bicubic" }.into())
            }
            "first_filaments" | "first_non_support_filaments" => {
                let Value::List(used) = self.var("is_extruder_used").ok()? else { return None };
                Value::List(
                    used.iter()
                        .enumerate()
                        .map(|(e, u)| Value::Int(if u.as_bool().unwrap_or(false) { e as i64 } else { -1 }))
                        .collect(),
                )
            }
            "filament_preset" | "filament_settings_id" => {
                self.per_extruder(|e| Value::Str(self.text_for("filament_type", e)))
            }
            "print_preset" | "printer_preset" | "plate_name" | "input_filename_base" => Value::Str(String::new()),
            "extruded_volume" => zeros(),
            "position" => {
                let z = self.var("layer_z").ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
                Value::List(vec![Value::Float(0.0), Value::Float(0.0), Value::Float(z)])
            }
            "x_after_toolchange" | "y_after_toolchange" => Value::Float(0.0),
            "z_after_toolchange" => self.var("layer_z").ok()?,
            "year" | "month" | "day" | "hour" | "minute" | "second" | "timestamp" => {
                let secs =
                    std::env::var("SOURCE_DATE_EPOCH").ok().and_then(|s| s.parse::<i64>().ok()).unwrap_or_else(|| {
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs() as i64)
                            .unwrap_or(0)
                    });
                let (y, mo, d) = civil_from_days(secs.div_euclid(86_400));
                let t = secs.rem_euclid(86_400);
                match name {
                    "year" => Value::Int(y),
                    "month" => Value::Int(mo),
                    "day" => Value::Int(d),
                    "hour" => Value::Int(t / 3600),
                    "minute" => Value::Int(t / 60 % 60),
                    "second" => Value::Int(t % 60),
                    _ => Value::Str(format!("{y:04}{mo:02}{d:02}-{:02}{:02}{:02}", t / 3600, t / 60 % 60, t % 60)),
                }
            }
            _ => return None,
        })
    }
}

/// Data (rok, miesiąc, dzień) z liczby dni od 1970-01-01 (algorytm H. Hinnanta).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

pub fn format_value(v: &Value) -> String {
    match v {
        Value::Float(f) => crate::num(*f, 4),
        Value::List(items) => items.iter().map(format_value).collect::<Vec<_>>().join(","),
        other => other.to_string(),
    }
}

/// Zwraca wynik i listę błędów. Fragment z błędem zostaje w tekście bez zmian.
/// Bloki warunkowe jak w PrusaSlicer/OrcaSlicer: `{if warunek}…{elsif warunek}…{else}…{endif}`
/// (warunek z błędem liczy się jako fałsz).
pub fn render(template: &str, ctx: &TemplateContext) -> (String, Vec<String>) {
    render_with_globals(template, ctx, &RefCell::new(HashMap::new()))
}

/// Jak [`render`], ze zmiennymi `global` wspólnymi dla kolejnych szablonów jednego G-code.
pub fn render_with_globals(
    template: &str,
    ctx: &TemplateContext,
    globals: &RefCell<HashMap<String, Value>>,
) -> (String, Vec<String>) {
    /// Poziom zagnieżdżenia: czy bieżąca gałąź jest drukowana i czy któraś już była.
    struct Frame {
        parent: bool,
        taken: bool,
        active: bool,
    }
    let vars = RefCell::new(HashMap::new());
    let ctx = &Locals { base: ctx, vars: &vars, globals };
    let mut out = String::with_capacity(template.len());
    let mut errors = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    let active = |s: &[Frame]| s.last().is_none_or(|f| f.active);
    let cond = |src: &str, errors: &mut Vec<String>| -> bool {
        match expr::parse(src).and_then(|e| e.eval(ctx)) {
            Ok(v) => truthy(&v),
            Err(e) => {
                errors.push(format!("`{{if {src}}}`: {e}"));
                false
            }
        }
    };
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        if active(&stack) {
            out.push_str(&rest[..start]);
        }
        let after = &rest[start + 1..];
        let Some(end) = closing_brace(after) else {
            if active(&stack) {
                out.push_str(&rest[start..]);
            }
            rest = "";
            break;
        };
        let src = after[..end].trim();
        // `{if(warunek)}` (Bambu, Raise3D) też jest blokiem `if`.
        // `{if a then … endif}` to makro w jednym bloku, nie blok warunkowy szablonu.
        let macro_block = is_macro_if(src);
        let word = |w: &str| {
            src.strip_prefix(w)
                .filter(|r| !macro_block && (r.is_empty() || r.starts_with(char::is_whitespace) || r.starts_with('(')))
        };
        if let Some(c) = word("if") {
            let parent = active(&stack);
            let ok = parent && cond(c, &mut errors);
            stack.push(Frame { parent, taken: ok, active: ok });
        } else if let Some(c) = word("elsif") {
            match stack.last() {
                Some(f) => {
                    let (parent, taken) = (f.parent, f.taken);
                    let ok = parent && !taken && cond(c, &mut errors);
                    let f = stack.last_mut().unwrap();
                    f.active = ok;
                    f.taken |= ok;
                }
                None => errors.push(i18n::tr!("{tag} without {opening}", tag = "`{elsif}`", opening = "`{if}`")),
            }
        } else if word("else").is_some_and(str::is_empty) {
            match stack.last_mut() {
                Some(f) => {
                    f.active = f.parent && !f.taken;
                    f.taken = true;
                }
                None => errors.push(i18n::tr!("{tag} without {opening}", tag = "`{else}`", opening = "`{if}`")),
            }
        } else if word("endif").is_some_and(str::is_empty) {
            if stack.pop().is_none() {
                errors.push(i18n::tr!("{tag} without {opening}", tag = "`{endif}`", opening = "`{if}`"));
            }
        } else if active(&stack) {
            match block(src, ctx) {
                Ok(v) => out.push_str(&v),
                Err(e) => {
                    errors.push(format!("`{{{src}}}`: {e}"));
                    out.push_str(&rest[start..start + end + 2]);
                }
            }
        }
        rest = &after[end + 1..];
    }
    if active(&stack) {
        out.push_str(rest);
    }
    if !stack.is_empty() {
        errors.push(i18n::tr!("missing {tag}", tag = "`{endif}`"));
    }
    (out, errors)
}

/// Zmienne nadane w szablonie: `local` (do końca szablonu) i `global` (wspólne dla wszystkich
/// szablonów jednego G-code, np. ustawiane w G-code startowym Prusa XL / CORE One INDX).
struct Locals<'a> {
    base: &'a TemplateContext<'a>,
    vars: &'a RefCell<HashMap<String, Value>>,
    globals: &'a RefCell<HashMap<String, Value>>,
}

impl EvalContext for Locals<'_> {
    fn var(&self, name: &str) -> Result<Value, ExprError> {
        if let Some(v) = self.vars.borrow().get(name) {
            return Ok(v.clone());
        }
        if let Some(v) = self.globals.borrow().get(name) {
            return Ok(v.clone());
        }
        self.base.var(name)
    }
    fn lenient_index(&self, name: &str) -> bool {
        self.base.lenient_index(name)
    }
}

impl Locals<'_> {
    fn assign(&self, scope: Option<&str>, name: String, value: Value) {
        let global = match scope {
            Some(s) => s == "global",
            None => !self.vars.borrow().contains_key(&name) && self.globals.borrow().contains_key(&name),
        };
        if global {
            self.globals.borrow_mut().insert(name, value);
        } else {
            self.vars.borrow_mut().insert(name, value);
        }
    }
}

/// Blok `{…}` w języku makr PrusaSlicera: instrukcje rozdzielone `;` (albo nową linią) –
/// wyrażenia (wynik trafia do G-code), przypisania (`local`/`global` opcjonalne)
/// oraz `if … then … elsif … then … else … endif` (także w jednej linii).
fn block(src: &str, ctx: &Locals) -> Result<String, ExprError> {
    static ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?s)\s*(?:(local|global)\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*(?:\[(.+?)\])?\s*=([^=~].*|)$").unwrap()
    });
    // (rodzic aktywny, gałąź już wybrana, gałąź aktywna)
    let mut stack: Vec<(bool, bool, bool)> = Vec::new();
    let active = |s: &[(bool, bool, bool)]| s.last().is_none_or(|f| f.2);
    let truthy_expr = |e: &str| -> Result<bool, ExprError> { Ok(truthy(&expr::parse(e)?.eval(ctx)?)) };
    let mut out = String::new();
    for stmt in statements(src) {
        if let Some((kw, cond)) = condition_statement(&stmt) {
            if kw == "if" {
                let parent = active(&stack);
                let ok = parent && truthy_expr(cond)?;
                stack.push((parent, ok, ok));
            } else if let Some(&(parent, taken, _)) = stack.last() {
                let ok = parent && !taken && truthy_expr(cond)?;
                *stack.last_mut().unwrap() = (parent, taken || ok, ok);
            }
            continue;
        }
        match stmt.as_str() {
            "else" => {
                if let Some(f) = stack.last_mut() {
                    *f = (f.0, true, f.0 && !f.1);
                }
                continue;
            }
            "endif" => {
                stack.pop();
                continue;
            }
            _ => {}
        }
        if !active(&stack) {
            continue;
        }
        let Some(c) = ASSIGN.captures(&stmt).filter(|c| !c[4].trim().is_empty()) else {
            out.push_str(&format_value(&expr::parse(&stmt)?.eval(ctx)?));
            continue;
        };
        let name = c[2].to_string();
        let value = expr::parse(&c[4])?.eval(ctx)?;
        let new = match c.get(3) {
            None => value,
            Some(idx) => {
                let i = expr::parse(idx.as_str())?.eval(ctx)?.as_f64().unwrap_or(0.0).max(0.0) as usize;
                let mut items = match ctx.var(&name) {
                    Ok(Value::List(l)) => l,
                    Ok(v) => vec![v],
                    Err(_) => Vec::new(),
                };
                if items.len() <= i {
                    items.resize(i + 1, Value::Float(0.0));
                }
                items[i] = value;
                Value::List(items)
            }
        };
        ctx.assign(c.get(1).map(|m| m.as_str()), name, new);
    }
    Ok(out)
}

/// Instrukcja `if warunek then` / `elsif warunek then` → (słowo, warunek).
fn condition_statement(stmt: &str) -> Option<(&'static str, &str)> {
    let body = stmt.strip_suffix("then")?;
    for kw in ["if", "elsif"] {
        if let Some(cond) = body.strip_prefix(kw)
            && cond.starts_with(|c: char| c.is_whitespace() || c == '(')
        {
            return Some((if kw == "if" { "if" } else { "elsif" }, cond.trim()));
        }
    }
    None
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Podział bloku na instrukcje: po `;` i nowych liniach poza napisami, wzorcami `/…/`
/// i nawiasami; `then` kończy instrukcję, `else`/`endif` są osobnymi instrukcjami, `elsif`
/// zaczyna nową. Warunek `if`/`elsif` bez `then` może ciągnąć się przez kilka linii.
fn statements(src: &str) -> Vec<String> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        let t = cur.trim();
        if !t.is_empty() {
            out.push(t.to_string());
        }
        cur.clear();
    };
    let open_condition = |cur: &str| {
        let t = cur.trim_start();
        ["if", "elsif"].iter().any(|kw| t.strip_prefix(kw).is_some_and(|r| r.starts_with([' ', '\t', '('])))
    };
    let keyword_at = |i: usize| -> Option<&'static str> {
        if i > 0 && is_ident(chars[i - 1]) {
            return None;
        }
        ["then", "elsif", "else", "endif"].into_iter().find(|w| {
            let n = w.len();
            chars.get(i..i + n).is_some_and(|s| s.iter().copied().eq(w.chars()))
                && !chars.get(i + n).copied().is_some_and(is_ident)
        })
    };
    let (mut depth, mut quote, mut regex) = (0i32, None::<char>, false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            cur.push(c);
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if regex {
            cur.push(c);
            if c == '\\' && i + 1 < chars.len() {
                cur.push(chars[i + 1]);
                i += 2;
                continue;
            }
            regex = c != '/';
            i += 1;
            continue;
        }
        if depth == 0
            && let Some(w) = keyword_at(i)
        {
            match w {
                "then" => {
                    cur.push_str(w);
                    flush(&mut cur, &mut out);
                }
                "elsif" => {
                    flush(&mut cur, &mut out);
                    cur.push_str(w);
                }
                _ => {
                    flush(&mut cur, &mut out);
                    out.push(w.to_string());
                }
            }
            i += w.len();
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '/' if cur.trim_end().ends_with("=~") || cur.trim_end().ends_with("!~") => regex = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ';' if depth == 0 => {
                flush(&mut cur, &mut out);
                i += 1;
                continue;
            }
            '\n' if depth == 0 && !open_condition(&cur) => {
                flush(&mut cur, &mut out);
                i += 1;
                continue;
            }
            '\n' => {
                cur.push(' ');
                i += 1;
                continue;
            }
            _ => {}
        }
        cur.push(c);
        i += 1;
    }
    flush(&mut cur, &mut out);
    out
}

/// Czy blok to makro z `if … then` (pierwsza instrukcja), a nie blok warunkowy szablonu `{if …}`.
fn is_macro_if(src: &str) -> bool {
    statements(src).first().and_then(|s| condition_statement(s)).is_some_and(|(kw, _)| kw == "if")
}

/// Pozycja `}` zamykającej blok (z zagnieżdżonymi `{…}`, np. `{if x{0}==1}`). Zwykły blok
/// kończy się w tej samej linii; kilka linii mogą zajmować tylko warunki i makra
/// (`{if …}`, `{local …}`, `{global …}` – Bambu H2D/P2S, Prusa XL / CORE One INDX).
fn closing_brace(s: &str) -> Option<usize> {
    static MULTILINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(if|elsif|local|global)[\s(]").unwrap());
    let multiline = MULTILINE.is_match(s);
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (_, '\n') if !multiline => return None,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') if depth == 0 => return Some(i),
            (None, '}') => depth -= 1,
            _ => {}
        }
    }
    None
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::Str(s) => !s.is_empty(),
        Value::List(l) => l.first().is_some_and(truthy),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(t: &str, layer: i64) -> (String, Vec<String>) {
        let cfg = ResolvedConfig { extruders: 1, entries: Default::default(), diagnostics: Vec::new() };
        let mut extra = HashMap::new();
        extra.insert("layer_num".to_string(), Value::Int(layer));
        render(t, &TemplateContext { cfg: &cfg, extra })
    }

    #[test]
    fn prusaslicer_templates() {
        let t = "{if layer_num{0}==1}A{else}B{endif} {(layer_num == 1 ? 4 : 2)} {if 'PETG'=~/.*PET.*/}P{endif} {z_offset+1}";
        assert_eq!(run(t, 1), ("A 4 P 1".to_string(), vec![]));
        // Pojedyncza klamra w komentarzu zostaje bez zmian.
        assert_eq!(run("; {\nG1", 1).0, "; {\nG1");
    }

    #[test]
    fn conditional_blocks() {
        let t = "A{if layer_num == 1}B{elsif layer_num == 2}C{else}D{endif}E";
        assert_eq!(run(t, 1).0, "ABE");
        assert_eq!(run(t, 2).0, "ACE");
        assert_eq!(run(t, 5).0, "ADE");
        assert_eq!(run("{if (layer_num == 1 or\n layer_num == 2)}A{endif}", 2).0, "A");
        let nested = "{if layer_num > 0}x{if layer_num > 3}y{endif}z{endif}";
        assert_eq!(run(nested, 1).0, "xz");
        assert_eq!(run(nested, 4).0, "xyz");
        assert_eq!(run(nested, 0).0, "");
        // Błąd w niewybranej gałęzi nie jest zgłaszany.
        let (out, errs) = run("{if layer_num == 1}{nieznana}{endif}ok", 2);
        assert_eq!(out, "ok");
        assert!(errs.is_empty());
        assert!(!run("{if layer_num == 1}x", 1).1.is_empty());
    }

    #[test]
    fn orca_and_prusaslicer_extensions() {
        // Przypisania (XL: `e_retracted`), kilka instrukcji, `%`, indeks poza listą = pierwszy.
        // Makra PrusaSlicera (XL/CORE One INDX): `global`, `if … then … endif`, napisy.
        let globals = RefCell::new(HashMap::new());
        let cfg = ResolvedConfig { extruders: 1, entries: Default::default(), diagnostics: Vec::new() };
        let c = TemplateContext { cfg: &cfg, extra: HashMap::new() };
        let (_, errs) = render_with_globals("{\nglobal n = 2;\nglobal t = (0,0);\n}", &c, &globals);
        assert!(errs.is_empty(), "{errs:?}");
        let (out, errs) = render_with_globals(
            "{local s = 5;\nif n > 1 then\n  s = s + n;\n  \"A\" + s + \"\n\";\nelse\n \"B\";\nendif\nt[1] = 3}{t[1]}",
            &c,
            &globals,
        );
        assert_eq!((out.as_str(), errs), ("A7\n3", vec![]));
        assert_eq!(globals.borrow().get("t"), Some(&Value::List(vec![Value::Int(0), Value::Int(3)])));
        // Makro w jednej linii, warunek na kilka linii, słowa kluczowe w napisach i wzorcach.
        let one = |t: &str| render_with_globals(t, &c, &globals);
        assert_eq!(one("{if n > 1 then \"x\" else \"y\" endif}"), ("x".to_string(), vec![]));
        assert_eq!(one("{if n > 5 then \"x\" elsif n == 2 then \"z\" else \"y\" endif}").0, "z");
        assert_eq!(one("{local a = 1;\nif n > 1 and\n n < 3 then\n a = 2;\nendif\na}").0, "2");
        assert_eq!(one("{if 'then else' =~ /.*else.*/ then \"then\" endif}").0, "then");
        // Zwykły blok nie sięga za koniec linii (niedomknięty nawias albo cudzysłów).
        assert_eq!(run("{(1 +\n2)}", 1).0, "{(1 +\n2)}");
        assert_eq!(run("; it's {\nG1 '", 1).0, "; it's {\nG1 '");
        let t = "{e_retracted[0] = 1.5 * 2}{e_retracted[0]} {local a = 3; a * 2} {layer_num % 2} {e_retracted[3]}";
        assert_eq!(run(t, 5), ("3 6 1 3".to_string(), vec![]));
        // `nazwa_0` = `nazwa[0]`, daty, zmienne Orca bez ustawień.
        let (out, errs) = run("{year > 2000} {standby_temperature_delta} {initial_no_support_filament_id}", 1);
        assert_eq!((out.as_str(), errs.len()), ("true -5 0", 0));
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_000), (2024, 10, 4));
    }
}
