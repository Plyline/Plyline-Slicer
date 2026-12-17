// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wyliczanie wartości ustawień Cury (z formułami) i zamiana na klucze tej aplikacji.
//!
//! Domyślne formuły i wartości pochodzą z `resources/definitions/fdmprinter.def.json` Cury 5.x –
//! dzięki nim zmiana np. `speed_print` w profilu przenosi się na prędkości pochodne
//! (`speed_wall_0 = speed_print / 2`…), tak jak w Curze.

use super::cfg::RawVal;
use super::expr::{self, Env, Val};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// Formuły `fdmprinter.def.json` (pole `value`) ustawień, których używamy.
const FORMULAS: &[(&str, &str)] = &[
    ("line_width", "machine_nozzle_size"),
    ("wall_line_width", "line_width"),
    ("wall_line_width_0", "wall_line_width"),
    ("wall_line_width_x", "wall_line_width"),
    ("skin_line_width", "line_width"),
    ("infill_line_width", "line_width"),
    ("support_line_width", "line_width"),
    ("support_interface_line_width", "line_width"),
    ("support_roof_line_width", "extruderValue(support_roof_extruder_nr, 'support_interface_line_width')"),
    (
        "wall_line_count",
        "1 if magic_spiralize else max(1, round((wall_thickness - wall_line_width_0) / wall_line_width_x) + 1) if wall_thickness != 0 else 0",
    ),
    ("top_thickness", "top_bottom_thickness"),
    ("bottom_thickness", "top_bottom_thickness"),
    ("top_layers", "math.ceil(round(top_thickness / resolveOrValue('layer_height'), 4))"),
    ("bottom_layers", "math.ceil(round(bottom_thickness / resolveOrValue('layer_height'), 4))"),
    ("speed_infill", "speed_print"),
    ("speed_wall", "speed_print / 2"),
    ("speed_wall_0", "speed_wall"),
    ("speed_wall_x", "speed_wall * 2"),
    ("speed_topbottom", "speed_print / 2"),
    ("speed_roofing", "speed_topbottom"),
    ("speed_support", "speed_print"),
    ("speed_support_interface", "speed_support / 1.5"),
    ("speed_layer_0", "speed_print / 2"),
    ("speed_print_layer_0", "speed_layer_0"),
    ("speed_ironing", "speed_topbottom * 20 / 30"),
    ("bridge_wall_speed", "max(cool_min_speed, speed_wall_0 / 2)"),
    ("acceleration_infill", "acceleration_print"),
    ("acceleration_wall", "acceleration_print"),
    ("acceleration_wall_0", "acceleration_wall"),
    ("acceleration_wall_x", "acceleration_wall"),
    ("acceleration_topbottom", "acceleration_print"),
    ("acceleration_roofing", "acceleration_topbottom"),
    ("acceleration_layer_0", "acceleration_print"),
    ("acceleration_print_layer_0", "acceleration_layer_0"),
    ("cool_fan_speed", "100.0 if cool_fan_enabled else 0.0"),
    ("cool_fan_speed_min", "cool_fan_speed"),
    ("cool_fan_speed_max", "cool_fan_speed"),
    ("support_top_distance", "support_z_distance"),
    ("support_bottom_distance", "support_z_distance if support_type == 'everywhere' else 0"),
    ("support_roof_enable", "support_interface_enable"),
    ("support_roof_height", "support_interface_height"),
    ("support_tree_angle", "max(min(support_angle, 85), 20)"),
    ("support_tree_tip_diameter", "support_line_width * 2"),
    ("support_infill_rate", "0 if support_structure == 'tree' else 15"),
    (
        "support_line_distance",
        "0 if support_infill_rate == 0 else (support_line_width * 100) / support_infill_rate * (2 if support_pattern == 'grid' else (3 if support_pattern == 'triangles' else 1))",
    ),
    ("support_roof_density", "support_interface_density"),
    ("support_roof_pattern", "support_interface_pattern"),
    (
        "support_roof_line_distance",
        "0 if support_roof_density == 0 else (support_roof_line_width * 100) / support_roof_density * (2 if support_roof_pattern == 'grid' else (3 if support_roof_pattern == 'triangles' else 1))",
    ),
    ("retraction_retract_speed", "retraction_speed"),
    ("retraction_prime_speed", "retraction_speed"),
    ("retraction_min_travel", "line_width * 2"),
    ("wipe_retraction_enable", "retraction_enable"),
    ("material_print_temperature_layer_0", "material_print_temperature"),
    ("material_bed_temperature_layer_0", "resolveOrValue('material_bed_temperature')"),
    ("material_shrinkage_percentage_xy", "material_shrinkage_percentage"),
    ("material_shrinkage_percentage_z", "material_shrinkage_percentage"),
    ("xy_offset_layer_0", "xy_offset"),
    ("top_bottom_pattern_0", "top_bottom_pattern"),
    ("roofing_pattern", "top_bottom_pattern"),
    ("infill_sparse_thickness", "resolveOrValue('layer_height')"),
    // Kąty błyskawicy: domyślnie z kąta podparcia (`lightning_infill_support_angle`).
    ("lightning_infill_overhang_angle", "lightning_infill_support_angle"),
    ("lightning_infill_prune_angle", "lightning_infill_support_angle"),
    ("lightning_infill_straightening_angle", "lightning_infill_support_angle"),
];

