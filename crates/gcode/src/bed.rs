// SPDX-License-Identifier: AGPL-3.0-or-later
//! Rodzaj płyty stołu i temperatura stołu (jak `curr_bed_type` w OrcaSlicerze): drukarki
//! z kilkoma płytami (`support_multi_bed_types`) biorą temperaturę stołu z ustawienia filamentu
//! dla wybranej płyty (`cool_plate_temp`, `eng_plate_temp`, `textured_plate_temp`…), pozostałe
//! – zawsze z `bed_temperature`. Przy kilku filamentach – temperatura pierwszego filamentu albo
//! najwyższa z filamentów pierwszej warstwy (`bed_temperature_formula`, Orca `GCode.cpp`:
//! `get_bed_temperature`, `get_highest_bed_temperature`).

use config::ResolvedConfig;

/// Rodzaj płyty: (nasza wartość `curr_bed_type`, nazwa w Orca, klucz temperatury, klucz
/// temperatury pierwszej warstwy). Nazwy jak `s_keys_map_BedType` w `PrintConfig.cpp`.
const PLATES: &[(&str, &str, &str, &str)] = &[
    ("cool_plate", "Cool Plate", "cool_plate_temp", "cool_plate_temp_initial_layer"),
    ("engineering_plate", "Engineering Plate", "eng_plate_temp", "eng_plate_temp_initial_layer"),
    ("high_temp_plate", "High Temp Plate", "bed_temperature", "bed_temperature_initial_layer"),
    ("textured_plate", "Textured PEI Plate", "textured_plate_temp", "textured_plate_temp_initial_layer"),
    (
        "textured_cool_plate",
        "Textured Cool Plate",
        "textured_cool_plate_temp",
        "textured_cool_plate_temp_initial_layer",
    ),
    ("supertack_plate", "Supertack Plate", "supertack_plate_temp", "supertack_plate_temp_initial_layer"),
];

fn flag(cfg: &ResolvedConfig, key: &str) -> bool {
    cfg.get_for(key, 0).and_then(|r| r.value.as_bool()).unwrap_or(false)
}

fn plate(cfg: &ResolvedConfig) -> &'static (&'static str, &'static str, &'static str, &'static str) {
    let v = cfg.get_for("curr_bed_type", 0).and_then(|r| r.value.as_str().map(str::to_string)).unwrap_or_default();
    PLATES.iter().find(|p| p.0 == v).unwrap_or(&PLATES[3])
}

/// Nazwa wybranej płyty w Orca (zmienna szablonów `curr_bed_type`, np. „Textured PEI Plate”).
pub fn orca_name(cfg: &ResolvedConfig) -> &'static str {
    plate(cfg).1
}

/// Czy drukarka ma wybór płyty (inaczej temperatura zawsze z `bed_temperature`).
pub fn multi_plate(cfg: &ResolvedConfig) -> bool {
    flag(cfg, "support_multi_bed_types")
}

/// Klucze temperatury stołu wybranej płyty: (pozostałe warstwy, pierwsza warstwa).
pub fn temp_keys(cfg: &ResolvedConfig) -> (&'static str, &'static str) {
    if multi_plate(cfg) {
        let p = plate(cfg);
        (p.2, p.3)
    } else {
        ("bed_temperature", "bed_temperature_initial_layer")
    }
}

fn num(cfg: &ResolvedConfig, key: &str, e: usize) -> i64 {
    cfg.get_for(key, e).and_then(|r| r.value.as_f64()).unwrap_or(0.0).round() as i64
}

/// Temperatura stołu filamentu `e` na wybranej płycie: (pozostałe warstwy, pierwsza warstwa).
/// Na płycie z wyborem: jedna z dwóch równa 0 – druga dla obu; obie 0 = filament nie nadaje
/// się na tę płytę – wtedy `bed_temperature` (patrz [`unsupported`]).
pub fn filament_temps(cfg: &ResolvedConfig, e: usize) -> (i64, i64) {
    let (k, k0) = temp_keys(cfg);
    let (t, t0) = (num(cfg, k, e), num(cfg, k0, e));
    if !multi_plate(cfg) {
        return (t, t0);
    }
    match (t > 0, t0 > 0) {
        (true, true) => (t, t0),
        (true, false) => (t, t),
        (false, true) => (t0, t0),
        (false, false) => (num(cfg, "bed_temperature", e), num(cfg, "bed_temperature_initial_layer", e)),
    }
}

/// Temperatura stołu wydruku: (pozostałe warstwy, pierwsza warstwa). `first_layer` –
/// filamenty pierwszej warstwy (tylko one dotykają stołu), `first` – pierwszy drukowany.
pub fn print_temps(cfg: &ResolvedConfig, first_layer: &[usize], first: usize) -> (i64, i64) {
    let highest = cfg.get_for("bed_temperature_formula", 0).and_then(|r| r.value.as_str()) == Some("by_highest_temp");
    if highest && !first_layer.is_empty() {
        first_layer.iter().map(|&e| filament_temps(cfg, e)).fold((0, 0), |(a, b), (t, t0)| (a.max(t), b.max(t0)))
    } else {
        filament_temps(cfg, first)
    }
}

/// Filamenty (z `used`), które na wybranej płycie mają temperaturę 0 – „płyta nieobsługiwana”
/// (Orca: `Plate %d: %s does not support filament %s`).
pub fn unsupported(cfg: &ResolvedConfig, used: &[usize]) -> Vec<usize> {
    if !multi_plate(cfg) {
        return Vec::new();
    }
    let (k, k0) = temp_keys(cfg);
    used.iter().copied().filter(|&e| num(cfg, k, e) <= 0 && num(cfg, k0, e) <= 0).collect()
}
