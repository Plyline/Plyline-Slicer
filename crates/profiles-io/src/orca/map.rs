// SPDX-License-Identifier: AGPL-3.0-or-later
//! Zamiana ustawień Orca (tekst albo listy tekstów) na klucze i typy schematu tej aplikacji.

use super::{App, first_str, preset_file, printer_tag, slug};
use config::{Kind as VKind, PresetFile, PresetType, Schema, SettingDef};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// Raport z importu.
#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct ImportReport {
    pub printers: usize,
    pub filaments: usize,
    pub processes: usize,
    /// Błędy (preset pominięty).
    pub errors: Vec<String>,
    /// Ostrzeżenia (wartość pominięta lub zastąpiona).
    pub warnings: Vec<String>,
    /// Ustawienia Orca bez odpowiednika (klucz → liczba presetów).
    pub unmapped: BTreeMap<String, usize>,
    /// Średnica dyszy importowanych drukarek.
    pub nozzles: IndexMap<String, f64>,
    /// Połączenia z drukarkami zapisane we własnych drukarkach Orca (`host_type`, `print_host`) –
    /// propozycje do dodania w „Moje drukarki”; nigdy z presetów systemowych, bez kluczy i haseł.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<ConnectionHint>,
}

/// Propozycja połączenia z fizyczną drukarką z własnej drukarki Orca / PrusaSlicera.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ConnectionHint {
    /// Nazwa drukarki w Orca (nazwa połączenia).
    pub name: String,
    /// Identyfikator zaimportowanego presetu drukarki (preset połączenia).
    pub preset: String,
    /// Rodzaj połączenia tej aplikacji (`moonraker`, `octoprint`, `prusalink`, `duet`,
    /// `repetier`, `creality`).
    pub kind: String,
    /// Adres z `print_host`.
    pub host: String,
    /// Użytkownik (PrusaLink z hasłem: `printhost_user`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Czy w Orca był zapisany klucz API / hasło (trzeba je wpisać ponownie).
    pub had_secret: bool,
}

impl ImportReport {
    pub(crate) fn count(&mut self, presets: &[PresetFile]) {
        for p in presets {
            match p.kind {
                PresetType::Printer => self.printers += 1,
                PresetType::Filament => self.filaments += 1,
                PresetType::Process => self.processes += 1,
                _ => {}
            }
        }
    }
    fn warn(&mut self, preset: &str, msg: String) {
        if self.warnings.len() < 200 {
            self.warnings.push(format!("{preset}: {msg}"));
        }
    }
}

/// Inne nazwy tych samych ustawień (Orca → nasze).
const RENAMES: &[(&str, &str)] = &[
    // drukarka
    ("machine_start_gcode", "start_gcode"),
    ("machine_end_gcode", "end_gcode"),
    ("change_filament_gcode", "toolchange_gcode"),
    ("machine_pause_gcode", "pause_gcode"),
    ("use_relative_e_distances", "use_relative_e"),
    ("retraction_minimum_travel", "retract_before_travel"),
    ("retract_when_changing_layer", "retract_on_layer_change"),
    ("printable_height", "max_print_height"),
    // filament
    ("close_fan_the_first_x_layers", "disable_fan_first_layers"),
    ("hot_plate_temp", "bed_temperature"),
    ("hot_plate_temp_initial_layer", "bed_temperature_initial_layer"),
    // Bambu Studio: temperatura komory filamentu (Orca: `chamber_temperature`).
    ("chamber_temperatures", "chamber_temperature"),
    // proces
    ("initial_layer_print_height", "initial_layer_height"),
    ("sparse_infill_line_width", "infill_line_width"),
    ("elefant_foot_compensation", "elephant_foot_compensation"),
    ("internal_solid_infill_speed", "solid_infill_speed"),
    ("gap_infill_speed", "gap_fill_speed"),
    ("support_interface_top_layers", "support_interface_layers"),
    ("exclude_object", "label_objects"),
    ("minimum_sparse_infill_area", "solid_infill_threshold_area"),
    // Filamenty typów linii (Orca 2.4: `*_filament_id`, 0 = filament obiektu – jak u nas).
    ("sparse_infill_filament_id", "sparse_infill_filament"),
    ("internal_solid_filament_id", "solid_infill_filament"),
    ("outer_wall_filament_id", "outer_wall_filament"),
    ("inner_wall_filament_id", "inner_wall_filament"),
    ("top_surface_filament_id", "top_surface_filament"),
    ("bottom_surface_filament_id", "bottom_surface_filament"),
    ("top_solid_infill_filament", "top_surface_filament"),
    ("bottom_solid_infill_filament", "bottom_surface_filament"),
    // Orca: dawne nazwy kluczy IDEX/IQEX (`ixex_*`, `PrintConfigDef::handle_legacy`).
    ("is_ixex", "is_imex"),
    ("ixex_firmware_managed_zones", "imex_firmware_managed_zones"),
    ("ixex_gantry_count", "imex_gantry_count"),
    ("ixex_tools_per_gantry", "imex_tools_per_gantry"),
    ("ixex_tool_layout", "imex_tool_layout"),
    ("ixex_carriage_width_x", "imex_nozzle_clearance_x"),
    ("ixex_carriage_width_y", "imex_nozzle_clearance_y"),
    ("ixex_carriage_margin", "imex_carriage_margin"),
    ("ixex_parallel_mode", "imex_parallel_mode"),
    ("ixex_mode_names", "imex_mode_names"),
    ("ixex_mode_active_tools", "imex_mode_active_tools"),
    ("ixex_mode_gcodes", "imex_mode_gcodes"),
];

/// Ustawienia na ekstruder przenoszone całą listą (każda głowica ma inną wartość); pozostałe
/// klucze na ekstruder biorą pierwszy element listy Orca (wariant pierwszego ekstrudera).
const PER_EXTRUDER_LISTS: &[&str] =
    &["extruder_offset", "extruder_printable_area", "extruder_printable_height", "physical_extruder_map"];

/// Nadpisania ustawień drukarki w filamencie (Orca: `filament_*`, „nil” = brak).
const FILAMENT_OVERRIDES: &[(&str, &str)] = &[
    ("filament_retraction_length", "retraction_length"),
    ("filament_retraction_speed", "retraction_speed"),
    ("filament_deretraction_speed", "deretraction_speed"),
    ("filament_z_hop", "z_hop"),
    ("filament_wipe", "wipe"),
    ("filament_wipe_distance", "wipe_distance"),
    ("filament_retract_before_wipe", "retract_before_wipe"),
    ("filament_retraction_minimum_travel", "retract_before_travel"),
    ("filament_retract_when_changing_layer", "retract_on_layer_change"),
    ("filament_z_hop_types", "z_hop_types"),
    ("filament_retract_lift_above", "retract_lift_above"),
    ("filament_retract_lift_below", "retract_lift_below"),
    ("filament_retract_lift_enforce", "retract_lift_enforce"),
    ("filament_retract_restart_extra", "retract_restart_extra"),
    ("filament_retract_length_toolchange", "retract_length_toolchange"),
    ("filament_retract_restart_extra_toolchange", "retract_restart_extra_toolchange"),
    ("filament_long_retractions_when_cut", "long_retractions_when_cut"),
    ("filament_retraction_distances_when_cut", "retraction_distances_when_cut"),
];

/// Ustawienia Orca czytane osobno (pochodne) albo celowo pomijane – nie trafiają do raportu.
const HANDLED: &[&str] = &[
    "gcode_label_objects",
    "printable_area",
    "nozzle_diameter",
    "printer_structure",
    "compatible_printers",
    "compatible_printers_condition",
    "compatible_prints",
    "compatible_prints_condition",
    "default_bed_type",
    "default_filament_colour",
    "inherits",
    "printer_model",
    "printer_variant",
    "printer_settings_id",
    "print_settings_id",
    "filament_settings_id",
    "default_filament_profile",
    "default_print_profile",
    "gap_fill_target",
    "perimeter_extruder",
    "infill_extruder",
    "solid_infill_extruder",
    // Orca: przełącznik interfejsu (tryb deweloperski) – długą retrakcję włącza filament.
    "enable_long_retraction_when_cut",
    // Orca – przeliczane w `filament()` / `printer()`
    "enable_pressure_advance",
    "slow_down_for_layer_cooling",
    "thumbnails_format",
    // PrusaSlicer
    "ironing",
    "chamber_minimal_temperature",
    "autoemit_temperature_commands",
    "printer_technology",
    "support_material_auto",
    "infill_every_layers",
    // Podpory zawsze na warstwach obiektu (wspólna wysokość warstwy).
    "independent_support_layer_height",
    "support_material_synchronize_layers",
    // PrusaSlicer: domknięcie obszaru podpór stylu „snug” – stałe (szerokość linii).
    "support_material_closing_radius",
    // Komentarze opisowe w G-code – Plyline zawsze zapisuje komentarze potrzebne podglądowi.
    "gcode_comments",
    // Orca: warianty ekstruderów (H2D: Direct Drive Standard / High Flow) rozwijane przy wczytaniu
    // presetu – import bierze wartości pierwszego wariantu; domyślny ekstruder automatycznego
    // grupowania filamentów (`master_extruder_id`) – u nas filament N drukuje ekstruder N.
    "printer_extruder_id",
    "printer_extruder_variant",
    "master_extruder_id",
    // Orca IDEX/IQEX: kolory stref w widoku (interfejs) i ręczne przypisanie filamentów głowicom
    // płyty (tryb deweloperski, w projekcie 3MF).
    "imex_viz_theme",
    "ixex_viz_theme",
    "imex_head_filament_map",
    // Orca/Bambu: filtr chłodzenia i kierunek wentylatora (tylko definicje i dane maszyn Bambu,
    // bez wpływu na cięcie ani G-code; `cooling_filter_enabled` – zmienna szablonu = false).
    "support_cooling_filter",
    "cooling_filter_enabled",
    "fan_direction",
    // PrusaSlicer: nachylenie spadku przepływu – Orca ma jedno (z `_positive`); patrz `process()`.
    "max_volumetric_extrusion_rate_slope_negative",
    // Orca: wieża / wiele materiałów bez odpowiednika w Plyline.
    // Objętości płukania z ekstruderów (PrusaSlicer) – Orca ich nie używa przy cięciu; import
    // PrusaSlicera zamienia je na macierz płukania (`prusa.rs`).
    "wiping_volumes_extruders",
    // Tylko tryb szybkiego płukania Bambu (`prime_volume_mode` = Fast) – nie zmienia G-code
    // (`filament_preheat_temperature_delta` – niżej, H2C).
    "filament_flush_temp_fast",
    "support_fast_purge_mode",
    // Bambu: pomijanie płukania w obiekty pominięte w firmware (kodowanie etykiet obiektów).
    "support_object_skip_flush",
    // Orca: ustawienie bez użycia przy cięciu (`GCode.cpp`: „no slicer consumer”).
    "deretract_speed_extruder_change",
    // Warianty „_nc” – zmiana głowicy w drukarkach z obrotową głowicą (H2C), nieobsługiwane.
    "filament_pre_cooling_temperature_nc",
    "filament_ramming_travel_time_nc",
    "filament_ramming_volumetric_speed_nc",
    "filament_retract_length_nc",
    "filament_prime_volume_nc",
    "filament_change_length_nc",
    // Połączenie z drukarką (Orca: drukarka fizyczna w presecie) – nigdy w presetach; z własnych
    // drukarek tylko propozycja połączenia bez sekretów ([`connection_hint`]).
    "host_type",
    "print_host",
    "print_host_webui",
    "printhost_apikey",
    "printhost_cafile",
    "printhost_password",
    "printhost_port",
    "printhost_user",
    "printhost_authorization_type",
    "printhost_ssl_ignore_revoke",
    "bbl_use_printhost",
    "printer_agent",
    "flashforge_serial_number",
    // Orca: obraz / model stołu – nazwy plików z katalogu producenta Orca (paczki Plyline ich
    // nie zawierają).
    "bed_custom_texture",
    "bed_custom_model",
    // Orca: wieża czyszcząca wymuszana przez tyle warstw przy wykrywaniu oblepienia (Plyline nie
    // wymusza wieży); kategoria przyczepności – bloki nowej wieży Bambu (`WipeTower::get_block_by_category`).
    "wrapping_detection_layers",
    "filament_adhesiveness_category",
    // Orca/Bambu H2C (magazyn dysz): planowanie grzania i chłodzenia dysz (`PreCoolingInjector`),
    // czas wymiany dyszy, grupowanie filamentów z czasem – bez odpowiednika (u nas filament N drukuje
    // ekstruder N, bez magazynu dysz).
    "enable_pre_heating",
    "filament_preheat_temperature_delta",
    "machine_prepare_compensation_time",
    "machine_hotend_change_time",
    "group_algo_with_time",
    "extruder_max_nozzle_count",
    // Orca: warianty ekstruderów i zestawy danych płukania dysz (import bierze pierwszy wariant),
    // kolory ekstruderów w podglądzie, wysyłka jako 3MF, zgodność projektów między modelami,
    // wewnętrzny znacznik kalibracji przepływu.
    "extruder_type",
    "extruder_variant_list",
    "filament_extruder_variant",
    "print_extruder_id",
    "print_extruder_variant",
    "default_nozzle_volume_type",
    "nozzle_flush_dataset",
    "extruder_colour",
    "use_3mf",
    "upward_compatible_machine",
    "calib_flowrate_topinfill_special_order",
    // Orca: geometria drukarek taśmowych i równoległych głowic (nieobsługiwane – ostrzeżenie
    // przy cięciu z `belt_printer` / `support_parallel_printheads`).
    "belt_slice_rotation",
    "belt_slice_rotation_angle",
    "belt_printer_infinite_y",
    "build_plate_tilt_x",
    "build_plate_tilt_y",
    "gcode_remap_x",
    "gcode_remap_y",
    "gcode_remap_z",
    "parallel_printheads_bed_exclude_areas",
];

/// Prefiksy ustawień Orca pomijanych w całości: suszenie filamentu w AMS (`filament_dev_*` –
/// panel urządzenia, nie cięcie).
const HANDLED_PREFIXES: &[&str] = &["filament_dev_"];

/// Ustawienia pomijane mimo odpowiednika: w presetach procesu zwykle „1”, co nadpisywałoby
/// filament przypisany obiektowi.
const SKIPPED: &[&str] = &["wall_filament", "sparse_infill_filament", "solid_infill_filament"];

/// Dawne (sprzed Orca 2.4) filamenty typów linii numerowane od 1, gdzie „1” znaczyło filament
/// obiektu (Orca `handle_legacy`: „1” → 0) – wartość „1” pomijana.
const LEGACY_FEATURE_FILAMENTS: &[&str] =
    &["outer_wall_filament", "inner_wall_filament", "top_solid_infill_filament", "bottom_solid_infill_filament"];