/// Wartości domyślne `fdmprinter.def.json` (pole `default_value`) ustawień, do których
/// odwołują się formuły – używane tylko do wyliczeń, same nie trafiają do presetów.
fn default(key: &str) -> Option<Val> {
    let n = Val::Num;
    let s = |x: &str| Val::Str(x.into());
    Some(match key {
        "magic_spiralize"
        | "support_enable"
        | "support_interface_enable"
        | "skin_monotonic"
        | "ironing_enabled"
        | "ironing_only_highest_layer"
        | "bridge_settings_enabled"
        | "retraction_hop_enabled"
        | "acceleration_enabled" => Val::Bool(false),
        "cool_fan_enabled" | "retraction_enable" | "roofing_monotonic" => Val::Bool(true),
        "wall_thickness" | "top_bottom_thickness" => n(0.8),
        "speed_print" => n(60.0),
        "lightning_infill_support_angle" => n(40.0),
        "acceleration_print" => n(3000.0),
        "cool_min_speed" => n(10.0),
        "support_z_distance" => n(0.1),
        "support_interface_height" => n(1.0),
        "support_angle" => n(50.0),
        // Tratwa (fdmprinter.def.json).
        "raft_airgap" => n(0.3),
        "raft_margin" => n(15.0),
        "raft_interface_layers" => n(1.0),
        "raft_surface_layers" => n(2.0),
        "support_interface_density" => n(100.0),
        "support_roof_extruder_nr" | "support_infill_extruder_nr" | "support_extruder_nr" | "extruder_nr" => n(0.0),
        "retraction_speed" => n(25.0),
        "retraction_hop" => n(1.0),
        "material_print_temperature" => n(210.0),
        "material_bed_temperature" => n(60.0),
        "material_shrinkage_percentage" => n(100.0),
        "xy_offset" => n(0.0),
        "machine_nozzle_size" => n(0.4),
        "initial_layer_line_width_factor" => n(100.0),
        "support_type" => s("everywhere"),
        "support_structure" => s("normal"),
        "support_pattern" => s("zigzag"),
        "support_interface_pattern" => s("concentric"),
        "top_bottom_pattern" => s("lines"),
        "brim_location" => s("outside"),
        "adhesion_type" => s("brim"),
        _ => return None,
    })
}

/// Najgłębszy łańcuch odwołań między ustawieniami (formuła → formuła → …).
pub(crate) const MAX_RESOLVE_DEPTH: usize = 100;

/// Wyliczanie wartości ustawień z warstw (najważniejsza pierwsza).
pub(crate) struct Resolver<'a> {
    /// Wartości jawnie ustawione (profil, definicja drukarki) – „dotknięte”.
    explicit: Vec<&'a IndexMap<String, RawVal>>,
    /// Wartości bazowe (np. `fdmprinter.def.json`) – tylko do wyliczeń.
    base: Vec<&'a IndexMap<String, RawVal>>,
    /// Założone wartości (np. wysokość warstwy presetu bazowego).
    assumed: HashMap<String, Val>,
    /// Klucze, które nie przenoszą „dotknięcia” na wartości pochodne (np. średnica dyszy
    /// w profilu – szerokości linii zostają z presetu bazowego).
    pub quiet: Vec<&'static str>,
    memo: HashMap<String, Result<(Val, bool), String>>,
    stack: Vec<String>,
    touched: bool,
}

impl<'a> Resolver<'a> {
    pub fn new(
        explicit: Vec<&'a IndexMap<String, RawVal>>,
        base: Vec<&'a IndexMap<String, RawVal>>,
        assumed: HashMap<String, Val>,
    ) -> Self {
        Resolver { explicit, base, assumed, quiet: Vec::new(), memo: HashMap::new(), stack: Vec::new(), touched: false }
    }

    pub fn is_explicit(&self, key: &str) -> bool {
        self.explicit.iter().any(|l| l.contains_key(key))
    }

    fn eval_src(&mut self, src: &str) -> Result<(Val, bool), String> {
        let ast = expr::parse(src)?;
        let saved = std::mem::replace(&mut self.touched, false);
        let r = expr::eval(&ast, self);
        let t = std::mem::replace(&mut self.touched, saved);
        r.map(|v| (v, t))
    }

    /// Wartość i to, czy wynika z jawnie ustawionej wartości.
    pub fn get(&mut self, key: &str) -> Result<(Val, bool), String> {
        if let Some(r) = self.memo.get(key) {
            return r.clone();
        }
        if self.stack.iter().any(|k| k == key) {
            return Err(format!("cycle at `{key}`"));
        }
        if self.stack.len() >= MAX_RESOLVE_DEPTH {
            // Bez zapamiętania – ten sam klucz wyliczony płycej może się udać.
            return Err(format!("settings reference each other too deeply (more than {MAX_RESOLVE_DEPTH} levels)"));
        }
        self.stack.push(key.to_string());
        let explicit = self.explicit.iter().find_map(|l| l.get(key)).cloned();
        let r = if let Some(raw) = explicit {
            match raw {
                RawVal::Lit(v) => Ok((v, true)),
                RawVal::Expr(e) => self.eval_src(&e).map(|(v, _)| (v, true)),
            }
        } else if let Some(v) = self.assumed.get(key) {
            Ok((v.clone(), false))
        } else if let Some(raw) = self.base.iter().find_map(|l| l.get(key)).cloned() {
            match raw {
                RawVal::Lit(v) => Ok((v, false)),
                RawVal::Expr(e) => self.eval_src(&e),
            }
        } else if let Some((_, f)) = FORMULAS.iter().find(|(k, _)| *k == key) {
            self.eval_src(f)
        } else if let Some(v) = default(key) {
            Ok((v, false))
        } else {
            Err(format!("unknown setting `{key}`"))
        };
        self.stack.pop();
        self.memo.insert(key.to_string(), r.clone());
        r
    }
}

impl Env for Resolver<'_> {
    fn lookup(&mut self, name: &str) -> Result<Val, String> {
        let (v, t) = self.get(name)?;
        self.touched |= t && !self.quiet.contains(&name);
        Ok(v)
    }
}

/// Ustawienia Cury przenoszone wprost (klucz Cury, nasz klucz, mnożnik).
const DIRECT: &[(&str, &str, f64)] = &[
    ("layer_height", "layer_height", 1.0),
    ("layer_height_0", "initial_layer_height", 1.0),
    ("line_width", "line_width", 1.0),
    ("wall_line_width_0", "outer_wall_line_width", 1.0),
    ("wall_line_width_x", "inner_wall_line_width", 1.0),
    ("infill_line_width", "infill_line_width", 1.0),
    ("skin_line_width", "top_surface_line_width", 1.0),
    ("support_line_width", "support_line_width", 1.0),
    ("wall_line_count", "wall_loops", 1.0),
    ("top_layers", "top_shell_layers", 1.0),
    ("bottom_layers", "bottom_shell_layers", 1.0),
    ("infill_sparse_density", "sparse_infill_density", 1.0),
    // Cura „Infill Line Multiplier” = Orca `fill_multiline`; kąty wypełnienia błyskawicą.
    ("infill_multiplier", "fill_multiline", 1.0),
    ("lightning_infill_overhang_angle", "lightning_overhang_angle", 1.0),
    ("lightning_infill_prune_angle", "lightning_prune_angle", 1.0),
    ("lightning_infill_straightening_angle", "lightning_straightening_angle", 1.0),
    ("infill_overlap", "infill_wall_overlap", 1.0),
    ("gradual_infill_steps", "gradual_infill_steps", 1.0),
    ("gradual_infill_step_height", "gradual_infill_step_height", 1.0),
    ("speed_wall_0", "outer_wall_speed", 1.0),
    ("speed_wall_x", "inner_wall_speed", 1.0),
    ("speed_infill", "sparse_infill_speed", 1.0),
    ("speed_topbottom", "solid_infill_speed", 1.0),
    ("speed_roofing", "top_surface_speed", 1.0),
    ("speed_support", "support_speed", 1.0),
    ("speed_support_interface", "support_interface_speed", 1.0),
    ("speed_print_layer_0", "initial_layer_speed", 1.0),
    ("speed_travel", "travel_speed", 1.0),
    ("speed_ironing", "ironing_speed", 1.0),
    ("support_top_distance", "support_top_z_distance", 1.0),
    ("support_bottom_distance", "support_bottom_z_distance", 1.0),
    ("support_xy_distance", "support_object_xy_distance", 1.0),
    ("support_tree_angle", "tree_support_branch_angle", 1.0),
    ("support_tree_branch_diameter", "tree_support_branch_diameter", 1.0),
    ("support_tree_tip_diameter", "tree_support_tip_diameter", 1.0),
    ("support_tree_branch_diameter_angle", "tree_support_branch_diameter_angle", 1.0),
    ("skirt_line_count", "skirt_loops", 1.0),
    ("skirt_gap", "skirt_distance", 1.0),
    ("brim_width", "brim_width", 1.0),
    ("brim_gap", "brim_object_gap", 1.0),
    ("xy_offset", "xy_contour_compensation", 1.0),
    ("hole_xy_offset", "xy_hole_compensation", 1.0),
    ("meshfix_maximum_deviation", "resolution", 1.0),
    ("ironing_flow", "ironing_flow", 1.0),
    ("ironing_line_spacing", "ironing_spacing", 1.0),
    ("prime_tower_size", "prime_tower_width", 1.0),
    ("prime_tower_min_volume", "prime_volume", 1.0),
    ("material_print_temperature", "nozzle_temperature", 1.0),
    ("material_print_temperature_layer_0", "nozzle_temperature_initial_layer", 1.0),
    ("material_bed_temperature", "bed_temperature", 1.0),
    ("material_bed_temperature_layer_0", "bed_temperature_initial_layer", 1.0),
    ("build_volume_temperature", "chamber_temperature", 1.0),
    ("material_flow", "filament_flow_ratio", 0.01),
    ("material_diameter", "filament_diameter", 1.0),
    ("cool_fan_speed_min", "fan_min_speed", 1.0),
    ("cool_fan_speed_max", "fan_max_speed", 1.0),
    ("cool_min_layer_time", "slow_down_layer_time", 1.0),
    ("cool_min_speed", "slow_down_min_speed", 1.0),
    ("retraction_amount", "retraction_length", 1.0),
    ("retraction_retract_speed", "retraction_speed", 1.0),
    ("retraction_prime_speed", "deretraction_speed", 1.0),
    ("retraction_min_travel", "retract_before_travel", 1.0),
    ("machine_width", "bed_size_x", 1.0),
    ("machine_depth", "bed_size_y", 1.0),
    ("machine_height", "max_print_height", 1.0),
    ("machine_nozzle_size", "nozzle_diameter", 1.0),
    ("machine_extruder_count", "extruder_count", 1.0),
    ("machine_max_feedrate_x", "machine_max_speed_x", 1.0),
    ("machine_max_feedrate_y", "machine_max_speed_y", 1.0),
    ("machine_max_feedrate_z", "machine_max_speed_z", 1.0),
    ("machine_max_feedrate_e", "machine_max_speed_e", 1.0),
    ("machine_max_acceleration_x", "machine_max_acceleration_x", 1.0),
    ("machine_max_acceleration_y", "machine_max_acceleration_y", 1.0),
    ("machine_max_acceleration_z", "machine_max_acceleration_z", 1.0),
    ("machine_max_acceleration_e", "machine_max_acceleration_e", 1.0),
    ("machine_acceleration", "machine_max_acceleration_extruding", 1.0),
    ("machine_max_jerk_xy", "machine_max_jerk_x", 1.0),
    ("machine_max_jerk_xy", "machine_max_jerk_y", 1.0),
    ("machine_max_jerk_z", "machine_max_jerk_z", 1.0),
    ("machine_max_jerk_e", "machine_max_jerk_e", 1.0),
];

/// Przyspieszenia – pomijane, gdy profil jawnie wyłącza sterowanie przyspieszeniem.
const ACCELERATIONS: &[(&str, &str)] = &[
    ("acceleration_print", "default_acceleration"),
    ("acceleration_wall_0", "outer_wall_acceleration"),
    ("acceleration_wall_x", "inner_wall_acceleration"),
    ("acceleration_roofing", "top_surface_acceleration"),
    ("acceleration_infill", "sparse_infill_acceleration"),
    ("acceleration_topbottom", "internal_solid_infill_acceleration"),
    ("acceleration_travel", "travel_acceleration"),
    ("acceleration_print_layer_0", "initial_layer_acceleration"),
];

/// Przełączniki przenoszone wprost.
const BOOLS: &[(&str, &str)] = &[
    ("support_enable", "enable_support"),
    ("magic_spiralize", "spiral_mode"),
    ("adaptive_layer_height_enabled", "adaptive_layer_height"),
    ("prime_tower_enable", "enable_prime_tower"),
    ("fill_outline_gaps", "gap_fill"),
    ("travel_avoid_other_parts", "reduce_crossing_wall"),
    ("retract_at_layer_change", "retract_on_layer_change"),
    ("relative_extrusion", "use_relative_e"),
    ("wipe_retraction_enable", "wipe"),
];