/// Wartości, które PrusaSlicer może podać jako procent innej (nasze klucze: ta → podstawa).
const PERCENT_SPEEDS: &[(&str, &str)] = &[
    ("initial_layer_height", "layer_height"),
    ("outer_wall_speed", "inner_wall_speed"),
    ("solid_infill_speed", "sparse_infill_speed"),
    ("top_surface_speed", "solid_infill_speed"),
    ("support_interface_speed", "support_speed"),
    ("initial_layer_speed", "inner_wall_speed"),
    // Orca: prędkości nawisów jako procent prędkości zewnętrznej ściany.
    ("overhang_1_4_speed", "outer_wall_speed"),
    ("overhang_2_4_speed", "outer_wall_speed"),
    ("overhang_3_4_speed", "outer_wall_speed"),
    ("overhang_4_4_speed", "outer_wall_speed"),
    // Orca: przyspieszenia jako procent innego.
    ("bridge_acceleration", "outer_wall_acceleration"),
    ("sparse_infill_acceleration", "default_acceleration"),
    ("internal_solid_infill_acceleration", "default_acceleration"),
    // Orca: wysokość początku szwu szalowego jako procent wysokości warstwy.
    ("seam_slope_start_height", "layer_height"),
    // Orca: próg jednej ściany na górze jako procent szerokości linii ściany wewnętrznej.
    ("min_width_top_surface", "inner_wall_line_width"),
    // Orca: małe obwody jako procent prędkości zewnętrznej ściany, ruchy jałowe pierwszej warstwy
    // jako procent zwykłych; PrusaSlicer: wypełnienie pierwszej warstwy jako procent prędkości.
    ("small_perimeter_speed", "outer_wall_speed"),
    ("initial_layer_travel_speed", "travel_speed"),
    ("initial_layer_travel_acceleration", "travel_acceleration"),
    ("initial_layer_infill_speed", "sparse_infill_speed"),
    // Orca: mosty wewnętrzne jako procent prędkości mostów (domyślnie 150%).
    ("internal_bridge_speed", "bridge_speed"),
];

fn enum_value(key: &str, v: &str) -> Option<&'static str> {
    let v = v.trim();
    Some(match (key, v) {
        ("sparse_infill_pattern", "line") => "lines",
        ("sparse_infill_pattern", "zig-zag" | "alignedrectilinear" | "rectilinear") => "rectilinear",
        ("sparse_infill_pattern", "grid" | "triangles" | "tri-hexagon" | "stars" | "crosshatch") => "grid",
        ("sparse_infill_pattern", "cubic" | "adaptivecubic" | "quartercubic" | "supportcubic") => "cubic",
        ("sparse_infill_pattern", "honeycomb" | "3dhoneycomb") => "honeycomb",
        ("sparse_infill_pattern", "gyroid") => "gyroid",
        ("sparse_infill_pattern", "concentric") => "concentric",
        ("top_surface_pattern" | "bottom_surface_pattern" | "internal_solid_infill_pattern", "monotonic") => {
            "monotonic"
        }
        (
            "top_surface_pattern" | "bottom_surface_pattern" | "internal_solid_infill_pattern",
            "monotonicline" | "monotoniclines",
        ) => "monotonic_lines",
        (
            "top_surface_pattern" | "bottom_surface_pattern" | "internal_solid_infill_pattern",
            "rectilinear" | "alignedrectilinear" | "zig-zag",
        ) => "rectilinear",
        ("top_surface_pattern" | "bottom_surface_pattern" | "internal_solid_infill_pattern", "concentric") => {
            "concentric"
        }
        // Orca `auto` – kierunek domyślny (kontury przeciwnie do ruchu wskazówek zegara).
        ("wall_direction", "auto" | "ccw") => "ccw",
        ("wall_direction", "cw") => "cw",
        ("seam_position", "back" | "rear") => "rear",
        ("seam_position", "aligned" | "aligned_back") => "aligned",
        ("seam_position", "nearest") => "nearest",
        ("seam_position", "random") => "random",
        ("wall_generator" | "perimeter_generator", "classic") => "classic",
        ("wall_generator" | "perimeter_generator", "arachne") => "arachne",
        ("wall_sequence", "inner wall/outer wall") => "inner_outer",
        ("wall_sequence", "outer wall/inner wall") => "outer_inner",
        ("wall_sequence", "inner-outer-inner wall") => "inner_outer_inner",
        ("ironing_type", "no ironing") => "none",
        ("ironing_type", "top") => "top",
        ("ironing_type", "topmost") => "topmost",
        ("ironing_type", "solid") => "all",
        ("seam_slope_type", "none" | "external" | "all") => return enum_value_same(v),
        ("fuzzy_skin", "none" | "external" | "all" | "allwalls") => return enum_value_same(v),
        // Orca: „Disabled” (domyślne) – bez fuzzy skin także na pomalowanych miejscach; „none” to
        // „Painted only”. Plyline nie ma malowania fuzzy skin, więc oba znaczą to samo.
        ("fuzzy_skin", "disabled_fuzzy") => "none",
        ("support_type", t) if t.starts_with("normal") => "normal",
        ("support_type", "grid" | "snug") => "normal",
        ("support_type", "organic") => "tree",
        ("support_type", t) if t.starts_with("tree") => "tree",
        ("brim_type", "auto_brim" | "outer_only" | "painted") => "outer",
        ("brim_type", "brim_ears") => "ears",
        ("support_style", "organic") => "tree_organic",
        ("support_ironing_pattern", "zig-zag" | "rectilinear") => "rectilinear",
        // PrusaSlicer „limited” = osłona tylko do wysokości skirtu, czyli zwykły skirt.
        ("draft_shield", "limited") => "disabled",
        ("brim_type", "inner_only") => "inner",
        ("brim_type", "outer_and_inner") => "both",
        ("brim_type", "no_brim") => "none",
        ("print_sequence", "by layer") => "by_layer",
        ("print_sequence", "by object") => "by_object",
        // Kolejność w warstwie: „best_of” / „snake” to też optymalizacja drogi – jak domyślna.
        ("print_order", "best_of" | "snake") => "default",
        ("gcode_flavor", "klipper") => "klipper",
        ("gcode_flavor", "reprapfirmware" | "reprap") => "reprapfirmware",
        (
            "gcode_flavor",
            "marlin" | "marlin2" | "marlinlegacy" | "smoothie" | "repetier" | "teacup" | "makerware" | "sailfish",
        ) => "marlin2",
        ("kinematics", "i3" | "cartesian") => "cartesian",
        ("kinematics", "corexy" | "hbot") => "corexy",
        ("kinematics", "corexz") => "corexz",
        ("kinematics", "delta") => "delta",
        ("z_hop_types", "Normal Lift") => "normal",
        ("z_hop_types", "Slope Lift") => "slope",
        ("z_hop_types", "Spiral Lift") => "spiral",
        ("z_hop_types", "Auto Lift") => "auto",
        ("retract_lift_enforce", "All Surfaces") => "all",
        ("retract_lift_enforce", "Top Only") => "top_only",
        ("retract_lift_enforce", "Bottom Only") => "bottom_only",
        ("retract_lift_enforce", "Top and Bottom") => "top_and_bottom",
        // Orca `TimelapseType`: "0" tradycyjny, "1" płynny; dawne pliki: "2" = tradycyjny
        // (`PrintConfigDef::handle_legacy`).
        ("timelapse_type", "0" | "2") => "traditional",
        ("timelapse_type", "1") => "smooth",
        // Orca `handle_legacy`: dawne 1/0.
        ("enable_power_loss_recovery", "1" | "true") => "enable",
        ("enable_power_loss_recovery", "0" | "false") => "disable",
        _ => return None,
    })
}

/// Rodzaj płyty (`curr_bed_type`) z Orca `default_bed_type`: nazwa (`s_keys_map_BedType`)
/// albo numer `BedType` (1 Cool, 2 Engineering, 3 High Temp, 4 Textured PEI, 5 Textured Cool,
/// 6 SuperTack – `PrintConfig.hpp`).
fn plate_from_orca(v: &str) -> Option<&'static str> {
    const PLATES: [(&str, &str); 6] = [
        ("Cool Plate", "cool_plate"),
        ("Engineering Plate", "engineering_plate"),
        ("High Temp Plate", "high_temp_plate"),
        ("Textured PEI Plate", "textured_plate"),
        ("Textured Cool Plate", "textured_cool_plate"),
        ("Supertack Plate", "supertack_plate"),
    ];
    let v = v.trim();
    match v.parse::<usize>() {
        Ok(i) => PLATES.get(i.checked_sub(1)?).map(|p| p.1),
        Err(_) => PLATES.iter().find(|p| p.0.eq_ignore_ascii_case(v)).map(|p| p.1),
    }
}

/// Wartości wyliczeń o tych samych nazwach w Orca i u nas.
fn enum_value_same(v: &str) -> Option<&'static str> {
    ["none", "external", "all", "allwalls"].into_iter().find(|x| *x == v)
}

static PLACEHOLDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([A-Za-z_][A-Za-z0-9_]*)(?:\[([A-Za-z0-9_]+)\])?\]").unwrap());

/// G-code Orca: `[nazwa]` / `[nazwa[0]]` → `{nazwa}` / `{nazwa[0]}`. Tekst wewnątrz wyrażeń
/// `{…}` zostaje bez zmian (tam `a[b]` to indeks listy, nie zmienna w nawiasach).
fn convert_gcode(s: &str) -> String {
    let convert = |t: &str| {
        PLACEHOLDER
            .replace_all(t, |c: &regex::Captures| match c.get(2) {
                Some(i) => format!("{{{}[{}]}}", &c[1], i.as_str()),
                None => format!("{{{}}}", &c[1]),
            })
            .into_owned()
    };
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    let mut start = 0;
    for (i, ch) in s.char_indices() {
        match ch {
            '{' => {
                if depth == 0 {
                    out.push_str(&convert(&s[start..i]));
                    start = i;
                }
                depth += 1;
            }
            '}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    out.push_str(&s[start..=i]);
                    start = i + 1;
                }
            }
            _ => {}
        }
    }
    if depth == 0 {
        out.push_str(&convert(&s[start..]));
    } else {
        out.push_str(&s[start..]);
    }
    out
}

/// Liczba z tekstu Orca; `(wartość, czy_procent)`.
fn number(s: &str) -> Option<(f64, bool)> {
    let s = s.trim();
    let (body, pct) = match s.strip_suffix('%') {
        Some(b) => (b, true),
        None => (s, false),
    };
    body.trim().parse::<f64>().ok().filter(|x| x.is_finite()).map(|x| (x, pct))
}

struct Ctx<'a> {
    schema: &'a Schema,
    owner: PresetType,
    nozzle: f64,
    preset: &'a str,
}

/// Wartość w typie schematu albo opis, dlaczego jej nie ma.
fn convert(ctx: &Ctx, def: &SettingDef, raw: &Value) -> Result<Value, String> {
    let text = match (def.key.as_str(), raw) {
        ("thumbnails", Value::Array(a)) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
        // Lista par „długość,mnożnik” (elementy Orca zaczynają się od „\n”).
        ("small_area_infill_flow_compensation_model", Value::Array(a)) => {
            a.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("; ")
        }
        ("small_area_infill_flow_compensation_model", Value::String(s)) => {
            s.split('\n').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("; ")
        }
        // Pomiary adaptacyjnego PA: wiersze „PA,przepływ,przyspieszenie” w jednym tekście
        // (elementy listy Orca to warianty ekstrudera – pierwszy).
        ("adaptive_pressure_advance_model", _) => {
            first_str(Some(raw)).split('\n').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("; ")
        }
        // Skrypty: Orca – lista tekstów, PrusaSlicer – tekst z wierszami (albo lista).
        ("post_process", Value::Array(a)) => {
            a.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
        }
        ("post_process", Value::String(s)) => s.trim().to_string(),
        // Macierz płukania: lista liczb (wierszami z → na) – cała, nie pierwszy element.
        ("flush_volumes_matrix", Value::Array(a)) => {
            a.iter().map(|x| first_str(Some(x)).trim().to_string()).collect::<Vec<_>>().join(", ")
        }
        // Wielokąt wykluczonego obszaru stołu (i obszarów wykrywania oblepienia): lista punktów
        // „XxY” – cała.
        ("bed_exclude_area" | "wrapping_exclude_area" | "head_wrap_detect_zone", Value::Array(a)) => {
            a.iter().map(|x| first_str(Some(x)).trim().to_string()).collect::<Vec<_>>().join(",")
        }
        // Tabela trybów IDEX/IQEX: jeden tryb na wiersz (w G-code trybu nowa linia jako `\n`).
        ("imex_mode_names" | "imex_mode_active_tools", Value::Array(a)) => {
            a.iter().map(|x| first_str(Some(x)).trim().to_string()).collect::<Vec<_>>().join("\n")
        }
        ("imex_mode_gcodes", Value::Array(a)) => a
            .iter()
            .map(|x| first_str(Some(x)).trim().replace("\r\n", "\n").replace('\n', "\\n"))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => first_str(Some(raw)),
    };
    if text == "nil" {
        // Nadpisania prasowania w filamencie: „nil” = wartość procesu (nasza domyślna -1).
        if def.key.starts_with("filament_ironing_") {
            return Err(String::new());
        }
        return Err(i18n::tr!("no value"));
    }
    let v = match def.kind {
        VKind::Bool => json!(matches!(text.trim(), "1" | "true" | "True")),
        VKind::Int | VKind::Float => {
            if text.trim().is_empty() {
                // Pusta wartość = nieustawiona – zostaje nasza domyślna.
                return Err(String::new());
            }
            let (mut x, pct) = number(&text).ok_or_else(|| i18n::tr!("`{text}` is not a number", text = text))?;
            if pct && def.unit.as_deref() != Some("%") {
                if def.key.ends_with("line_width")
                    || def.key == "support_object_xy_distance"
                    || def.key == "infill_combination_max_layer_height"
                {
                    // Szerokość linii (i odstęp podpory w PrusaSlicerze) może być procentem
                    // średnicy dyszy / szerokości linii.
                    x = x / 100.0 * ctx.nozzle;
                } else if PERCENT_SPEEDS.iter().any(|(k, _)| *k == def.key) || def.key == "max_travel_detour_distance" {
                    // Procent innej wartości – przeliczany po przeniesieniu wszystkich.
                    return Err(String::new());
                } else {
                    return Err(match def.unit.as_deref() {
                        Some(unit) => {
                            i18n::tr!("`{text}` – a percentage where {unit} was expected", text = text, unit = unit)
                        }
                        None => i18n::tr!("`{text}` – a percentage where a number was expected", text = text),
                    });
                }
            }
            if x == 0.0 && def.key.ends_with("line_width") {
                // 0 = automatyczna (z dyszy) – zostaje nasza domyślna.
                return Err(String::new());
            }
            let below = def.min.is_some_and(|m| x < m);
            let above = def.max.is_some_and(|m| x > m);
            if below || above {
                if x == 0.0 {
                    // 0 = wyłączone / automatycznie (np. `resolution`, `max_layer_height` w PrusaSlicerze).
                    return Err(String::new());
                }
                return Err(i18n::tr!("`{text}` out of range – the default value is kept", text = text));
            }
            if def.kind == VKind::Int { json!(x.round() as i64) } else { json!(x) }
        }
        // Długość „mm albo %” (kotwice wypełnienia): zostaje tekst, np. „400%” albo „20”.
        VKind::String
            if matches!(def.key.as_str(), "infill_anchor" | "infill_anchor_max" | "seam_gap" | "scarf_joint_speed") =>
        {
            match number(&text) {
                Some((x, pct)) if x >= 0.0 => json!(if pct { format!("{x}%") } else { format!("{x}") }),
                _ => return Err(i18n::tr!("`{text}` is not a length in mm or %", text = text)),
            }
        }
        VKind::String => json!(text),
        // Polecenia systemu, nie G-code – bez zamiany zmiennych.
        VKind::Gcode if def.key == "post_process" => json!(text),
        VKind::Gcode => json!(convert_gcode(&text)),
        VKind::Enum => {
            let mapped = enum_value(&def.key, &text)
                .map(str::to_string)
                .or_else(|| def.values.iter().find(|v| v.eq_ignore_ascii_case(text.trim())).cloned());
            match mapped {
                Some(m) if def.values.contains(&m) => json!(m),
                _ if def.key == "filament_type" => json!("OTHER"),
                _ => return Err(i18n::tr!("value `{text}` has no equivalent", text = text)),
            }
        }
    };
    ctx.schema.coerce(def, &v).map_err(|e| e.to_string())?;
    Ok(v)
}