/// Ustawienia czytane w regułach złożonych (poza tabelami powyżej).
const COMPOSITE: &[&str] = &[
    "adhesion_type",
    "raft_airgap",
    "raft_margin",
    "raft_interface_layers",
    "raft_surface_layers",
    "draft_shield_enabled",
    "skin_overlap",
    "brim_location",
    "brim_outside_only",
    "ironing_enabled",
    "ironing_only_highest_layer",
    "support_interface_enable",
    "support_roof_enable",
    "support_interface_height",
    "support_roof_height",
    "support_line_distance",
    "support_roof_line_distance",
    "support_interface_line_distance",
    "support_infill_rate",
    "support_interface_density",
    "support_roof_density",
    "z_seam_type",
    "infill_pattern",
    "top_bottom_pattern",
    "top_bottom_pattern_0",
    "roofing_pattern",
    "skin_monotonic",
    "roofing_monotonic",
    "support_structure",
    "support_type",
    "support_angle",
    "print_sequence",
    "inset_direction",
    "outer_inset_first",
    "machine_shape",
    "machine_center_is_zero",
    "machine_gcode_flavor",
    "retraction_combing",
    "zig_zaggify_infill",
    "cool_fan_enabled",
    "cool_fan_speed",
    "cool_fan_speed_0",
    "retraction_enable",
    "retraction_hop_enabled",
    "retraction_hop",
    "retraction_speed",
    "infill_sparse_thickness",
    "xy_offset_layer_0",
    "initial_layer_line_width_factor",
    "bridge_settings_enabled",
    "bridge_wall_speed",
    "bridge_wall_material_flow",
    "acceleration_enabled",
    "machine_start_gcode",
    "machine_end_gcode",
    "material_shrinkage_percentage",
    "material_shrinkage_percentage_xy",
    "material_shrinkage_percentage_z",
    // Pośrednie ustawienia, z których wynikają przeniesione wartości.
    "wall_thickness",
    "wall_line_width",
    "top_bottom_thickness",
    "top_thickness",
    "bottom_thickness",
    "speed_print",
    "lightning_infill_support_angle",
    "speed_wall",
    "speed_layer_0",
    "acceleration_wall",
    "acceleration_layer_0",
    "support_z_distance",
    "support_interface_line_width",
    "support_roof_line_width",
];

/// Ustawienia bez znaczenia dla wydruku albo opisujące tylko interfejs Cury – bez raportu.
const IGNORED: &[&str] = &[
    "machine_name",
    "machine_heated_bed",
    "machine_heated_build_volume",
    "machine_disallowed_areas",
    "machine_head_with_fans_polygon",
    "gantry_height",
    "machine_use_extruder_offset_to_offset_coords",
    "machine_extruders_share_heater",
    "machine_extruders_share_nozzle",
    "material_guid",
    "material_bed_temp_prepend",
    "material_print_temp_prepend",
    "material_print_temp_wait",
    "material_bed_temp_wait",
    "extruder_nr",
    "extruder_prime_pos_abs",
    "machine_always_write_active_tool",
    "machine_buildplate_type",
    "speed_slowdown_layers",
];

/// Wynik przeniesienia: nasze ustawienia (bez sprawdzenia typu), nieudane formuły
/// (klucz Cury → opis) i ustawienia Cury bez odpowiednika.
#[derive(Debug, Default)]
pub(crate) struct Mapped {
    pub values: IndexMap<String, Value>,
    pub failed: BTreeMap<String, String>,
    pub unmapped: Vec<String>,
}

struct Mapper<'r, 'a> {
    r: &'r mut Resolver<'a>,
    out: Mapped,
}

impl Mapper<'_, '_> {
    /// Wartość ustawienia, jeśli wynika z jawnie ustawionych wartości.
    fn val(&mut self, key: &str) -> Option<Val> {
        match self.r.get(key) {
            Ok((v, true)) => Some(v),
            Ok(_) => None,
            Err(e) => {
                if self.r.is_explicit(key) {
                    self.out.failed.insert(key.to_string(), e);
                }
                None
            }
        }
    }
    /// Wartość niezależnie od tego, skąd pochodzi (do reguł złożonych).
    fn any(&mut self, key: &str) -> Option<Val> {
        self.r.get(key).ok().map(|(v, _)| v)
    }
    fn touched(&mut self, key: &str) -> bool {
        matches!(self.r.get(key), Ok((_, true)))
    }
    fn num(&mut self, key: &str) -> Option<f64> {
        let v = self.val(key)?;
        match v.as_f64() {
            Some(x) => Some(x),
            None => {
                self.out.failed.insert(key.to_string(), format!("`{}` is not a number", v.text()));
                None
            }
        }
    }
    fn text(&mut self, key: &str) -> Option<String> {
        self.val(key).map(|v| v.text())
    }
    fn put(&mut self, ours: &str, v: Value) {
        self.out.values.insert(ours.to_string(), v);
    }
    fn put_num(&mut self, ours: &str, x: f64) {
        self.put(ours, json!((x * 1e6).round() / 1e6));
    }
}

fn infill_pattern(v: &str) -> Option<&'static str> {
    Some(match v {
        "grid" | "triangles" | "trihexagon" | "cross" | "cross_3d" | "octagon" => "grid",
        "lightning" => "lightning",
        "lines" => "lines",
        "zigzag" => "zigzag",
        "cubic" | "cubicsubdiv" | "tetrahedral" | "quarter_cubic" => "cubic",
        "gyroid" => "gyroid",
        "honeycomb" => "honeycomb",
        "concentric" => "concentric",
        _ => return None,
    })
}

fn skin_pattern(v: &str, monotonic: bool) -> Option<&'static str> {
    Some(match v {
        "lines" | "zigzag" if monotonic => "monotonic",
        "lines" | "zigzag" => "rectilinear",
        "concentric" => "concentric",
        _ => return None,
    })
}

fn gcode_flavor(v: &str) -> Option<&'static str> {
    Some(match v {
        "RepRap (RepRap)" => "reprapfirmware",
        "BambuLab" => "bambu",
        "RepRap (Marlin/Sprinter)" | "RepRap (Volumetric)" | "Repetier" | "Griffin" | "UltiGCode" | "Cheetah" => {
            "marlin2"
        }
        _ => return None,
    })
}

/// Zmienne G-code Cury (`{nazwa}` w start/end G-code) → wyrażenia tej aplikacji.
const GCODE_VARS: &[(&str, &str)] = &[
    ("material_print_temperature", "nozzle_temperature[0]"),
    ("material_print_temperature_layer_0", "nozzle_temperature_initial_layer[0]"),
    ("print_temperature", "nozzle_temperature[0]"),
    ("material_bed_temperature", "bed_temperature[0]"),
    ("material_bed_temperature_layer_0", "bed_temperature_initial_layer[0]"),
    ("print_bed_temperature", "bed_temperature[0]"),
    ("material_diameter", "filament_diameter[0]"),
    ("material_type", "filament_type[0]"),
    ("build_volume_temperature", "chamber_temperature[0]"),
    ("machine_nozzle_size", "nozzle_diameter[0]"),
    ("machine_width", "bed_size_x"),
    ("machine_depth", "bed_size_y"),
    ("machine_height", "max_print_height"),
    ("layer_height_0", "initial_layer_height"),
    ("initial_extruder_nr", "initial_extruder"),
    ("speed_travel", "travel_speed"),
];

static IDENT: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"[A-Za-z_][A-Za-z0-9_]*").unwrap());

/// Start/end G-code Cury: `{wyrażenie}` i `{wyrażenie, ekstruder}` → nasze zmienne. Zwraca też
/// zmienne bez odpowiednika (zostają bez zmian).
pub(crate) fn convert_gcode(text: &str) -> (String, Vec<String>) {
    let mut out = String::new();
    let mut unknown: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let Some(len) = rest[start..].find('}') else {
            // Niezamknięty `{` – reszta tekstu bez zmian (początek już przepisany).
            rest = &rest[start..];
            break;
        };
        let inner = &rest[start + 1..start + len];
        let (body, extruder) = match inner.rsplit_once(',') {
            Some((b, e)) if e.trim().parse::<u32>().is_ok() => (b.trim(), Some(e.trim().to_string())),
            _ => (inner.trim(), None),
        };
        let converted = IDENT.replace_all(body, |c: &regex::Captures| {
            let word = &c[0];
            match GCODE_VARS.iter().find(|(k, _)| *k == word) {
                Some((_, v)) => match (&extruder, v.strip_suffix("[0]")) {
                    (Some(e), Some(base)) => format!("{base}[{e}]"),
                    _ => v.to_string(),
                },
                None => {
                    let keyword = matches!(word, "if" | "elif" | "else" | "endif" | "and" | "or" | "not");
                    if !keyword && !unknown.iter().any(|u| u == word) {
                        unknown.push(word.to_string());
                    }
                    word.to_string()
                }
            }
        });
        out.push('{');
        out.push_str(&converted);
        out.push('}');
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    (out, unknown)
}