/// Przenosi wszystkie ustawienia, które mają odpowiednik dla danego typu presetu.
fn map_common(ctx: &Ctx, flat: &IndexMap<String, Value>, file: &mut PresetFile, report: &mut ImportReport) {
    for (okey, raw) in flat {
        if SKIPPED.contains(&okey.as_str()) {
            continue;
        }
        if LEGACY_FEATURE_FILAMENTS.contains(&okey.as_str()) && first_str(Some(raw)).trim() == "1" {
            continue;
        }
        let key = RENAMES.iter().find(|(o, _)| o == okey).map(|(_, k)| *k).unwrap_or(okey.as_str());
        let def = match ctx.schema.get(key) {
            Some(d) if d.owner == ctx.owner => d,
            known => {
                // Klucz innego rodzaju presetu (np. w pełnym pliku konfiguracji PrusaSlicera) to nie brak.
                let overridable = FILAMENT_OVERRIDES.iter().any(|(o, _)| o == okey);
                let handled = HANDLED.contains(&okey.as_str()) || HANDLED_PREFIXES.iter().any(|p| okey.starts_with(p));
                if known.is_none() && !handled && !overridable {
                    *report.unmapped.entry(okey.clone()).or_default() += 1;
                }
                continue;
            }
        };
        // Wartości każdej głowicy (przesunięcie, zasięg): cała lista.
        if def.per_extruder
            && PER_EXTRUDER_LISTS.contains(&key)
            && let Value::Array(items) = raw
            && items.len() > 1
        {
            let vals: Result<Vec<Value>, String> = items.iter().map(|x| convert(ctx, def, x)).collect();
            match vals {
                Ok(v) => {
                    file.settings.insert(key.to_string(), Value::Array(v));
                }
                Err(e) if e.is_empty() => {}
                Err(e) => report.warn(ctx.preset, format!("{key}: {e}")),
            }
            continue;
        }
        match convert(ctx, def, raw) {
            Ok(v) => {
                file.settings.insert(key.to_string(), v);
            }
            Err(e) if e.is_empty() => {}
            Err(e) => report.warn(ctx.preset, format!("{key}: {e}")),
        }
    }
}

/// Punkty „XxY,…” przesunięte o (dx, dy); niepoprawne pomijane.
fn shift_points(text: &str, dx: f64, dy: f64) -> String {
    let r = |v: f64| (v * 1000.0).round() / 1000.0;
    text.split(',')
        .filter_map(|w| {
            let (x, y) = w.trim().split_once(['x', 'X'])?;
            Some(format!("{}x{}", r(x.trim().parse::<f64>().ok()? + dx), r(y.trim().parse::<f64>().ok()? + dy)))
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn set(file: &mut PresetFile, key: &str, v: Value) {
    file.settings.insert(key.to_string(), v);
}

pub(crate) fn printer(
    schema: &Schema,
    app: App,
    name: &str,
    vendor: &str,
    flat: &IndexMap<String, Value>,
    report: &mut ImportReport,
) -> PresetFile {
    let mut file = preset_file(app, PresetType::Printer, name);
    let nozzle = first_str(flat.get("nozzle_diameter")).parse::<f64>().unwrap_or(0.4);
    let ctx = Ctx { schema, owner: PresetType::Printer, nozzle, preset: name };
    map_common(&ctx, flat, &mut file, report);

    // Stół z obrysu `printable_area` (punkty „XxY”).
    let pts: Vec<(f64, f64)> = match flat.get("printable_area") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|s| {
                let (x, y) = s.split_once('x')?;
                Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
            })
            .collect(),
        _ => Vec::new(),
    };
    if pts.len() >= 3 {
        let (x0, x1) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)));
        let (y0, y1) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
        let circle = pts.len() > 8;
        set(&mut file, "bed_shape", json!(if circle { "circle" } else { "rectangle" }));
        set(&mut file, "bed_size_x", json!(x1 - x0));
        set(&mut file, "bed_size_y", json!(y1 - y0));
        let centered = x0 < -1.0 && y0 < -1.0;
        set(&mut file, "bed_origin", json!(if centered { "center" } else { "corner" }));
        if !centered && (x0.abs() > 0.5 || y0.abs() > 0.5) {
            report.warn(
                name,
                i18n::tr!("print area starts at ({x}, {y}) – bed assumed to start at (0, 0)", x = x0, y = y0),
            );
        }
        // Wykluczony obszar stołu jest w układzie `printable_area` – przesunięty tak samo jak stół
        // (narożnik w (0, 0) albo środek w (0, 0)), żeby leżał w tym samym miejscu stołu.
        let (nx0, ny0) = if centered { (-(x1 - x0) / 2.0, -(y1 - y0) / 2.0) } else { (0.0, 0.0) };
        let (dx, dy) = (nx0 - x0, ny0 - y0);
        for key in ["bed_exclude_area", "wrapping_exclude_area", "head_wrap_detect_zone"] {
            if (dx.abs() > 1e-9 || dy.abs() > 1e-9)
                && let Some(area) = file.settings.get(key).and_then(Value::as_str)
            {
                let moved = shift_points(area, dx, dy);
                set(&mut file, key, json!(moved));
            }
        }
        // Zasięg ekstruderów (Orca `extruder_printable_area`) też w układzie `printable_area`.
        if dx.abs() > 1e-9 || dy.abs() > 1e-9 {
            let shift = |v: &Value| match v {
                Value::String(a) if !a.trim().is_empty() => json!(shift_points(a, dx, dy)),
                other => other.clone(),
            };
            match file.settings.get("extruder_printable_area").cloned() {
                Some(Value::Array(a)) => {
                    set(&mut file, "extruder_printable_area", json!(a.iter().map(shift).collect::<Vec<_>>()))
                }
                Some(v @ Value::String(_)) => set(&mut file, "extruder_printable_area", shift(&v)),
                _ => {}
            }
        }
    } else {
        report.warn(name, i18n::tr!("no print area (printable_area) – the default bed is kept"));
    }
    // PrusaSlicer wysyła temperaturę komory z filamentu w każdej drukarce (o ile
    // `autoemit_temperature_commands`), ale komorę ze sterowaniem mają tylko CORE One / CORE One L
    // (profile PrusaResearch `preset-printer-coreone*.yaml`) – tylko im włączamy sterowanie.
    if app == App::Prusa {
        let auto = !matches!(first_str(flat.get("autoemit_temperature_commands")).trim(), "0" | "false");
        if auto && first_str(flat.get("printer_model")).to_ascii_uppercase().starts_with("COREONE") {
            set(&mut file, "support_chamber_temp_control", json!(true));
        }
    }
    if let Some(Value::Array(n)) = flat.get("nozzle_diameter") {
        set(&mut file, "extruder_count", json!(n.len().max(1)));
    }
    // Rodzaj płyty: Orca `default_bed_type` (nazwa albo numer `BedType`); drukarki Bambu Lab
    // mają wybór płyty zawsze (Orca `is_BBL_printer() || support_multi_bed_types`).
    if let Some(plate) = plate_from_orca(&first_str(flat.get("default_bed_type"))) {
        set(&mut file, "curr_bed_type", json!(plate));
    }
    if vendor.eq_ignore_ascii_case("BBL") && !flat.contains_key("support_multi_bed_types") {
        set(&mut file, "support_multi_bed_types", json!(true));
    }
    // Orca: format miniatur osobno (`thumbnails = 300x300`, `thumbnails_format = PNG`).
    let fmt = first_str(flat.get("thumbnails_format"));
    if let Some(Value::String(t)) = file.settings.get("thumbnails").cloned()
        && !fmt.is_empty()
        && !t.is_empty()
    {
        let joined: Vec<String> = t
            .split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(|x| if x.contains('/') { x.to_string() } else { format!("{x}/{fmt}") })
            .collect();
        set(&mut file, "thumbnails", json!(joined.join(", ")));
    }
    if let Some(k) = enum_value("kinematics", &first_str(flat.get("printer_structure"))) {
        set(&mut file, "kinematics", json!(k));
    }
    // Model drukarki (sprawdzany przez firmware Prusy `M862.3 P "MK4S"`, `printer_model_id`
    // paczek Bambu): ustawienie `printer_model`; w tekstach G-code podstawiony od razu.
    let model = first_str(flat.get("printer_model"));
    if !model.is_empty() {
        set(&mut file, "printer_model", json!(model));
        for v in file.settings.values_mut() {
            if let Value::String(s) = v
                && s.contains("{printer_model}")
            {
                *s = s.replace("{printer_model}", &model);
            }
        }
    }
    file.tags.push(printer_tag(app, name));
    file.tags.push(format!("vendor:{}", slug(vendor)));
    file.tags.push(format!("nozzle:{nozzle}"));
    file
}

/// Adres drukarki z `print_host` bez danych logowania: `http(s)://` albo samo `host[:port][/ścieżka]`.
/// Zwraca adres i czy zawierał `użytkownik:hasło@` (usunięte). Inne schematy, białe znaki i znaki
/// sterujące – None.
fn clean_host(raw: &str) -> Option<(String, bool)> {
    if raw.is_empty() || raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let (scheme, rest) = match raw.split_once("://") {
        Some((sc, rest)) if sc.eq_ignore_ascii_case("http") || sc.eq_ignore_ascii_case("https") => {
            (Some(sc.to_ascii_lowercase()), rest)
        }
        Some(_) => return None,
        None => (None, raw),
    };
    let (auth, path) = match rest.find('/') {
        Some(k) => rest.split_at(k),
        None => (rest, ""),
    };
    let (userinfo, hostport) = match auth.rsplit_once('@') {
        Some((_, h)) => (true, h),
        None => (false, auth),
    };
    if hostport.is_empty() || !hostport.chars().all(|c| c.is_ascii_alphanumeric() || "-.:[]_".contains(c)) {
        return None;
    }
    let host = match scheme {
        Some(sc) => format!("{sc}://{hostport}{path}"),
        None => format!("{hostport}{path}"),
    };
    Some((host, userinfo))
}

/// Propozycja połączenia z drukarki Orca / PrusaSlicera (`host_type`, `print_host`,
/// `printhost_authorization_type`, `printhost_user`; Orca `PhysicalPrinter` / `PrintHost::get_print_host`).
/// Wywoływana tylko dla własnych drukarek użytkownika – presety systemowe nie dają połączeń.
/// Klucz API i hasło nie są przenoszone (`had_secret` – trzeba je wpisać ponownie).
/// Drukarki Bambu Lab łączą się przez agenta sieciowego Orca – adres tylko z `bbl_use_printhost`.
pub(crate) fn connection_hint(
    name: &str,
    preset: &str,
    flat: &IndexMap<String, Value>,
    report: &mut ImportReport,
) -> Option<ConnectionHint> {
    let raw = first_str(flat.get("print_host"));
    let (host, userinfo) = clean_host(raw.trim())?;
    let bambu = first_str(flat.get("printer_model")).starts_with("Bambu Lab");
    if bambu && first_str(flat.get("bbl_use_printhost")).trim() != "1" {
        return None;
    }
    let host_type = first_str(flat.get("host_type"));
    let host_type = if host_type.trim().is_empty() { "octoprint".to_string() } else { host_type.trim().to_string() };
    let klipper = first_str(flat.get("gcode_flavor")).trim() == "klipper";
    let kind = match host_type.as_str() {
        // Orca „Octo/Klipper”: drukarki z Klipperem – Moonraker (ma API OctoPrinta).
        "octoprint" if klipper => "moonraker",
        "octoprint" => "octoprint",
        "moonraker" => "moonraker",
        "prusalink" => "prusalink",
        "duet" => "duet",
        "repetier" => "repetier",
        "crealityprint" => "creality",
        other => {
            report.warn(
                name,
                i18n::tr!(
                    "printer connection “{kind}” ({host}) is not supported – add the printer in My printers",
                    kind = other.chars().filter(|c| !c.is_control()).take(40).collect::<String>(),
                    host = host
                ),
            );
            return None;
        }
    };
    let digest = first_str(flat.get("printhost_authorization_type")).trim() == "user";
    let user = Some(first_str(flat.get("printhost_user")).trim().to_string()).filter(|u| digest && !u.is_empty());
    let had_secret = userinfo
        || ["printhost_apikey", "printhost_password"].iter().any(|k| !first_str(flat.get(*k)).trim().is_empty());
    Some(ConnectionHint {
        name: name.to_string(),
        preset: preset.to_string(),
        kind: kind.into(),
        host,
        user,
        had_secret,
    })
}

pub(crate) fn filament(
    schema: &Schema,
    app: App,
    name: &str,
    flat: &IndexMap<String, Value>,
    report: &mut ImportReport,
) -> PresetFile {
    let mut file = preset_file(app, PresetType::Filament, name);
    let ctx = Ctx { schema, owner: PresetType::Filament, nozzle: 0.4, preset: name };
    map_common(&ctx, flat, &mut file, report);
    // Stół: płyta gładka (hot plate), a gdy jej brak – teksturowana.
    for (ours, alt) in [
        ("bed_temperature", "textured_plate_temp"),
        ("bed_temperature_initial_layer", "textured_plate_temp_initial_layer"),
    ] {
        let missing = file.settings.get(ours).and_then(Value::as_f64).is_none_or(|t| t <= 0.0);
        if missing
            && let Some(def) = schema.get(ours)
            && let Some(raw) = flat.get(alt)
            && let Ok(v) = convert(&ctx, def, raw)
        {
            file.settings.insert(ours.into(), v);
        }
    }
    // Próg wentylatora wg czasu warstwy: u nas brak = `slow_down_layer_time` (jak dotąd),
    // w Orca i PrusaSlicerze domyślnie 60 s (`fan_cooling_layer_time` / `fan_below_layer_time`).
    if !file.settings.contains_key("fan_cooling_layer_time") {
        set(&mut file, "fan_cooling_layer_time", json!(60));
    }
    // Kolor: filament_colour, a gdy pusty – domyślny.
    if file.settings.get("filament_colour").and_then(Value::as_str).is_none_or(str::is_empty) {
        let c = first_str(flat.get("default_filament_colour"));
        if !c.is_empty() {
            set(&mut file, "filament_colour", json!(c));
        } else {
            file.settings.shift_remove("filament_colour");
        }
    }
    // Temperatura komory: Orca – osobny włącznik `activate_chamber_temp_control`; Bambu Studio
    // (`chamber_temperatures`) i PrusaSlicer ustawiają ją zawsze, gdy > 0. PrusaSlicer 2.8+
    // ustawia `chamber_temperature` (`M141`) i czeka na `chamber_minimal_temperature` (`M191`);
    // u nas czekanie jest na temperaturę docelową, więc: tylko minimalna > 0 – ona jest celem
    // z czekaniem; obie > 0 – cel `chamber_temperature` bez czekania (czekanie na wyższą
    // temperaturę niż w PrusaSlicerze mogłoby trwać bardzo długo).
    let chamber = file.settings.get("chamber_temperature").and_then(Value::as_f64).unwrap_or(0.0);
    let always = app == App::Prusa || flat.contains_key("chamber_temperatures");
    if always && !flat.contains_key("activate_chamber_temp_control") && chamber > 0.0 {
        set(&mut file, "activate_chamber_temp_control", json!(true));
    }
    if let Some((min, _)) = flat.get("chamber_minimal_temperature").and_then(|v| number(&first_str(Some(v))))
        && min > 0.0
        && chamber <= 0.0
    {
        set(&mut file, "chamber_temperature", json!(min.round() as i64));
        set(&mut file, "activate_chamber_temp_control", json!(true));
        set(&mut file, "chamber_temp_wait", json!(true));
    }
    // Orca: wyłączony pressure advance – bez wartości (nasze 0 = nie ustawiaj).
    if first_str(flat.get("enable_pressure_advance")) == "0" {
        file.settings.shift_remove("pressure_advance");
        // Adaptacyjny PA działa w Orca tylko z włączonym pressure advance.
        if file.settings.contains_key("adaptive_pressure_advance") {
            set(&mut file, "adaptive_pressure_advance", json!(false));
        }
    }
    // Orca: bez zwalniania dla chłodzenia warstwy.
    if first_str(flat.get("slow_down_for_layer_cooling")) == "0" {
        set(&mut file, "slow_down_layer_time", json!(0));
    }
    // Orca/Bambu: wymagana twardość dyszy (HRC) – 40 i więcej to filamenty ścierne (z włóknem
    // węglowym/szklanym), dla zwykłych 0–3.
    if let Some((hrc, _)) = number(&first_str(flat.get("required_nozzle_HRC")))
        && !flat.contains_key("filament_abrasive")
    {
        set(&mut file, "filament_abrasive", json!(hrc >= 40.0));
    }
    // Nadpisania ustawień drukarki.
    for (okey, key) in FILAMENT_OVERRIDES {
        if let (Some(raw), Some(def)) = (flat.get(*okey), schema.get(key))
            && def.filament_overridable
            && let Ok(v) = convert(&Ctx { owner: def.owner, ..ctx }, def, raw)
        {
            file.overrides.insert(key.to_string(), v);
        }
    }
    file
}