/// Przenosi wszystkie ustawienia z odpowiednikiem; `keys` – jawnie ustawione klucze Cury
/// (do raportu o brakach odpowiednika).
pub(crate) fn map_settings(r: &mut Resolver, keys: &[String]) -> Mapped {
    let mut m = Mapper { r, out: Mapped::default() };
    for (cura, ours, scale) in DIRECT {
        if let Some(x) = m.num(cura) {
            m.put_num(ours, x * scale);
        }
    }
    let accel_off = matches!(m.val("acceleration_enabled"), Some(v) if !v.truthy());
    if !accel_off {
        for (cura, ours) in ACCELERATIONS {
            if let Some(x) = m.num(cura) {
                m.put_num(ours, x);
            }
        }
    }
    for (cura, ours) in BOOLS {
        if let Some(v) = m.val(cura) {
            m.put(ours, json!(v.truthy()));
        }
    }

    // Przyczepność: brim / skirt / tratwa / brak.
    if m.touched("adhesion_type") || m.touched("brim_location") {
        let adhesion = m.any("adhesion_type").map(|v| v.text()).unwrap_or_default();
        match adhesion.as_str() {
            "brim" => {
                let loc = m.any("brim_location").map(|v| v.text()).unwrap_or_default();
                let brim = match loc.as_str() {
                    "inside" => "inner",
                    "everywhere" => "both",
                    _ => "outer",
                };
                m.put("brim_type", json!(brim));
                if m.touched("adhesion_type") && !m.touched("skirt_line_count") {
                    m.put("skirt_loops", json!(0));
                }
            }
            "none" => {
                m.put("brim_type", json!("none"));
                m.put("skirt_loops", json!(0));
            }
            "skirt" => {
                m.put("brim_type", json!("none"));
            }
            "raft" => {
                // Cura: warstwa podstawy + środkowe + wierzchnie; odstęp nad tratwą i margines.
                m.put("brim_type", json!("none"));
                let count = |m: &mut Mapper, k: &str| m.any(k).and_then(|v| v.as_f64()).unwrap_or(0.0).max(0.0);
                let layers = 1.0 + count(&mut m, "raft_interface_layers") + count(&mut m, "raft_surface_layers");
                m.put("raft_layers", json!(layers.round() as i64));
                if let Some(gap) = m.any("raft_airgap").and_then(|v| v.as_f64()) {
                    m.put_num("raft_contact_distance", gap.clamp(0.0, 2.0));
                }
                if let Some(margin) = m.any("raft_margin").and_then(|v| v.as_f64()) {
                    m.put_num("raft_expansion", margin.clamp(0.0, 50.0));
                }
            }
            _ => {}
        }
    }
    // Osłona: Cura – ściana do pełnej wysokości (ograniczenie wysokości – pomijane).
    if let Some(v) = m.val("draft_shield_enabled") {
        m.put("draft_shield", json!(if v.truthy() { "enabled" } else { "disabled" }));
    }
    if m.touched("ironing_enabled") || m.touched("ironing_only_highest_layer") {
        let on = m.any("ironing_enabled").is_some_and(|v| v.truthy());
        let top = m.any("ironing_only_highest_layer").is_some_and(|v| v.truthy());
        m.put(
            "ironing_type",
            json!(if !on {
                "none"
            } else if top {
                "topmost"
            } else {
                "top"
            }),
        );
    }
    // Warstwy łączące podpory: grubość warstwy łączącej / wysokość warstwy.
    if m.touched("support_roof_enable") || m.touched("support_roof_height") {
        let on = m.any("support_roof_enable").is_some_and(|v| v.truthy());
        let h = m.any("support_roof_height").and_then(|v| v.as_f64()).unwrap_or(1.0);
        let lh = m.any("layer_height").and_then(|v| v.as_f64()).unwrap_or(0.2).max(0.01);
        let n = if on { (h / lh).round().max(1.0) } else { 0.0 };
        m.put("support_interface_layers", json!(n as i64));
    }
    // Odstępy linii podpór: Cura – rozstaw osi linii, u nas – odstęp między liniami.
    for (cura, width, ours) in [
        ("support_line_distance", "support_line_width", "support_base_pattern_spacing"),
        ("support_roof_line_distance", "support_roof_line_width", "support_interface_spacing"),
    ] {
        // 0 = brak wypełnienia podpory / warstwy łączącej – zostaje wartość z bazy.
        if let Some(d) = m.num(cura).filter(|d| *d > 0.0) {
            let w = m.any(width).and_then(|v| v.as_f64()).unwrap_or(0.4);
            m.put_num(ours, (d - w).max(0.0));
        }
    }
    if let Some(v) = m.text("z_seam_type") {
        let seam = match v.as_str() {
            "back" => Some("rear"),
            "shortest" => Some("nearest"),
            "random" => Some("random"),
            "sharpest_corner" => Some("aligned"),
            _ => None,
        };
        match seam {
            Some(s) => m.put("seam_position", json!(s)),
            None => _ = m.out.failed.insert("z_seam_type".into(), format!("value `{v}` has no equivalent")),
        }
    }
    if let Some(v) = m.text("infill_pattern") {
        match infill_pattern(&v) {
            Some(p) => m.put("sparse_infill_pattern", json!(p)),
            None => _ = m.out.failed.insert("infill_pattern".into(), format!("value `{v}` has no equivalent")),
        }
    }
    let pattern = m.any("infill_pattern").map(|v| v.text()).unwrap_or_default();
    // Cura: wielokrotność linii wyłączona przy zygzaku (`infill_multiplier.enabled`).
    if pattern == "zigzag" {
        m.out.values.shift_remove("fill_multiline");
    }
    // Błyskawica: Cura – promień podparcia = rozstaw linii / 2 = szerokość / (2 · gęstość),
    // Orca (i my) – szerokość / gęstość; ta sama gęstość drzew przy gęstości × 2.
    if pattern == "lightning"
        && (m.touched("infill_pattern") || m.touched("infill_sparse_density"))
        && let Some(d) = m.any("infill_sparse_density").and_then(|v| v.as_f64())
    {
        m.put_num("sparse_infill_density", (2.0 * d).min(100.0));
    }
    for (pattern, mono, ours) in [
        ("roofing_pattern", "roofing_monotonic", "top_surface_pattern"),
        ("top_bottom_pattern_0", "skin_monotonic", "bottom_surface_pattern"),
    ] {
        if m.touched(pattern) || m.touched(mono) {
            let p = m.any(pattern).map(|v| v.text()).unwrap_or_default();
            let mono = m.any(mono).is_some_and(|v| v.truthy());
            if let Some(x) = skin_pattern(&p, mono) {
                m.put(ours, json!(x));
            }
        }
    }
    // Próg nawisu: Cura mierzy `support_angle` od pionu (0° – podpory pod każdym nawisem,
    // 90° – żadnych), `support_threshold_angle` – od poziomu jak PrusaSlicer (nawis o mniejszym
    // nachyleniu dostaje podporę). U nas (jak w Orca) 0° to próg z nakładania linii, więc Cura
    // 90° (bez podpór automatycznych) wyłącza podpory – zostają tylko malowane wymuszenia.
    if let Some(x) = m.num("support_angle") {
        if x >= 90.0 - 1e-9 {
            m.put("enable_support", json!(false));
            m.put_num("support_threshold_angle", 1.0);
        } else {
            m.put_num("support_threshold_angle", (90.0 - x).clamp(1.0, 90.0));
        }
    }
    if let Some(v) = m.text("support_structure") {
        m.put("support_type", json!(if v == "tree" { "tree" } else { "normal" }));
    }
    if let Some(v) = m.text("support_type") {
        m.put("support_on_build_plate_only", json!(v == "buildplate"));
    }
    if let Some(v) = m.text("print_sequence") {
        m.put("print_sequence", json!(if v == "one_at_a_time" { "by_object" } else { "by_layer" }));
    }
    // Kolejność ścian: Cura 5 `inset_direction`, Cura 4 `outer_inset_first`.
    if let Some(v) = m.text("inset_direction") {
        m.put("wall_sequence", json!(if v == "outside_in" { "outer_inner" } else { "inner_outer" }));
    } else if let Some(v) = m.val("outer_inset_first") {
        m.put("wall_sequence", json!(if v.truthy() { "outer_inner" } else { "inner_outer" }));
    }
    if let Some(v) = m.text("machine_shape") {
        m.put("bed_shape", json!(if v == "elliptic" { "circle" } else { "rectangle" }));
    }
    if let Some(v) = m.val("machine_center_is_zero") {
        m.put("bed_origin", json!(if v.truthy() { "center" } else { "corner" }));
    }
    if let Some(v) = m.text("machine_gcode_flavor") {
        match gcode_flavor(&v) {
            Some(f) => m.put("gcode_flavor", json!(f)),
            None => _ = m.out.failed.insert("machine_gcode_flavor".into(), format!("value `{v}` has no equivalent")),
        }
    }
    // „Connect Infill Lines”: Cura łączy końce linii wypełnienia wzdłuż ściany bez limitu długości
    // (u nas `infill_anchor_max` ≥ 1000 – łączniki wzdłuż brzegu), wyłączone – linie kończą się
    // przy ścianie bez łączenia i bez kotwic (`infill_anchor_max` = 0). Tylko jawnie ustawione:
    // domyślna Cury zależy od wzoru, a nasza (kotwice jak w Orce) leży między tymi skrajnościami.
    if let Some(v) = m.val("zig_zaggify_infill") {
        m.put("infill_anchor_max", json!(if v.truthy() { "1000" } else { "0" }));
    }
    if let Some(v) = m.text("retraction_combing") {
        m.put("reduce_infill_retraction", json!(v != "off"));
    }
    if let Some(x) = m.num("cool_fan_speed_0") {
        m.put("disable_fan_first_layers", json!(if x <= 0.0 { 1 } else { 0 }));
    }
    if matches!(m.val("retraction_enable"), Some(v) if !v.truthy()) {
        m.put("retraction_length", json!(0.0));
    }
    if (m.touched("retraction_hop_enabled") || m.touched("retraction_hop"))
        && let Some(on) = m.any("retraction_hop_enabled")
    {
        let hop = m.any("retraction_hop").and_then(|v| v.as_f64()).unwrap_or(0.0);
        m.put_num("z_hop", if on.truthy() { hop } else { 0.0 });
    }
    // Wypełnienie grubsze niż warstwa = łączenie warstw wypełnienia.
    if let Some(t) = m.num("infill_sparse_thickness") {
        let lh = m.any("layer_height").and_then(|v| v.as_f64()).unwrap_or(0.2);
        if t > lh * 1.01 {
            m.put("infill_combination", json!(true));
            m.put_num("infill_combination_max_layer_height", t);
        }
    }
    // Pierwsza warstwa: Cura – osobne przesunięcie XY (ujemne = mniejsza), u nas kompensacja
    // stopy słonia (dodatnia = mniejsza) względem kompensacji konturu.
    if let Some(x0) = m.num("xy_offset_layer_0") {
        let xy = m.any("xy_offset").and_then(|v| v.as_f64()).unwrap_or(0.0);
        m.put_num("elephant_foot_compensation", (xy - x0).max(0.0));
    }
    if let Some(f) = m.num("initial_layer_line_width_factor") {
        let w = m.any("line_width").and_then(|v| v.as_f64()).unwrap_or(0.4);
        m.put_num("initial_layer_line_width", w * f / 100.0);
    }
    if m.any("bridge_settings_enabled").is_some_and(|v| v.truthy()) {
        if let Some(x) = m.num("bridge_wall_speed") {
            m.put_num("bridge_speed", x);
        }
        if let Some(x) = m.num("bridge_wall_material_flow") {
            m.put_num("bridge_flow", x / 100.0);
        }
    }
    // Skurcz: Cura powiększa model o podany procent, u nas – procent wymiaru po skurczu.
    for (cura, ours) in [
        ("material_shrinkage_percentage_xy", "filament_shrink"),
        ("material_shrinkage_percentage_z", "filament_shrinkage_compensation_z"),
    ] {
        if let Some(x) = m.num(cura)
            && x > 0.0
        {
            m.put_num(ours, (1e4 / x * 100.0).round() / 100.0);
        }
    }
    for (cura, ours) in [("machine_start_gcode", "start_gcode"), ("machine_end_gcode", "end_gcode")] {
        if let Some(v) = m.text(cura) {
            let (g, unknown) = convert_gcode(&v);
            if !unknown.is_empty() {
                m.out.failed.insert(cura.to_string(), format!("unknown G-code variables: {}", unknown.join(", ")));
            }
            m.put(ours, json!(g));
        }
    }

    // Funkcji Orki, których Cura nie ma, nie włączamy: bez przerwy w szwie i bez grubych mostów
    // wewnętrznych; zakładka górnych/dolnych powierzchni jak `skin_overlap` (inaczej jak zakładka
    // wypełnienia).
    m.put("seam_gap", json!("0"));
    m.put("thick_internal_bridges", json!(false));
    if let Some(x) = m.num("skin_overlap") {
        m.put_num("top_bottom_infill_wall_overlap", x);
    } else if let Some(o) = m.out.values.get("infill_wall_overlap").cloned() {
        m.put("top_bottom_infill_wall_overlap", o);
    }

    for k in keys {
        let known = DIRECT.iter().any(|(c, _, _)| c == k)
            || ACCELERATIONS.iter().any(|(c, _)| c == k)
            || BOOLS.iter().any(|(c, _)| c == k)
            || COMPOSITE.contains(&k.as_str())
            || IGNORED.contains(&k.as_str());
        if !known && !m.out.unmapped.contains(k) {
            m.out.unmapped.push(k.clone());
        }
    }
    m.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(pairs: &[(&str, &str)]) -> IndexMap<String, RawVal> {
        pairs.iter().map(|(k, v)| (k.to_string(), RawVal::from_cfg(v))).collect()
    }

    fn mapped(pairs: &[(&str, &str)]) -> Mapped {
        let l = layer(pairs);
        let keys: Vec<String> = l.keys().cloned().collect();
        let assumed = HashMap::from([("layer_height".to_string(), Val::Num(0.2))]);
        let mut r = Resolver::new(vec![&l], vec![], assumed);
        map_settings(&mut r, &keys)
    }

    #[test]
    fn derived_values_follow_fdmprinter() {
        let m = mapped(&[("speed_print", "80"), ("wall_thickness", "1.2"), ("top_bottom_thickness", "0.8")]);
        let v = &m.values;
        assert_eq!(v["sparse_infill_speed"], json!(80.0));
        assert_eq!(v["outer_wall_speed"], json!(40.0));
        assert_eq!(v["inner_wall_speed"], json!(80.0));
        assert_eq!(v["support_interface_speed"], json!(53.333333));
        assert_eq!(v["wall_loops"], json!(3.0));
        assert_eq!(v["top_shell_layers"], json!(4.0));
        // Nieruszone ustawienia nie trafiają do presetu.
        assert!(!v.contains_key("layer_height") && !v.contains_key("travel_speed"));
        assert!(m.unmapped.is_empty() && m.failed.is_empty(), "{m:?}");
    }

    #[test]
    fn infill_patterns_and_lightning() {
        let m = mapped(&[
            ("infill_pattern", "lightning"),
            ("infill_sparse_density", "15"),
            ("infill_multiplier", "2"),
            ("lightning_infill_overhang_angle", "40"),
            ("lightning_infill_prune_angle", "35"),
            ("lightning_infill_straightening_angle", "30"),
        ]);
        let v = &m.values;
        assert_eq!(v["sparse_infill_pattern"], json!("lightning"));
        // Gęstość błyskawicy Cury × 2 (promień podparcia: rozstaw linii / 2).
        assert_eq!(v["sparse_infill_density"], json!(30.0));
        assert_eq!(v["fill_multiline"], json!(2.0));
        assert_eq!(v["lightning_overhang_angle"], json!(40.0));
        assert_eq!(v["lightning_prune_angle"], json!(35.0));
        assert_eq!(v["lightning_straightening_angle"], json!(30.0));
        assert!(m.unmapped.is_empty() && m.failed.is_empty(), "{m:?}");
        // Sam kąt podparcia ustawia wszystkie trzy kąty (formuły fdmprinter).
        let m = mapped(&[("infill_pattern", "lightning"), ("lightning_infill_support_angle", "50")]);
        for k in ["lightning_overhang_angle", "lightning_prune_angle", "lightning_straightening_angle"] {
            assert_eq!(m.values[k], json!(50.0), "{k}");
        }
        assert!(m.unmapped.is_empty() && m.failed.is_empty(), "{m:?}");
        // Zygzak: Cura nie używa wielokrotności linii.
        let m = mapped(&[("infill_pattern", "zigzag"), ("infill_multiplier", "3"), ("infill_sparse_density", "20")]);
        assert_eq!(m.values["sparse_infill_pattern"], json!("zigzag"));
        assert_eq!(m.values["sparse_infill_density"], json!(20.0));
        assert!(!m.values.contains_key("fill_multiline"));
    }

    #[test]
    fn composite_rules() {
        let m = mapped(&[
            ("adhesion_type", "none"),
            ("ironing_enabled", "True"),
            ("ironing_only_highest_layer", "True"),
            ("support_interface_enable", "True"),
            ("support_interface_height", "0.6"),
            ("support_structure", "tree"),
            ("z_seam_type", "back"),
            ("infill_pattern", "cubicsubdiv"),
            ("roofing_monotonic", "True"),
            ("retraction_hop_enabled", "True"),
            ("retraction_hop", "0.4"),
            ("material_flow", "95"),
            ("cool_fan_enabled", "False"),
            ("xy_offset_layer_0", "-0.2"),
            ("inset_direction", "outside_in"),
            ("support_line_distance", "2.4"),
            ("wall_0_wipe_dist", "0.2"),
            ("zig_zaggify_infill", "True"),
        ]);
        let v = &m.values;
        assert_eq!((v["brim_type"].clone(), v["skirt_loops"].clone()), (json!("none"), json!(0)));
        assert_eq!(v["ironing_type"], json!("topmost"));
        assert_eq!(v["support_interface_layers"], json!(3));
        assert_eq!(v["support_type"], json!("tree"));
        assert_eq!(v["seam_position"], json!("rear"));
        // Funkcje Orki, których Cura nie ma – wyłączone.
        assert_eq!((v["seam_gap"].clone(), v["thick_internal_bridges"].clone()), (json!("0"), json!(false)));
        assert_eq!(v["sparse_infill_pattern"], json!("cubic"));
        assert_eq!(v["top_surface_pattern"], json!("monotonic"));
        assert_eq!(v["z_hop"], json!(0.4));
        assert_eq!(v["filament_flow_ratio"], json!(0.95));
        assert_eq!((v["fan_min_speed"].clone(), v["fan_max_speed"].clone()), (json!(0.0), json!(0.0)));
        assert_eq!(v["elephant_foot_compensation"], json!(0.2));
        assert_eq!(v["wall_sequence"], json!("outer_inner"));
        assert_eq!(v["support_base_pattern_spacing"], json!(2.0));
        assert_eq!(v["infill_anchor_max"], json!("1000"));
        assert_eq!(mapped(&[("zig_zaggify_infill", "False")]).values["infill_anchor_max"], json!("0"));
        assert!(!mapped(&[("infill_pattern", "grid")]).values.contains_key("infill_anchor_max"));
        assert_eq!(m.unmapped, ["wall_0_wipe_dist"]);
    }

    #[test]
    fn failed_formulas_are_reported() {
        let m = mapped(&[("speed_infill", "=speed_print * unknown_factor"), ("layer_height", "=0.1 + 0.05")]);
        assert!(m.failed["speed_infill"].contains("unknown_factor"), "{:?}", m.failed);
        assert_eq!(m.values["layer_height"], json!(0.15));
        assert!(!m.values.contains_key("sparse_infill_speed"));
    }

    #[test]
    fn gcode_variables() {
        let (g, unknown) = convert_gcode(
            "M190 S{material_bed_temperature_layer_0}\nM109 S{material_print_temperature, 1}\nM117 {jobname}\nG1 X{machine_width - 10}",
        );
        assert_eq!(
            g,
            "M190 S{bed_temperature_initial_layer[0]}\nM109 S{nozzle_temperature[1]}\nM117 {jobname}\nG1 X{bed_size_x - 10}"
        );
        assert_eq!(unknown, ["jobname"]);
        // Niezamknięty `{`: tekst bez podwojonego początku.
        let (g, _) = convert_gcode("G28\nM104 S{material_print_temperature}\nM117 {oops\nG1 X5");
        assert_eq!(g, "G28\nM104 S{nozzle_temperature[0]}\nM117 {oops\nG1 X5");
        assert_eq!(convert_gcode("abc {").0, "abc {");
    }

    #[test]
    fn support_angle_is_converted_from_vertical() {
        // Cura 50° od pionu = 40° od poziomu; 0° (wszystko) → 90°; 89,5° → 1° (najmniejszy próg
        // kątowy – 0° to u nas próg z nakładania); 90° (bez podpór) → podpory wyłączone.
        for (cura, ours) in [("50", 40.0), ("89.5", 1.0), ("0", 90.0), ("30", 60.0)] {
            let m = mapped(&[("support_angle", cura)]);
            assert_eq!(m.values["support_threshold_angle"], json!(ours), "{cura}");
            assert!(!m.values.contains_key("enable_support") || m.values["enable_support"] != json!(false));
            assert!(m.unmapped.is_empty());
        }
        let m = mapped(&[("support_angle", "90"), ("support_enable", "True")]);
        assert_eq!(m.values["enable_support"], json!(false));
        assert_eq!(m.values["support_threshold_angle"], json!(1.0));
    }

    #[test]
    fn deep_reference_chains_are_an_error() {
        // s0 = s1 + 1, s1 = s2 + 1, … – rekurencja bez limitu przepełniała stos.
        let n = 5000;
        let mut l: IndexMap<String, RawVal> =
            (0..n).map(|i| (format!("s{i}"), RawVal::Expr(format!("s{} + 1", i + 1)))).collect();
        l.insert(format!("s{n}"), RawVal::Lit(Val::Num(0.0)));
        let mut r = Resolver::new(vec![&l], vec![], HashMap::new());
        let e = r.get("s0").unwrap_err();
        assert!(e.contains("too deeply"), "{e}");
        // Krótki łańcuch działa.
        assert_eq!(r.get(&format!("s{}", n - 10)).unwrap().0, Val::Num(10.0));
    }
}