pub(crate) fn process(
    schema: &Schema,
    app: App,
    name: &str,
    flat: &IndexMap<String, Value>,
    nozzle: f64,
    report: &mut ImportReport,
) -> PresetFile {
    let mut file = preset_file(app, PresetType::Process, name);
    let ctx = Ctx { schema, owner: PresetType::Process, nozzle, preset: name };
    map_common(&ctx, flat, &mut file, report);
    // Etykiety obiektów: Orca `gcode_label_objects` (0/1) i PrusaSlicer (`disabled` / `octoprint`
    // / `firmware`) mają pierwszeństwo przed `exclude_object` (Orca, drukarka).
    if let Some(v) = flat.get("gcode_label_objects") {
        let on = !matches!(first_str(Some(v)).trim().to_ascii_lowercase().as_str(), "" | "0" | "false" | "disabled");
        set(&mut file, "label_objects", json!(on));
    }
    if app == App::Orca {
        // Wartości domyślne Orki zapisane jawnie: brak klucza w presecie Plyline oznacza dawne
        // zachowanie (kierunek pełnego wypełnienia = rzadkiego, prasowanie pod 45°, podpory pod
        // wszystkimi mostami).
        for (key, default) in
            [("solid_infill_direction", json!(45.0)), ("ironing_angle", json!(0.0)), ("max_bridge_length", json!(10.0))]
        {
            file.settings.entry(key.to_string()).or_insert(default);
        }
    }
    if app == App::Prusa {
        // Odpowiedniki PrusaSlicera: jeden kąt i jedna zakładka wypełnienia dla wszystkich
        // powierzchni, prasowanie pod 45° do linii (`Layer::make_ironing`), mosty grube także
        // wewnętrzne (`thick_bridges`, domyślnie włączone), przerwa w szwie 15% dyszy
        // (`seam_gap_distance`; starsze wersje – stała `LOOP_CLIPPING_LENGTH_OVER_NOZZLE_DIAMETER`).
        if let Some(a) = file.settings.get("infill_direction").cloned() {
            set(&mut file, "solid_infill_direction", a);
        }
        if let Some(o) = file.settings.get("infill_wall_overlap").cloned() {
            set(&mut file, "top_bottom_infill_wall_overlap", o);
        }
        set(&mut file, "ironing_angle", json!(45.0));
        let thick = flat.get("thick_bridges").is_none_or(|v| first_str(Some(v)).trim() == "1");
        set(&mut file, "thick_bridges", json!(thick));
        set(&mut file, "thick_internal_bridges", json!(thick));
        if !file.settings.contains_key("seam_gap") {
            set(&mut file, "seam_gap", json!("15%"));
        }
        // Tylko ograniczenie spadku przepływu (`_negative`) – bez odpowiednika.
        let negative = flat
            .get("max_volumetric_extrusion_rate_slope_negative")
            .and_then(|v| number(&first_str(Some(v))))
            .is_some_and(|(x, _)| x > 0.0);
        let positive =
            file.settings.get("max_volumetric_extrusion_rate_slope").and_then(Value::as_f64).is_some_and(|x| x > 0.0);
        if negative && !positive {
            report.warn(
                name,
                i18n::tr!(
                    "max_volumetric_extrusion_rate_slope_negative: only the decrease is limited – extrusion rate smoothing has one slope for both directions, so it stays off"
                ),
            );
        }
        // Wyrównywanie ciśnienia PrusaSlicera dzieli ruchy na odcinki 5 mm (`max_segment_length`).
        if file.settings.contains_key("max_volumetric_extrusion_rate_slope") {
            set(&mut file, "max_volumetric_extrusion_rate_slope_segment_length", json!(5.0));
        }
        // Przejście wazy: przepływ od 0 i płaska pętla do 0 (`SpiralVase`, jak w Orce).
        set(&mut file, "spiral_starting_flow_ratio", json!(0.0));
        set(&mut file, "spiral_finishing_flow_ratio", json!(0.0));
        // Prasowanie włączane osobno od rodzaju (brak klucza = wyłączone).
        if first_str(flat.get("ironing")) != "1" {
            set(&mut file, "ironing_type", json!("none"));
        }
        // Styl podpór PrusaSlicera (`support_material_style`, przetłumaczony na `support_type`):
        // grid / snug – zwykłe tego stylu, organic – drzewa organiczne.
        let style = match first_str(flat.get("support_type")).trim() {
            "grid" => Some("grid"),
            "snug" => Some("snug"),
            "organic" => Some("tree_organic"),
            _ => None,
        };
        if let Some(st) = style {
            set(&mut file, "support_style", json!(st));
        }
        // Podpory bez „automatycznych” = tylko z wymuszeń malowanych w PrusaSlicerze.
        if first_str(flat.get("support_material_auto")) == "0" {
            set(&mut file, "enable_support", json!(false));
        }
    }
    // Limit objazdu: Orca/PrusaSlicer – mm albo procent prostej (u nas osobne ustawienie).
    let detour = flat.get("max_travel_detour_distance").or_else(|| flat.get("avoid_crossing_perimeters_max_detour"));
    if let Some((pct, true)) = detour.and_then(|raw| number(&first_str(Some(raw)))) {
        file.settings.shift_remove("max_travel_detour_distance");
        set(&mut file, "max_travel_detour_percent", json!(pct));
    }
    // Prędkości podane jako procent innej.
    for (key, base) in PERCENT_SPEEDS {
        let raw = flat
            .iter()
            .find(|(k, _)| RENAMES.iter().find(|(o, _)| o == k).map(|(_, n)| *n).unwrap_or(k.as_str()) == *key);
        if let Some((_, raw)) = raw
            && let Some((pct, true)) = number(&first_str(Some(raw)))
        {
            if let Some(b) = file.settings.get(*base).and_then(Value::as_f64) {
                let x = b * pct / 100.0;
                let x = if key.ends_with("height") { (x * 1000.0).round() / 1000.0 } else { (x * 10.0).round() / 10.0 };
                set(&mut file, key, json!(x));
            } else {
                // Podstawa dziedziczona (nie w tym pliku): formuła liczona z wartości po
                // dziedziczeniu – tak jak procent w Orce.
                set(&mut file, key, json!(format!("={base} * {}", pct / 100.0)));
            }
        }
    }
    // PrusaSlicer: małe obwody to pętle krótsze niż okrąg o promieniu 6,5 mm (stała
    // `SMALL_PERIMETER_LENGTH`), a procent jest liczony od prędkości obwodów (`perimeter_speed`).
    if app == App::Prusa && flat.contains_key("small_perimeter_speed") {
        set(&mut file, "small_perimeter_threshold", json!(6.5));
        if let Some((pct, true)) = number(&first_str(flat.get("small_perimeter_speed")))
            && let Some(b) = file.settings.get("inner_wall_speed").and_then(Value::as_f64)
        {
            set(&mut file, "small_perimeter_speed", json!((b * pct / 100.0 * 10.0).round() / 10.0));
        }
    }
    // Pionowe powłoki: Orca (`none` / `ensure_critical_only` / `ensure_moderate` / `ensure_all`),
    // PrusaSlicer 2.6+ (`disabled` / `partial` / `enabled`) i starsze wersje (0 / 1).
    if let Some(v) = flat.get("ensure_vertical_shell_thickness") {
        let off = matches!(first_str(Some(v)).trim(), "none" | "disabled" | "0" | "false" | "");
        set(&mut file, "ensure_vertical_shell_thickness", json!(!off));
    }
    // Orca: 0 = średnica dyszy (u nas 0 = ¾ średnicy).
    if file.settings.get("infill_combination_max_layer_height").and_then(Value::as_f64) == Some(0.0) && nozzle > 0.0 {
        set(&mut file, "infill_combination_max_layer_height", json!(nozzle));
    }
    // PrusaSlicer: wypełnienie co N warstw.
    if app == App::Prusa
        && let Some((n, false)) = flat.get("infill_every_layers").and_then(|v| number(&first_str(Some(v))))
        && n >= 2.0
    {
        set(&mut file, "infill_combination", json!(true));
        if let Some((h, false)) = flat.get("layer_height").and_then(|v| number(&first_str(Some(v)))) {
            set(&mut file, "infill_combination_max_layer_height", json!((n.round() * h * 1000.0).round() / 1000.0));
        }
    }
    // Orca: gdzie wypełniać szczeliny (everywhere / topbottom / nowhere).
    if let Some(target) = flat.get("gap_fill_target") {
        set(&mut file, "gap_fill", json!(first_str(Some(target)) != "nowhere"));
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_objects_values() {
        let label = |pairs: &[(&str, &str)]| {
            let flat: IndexMap<String, Value> = pairs.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
            let mut report = ImportReport::default();
            let f = process(Schema::builtin(), App::Orca, "p", &flat, 0.4, &mut report);
            assert!(report.warnings.is_empty(), "{:?}", report.warnings);
            f.settings.get("label_objects").cloned()
        };
        assert_eq!(label(&[("gcode_label_objects", "firmware")]), Some(json!(true)));
        assert_eq!(label(&[("gcode_label_objects", "octoprint")]), Some(json!(true)));
        assert_eq!(label(&[("gcode_label_objects", "disabled")]), Some(json!(false)));
        // Pierwszeństwo przed `exclude_object`, niezależnie od kolejności kluczy.
        assert_eq!(label(&[("exclude_object", "1"), ("gcode_label_objects", "0")]), Some(json!(false)));
        assert_eq!(label(&[("gcode_label_objects", "0"), ("exclude_object", "1")]), Some(json!(false)));
        assert_eq!(label(&[("exclude_object", "1")]), Some(json!(true)));
    }

    #[test]
    fn gcode_placeholders() {
        assert_eq!(
            convert_gcode("M104 S[nozzle_temperature_initial_layer] ; [layer_z]"),
            "M104 S{nozzle_temperature_initial_layer} ; {layer_z}"
        );
        assert_eq!(convert_gcode("M140 S[bed_temperature[0]]"), "M140 S{bed_temperature[0]}");
        assert_eq!(convert_gcode("{if layer_num==1}G1{endif}"), "{if layer_num==1}G1{endif}");
        // Indeks w wyrażeniu zostaje indeksem; zmienna jako indeks w nawiasach – też.
        assert_eq!(
            convert_gcode(
                "M1002 set_filament_type:{filament_type[initial_no_support_extruder]} [bed_temperature[initial_extruder]]"
            ),
            "M1002 set_filament_type:{filament_type[initial_no_support_extruder]} {bed_temperature[initial_extruder]}"
        );
    }

    #[test]
    fn numbers_and_enums() {
        assert_eq!(number("15%"), Some((15.0, true)));
        assert_eq!(number(" 0.2 "), Some((0.2, false)));
        assert_eq!(number("nil"), None);
        assert_eq!(enum_value("sparse_infill_pattern", "3dhoneycomb"), Some("honeycomb"));
        assert_eq!(enum_value("brim_type", "no_brim"), Some("none"));
        assert_eq!(enum_value("wall_generator", "arachne"), Some("arachne"));
        assert_eq!(enum_value("support_type", "tree(manual)"), Some("tree"));
        assert_eq!(enum_value("z_hop_types", "Spiral Lift"), Some("spiral"));
        assert_eq!(enum_value("retract_lift_enforce", "Top Only"), Some("top_only"));
        assert_eq!(enum_value("fuzzy_skin", "allwalls"), Some("allwalls"));
        assert_eq!(enum_value("seam_slope_type", "external"), Some("external"));
    }

    #[test]
    fn motion_settings() {
        let schema = Schema::builtin();
        let ctx = Ctx { schema, owner: PresetType::Process, nozzle: 0.4, preset: "p" };
        let def = |k: &str| schema.get(k).unwrap();
        let model = json!(["0,0", "\n0.2,0.4444", "\n10,1"]);
        assert_eq!(
            convert(&ctx, def("small_area_infill_flow_compensation_model"), &model).unwrap(),
            json!("0,0; 0.2,0.4444; 10,1")
        );
        assert_eq!(convert(&ctx, def("enable_arc_fitting"), &json!("1")).unwrap(), json!(true));
        assert_eq!(convert(&ctx, def("hole_to_polyhole_threshold"), &json!("5%")).unwrap(), json!("5%"));
        let pctx = Ctx { owner: PresetType::Printer, ..ctx };
        assert_eq!(convert(&pctx, def("z_hop_types"), &json!(["Slope Lift"])).unwrap(), json!("slope"));
        // Orca `fan_speedup_time` (drukarka, sekundy) – ten sam klucz.
        assert_eq!(convert(&pctx, def("fan_speedup_time"), &json!("0.3")).unwrap(), json!(0.3));
        assert_eq!(
            convert(&pctx, def("retract_lift_enforce"), &json!(["Top and Bottom"])).unwrap(),
            json!("top_and_bottom")
        );
    }

    fn flat(v: Value) -> IndexMap<String, Value> {
        v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    #[test]
    fn speeds_jerk_flow_and_adaptive_pressure_advance() {
        let schema = Schema::builtin();
        let mut report = ImportReport::default();
        let p = process(
            schema,
            App::Orca,
            "p",
            &flat(json!({
                "outer_wall_speed": "200", "small_perimeter_speed": "50%", "small_perimeter_threshold": "4",
                "travel_speed": "300", "initial_layer_travel_speed": "40%",
                "travel_acceleration": "10000", "initial_layer_travel_acceleration": "50%",
                "initial_layer_infill_speed": "105", "skirt_speed": "50", "travel_speed_z": "12",
                "default_jerk": "9", "outer_wall_jerk": "7", "accel_to_decel_enable": "1", "accel_to_decel_factor": "50%",
                "internal_solid_infill_line_width": "0.42", "print_flow_ratio": "0.98",
                "set_other_flow_ratios": "1", "gap_fill_flow_ratio": "0.9", "role_based_wipe_speed": "1"
            })),
            0.4,
            &mut report,
        );
        for (k, v) in [
            ("small_perimeter_speed", json!(100.0)),
            ("small_perimeter_threshold", json!(4.0)),
            ("initial_layer_travel_speed", json!(120.0)),
            ("initial_layer_travel_acceleration", json!(5000.0)),
            ("initial_layer_infill_speed", json!(105.0)),
            ("skirt_speed", json!(50.0)),
            ("travel_speed_z", json!(12.0)),
            ("default_jerk", json!(9.0)),
            ("outer_wall_jerk", json!(7.0)),
            ("accel_to_decel_enable", json!(true)),
            ("internal_solid_infill_line_width", json!(0.42)),
            ("print_flow_ratio", json!(0.98)),
            ("set_other_flow_ratios", json!(true)),
            ("gap_fill_flow_ratio", json!(0.9)),
            ("role_based_wipe_speed", json!(true)),
        ] {
            assert_eq!(
                p.settings.get(k).and_then(Value::as_f64).map(|x| json!(x)).unwrap_or_else(|| p.settings[k].clone()),
                v,
                "{k}"
            );
        }
        let f = filament(
            schema,
            App::Orca,
            "PLA",
            &flat(json!({
                "enable_pressure_advance": ["1"], "pressure_advance": ["0.04"],
                "adaptive_pressure_advance": ["1"], "adaptive_pressure_advance_overhangs": ["0"],
                "adaptive_pressure_advance_bridges": ["0.01"],
                "adaptive_pressure_advance_model": ["0.04,3.96,3000\n0.033,3.96,10000\n0.029,7.91,3000\n"]
            })),
            &mut report,
        );
        assert_eq!(f.settings["adaptive_pressure_advance"], json!(true));
        assert_eq!(
            f.settings["adaptive_pressure_advance_model"],
            json!("0.04,3.96,3000; 0.033,3.96,10000; 0.029,7.91,3000")
        );
        assert_eq!(f.settings["adaptive_pressure_advance_bridges"], json!(0.01));
        let off = filament(
            schema,
            App::Orca,
            "PLA",
            &flat(json!({"enable_pressure_advance": ["0"], "adaptive_pressure_advance": ["1"]})),
            &mut report,
        );
        assert_eq!(off.settings["adaptive_pressure_advance"], json!(false));
        // PrusaSlicer: małe obwody – procent prędkości obwodów i stały promień 6,5 mm.
        let prusa = process(
            schema,
            App::Prusa,
            "p",
            &flat(json!({"inner_wall_speed": "60", "outer_wall_speed": "40", "small_perimeter_speed": "25%"})),
            0.4,
            &mut report,
        );
        assert_eq!(prusa.settings["small_perimeter_speed"], json!(15.0));
        assert_eq!(prusa.settings["small_perimeter_threshold"], json!(6.5));
    }

    #[test]
    fn accessory_fans_and_chamber() {
        let schema = Schema::builtin();
        let mut report = ImportReport::default();
        // Orca: drukarka (Creality K1 Max) i filament z tymi samymi kluczami.
        let p = printer(
            schema,
            App::Orca,
            "K1 Max",
            "Creality",
            &flat(json!({
                "auxiliary_fan": "1", "support_chamber_temp_control": "0", "support_air_filtration": "1",
                "machine_start_gcode": "M141 S[chamber_temperature]\nM191 S[overall_chamber_temperature]",
                "printable_area": ["0x0", "300x0", "300x300", "0x300"]
            })),
            &mut report,
        );
        assert_eq!(p.settings["auxiliary_fan"], json!(true));
        assert_eq!(p.settings["support_chamber_temp_control"], json!(false));
        assert_eq!(p.settings["support_air_filtration"], json!(true));
        assert_eq!(
            p.settings["start_gcode"],
            json!("M141 S{chamber_temperature}\nM191 S{overall_chamber_temperature}")
        );
        let f = filament(
            schema,
            App::Orca,
            "ABS",
            &flat(json!({
                "additional_cooling_fan_speed": ["70"], "activate_chamber_temp_control": ["1"],
                "chamber_temperature": ["45"], "activate_air_filtration": ["1"],
                "during_print_exhaust_fan_speed": ["60"], "complete_print_exhaust_fan_speed": ["80"],
                "activate_air_filtration_during_print": ["0"], "activate_air_filtration_on_completion": ["1"]
            })),
            &mut report,
        );
        for (k, v) in [
            ("additional_cooling_fan_speed", json!(70)),
            ("activate_chamber_temp_control", json!(true)),
            ("chamber_temperature", json!(45)),
            ("activate_air_filtration", json!(true)),
            ("during_print_exhaust_fan_speed", json!(60)),
            ("complete_print_exhaust_fan_speed", json!(80)),
            ("activate_air_filtration_during_print", json!(false)),
            ("activate_air_filtration_on_completion", json!(true)),
        ] {
            assert_eq!(f.settings[k], v, "{k}");
        }
        assert!(!f.settings.contains_key("chamber_temp_wait"));
        // Grupa nadpisań Orca: prasowanie w filamencie („nil” = proces), adaptacyjna prędkość
        // objętościowa, filtr chłodzenia (pomijany).
        let mut r = ImportReport::default();
        let f = filament(
            schema,
            App::Orca,
            "PLA",
            &flat(json!({
                "filament_ironing_flow": ["nil"], "filament_ironing_speed": ["30"],
                "filament_ironing_spacing": ["0.12"], "filament_ironing_inset": ["nil"],
                "filament_adaptive_volumetric_speed": ["1"],
                "volumetric_speed_coefficients": ["0.1 0 0 2 3 4"],
                "support_cooling_filter": ["1"], "fan_direction": "left"
            })),
            &mut r,
        );
        assert!(r.warnings.is_empty() && r.unmapped.is_empty(), "{r:?}");
        assert!(!f.settings.contains_key("filament_ironing_flow"));
        assert_eq!(f.settings["filament_ironing_speed"], json!(30.0));
        assert_eq!(f.settings["filament_ironing_spacing"], json!(0.12));
        assert_eq!(f.settings["filament_adaptive_volumetric_speed"], json!(true));
        assert_eq!(f.settings["volumetric_speed_coefficients"], json!("0.1 0 0 2 3 4"));
        // Orca bez włącznika: temperatura nie włącza sterowania.
        let f = filament(schema, App::Orca, "ABS", &flat(json!({"chamber_temperature": ["45"]})), &mut report);
        assert!(!f.settings.contains_key("activate_chamber_temp_control"));
        // Bambu Studio: `chamber_temperatures` (zawsze aktywne, gdy > 0).
        let f = filament(schema, App::Orca, "ABS", &flat(json!({"chamber_temperatures": ["50"]})), &mut report);
        assert_eq!(
            (f.settings["chamber_temperature"].clone(), f.settings["activate_chamber_temp_control"].clone()),
            (json!(50), json!(true))
        );
        // PrusaSlicer 2.8+: temperatura i minimalna temperatura (czekanie).
        let f = filament(
            schema,
            App::Prusa,
            "ASA",
            &flat(json!({"chamber_temperature": "0", "chamber_minimal_temperature": "35"})),
            &mut report,
        );
        assert_eq!(f.settings["chamber_temperature"], json!(35));
        assert_eq!(f.settings["activate_chamber_temp_control"], json!(true));
        assert_eq!(f.settings["chamber_temp_wait"], json!(true));
        // Obie: cel = `chamber_temperature`, bez czekania (nie na wyższą temperaturę niż PrusaSlicer).
        let f = filament(
            schema,
            App::Prusa,
            "ASA",
            &flat(json!({"chamber_temperature": "45", "chamber_minimal_temperature": "35"})),
            &mut report,
        );
        assert_eq!(f.settings["chamber_temperature"], json!(45));
        assert_eq!(f.settings["activate_chamber_temp_control"], json!(true));
        assert!(!f.settings.contains_key("chamber_temp_wait"));
        let f = filament(schema, App::Prusa, "PLA", &flat(json!({"chamber_temperature": "0"})), &mut report);
        assert!(!f.settings.contains_key("activate_chamber_temp_control"));
        // Sterowanie komorą tylko w drukarkach z komorą (CORE One), nie w każdej z PrusaSlicera.
        let core =
            printer(schema, App::Prusa, "CORE One", "Prusa", &flat(json!({"printer_model": "COREONE"})), &mut report);
        assert_eq!(core.settings["support_chamber_temp_control"], json!(true));
        let mk4s = printer(schema, App::Prusa, "MK4S", "Prusa", &flat(json!({"printer_model": "MK4S"})), &mut report);
        assert!(!mk4s.settings.contains_key("support_chamber_temp_control"));
        assert!(report.unmapped.is_empty(), "{:?}", report.unmapped);
    }

    #[test]
    fn post_process_scripts() {
        let schema = Schema::builtin();
        let ctx = Ctx { schema, owner: PresetType::Process, nozzle: 0.4, preset: "p" };
        let def = schema.get("post_process").unwrap();
        // Orca: lista tekstów; zmienne w nawiasach zostają (to nie G-code).
        assert_eq!(
            convert(&ctx, def, &json!(["/usr/bin/python3 /opt/a.py [x]", "", "\"C:\\b c\\run.exe\" -v"])).unwrap(),
            json!("/usr/bin/python3 /opt/a.py [x]\n\"C:\\b c\\run.exe\" -v")
        );
        // PrusaSlicer: tekst z wierszami.
        assert_eq!(convert(&ctx, def, &json!("a.exe\nb.exe\n")).unwrap(), json!("a.exe\nb.exe"));
    }

    #[test]
    fn strength_settings() {
        let schema = Schema::builtin();
        let flat = |pairs: &[(&str, &str)]| -> IndexMap<String, Value> {
            pairs.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
        };
        let mut report = ImportReport::default();
        let orca = process(
            schema,
            App::Orca,
            "o",
            &flat(&[
                ("ensure_vertical_shell_thickness", "ensure_moderate"),
                ("minimum_sparse_infill_area", "10"),
                ("infill_combination", "1"),
                ("infill_combination_max_layer_height", "100%"),
            ]),
            0.6,
            &mut report,
        );
        assert_eq!(orca.settings["ensure_vertical_shell_thickness"], json!(true));
        assert_eq!(orca.settings["solid_infill_threshold_area"].as_f64(), Some(10.0));
        assert_eq!(orca.settings["infill_combination"], json!(true));
        assert!((orca.settings["infill_combination_max_layer_height"].as_f64().unwrap() - 0.6).abs() < 1e-9);
        let none =
            process(schema, App::Orca, "n", &flat(&[("ensure_vertical_shell_thickness", "none")]), 0.4, &mut report);
        assert_eq!(none.settings["ensure_vertical_shell_thickness"], json!(false));
        // PrusaSlicer (klucze już w nazewnictwie Orca): wypełnienie co 3 warstwy po 0,1 mm.
        let prusa = process(
            schema,
            App::Prusa,
            "p",
            &flat(&[
                ("ensure_vertical_shell_thickness", "enabled"),
                ("infill_every_layers", "3"),
                ("layer_height", "0.1"),
            ]),
            0.4,
            &mut report,
        );
        assert_eq!(prusa.settings["ensure_vertical_shell_thickness"], json!(true));
        assert_eq!(prusa.settings["infill_combination"], json!(true));
        assert_eq!(prusa.settings["infill_combination_max_layer_height"].as_f64(), Some(0.3));
        assert!(report.warnings.is_empty() && report.unmapped.is_empty(), "{report:?}");
    }

    #[test]
    fn purge_settings_import() {
        let schema = Schema::builtin();
        let mut report = ImportReport::default();
        let flat: IndexMap<String, Value> = [
            ("flush_volumes_matrix", json!(["0", "280", "160.5", "0"])),
            ("flush_multiplier", json!(["1.2"])),
            ("flush_into_infill", json!("1")),
            ("flush_into_support", json!("0")),
            ("flush_into_objects", json!("1")),
            ("prime_volume", json!("30")),
            ("enable_prime_tower", json!("1")),
            ("support_filament", json!("2")),
            ("support_interface_filament", json!("3")),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let p = process(schema, App::Orca, "o", &flat, 0.4, &mut report);
        assert_eq!(p.settings["flush_volumes_matrix"], json!("0, 280, 160.5, 0"));
        assert_eq!(p.settings["flush_multiplier"].as_f64(), Some(1.2));
        assert_eq!(p.settings["flush_into_infill"], json!(true));
        assert_eq!(p.settings["flush_into_support"], json!(false));
        assert_eq!(p.settings["flush_into_objects"], json!(true));
        assert_eq!(p.settings["prime_volume"].as_f64(), Some(30.0));
        assert_eq!(p.settings["support_interface_filament"], json!(3));
        let fil: IndexMap<String, Value> =
            [("filament_soluble", json!(["1"])), ("filament_minimal_purge_on_wipe_tower", json!(["20"]))]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect();
        let f = filament(schema, App::Orca, "pva", &fil, &mut report);
        assert_eq!(f.settings["filament_soluble"], json!(true));
        assert_eq!(f.settings["filament_minimal_purge_on_wipe_tower"].as_f64(), Some(20.0));
        assert!(report.warnings.is_empty() && report.unmapped.is_empty(), "{report:?}");
    }

    #[test]
    fn infill_anchor_import() {
        let flat = |pairs: &[(&str, &str)]| -> IndexMap<String, Value> {
            pairs.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
        };
        let schema = Schema::builtin();
        let mut report = ImportReport::default();
        // Orca: te same klucze, procent szerokości linii albo mm.
        let orca = process(
            schema,
            App::Orca,
            "o",
            &flat(&[("infill_anchor", "400%"), ("infill_anchor_max", "20")]),
            0.4,
            &mut report,
        );
        assert_eq!(orca.settings["infill_anchor"], json!("400%"));
        assert_eq!(orca.settings["infill_anchor_max"], json!("20"));
        // PrusaSlicer: domyślne 600% / 50 mm, „1000” = bez limitu.
        let prusa = process(
            schema,
            App::Prusa,
            "p",
            &flat(&[("infill_anchor", "2.5"), ("infill_anchor_max", "1000")]),
            0.4,
            &mut report,
        );
        assert_eq!(prusa.settings["infill_anchor"], json!("2.5"));
        assert_eq!(prusa.settings["infill_anchor_max"], json!("1000"));
        assert!(report.warnings.is_empty() && report.unmapped.is_empty(), "{report:?}");
        // Niepoprawna wartość – ostrzeżenie, zostaje nasza domyślna.
        let bad = process(schema, App::Orca, "b", &flat(&[("infill_anchor", "abc")]), 0.4, &mut report);
        assert!(!bad.settings.contains_key("infill_anchor"));
        assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    }

    #[test]
    fn seam_wall_and_infill_details_import() {
        let flat = |pairs: &[(&str, &str)]| -> IndexMap<String, Value> {
            pairs.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
        };
        let schema = Schema::builtin();
        let mut report = ImportReport::default();
        let orca = process(
            schema,
            App::Orca,
            "o",
            &flat(&[
                ("seam_gap", "15%"),
                ("scarf_joint_speed", "35"),
                ("scarf_overhang_threshold", "40%"),
                ("staggered_inner_seams", "1"),
                ("wall_direction", "auto"),
                ("internal_solid_infill_pattern", "monotonicline"),
                ("top_bottom_infill_wall_overlap", "5%"),
                ("top_surface_density", "90%"),
                ("dont_filter_internal_bridges", "limited"),
                ("solid_infill_rotate_template", "0,90"),
                ("ironing_pattern", "concentric"),
                ("slicing_mode", "close_holes"),
                ("elefant_foot_compensation_layers", "3"),
                ("spiral_starting_flow_ratio", "0.5"),
                ("gcode_comments", "0"),
            ]),
            0.4,
            &mut report,
        );
        let s = &orca.settings;
        assert_eq!(s["seam_gap"], json!("15%"));
        assert_eq!(s["scarf_joint_speed"], json!("35"));
        assert_eq!(s["scarf_overhang_threshold"], json!(40.0));
        assert_eq!(s["staggered_inner_seams"], json!(true));
        assert_eq!(s["wall_direction"], json!("ccw"));
        assert_eq!(s["internal_solid_infill_pattern"], json!("monotonic_lines"));
        assert_eq!(s["top_bottom_infill_wall_overlap"], json!(5.0));
        assert_eq!(s["top_surface_density"], json!(90.0));
        assert_eq!(s["dont_filter_internal_bridges"], json!("limited"));
        assert_eq!(s["solid_infill_rotate_template"], json!("0,90"));
        assert_eq!(s["ironing_pattern"], json!("concentric"));
        assert_eq!(s["slicing_mode"], json!("close_holes"));
        assert_eq!(s["elefant_foot_compensation_layers"], json!(3));
        assert_eq!(s["spiral_starting_flow_ratio"], json!(0.5));
        // Wartości domyślne Orki zapisane jawnie.
        assert_eq!(s["solid_infill_direction"], json!(45.0));
        assert_eq!(s["ironing_angle"], json!(0.0));
        assert_eq!(s["max_bridge_length"], json!(10.0));
        // Wygładzanie ekstruzji, mosty, waza, fuzzy skin (nazwy Orca).
        let mut r = ImportReport::default();
        let o = process(
            schema,
            App::Orca,
            "o2",
            &flat(&[
                ("max_volumetric_extrusion_rate_slope", "300"),
                ("max_volumetric_extrusion_rate_slope_segment_length", "2"),
                ("extrusion_rate_smoothing_external_perimeter_only", "1"),
                ("max_bridge_length", "25"),
                ("enable_extra_bridge_layer", "apply_to_all"),
                ("counterbore_hole_bridging", "sacrificiallayer"),
                ("overhang_reverse_internal_only", "1"),
                ("spiral_mode_smooth", "1"),
                ("spiral_mode_max_xy_smoothing", "150%"),
                ("fuzzy_skin_noise_type", "ridgedmulti"),
                ("fuzzy_skin_scale", "2"),
                ("fuzzy_skin_octaves", "6"),
                ("fuzzy_skin_persistence", "0.3"),
                ("fuzzy_skin_mode", "combined"),
            ]),
            0.4,
            &mut r,
        );
        assert!(r.warnings.is_empty() && r.unmapped.is_empty(), "{r:?}");
        let s = &o.settings;
        assert_eq!(s["max_volumetric_extrusion_rate_slope"], json!(300.0));
        assert_eq!(s["max_volumetric_extrusion_rate_slope_segment_length"], json!(2.0));
        assert_eq!(s["extrusion_rate_smoothing_external_perimeter_only"], json!(true));
        assert_eq!(s["max_bridge_length"], json!(25.0));
        assert_eq!(s["enable_extra_bridge_layer"], json!("apply_to_all"));
        assert_eq!(s["counterbore_hole_bridging"], json!("sacrificiallayer"));
        assert_eq!(s["overhang_reverse_internal_only"], json!(true));
        assert_eq!(s["spiral_mode_smooth"], json!(true));
        assert_eq!(s["spiral_mode_max_xy_smoothing"], json!("150%"));
        assert_eq!(s["fuzzy_skin_noise_type"], json!("ridgedmulti"));
        assert_eq!(s["fuzzy_skin_octaves"], json!(6));
        assert_eq!(s["fuzzy_skin_mode"], json!("combined"));
        // PrusaSlicer: zachowanie PrusaSlicera, nie domyślne Orki.
        let prusa = process(
            schema,
            App::Prusa,
            "p",
            &flat(&[("infill_direction", "30"), ("infill_wall_overlap", "10%"), ("thick_bridges", "0")]),
            0.4,
            &mut report,
        );
        let p = &prusa.settings;
        assert_eq!(p["solid_infill_direction"], json!(30.0));
        assert_eq!(p["top_bottom_infill_wall_overlap"], p["infill_wall_overlap"]);
        assert_eq!((&p["thick_bridges"], &p["thick_internal_bridges"]), (&json!(false), &json!(false)));
        assert_eq!(p["seam_gap"], json!("15%"));
        assert_eq!(p["ironing_angle"], json!(45.0));
        let mut r = ImportReport::default();
        process(
            schema,
            App::Prusa,
            "p3",
            &flat(&[("max_volumetric_extrusion_rate_slope_negative", "30")]),
            0.4,
            &mut r,
        );
        assert_eq!(r.warnings.len(), 1, "{r:?}");
        let mut r = ImportReport::default();
        let both = process(
            schema,
            App::Prusa,
            "p4",
            &flat(&[
                ("max_volumetric_extrusion_rate_slope", "20"),
                ("max_volumetric_extrusion_rate_slope_negative", "30"),
            ]),
            0.4,
            &mut r,
        );
        assert!(r.warnings.is_empty() && r.unmapped.is_empty(), "{r:?}");
        assert_eq!(both.settings["max_volumetric_extrusion_rate_slope_segment_length"], json!(5.0));
        let newer = process(schema, App::Prusa, "p2", &flat(&[("seam_gap", "0")]), 0.4, &mut report);
        assert_eq!(newer.settings["seam_gap"], json!("0"));
        assert_eq!(newer.settings["thick_internal_bridges"], json!(true));
        assert!(report.warnings.is_empty() && report.unmapped.is_empty(), "{report:?}");
        let printer =
            printer(schema, App::Orca, "p", "v", &flat(&[("z_offset", "-0.05"), ("disable_m73", "1")]), &mut report);
        assert_eq!(printer.settings["z_offset"], json!(-0.05));
        assert_eq!(printer.settings["disable_m73"], json!(true));
    }

    #[test]
    fn wall_features_import() {
        let flat: IndexMap<String, Value> = [
            ("layer_height", "0.2"),
            ("outer_wall_speed", "200"),
            ("inner_wall_line_width", "0.45"),
            ("seam_slope_type", "external"),
            ("seam_slope_start_height", "50%"),
            ("seam_slope_min_length", "15"),
            ("overhang_2_4_speed", "50%"),
            ("overhang_4_4_speed", "10"),
            ("enable_overhang_speed", "1"),
            ("only_one_wall_top", "1"),
            ("min_width_top_surface", "300%"),
            ("fuzzy_skin", "allwalls"),
            ("fuzzy_skin_point_distance", "0.6"),
            ("make_overhang_printable", "1"),
            ("overhang_reverse_threshold", "40%"),
            ("slowdown_for_curled_perimeters", "0"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect();
        let mut report = ImportReport::default();
        let f = process(Schema::builtin(), App::Orca, "p", &flat, 0.4, &mut report);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert!(report.unmapped.is_empty(), "{:?}", report.unmapped);
        let get = |k: &str| f.settings.get(k).cloned().unwrap_or(Value::Null);
        assert_eq!(get("seam_slope_type"), json!("external"));
        assert_eq!(get("seam_slope_start_height"), json!(0.1));
        assert_eq!(get("seam_slope_min_length"), json!(15.0));
        assert_eq!(get("overhang_2_4_speed"), json!(100.0));
        assert_eq!(get("overhang_4_4_speed"), json!(10.0));
        assert_eq!(get("only_one_wall_top"), json!(true));
        assert_eq!(get("min_width_top_surface"), json!(1.4));
        assert_eq!(get("fuzzy_skin"), json!("allwalls"));
        assert_eq!(get("make_overhang_printable"), json!(true));
        assert_eq!(get("overhang_reverse_threshold"), json!(40.0));
        assert_eq!(get("slowdown_for_curled_perimeters"), json!(false));
    }
    #[test]
    fn support_adhesion_raft_import() {
        let flat: IndexMap<String, Value> = [
            ("support_style", "snug"),
            ("support_base_pattern", "lightning"),
            ("support_interface_pattern", "rectilinear_interlaced"),
            ("support_interface_bottom_layers", "-1"),
            ("support_threshold_overlap", "50%"),
            ("tree_support_top_rate", "30%"),
            ("support_ironing_pattern", "zig-zag"),
            ("support_ironing_flow", "10%"),
            ("independent_support_layer_height", "1"),
            ("bridge_no_support", "1"),
            ("brim_type", "brim_ears"),
            ("brim_object_gap", "0.1"),
            ("skirt_height", "3"),
            ("skirt_type", "perobject"),
            ("draft_shield", "enabled"),
            ("raft_layers", "3"),
            ("raft_contact_distance", "0.15"),
            ("raft_first_layer_density", "80%"),
            ("raft_first_layer_expansion", "3.5"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect();
        let mut report = ImportReport::default();
        let f = process(Schema::builtin(), App::Orca, "p", &flat, 0.4, &mut report);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert!(report.unmapped.is_empty(), "{:?}", report.unmapped);
        let get = |k: &str| f.settings.get(k).cloned().unwrap_or(Value::Null);
        assert_eq!(get("support_style"), json!("snug"));
        assert_eq!(get("support_base_pattern"), json!("lightning"));
        assert_eq!(get("support_interface_pattern"), json!("rectilinear_interlaced"));
        assert_eq!(get("support_interface_bottom_layers"), json!(-1));
        assert_eq!(get("support_threshold_overlap"), json!(50.0));
        assert_eq!(get("support_ironing_pattern"), json!("rectilinear"));
        assert_eq!(get("bridge_no_support"), json!(true));
        assert_eq!(get("brim_type"), json!("ears"));
        assert_eq!(get("brim_object_gap"), json!(0.1));
        assert_eq!(get("skirt_height"), json!(3));
        assert_eq!(get("skirt_type"), json!("perobject"));
        assert_eq!(get("draft_shield"), json!("enabled"));
        assert_eq!(get("raft_layers"), json!(3));
        assert_eq!(get("raft_contact_distance"), json!(0.15));
        assert_eq!(get("raft_first_layer_density"), json!(80.0));
        assert_eq!(get("raft_first_layer_expansion"), json!(3.5));
        assert!(!f.settings.contains_key("independent_support_layer_height"));
    }

    #[test]
    fn prusa_support_style() {
        for (style, kind, ours) in
            [("organic", "tree", "tree_organic"), ("snug", "normal", "snug"), ("grid", "normal", "grid")]
        {
            // Klucze już przetłumaczone przez `prusa::translate` (`support_material_style` → `support_type`).
            let flat: IndexMap<String, Value> = [("support_type", style), ("draft_shield", "limited")]
                .into_iter()
                .map(|(k, v)| (k.to_string(), json!(v)))
                .collect();
            let mut report = ImportReport::default();
            let f = process(Schema::builtin(), App::Prusa, "p", &flat, 0.4, &mut report);
            assert_eq!(f.settings.get("support_type"), Some(&json!(kind)));
            assert_eq!(f.settings.get("support_style"), Some(&json!(ours)));
            assert_eq!(f.settings.get("draft_shield"), Some(&json!("disabled")));
        }
    }

    #[test]
    fn motion_settings_import() {
        let flat = |pairs: &[(&str, &str)]| -> IndexMap<String, Value> {
            pairs.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
        };
        let mut report = ImportReport::default();
        let f = process(
            Schema::builtin(),
            App::Orca,
            "p",
            &flat(&[
                ("default_acceleration", "10000"),
                ("outer_wall_acceleration", "5000"),
                ("inner_wall_acceleration", "5000"),
                ("top_surface_acceleration", "2000"),
                ("bridge_acceleration", "50%"),
                ("sparse_infill_acceleration", "100%"),
                ("internal_solid_infill_acceleration", "80%"),
                ("max_travel_detour_distance", "50%"),
                ("wipe_speed", "80%"),
            ]),
            0.4,
            &mut report,
        );
        assert!(report.warnings.is_empty() && report.unmapped.is_empty(), "{report:?}");
        let get = |k: &str| f.settings.get(k).and_then(Value::as_f64);
        assert_eq!(get("inner_wall_acceleration"), Some(5000.0));
        assert_eq!(get("top_surface_acceleration"), Some(2000.0));
        assert_eq!(get("bridge_acceleration"), Some(2500.0));
        assert_eq!(get("sparse_infill_acceleration"), Some(10000.0));
        assert_eq!(get("internal_solid_infill_acceleration"), Some(8000.0));
        assert_eq!(get("max_travel_detour_percent"), Some(50.0));
        assert_eq!(get("max_travel_detour_distance"), None);
        assert_eq!(get("wipe_speed"), Some(80.0));
        let mm = process(
            Schema::builtin(),
            App::Orca,
            "q",
            &flat(&[("max_travel_detour_distance", "12")]),
            0.4,
            &mut report,
        );
        assert_eq!(mm.settings.get("max_travel_detour_distance").and_then(Value::as_f64), Some(12.0));
        assert!(!mm.settings.contains_key("max_travel_detour_percent"));
    }

    #[test]
    fn plates_cooling_retraction_and_nozzle() {
        let schema = Schema::builtin();
        let mut report = ImportReport::default();
        // Bambu: wybór płyty zawsze, rodzaj płyty z `default_bed_type` (numer `BedType`).
        let p = printer(
            schema,
            App::Orca,
            "X1C",
            "BBL",
            &flat(json!({
                "default_bed_type": "4", "bed_temperature_formula": "by_highest_temp",
                "nozzle_type": ["hardened_steel"], "nozzle_hrc": "0", "fan_kickstart": "0.5",
                "fan_speedup_overhangs": "0", "retract_restart_extra": ["0.2"],
                "retract_length_toolchange": ["2"], "use_firmware_retraction": "1",
                "printable_area": ["0x0", "256x0", "256x256", "0x256"]
            })),
            &mut report,
        );
        assert_eq!(p.settings["support_multi_bed_types"], json!(true));
        assert_eq!(p.settings["curr_bed_type"], json!("textured_plate"));
        assert_eq!(p.settings["bed_temperature_formula"], json!("by_highest_temp"));
        assert_eq!(p.settings["nozzle_type"], json!("hardened_steel"));
        assert_eq!(p.settings["fan_kickstart"].as_f64(), Some(0.5));
        assert_eq!(p.settings["fan_speedup_overhangs"], json!(false));
        assert_eq!(p.settings["retract_restart_extra"].as_f64(), Some(0.2));
        assert_eq!(p.settings["retract_length_toolchange"].as_f64(), Some(2.0));
        assert_eq!(p.settings["use_firmware_retraction"], json!(true));
        // Inny producent: nazwa płyty, bez wyboru płyty, gdy go nie ma w presecie.
        let p = printer(
            schema,
            App::Orca,
            "Other",
            "Acme",
            &flat(
                json!({"default_bed_type": "Engineering Plate", "printable_area": ["0x0", "200x0", "200x200", "0x200"]}),
            ),
            &mut report,
        );
        assert_eq!(p.settings["curr_bed_type"], json!("engineering_plate"));
        assert!(!p.settings.contains_key("support_multi_bed_types"));
        assert_eq!(plate_from_orca("6"), Some("supertack_plate"));
        assert_eq!(plate_from_orca("0"), None);
        assert_eq!(plate_from_orca("Default Plate"), None);
        // Filament: temperatury płyt, chłodzenie, zakresy, nadpisania retrakcji („NaN” = brak).
        let f = filament(
            schema,
            App::Orca,
            "PETG",
            &flat(json!({
                "hot_plate_temp": ["70"], "cool_plate_temp": ["0"], "eng_plate_temp": ["70"],
                "textured_plate_temp": ["75"], "textured_plate_temp_initial_layer": ["75"],
                "supertack_plate_temp_initial_layer": ["70"],
                "fan_cooling_layer_time": ["30"], "full_fan_speed_layer": ["3"],
                "reduce_fan_stop_start_freq": ["0"], "overhang_fan_threshold": ["25%"],
                "internal_bridge_fan_speed": ["60"], "support_material_interface_fan_speed": ["-1"],
                "dont_slow_down_outer_wall": ["1"], "enable_overhang_bridge_fan": ["1"],
                "nozzle_temperature_range_low": ["220"], "nozzle_temperature_range_high": ["260"],
                "temperature_vitrification": ["70"], "idle_temperature": ["150"], "required_nozzle_HRC": ["40"],
                "filament_retract_restart_extra": ["NaN"], "filament_retract_length_toolchange": ["5"]
            })),
            &mut report,
        );
        for (k, v) in [
            ("bed_temperature", 70.0),
            ("cool_plate_temp", 0.0),
            ("eng_plate_temp", 70.0),
            ("textured_plate_temp", 75.0),
            ("textured_plate_temp_initial_layer", 75.0),
            ("supertack_plate_temp_initial_layer", 70.0),
            ("fan_cooling_layer_time", 30.0),
            ("full_fan_speed_layer", 3.0),
            ("internal_bridge_fan_speed", 60.0),
            ("support_material_interface_fan_speed", -1.0),
            ("nozzle_temperature_range_low", 220.0),
            ("nozzle_temperature_range_high", 260.0),
            ("temperature_vitrification", 70.0),
            ("idle_temperature", 150.0),
            ("required_nozzle_HRC", 40.0),
        ] {
            assert_eq!(f.settings[k].as_f64(), Some(v), "{k}");
        }
        assert_eq!(f.settings["reduce_fan_stop_start_freq"], json!(false));
        assert_eq!(f.settings["overhang_fan_threshold"], json!("25%"));
        assert_eq!(f.settings["dont_slow_down_outer_wall"], json!(true));
        assert_eq!(f.settings["filament_abrasive"], json!(true));
        assert!(!f.overrides.contains_key("retract_restart_extra"));
        assert_eq!(f.overrides["retract_length_toolchange"].as_f64(), Some(5.0));
        assert!(!report.unmapped.contains_key("cool_plate_temp"), "{:?}", report.unmapped);
        // Bez `fan_cooling_layer_time` – domyślne 60 s Orca/PrusaSlicera (u nas brak = stary próg).
        let f = filament(schema, App::Orca, "PLA", &flat(json!({"fan_cooling_layer_time": ["100"]})), &mut report);
        assert_eq!(f.settings["fan_cooling_layer_time"].as_f64(), Some(100.0));
        let f = filament(schema, App::Orca, "PLA", &flat(json!({"nozzle_temperature": ["210"]})), &mut report);
        assert_eq!(f.settings["fan_cooling_layer_time"].as_f64(), Some(60.0));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn machine_features_import() {
        let schema = Schema::builtin();
        let mut report = ImportReport::default();
        // Bambu H2D: wykrywanie oblepienia, zdjęcie w najdalszym punkcie, skan, zanik zasilania,
        // koszt godziny, położenie i obrót obiektów, masa (A2L), drukarka taśmowa; połączenie i pliki
        // stołu – pomijane bez raportu.
        let p = printer(
            schema,
            App::Orca,
            "H2D",
            "BBL",
            &flat(json!({
                "printable_area": ["-175x-160", "175x-160", "175x160", "-175x160"],
                "wrapping_exclude_area": ["0x0", "20x0", "20x10", "0x10"],
                "head_wrap_detect_zone": ["10x10", "30x10", "30x30"],
                "wrapping_detection_gcode": "; wrap {layer_num}", "wrapping_detection_layers": "20",
                "farthest_point_timelapse": "1", "scan_first_layer": "1", "enable_power_loss_recovery": "1",
                "time_cost": "2.5", "best_object_pos": "0.7x0.5", "preferred_orientation": "90",
                "machine_bed_mass_Y": "1500", "machine_max_force_Y": "20", "machine_max_printed_mass": "3000",
                "belt_printer": "0", "pellet_modded_printer": "1", "hotend_heating_rate": ["3.5", "3.5"],
                "host_type": "octoprint", "print_host": "192.168.0.60", "printhost_apikey": "",
                "bbl_use_printhost": "0", "printer_agent": "bbl", "bed_custom_texture": "x.svg",
                "bed_custom_model": "x.stl", "extruder_variant_list": ["Direct Drive Standard"],
                "nozzle_flush_dataset": ["0"], "enable_pre_heating": "1", "machine_hotend_change_time": "0",
                "filament_dev_ams_drying_temperature": ["55"]
            })),
            &mut report,
        );
        // Obszary przeliczane ze stołem jak `bed_exclude_area` (stół ze środkiem w (0, 0) – bez zmian).
        assert_eq!(p.settings["wrapping_exclude_area"], json!("0x0,20x0,20x10,0x10"));
        assert_eq!(p.settings["head_wrap_detect_zone"], json!("10x10,30x10,30x30"));
        assert_eq!(p.settings["wrapping_detection_gcode"], json!("; wrap {layer_num}"));
        assert_eq!(p.settings["farthest_point_timelapse"], json!(true));
        assert_eq!(p.settings["scan_first_layer"], json!(true));
        assert_eq!(p.settings["enable_power_loss_recovery"], json!("enable"));
        assert_eq!(p.settings["time_cost"].as_f64(), Some(2.5));
        assert_eq!(p.settings["best_object_pos"], json!("0.7x0.5"));
        assert_eq!(p.settings["preferred_orientation"].as_f64(), Some(90.0));
        assert_eq!(p.settings["machine_max_printed_mass"].as_f64(), Some(3000.0));
        assert_eq!(p.settings["pellet_modded_printer"], json!(true));
        for k in ["print_host", "host_type", "printhost_apikey", "bed_custom_texture", "printer_agent"] {
            assert!(!p.settings.contains_key(k), "{k}");
        }
        // Filament i proces.
        let f = filament(
            schema,
            App::Orca,
            "PLA",
            &flat(json!({
                "filament_notes": ["dry first"], "filament_printable": ["1"], "filament_extruder_compatibility": ["8"],
                "pellet_flow_coefficient": ["0.4157"], "filament_adhesiveness_category": ["100"],
                "filament_extruder_variant": ["Direct Drive Standard"]
            })),
            &mut report,
        );
        assert_eq!(f.settings["filament_notes"], json!("dry first"));
        assert_eq!(f.settings["filament_printable"], json!(1));
        assert_eq!(f.settings["filament_extruder_compatibility"], json!(8));
        assert_eq!(f.settings["pellet_flow_coefficient"].as_f64(), Some(0.4157));
        let pr = process(
            schema,
            App::Orca,
            "p",
            &flat(json!({
                "timelapse_type": "1", "enable_wrapping_detection": "1", "exclude_object_tolerance": "0.2",
                "preheat_time": "30", "preheat_steps": "10", "notes": "fine"
            })),
            0.4,
            &mut report,
        );
        assert_eq!(pr.settings["timelapse_type"], json!("smooth"));
        assert_eq!(pr.settings["enable_wrapping_detection"], json!(true));
        assert_eq!(pr.settings["exclude_object_tolerance"].as_f64(), Some(0.2));
        assert_eq!(pr.settings["preheat_steps"], json!(10));
        assert_eq!(pr.settings["notes"], json!("fine"));
        // Dawne pliki: „2” = tradycyjne.
        let old = process(schema, App::Orca, "o", &flat(json!({"timelapse_type": "2"})), 0.4, &mut report);
        assert_eq!(old.settings["timelapse_type"], json!("traditional"));
        assert!(report.warnings.is_empty() && report.unmapped.is_empty(), "{report:?}");
    }

    #[test]
    fn connection_hint_without_secrets() {
        let mut report = ImportReport::default();
        let hint = |v: Value, report: &mut ImportReport| connection_hint("My K1", "user.k1", &flat(v), report);
        // Klipper przez „Octo/Klipper” – Moonraker; klucz API nie jest przenoszony.
        let h = hint(
            json!({"host_type": "octoprint", "print_host": "http://192.168.1.5:7125", "gcode_flavor": "klipper",
                   "printhost_apikey": "SECRET"}),
            &mut report,
        )
        .unwrap();
        assert_eq!((h.kind.as_str(), h.host.as_str(), h.had_secret), ("moonraker", "http://192.168.1.5:7125", true));
        assert!(!format!("{h:?}").contains("SECRET"));
        // PrusaLink z logowaniem użytkownikiem – nazwa użytkownika bez hasła.
        let h = hint(
            json!({"host_type": "prusalink", "print_host": "10.0.0.2", "printhost_authorization_type": "user",
                   "printhost_user": "maker", "printhost_password": "pw"}),
            &mut report,
        )
        .unwrap();
        assert_eq!((h.kind.as_str(), h.user.as_deref(), h.preset.as_str()), ("prusalink", Some("maker"), "user.k1"));
        // Bez adresu, Bambu Lab bez `bbl_use_printhost` – brak; nieobsługiwany rodzaj – ostrzeżenie.
        assert!(hint(json!({"host_type": "octoprint"}), &mut report).is_none());
        assert!(hint(json!({"print_host": "1.2.3.4", "printer_model": "Bambu Lab X1 Carbon"}), &mut report).is_none());
        assert!(report.warnings.is_empty());
        assert!(hint(json!({"host_type": "flashair", "print_host": "1.2.3.4"}), &mut report).is_none());
        assert_eq!(report.warnings.len(), 1);
        // Dane logowania w adresie – usunięte, nigdzie nie trafiają; inne schematy i białe znaki – brak.
        let h =
            hint(json!({"host_type": "octoprint", "print_host": "http://bob:APIKEY@10.0.0.9:5000/op"}), &mut report)
                .unwrap();
        assert_eq!((h.host.as_str(), h.had_secret), ("http://10.0.0.9:5000/op", true));
        let mut r2 = ImportReport::default();
        assert!(hint(json!({"host_type": "flashair", "print_host": "u:SECRET@1.2.3.4"}), &mut r2).is_none());
        assert!(!format!("{r2:?}").contains("SECRET"), "{r2:?}");
        for bad in ["file:///etc/passwd", "10.0.0.1 x", "10.0\t.0.1", "10.0.0.1\u{7}", "ftp://a"] {
            assert!(hint(json!({"host_type": "octoprint", "print_host": bad}), &mut report).is_none(), "{bad}");
        }
    }

    #[test]
    fn multi_material_hooks_and_bed_import() {
        let schema = Schema::builtin();
        let mut report = ImportReport::default();
        // Bambu H2D / X1: drukarka z obcinaczem, wykluczonym obszarem stołu i siatką stołu.
        let p = printer(
            schema,
            App::Orca,
            "H2D",
            "BBL",
            &flat(json!({
                "printable_area": ["0x0", "350x0", "350x320", "0x320"],
                "bed_exclude_area": ["0x0", "18x0", "18x28", "0x28"],
                "bed_mesh_min": "-99999,-99999", "bed_mesh_probe_distance": "40,40",
                "adaptive_bed_mesh_margin": "5", "grab_length": ["17.4"],
                "long_retractions_when_cut": ["1"], "retraction_distances_when_cut": ["15"],
                "enable_long_retraction_when_cut": "2", "purge_in_prime_tower": "0",
                "machine_tool_change_time": "8", "manual_filament_change": "1",
                "time_lapse_gcode": "M971 S11 C10 O0 ; [layer_num]", "file_start_gcode": "; start",
                "change_extrusion_role_gcode": "; role {extrusion_role}"
            })),
            &mut report,
        );
        assert_eq!(p.settings["bed_exclude_area"], json!("0x0,18x0,18x28,0x28"));
        // Stół ze środkiem w (0, 0) w Orce zaczyna się w (−175, −160): obszar przesunięty razem ze stołem,
        // stół zaczynający się w (5, 5) – też.
        let moved = |area: Value| {
            let p = printer(
                schema,
                App::Orca,
                "x",
                "v",
                &flat(json!({"printable_area": area, "bed_exclude_area": ["10x10", "20x10", "20x20"]})),
                &mut ImportReport::default(),
            );
            p.settings["bed_exclude_area"].clone()
        };
        assert_eq!(moved(json!(["-175x-160", "175x-160", "175x160", "-175x160"])), json!("10x10,20x10,20x20"));
        assert_eq!(moved(json!(["-150x-150", "200x-150", "200x150", "-150x150"])), json!("-15x10,-5x10,-5x20"));
        assert_eq!(moved(json!(["5x5", "305x5", "305x305", "5x305"])), json!("5x5,15x5,15x15"));
        assert_eq!(p.settings["bed_mesh_min"], json!("-99999,-99999"));
        assert_eq!(p.settings["bed_mesh_probe_distance"], json!("40,40"));
        assert_eq!(p.settings["adaptive_bed_mesh_margin"].as_f64(), Some(5.0));
        assert_eq!(p.settings["grab_length"].as_f64(), Some(17.4));
        assert_eq!(p.settings["long_retractions_when_cut"], json!(true));
        assert_eq!(p.settings["retraction_distances_when_cut"].as_f64(), Some(15.0));
        assert_eq!(p.settings["purge_in_prime_tower"], json!(false));
        assert_eq!(p.settings["machine_tool_change_time"].as_f64(), Some(8.0));
        assert_eq!(p.settings["manual_filament_change"], json!(true));
        assert_eq!(p.settings["time_lapse_gcode"], json!("M971 S11 C10 O0 ; {layer_num}"));
        assert_eq!(p.settings["file_start_gcode"], json!("; start"));
        assert_eq!(p.settings["change_extrusion_role_gcode"], json!("; role {extrusion_role}"));
        // Filament: płukanie w drukarce, długa retrakcja (nadpisanie drukarki, „nil” = brak).
        let f = filament(
            schema,
            App::Orca,
            "PLA",
            &flat(json!({
                "filament_flush_temp": ["240"], "filament_flush_volumetric_speed": ["18"],
                "long_retractions_when_ec": ["1"], "retraction_distances_when_ec": ["8"],
                "filament_long_retractions_when_cut": ["1"], "filament_retraction_distances_when_cut": ["nil"]
            })),
            &mut report,
        );
        assert_eq!(f.settings["filament_flush_temp"], json!(240));
        assert_eq!(f.settings["filament_flush_volumetric_speed"].as_f64(), Some(18.0));
        assert_eq!(f.settings["long_retractions_when_ec"], json!(true));
        assert_eq!(f.settings["retraction_distances_when_ec"].as_f64(), Some(8.0));
        assert_eq!(f.overrides["long_retractions_when_cut"], json!(true));
        assert!(!f.overrides.contains_key("retraction_distances_when_cut"));
        // Proces: filamenty typów linii (Orca 2.4 `*_filament_id`, dawne klucze z „1” = domyślny),
        // wieża, kolor na powierzchniach i szablon nazwy pliku.
        let pr = process(
            schema,
            App::Orca,
            "p",
            &flat(json!({
                "outer_wall_filament_id": "2", "inner_wall_filament_id": "0", "sparse_infill_filament_id": "3",
                "internal_solid_filament_id": "0", "top_surface_filament_id": "4", "bottom_surface_filament_id": "1",
                "wipe_tower_extra_flow": "120%", "wipe_tower_extra_spacing": "110%", "wipe_tower_max_purge_speed": "80",
                "top_color_penetration_layers": "3", "bottom_color_penetration_layers": "2",
                "filename_format": "{input_filename_base}_{filament_type[0]}_{print_time}.gcode"
            })),
            0.4,
            &mut report,
        );
        for (k, v) in [
            ("outer_wall_filament", 2),
            ("inner_wall_filament", 0),
            ("sparse_infill_filament", 3),
            ("solid_infill_filament", 0),
            ("top_surface_filament", 4),
            ("bottom_surface_filament", 1),
            ("top_color_penetration_layers", 3),
            ("bottom_color_penetration_layers", 2),
        ] {
            assert_eq!(pr.settings[k], json!(v), "{k}");
        }
        assert_eq!(pr.settings["wipe_tower_extra_flow"].as_f64(), Some(120.0));
        assert_eq!(pr.settings["wipe_tower_extra_spacing"].as_f64(), Some(110.0));
        assert_eq!(pr.settings["wipe_tower_max_purge_speed"].as_f64(), Some(80.0));
        assert_eq!(
            pr.settings["filename_format"],
            json!("{input_filename_base}_{filament_type[0]}_{print_time}.gcode")
        );
        let legacy = process(
            schema,
            App::Orca,
            "old",
            &flat(json!({"outer_wall_filament": "1", "inner_wall_filament": "2", "top_solid_infill_filament": "3"})),
            0.4,
            &mut report,
        );
        assert!(!legacy.settings.contains_key("outer_wall_filament"));
        assert_eq!(legacy.settings["inner_wall_filament"], json!(2));
        assert_eq!(legacy.settings["top_surface_filament"], json!(3));
        assert!(report.warnings.is_empty() && report.unmapped.is_empty(), "{report:?}");
    }

    #[test]
    fn prime_tower_details_import() {
        // Orca: szczegóły wieży i wielu materiałów – te same nazwy kluczy, „%” i wyliczenia;
        // klucze bez odpowiednika (Bambu, warianty „_nc”) pomijane bez wpisu w raporcie.
        let schema = Schema::builtin();
        let mut report = ImportReport::default();
        let pr = printer(
            schema,
            App::Orca,
            "p",
            "v",
            &flat(json!({
                "wipe_tower_type": "type1", "support_object_skip_flush": "1", "support_fast_purge_mode": "1",
                "printable_area": ["0x0", "200x0", "200x200", "0x200"],
                "deretract_speed_extruder_change": ["30"]
            })),
            &mut report,
        );
        assert_eq!(pr.settings["wipe_tower_type"], json!("type1"));
        let pc = process(
            schema,
            App::Orca,
            "p",
            &flat(json!({
                "wipe_tower_wall_type": "rib", "wipe_tower_cone_angle": "25", "wipe_tower_rib_width": "6",
                "wipe_tower_extra_rib_length": "4", "wipe_tower_fillet_wall": "0", "wipe_tower_rotation_angle": "45",
                "wipe_tower_bridging": "8", "wipe_tower_no_sparse_layers": "1", "wipe_tower_filament": "2",
                "prime_tower_infill_gap": "180%", "prime_tower_skip_points": "0", "prime_tower_enable_framework": "1",
                "prime_tower_flat_ironing": "1", "enable_tower_interface_features": "1",
                "enable_tower_interface_cooldown_during_tower": "1", "single_extruder_multi_material_priming": "1",
                "toolchange_ordering": "cyclic", "interface_shells": "1", "wiping_volumes_extruders": "70,70"
            })),
            0.4,
            &mut report,
        );
        assert_eq!(pc.settings["wipe_tower_wall_type"], json!("rib"));
        assert_eq!(pc.settings["toolchange_ordering"], json!("cyclic"));
        assert_eq!(pc.settings["prime_tower_infill_gap"].as_f64(), Some(180.0));
        assert_eq!(pc.settings["wipe_tower_rotation_angle"].as_f64(), Some(45.0));
        assert_eq!(pc.settings["wipe_tower_filament"], json!(2));
        assert_eq!(pc.settings["wipe_tower_fillet_wall"], json!(false));
        assert_eq!(pc.settings["interface_shells"], json!(true));
        let f = filament(
            schema,
            App::Orca,
            "PLA",
            &flat(json!({
                "filament_prime_volume": ["30"], "filament_change_length": ["12"], "filament_is_support": ["1"],
                "filament_ramming_volumetric_speed": ["-1"], "filament_pre_cooling_temperature": ["180"],
                "filament_tower_interface_print_temp": ["-1"], "filament_multitool_ramming": ["1"],
                "filament_stamping_distance": ["20"], "filament_prime_volume_nc": ["60"],
                "filament_retract_length_nc": ["10"], "filament_flush_temp_fast": ["0"],
                "filament_preheat_temperature_delta": ["10"]
            })),
            &mut report,
        );
        assert_eq!(f.settings["filament_prime_volume"].as_f64(), Some(30.0));
        assert_eq!(f.settings["filament_is_support"], json!(true));
        assert_eq!(f.settings["filament_tower_interface_print_temp"], json!(-1));
        assert_eq!(f.settings["filament_pre_cooling_temperature"], json!(180));
        assert!(report.warnings.is_empty() && report.unmapped.is_empty(), "{report:?}");
    }

    #[test]
    fn sequential_printing_import() {
        let schema = Schema::builtin();
        let mut report = ImportReport::default();
        let pr = printer(
            schema,
            App::Orca,
            "p",
            "v",
            &flat(json!({
                "extruder_clearance_radius": "65",
                "extruder_clearance_height_to_rod": "36",
                "extruder_clearance_height_to_lid": "140",
                "extruder_clearance_dist_to_rod": "24",
                "nozzle_height": "4",
                "printing_by_object_gcode": ";BETWEEN_OBJECTS [layer_num]\nG92 E0"
            })),
            &mut report,
        );
        let s = &pr.settings;
        assert_eq!(s["extruder_clearance_radius"], json!(65.0));
        assert_eq!(s["extruder_clearance_height_to_rod"], json!(36.0));
        assert_eq!(s["extruder_clearance_height_to_lid"], json!(140.0));
        assert_eq!(s["extruder_clearance_dist_to_rod"], json!(24.0));
        assert_eq!(s["nozzle_height"], json!(4.0));
        assert_eq!(s["printing_by_object_gcode"], json!(";BETWEEN_OBJECTS {layer_num}\nG92 E0"));
        for (orca, ours) in [("by object", "by_object"), ("by layer", "by_layer")] {
            let pc = process(schema, App::Orca, "p", &flat(json!({ "print_sequence": orca })), 0.4, &mut report);
            assert_eq!(pc.settings["print_sequence"], json!(ours));
        }
        for (orca, ours) in [("default", "default"), ("as_obj_list", "as_obj_list"), ("snake", "default")] {
            let pc = process(schema, App::Orca, "p", &flat(json!({ "print_order": orca })), 0.4, &mut report);
            assert_eq!(pc.settings["print_order"], json!(ours));
        }
        // Jedyne ostrzeżenie: brak obrysu stołu w tej drukarce.
        assert!(
            report.warnings.iter().all(|w| w.contains("printable_area")) && report.unmapped.is_empty(),
            "{report:?}"
        );
    }

    #[test]
    fn layer_action_gcodes_import() {
        let schema = Schema::builtin();
        let mut report = ImportReport::default();
        // Orca: pauza (`machine_pause_gcode`), szablon i zmiana filamentu (= zmiana narzędzia).
        let p = printer(
            schema,
            App::Orca,
            "K1",
            "Creality",
            &flat(json!({
                "machine_pause_gcode": "PAUSE", "template_custom_gcode": ";FILAMENT_CHANGE\nM600",
                "change_filament_gcode": "T[next_extruder]"
            })),
            &mut report,
        );
        assert_eq!(p.settings["pause_gcode"], json!("PAUSE"));
        assert_eq!(p.settings["template_custom_gcode"], json!(";FILAMENT_CHANGE\nM600"));
        assert_eq!(p.settings["toolchange_gcode"], json!("T{next_extruder}"));
        // PrusaSlicer (klucze po `prusa::translate`): `pause_print_gcode` → `pause_gcode`,
        // `color_change_gcode` i `template_custom_gcode` bez zmian.
        let p = printer(
            schema,
            App::Prusa,
            "MK4",
            "Prusa",
            &flat(
                json!({"pause_gcode": "M601", "color_change_gcode": "M600 X[color_change_extruder]", "template_custom_gcode": ""}),
            ),
            &mut report,
        );
        assert_eq!(p.settings["color_change_gcode"], json!("M600 X{color_change_extruder}"));
        assert!(report.unmapped.keys().all(|k| !k.contains("gcode")), "{report:?}");
    }

    #[test]
    fn idex_and_multi_head_import() {
        let schema = Schema::builtin();
        let mut report = ImportReport::default();
        // Vivedino Xplorer IDEX (Orca 2.5): tabela trybów, pozycja T1 i odstęp karetek.
        let p = printer(
            schema,
            App::Orca,
            "Xplorer IDEX",
            "Vivedino",
            &flat(json!({
                "printable_area": ["10x0", "410x0", "410x342.5", "10x342.5"],
                "nozzle_diameter": ["0.4", "0.4"],
                "is_imex": "1", "imex_tool_layout": "front-left", "imex_nozzle_clearance_x": "40",
                "imex_gantry_count": "1", "imex_tools_per_gantry": "2",
                "imex_mode_names": ["primary", "copy", "mirror"],
                "imex_mode_active_tools": ["0:P", "0:P,1:C", "0:P,1:M"],
                "imex_mode_gcodes": ["SET_PRINT_MODE MODE=PRIMARY", "SET_PRINT_MODE MODE=COPY T=[initial_tool]", "M605 S3\nM400"],
                "imex_viz_theme": "standard",
                "extruder_offset": ["0x0", "0.5x-0.25"],
                "extruder_printable_area": ["10x0,335x0,335x320,10x320", "35x0,360x0,360x320,35x320"],
                "extruder_printable_height": ["320", "325"],
                "physical_extruder_map": ["1", "0"],
                "master_extruder_id": "2", "printer_extruder_id": ["1", "2"],
                "printer_extruder_variant": ["Direct Drive Standard", "Direct Drive Standard"]
            })),
            &mut report,
        );
        assert_eq!(p.settings["is_imex"], json!(true));
        assert_eq!(p.settings["imex_tool_layout"], json!("front-left"));
        assert_eq!(p.settings["imex_nozzle_clearance_x"].as_f64(), Some(40.0));
        assert_eq!(p.settings["imex_tools_per_gantry"], json!(2));
        assert_eq!(p.settings["imex_mode_names"], json!("primary\ncopy\nmirror"));
        assert_eq!(p.settings["imex_mode_active_tools"], json!("0:P\n0:P,1:C\n0:P,1:M"));
        // Placeholder Orki zamieniony, wieloliniowy G-code trybu w jednym wierszu (`\n`).
        assert_eq!(
            p.settings["imex_mode_gcodes"],
            json!("SET_PRINT_MODE MODE=PRIMARY\nSET_PRINT_MODE MODE=COPY T={initial_tool}\nM605 S3\\nM400")
        );
        assert_eq!(p.settings["extruder_offset"], json!(["0x0", "0.5x-0.25"]));
        // Obszary ekstruderów przesunięte razem ze stołem (stół Orki zaczyna się w X = 10).
        assert_eq!(
            p.settings["extruder_printable_area"],
            json!(["0x0,325x0,325x320,0x320", "25x0,350x0,350x320,25x320"])
        );
        assert_eq!(p.settings["extruder_printable_height"], json!([320.0, 325.0]));
        assert_eq!(p.settings["physical_extruder_map"], json!([1, 0]));
        for k in ["imex_viz_theme", "master_extruder_id", "printer_extruder_id", "printer_extruder_variant"] {
            assert!(!report.unmapped.contains_key(k), "{k}");
            assert!(!p.settings.contains_key(k));
        }
        // Dawne nazwy (`ixex_*`) i tryb w procesie.
        let p = printer(
            schema,
            App::Orca,
            "old",
            "v",
            &flat(json!({"is_ixex": "1", "ixex_carriage_width_x": "35", "ixex_tool_layout": "rear-right"})),
            &mut report,
        );
        assert_eq!(p.settings["is_imex"], json!(true));
        assert_eq!(p.settings["imex_nozzle_clearance_x"].as_f64(), Some(35.0));
        assert_eq!(p.settings["imex_tool_layout"], json!("rear-right"));
        let pr = process(schema, App::Orca, "p", &flat(json!({"imex_parallel_mode": "mirror"})), 0.4, &mut report);
        assert_eq!(pr.settings["imex_parallel_mode"], json!("mirror"));
        // Tylko ostrzeżenia o obszarze stołu (stół Orki od X = 10, drukarka bez stołu).
        assert!(report.warnings.iter().all(|w| w.contains("print area")), "{:?}", report.warnings);
    }

    #[test]
    fn internal_bridge_speed_percent_and_disabled_fuzzy_skin() {
        let imp = |pairs: &[(&str, &str)]| {
            let flat: IndexMap<String, Value> = pairs.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
            let mut report = ImportReport::default();
            let f = process(Schema::builtin(), App::Orca, "p", &flat, 0.4, &mut report);
            assert!(report.warnings.is_empty(), "{:?}", report.warnings);
            f
        };
        // Podstawa w tym samym pliku – liczba; dziedziczona – formuła.
        let f = imp(&[("bridge_speed", "40"), ("internal_bridge_speed", "150%"), ("fuzzy_skin", "disabled_fuzzy")]);
        assert_eq!(f.settings.get("internal_bridge_speed"), Some(&json!(60.0)));
        assert_eq!(f.settings.get("fuzzy_skin"), Some(&json!("none")));
        let f = imp(&[("internal_bridge_speed", "150%")]);
        assert_eq!(f.settings.get("internal_bridge_speed"), Some(&json!("=bridge_speed * 1.5")));
        let f = imp(&[("internal_bridge_speed", "70")]);
        assert_eq!(f.settings.get("internal_bridge_speed"), Some(&json!(70.0)));
    }

    #[test]
    fn infill_pattern_keys_import() {
        let flat: IndexMap<String, Value> = [
            ("sparse_infill_pattern", "lockedzag"),
            ("fill_multiline", "3"),
            ("infill_shift_step", "0.5"),
            ("symmetric_infill_y_axis", "1"),
            ("align_infill_direction_to_model", "1"),
            ("skin_infill_density", "30%"),
            ("skeleton_infill_density", "12%"),
            ("skin_infill_depth", "2.5"),
            ("infill_lock_depth", "1.5"),
            ("skin_infill_line_width", "110%"),
            ("skeleton_infill_line_width", "0.45"),
            ("lateral_lattice_angle_1", "-30"),
            ("lateral_lattice_angle_2", "30"),
            ("infill_overhang_angle", "50"),
            ("lightning_overhang_angle", "40"),
            ("lightning_prune_angle", "35"),
            ("lightning_straightening_angle", "30"),
            ("min_length_factor", "0.8"),
            ("support_base_pattern", "lightning"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect();
        let mut report = ImportReport::default();
        let f = process(Schema::builtin(), App::Orca, "p", &flat, 0.4, &mut report);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert!(report.unmapped.is_empty(), "{:?}", report.unmapped);
        let get = |k: &str| f.settings.get(k).cloned().unwrap_or(Value::Null);
        assert_eq!(get("sparse_infill_pattern"), json!("lockedzag"));
        assert_eq!(get("fill_multiline"), json!(3));
        assert_eq!(get("infill_shift_step"), json!(0.5));
        assert_eq!(get("symmetric_infill_y_axis"), json!(true));
        assert_eq!(get("align_infill_direction_to_model"), json!(true));
        assert_eq!(get("skin_infill_density"), json!(30.0));
        assert_eq!(get("skeleton_infill_density"), json!(12.0));
        assert_eq!(get("skin_infill_depth"), json!(2.5));
        assert_eq!(get("infill_lock_depth"), json!(1.5));
        assert!((get("skin_infill_line_width").as_f64().unwrap() - 0.44).abs() < 1e-9);
        assert_eq!(get("skeleton_infill_line_width"), json!(0.45));
        assert_eq!(get("lateral_lattice_angle_1"), json!(-30.0));
        assert_eq!(get("infill_overhang_angle"), json!(50.0));
        assert_eq!(get("lightning_straightening_angle"), json!(30.0));
        assert_eq!(get("min_length_factor"), json!(0.8));
        assert_eq!(get("support_base_pattern"), json!("lightning"));
        for p in ["zigzag", "crosszag", "lateral-lattice", "lateral-honeycomb", "lightning"] {
            let flat: IndexMap<String, Value> = [("sparse_infill_pattern".to_string(), json!(p))].into_iter().collect();
            let mut report = ImportReport::default();
            let f = process(Schema::builtin(), App::Orca, "p", &flat, 0.4, &mut report);
            assert_eq!(f.settings.get("sparse_infill_pattern"), Some(&json!(p)), "{:?}", report);
        }
    }
}
