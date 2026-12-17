// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wspólne narzędzia testów regresji G-code: wczytanie presetów, streszczenie G-code
//! (porównywane z migawkami JSON), walidator struktury i porównanie z tolerancją.

#![allow(dead_code)]

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// Rozwiązana konfiguracja z presetów systemowych `profiles/` + zmiany `set`.
pub fn config(printer: &str, filaments: &[&str], set: &[(&str, Value)]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    // Presety generyczne i stałe presety testowe drukarek (`tests/fixtures/legacy-profiles`:
    // dawne ręcznie pisane Bambu A1, Prusa MK4S, Creality K1/K1 Max) – testy nie zależą od
    // generowanej biblioteki producentów.
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    let mut sel = Selection::new(printer, filaments, Some("generic.process.0.20.0.4"));
    sel.user_layers.push(UserLayer {
        label: "golden".into(),
        values: set.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        extruder: None,
    });
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

/// Przestrzeń robocza drukarki (do sprawdzania ruchów).
#[derive(Debug, Clone, Copy)]
pub struct BedVolume {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub z_max: f64,
    /// Okrągły stół: środek i promień zamiast prostokąta.
    pub circle: Option<(f64, f64, f64)>,
}

impl BedVolume {
    pub fn from_config(cfg: &ResolvedConfig) -> Self {
        let f = |k: &str| cfg.f64(k).unwrap_or_else(|| panic!("brak {k}"));
        let text = |k: &str| cfg.get(k).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let (bx, by) = (f("bed_size_x"), f("bed_size_y"));
        let center = text("bed_origin") == "center";
        let (x0, y0) = if center { (-bx / 2.0, -by / 2.0) } else { (0.0, 0.0) };
        let circle = (text("bed_shape") == "circle").then(|| {
            let r = bx / 2.0;
            if center { (0.0, 0.0, r) } else { (r, r, r) }
        });
        BedVolume { x0, y0, x1: x0 + bx, y1: y0 + by, z_max: f("max_print_height"), circle }
    }

    fn contains(&self, x: f64, y: f64, eps: f64) -> bool {
        match self.circle {
            Some((cx, cy, r)) => (x - cx).hypot(y - cy) <= r + eps,
            None => x >= self.x0 - eps && x <= self.x1 + eps && y >= self.y0 - eps && y <= self.y1 + eps,
        }
    }
}

/// Słowa polecenia G-code (bez komentarza): litera → wartość (`None`, gdy nie jest liczbą).
fn words(code: &str) -> Vec<(char, Option<f64>, &str)> {
    code.split_whitespace()
        .skip(1)
        .filter_map(|w| {
            let c = w.chars().next()?.to_ascii_uppercase();
            Some((c, w[c.len_utf8()..].parse::<f64>().ok(), w))
        })
        .collect()
}

fn word(ws: &[(char, Option<f64>, &str)], c: char) -> Option<f64> {
    ws.iter().find(|w| w.0 == c).and_then(|w| w.1)
}

/// Stan maszyny przy przechodzeniu przez G-code.
struct Machine {
    pos: [f64; 3],
    e: f64,
    abs_xyz: bool,
    rel_e: Option<bool>,
}

impl Machine {
    fn new() -> Self {
        Machine { pos: [f64::NAN; 3], e: 0.0, abs_xyz: true, rel_e: None }
    }

    /// Ruch G0/G1: nowa pozycja i przyrost E.
    fn step(&mut self, ws: &[(char, Option<f64>, &str)]) -> ([f64; 3], [f64; 3], f64) {
        let from = self.pos;
        for (k, c) in ['X', 'Y', 'Z'].into_iter().enumerate() {
            if let Some(v) = word(ws, c) {
                self.pos[k] = if self.abs_xyz { v } else { self.pos[k] + v };
            }
        }
        let de = match word(ws, 'E') {
            Some(v) if self.rel_e == Some(false) => {
                let d = v - self.e;
                self.e = v;
                d
            }
            Some(v) => {
                self.e += v;
                v
            }
            None => 0.0,
        };
        (from, self.pos, de)
    }
}

fn xy_dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = (b[0] - a[0]).hypot(b[1] - a[1]);
    if d.is_finite() { d } else { 0.0 }
}

/// Streszczenie G-code niezależne od drobnych zmian tekstu: wysokości warstw, długość ekstruzji
/// (filament E i droga XY) dla każdego typu linii, droga przejazdów, retrakcje, zmiany narzędzia,
/// obrys ekstruzji. `stats` – czas i filament z estymatora generatora.
pub fn summarize(gcode: &str, stats: &gcode::PrintStats) -> Value {
    let mut m = Machine::new();
    let mut role = String::from("(none)");
    let mut layer_z: Vec<Value> = Vec::new();
    let mut roles: Map<String, Value> = Map::new();
    let mut acc: Vec<(String, f64, f64)> = Vec::new();
    let (mut travel, mut retractions, mut tool_changes) = (0.0, 0usize, 0usize);
    let mut bb = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    for line in gcode.lines() {
        let line = line.trim();
        if let Some(c) = line.strip_prefix(';') {
            if let Some(t) = c.strip_prefix("TYPE:") {
                role = t.to_string();
            } else if let Some(z) = c.strip_prefix("Z:") {
                layer_z.push(json!(round(z.parse::<f64>().unwrap_or(f64::NAN), 3)));
            }
            continue;
        }
        let code = line.split(';').next().unwrap_or("").trim();
        let cmd = code.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
        let ws = words(code);
        match cmd.as_str() {
            "G90" => m.abs_xyz = true,
            "G91" => m.abs_xyz = false,
            "M82" => m.rel_e = Some(false),
            "M83" => m.rel_e = Some(true),
            "G92" => {
                if let Some(e) = word(&ws, 'E') {
                    m.e = e;
                }
            }
            "G0" | "G1" => {
                let (from, to, de) = m.step(&ws);
                let d = xy_dist(from, to);
                if de > 1e-9 && d > 0.0 {
                    let slot = match acc.iter_mut().position(|a| a.0 == role) {
                        Some(i) => i,
                        None => {
                            acc.push((role.clone(), 0.0, 0.0));
                            acc.len() - 1
                        }
                    };
                    acc[slot].1 += de;
                    acc[slot].2 += d;
                    for p in [from, to] {
                        for k in 0..3 {
                            if p[k].is_finite() {
                                bb[0][k] = bb[0][k].min(p[k]);
                                bb[1][k] = bb[1][k].max(p[k]);
                            }
                        }
                    }
                } else if de < -1e-9 && d == 0.0 {
                    retractions += 1;
                } else if de <= 1e-9 {
                    travel += d;
                }
            }
            c if c.len() > 1 && c.starts_with('T') && c[1..].chars().all(|ch| ch.is_ascii_digit()) => {
                tool_changes += 1;
            }
            _ => {}
        }
    }
    acc.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, e, xy) in acc {
        roles.insert(name, json!({ "filament_mm": round(e, 3), "path_mm": round(xy, 3) }));
    }
    let r3 = |v: [f64; 3]| json!([round(v[0], 3), round(v[1], 3), round(v[2], 3)]);
    json!({
        "layers": layer_z.len(),
        "layer_z": layer_z,
        "roles": roles,
        "travel_mm": round(travel, 2),
        "retractions": retractions,
        "tool_changes": tool_changes,
        "extrusion_bbox": { "min": r3(bb[0]), "max": r3(bb[1]) },
        "time_s": round(stats.time_s, 1),
        "filament_mm": round(stats.filament_mm, 2),
        "filament_g": round(stats.filament_g, 3),
    })
}

fn round(v: f64, decimals: i32) -> f64 {
    let k = 10f64.powi(decimals);
    (v * k).round() / k
}

/// Walidator struktury G-code. Zwraca listę błędów (pusta = poprawny):
/// - liczby w poleceniach skończone (bez NaN / inf),
/// - wysokości warstw (`;Z:`) rosnące, liczba warstw = `layers`,
/// - tryb E (M82/M83) ustawiony przed pierwszym ruchem z E, w trybie absolutnym `G92 E` tylko na 0,
///   ekstruzja tylko przy ruchu do przodu (bez ujemnego E w ruchu XY poza wycieraniem
///   `;WIPE_START` … `;WIPE_END`), retrakcje zrównoważone
///   (nie ma ekstruzji w stanie wycofanym, wycofanie nie przekracza `max_retract`),
/// - temperatura dyszy (M109 / makro startowe z temperaturą) ustawiona przed pierwszą ekstruzją,
///   temperatura stołu przed pierwszą ekstruzją,
/// - wszystkie ruchy o znanej pozycji w przestrzeni roboczej `bed`.
pub fn validate(gcode: &str, bed: &BedVolume, layers: usize, max_retract: f64) -> Vec<String> {
    validate_with_slack(gcode, bed, layers, max_retract, 0.0)
}

/// Jak [`validate`], ale dopuszcza drukowanie z filamentem wycofanym o `slack` mm – ujemne
/// „dodatkowe wytłoczenie po retrakcji” (`retract_restart_extra` < 0) celowo nie wraca do zera.
pub fn validate_with_slack(gcode: &str, bed: &BedVolume, layers: usize, max_retract: f64, slack: f64) -> Vec<String> {
    let mut errors = Vec::new();
    let mut err = |n: usize, line: &str, msg: &str| {
        if errors.len() < 50 {
            errors.push(format!("line {}: {msg}: `{line}`", n + 1));
        }
    };
    let mut m = Machine::new();
    let mut last_z: Option<f64> = None;
    let mut z_count = 0;
    let (mut nozzle_hot, mut bed_hot, mut extruded) = (false, false, false);
    let mut retracted = 0.0f64;
    let mut wiping = false;
    let eps = 1e-3;
    for (n, raw) in gcode.lines().enumerate() {
        let line = raw.trim();
        match line {
            ";WIPE_START" => wiping = true,
            ";WIPE_END" => wiping = false,
            _ => {}
        }
        if let Some(z) = line.strip_prefix(";Z:") {
            z_count += 1;
            match z.parse::<f64>() {
                Ok(z) if z.is_finite() => {
                    if last_z.is_some_and(|l| z <= l + 1e-9) {
                        err(n, line, "layer Z does not increase");
                    }
                    last_z = Some(z);
                }
                _ => err(n, line, "invalid layer Z"),
            }
            continue;
        }
        let code = line.split(';').next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }
        let upper = code.to_ascii_uppercase();
        // Wartości słów (`X12.5`) i parametrów makr (`EXTRUDER_TEMP=215`).
        let non_finite = code.split_whitespace().skip(1).any(|w| {
            let v = w.split_once('=').map(|p| p.1).unwrap_or_else(|| w.get(1..).unwrap_or(""));
            v.parse::<f64>().is_ok_and(|v| !v.is_finite())
        });
        if non_finite {
            err(n, line, "NaN / inf in a command");
        }
        // Makra startowe Klippera z temperaturami.
        if upper.starts_with("START_PRINT") || upper.starts_with("PRINT_START") {
            // Nazwy parametrów różnią się między producentami (EXTRUDER=, EXTRUDER_TEMP=, HOTEND_TEMP=…).
            let keys: Vec<&str> = upper.split_whitespace().filter_map(|w| w.split_once('=').map(|p| p.0)).collect();
            nozzle_hot |= keys.iter().any(|k| ["EXTRUDER", "HOTEND", "NOZZLE"].iter().any(|n| k.contains(n)));
            bed_hot |= keys.iter().any(|k| k.contains("BED"));
        }
        let cmd = upper.split_whitespace().next().unwrap_or("").to_string();
        let is_gm = cmd.len() > 1
            && (cmd.starts_with('G') || cmd.starts_with('M') || cmd.starts_with('T'))
            && cmd[1..].chars().all(|c| c.is_ascii_digit() || c == '.');
        if !is_gm {
            continue;
        }
        let ws = words(code);
        if matches!(cmd.as_str(), "G0" | "G1" | "G92" | "M104" | "M109" | "M140" | "M190" | "M106" | "M204")
            && ws.iter().any(|w| w.1.is_none_or(|v| !v.is_finite()))
        {
            err(n, line, "invalid number");
        }
        let s = word(&ws, 'S').unwrap_or(0.0);
        match cmd.as_str() {
            "G90" => m.abs_xyz = true,
            "G91" => m.abs_xyz = false,
            "M82" => m.rel_e = Some(false),
            "M83" => m.rel_e = Some(true),
            "M109" if s > 0.0 => nozzle_hot = true,
            "M190" if s > 0.0 => bed_hot = true,
            // Bez czekania – wystarczy dla stołu (dysza musi być rozgrzana: M109).
            "M140" if s > 0.0 => bed_hot = true,
            "G92" => {
                if let Some(e) = word(&ws, 'E') {
                    if m.rel_e == Some(false) && e != 0.0 {
                        err(n, line, "E reset to a non-zero value in absolute E mode");
                    }
                    m.e = e;
                }
            }
            "G0" | "G1" => {
                if word(&ws, 'E').is_some() && m.rel_e.is_none() {
                    err(n, line, "E move before M82/M83");
                }
                let (from, to, de) = m.step(&ws);
                let d = xy_dist(from, to);
                if de > 1e-9 && d > 0.0 {
                    if !extruded {
                        extruded = true;
                        if !nozzle_hot {
                            err(n, line, "extrusion before the nozzle is heated (M109)");
                        }
                        if !bed_hot {
                            err(n, line, "extrusion before the bed temperature is set");
                        }
                    }
                    // Tolerancja na zaokrąglenie E do 5 miejsc w kilku odcinkach wycierania.
                    if retracted > 1e-4 {
                        err(n, line, "extrusion while retracted");
                    }
                } else if de < -1e-9 {
                    if d > 0.0 && !wiping {
                        err(n, line, "negative E during an XY move");
                    }
                    retracted -= de;
                    if retracted > max_retract + 1e-4 {
                        err(n, line, "retraction longer than the configured maximum");
                    }
                } else if de > 1e-9 {
                    // Powrót po retrakcji (dodatkowy powrót, np. czyszczenie dyszy, dopuszczalny).
                    retracted = (retracted - de).max(0.0);
                    // Niedopchnięcie o `slack` jest zamierzone i nie kumuluje się w dyszy.
                    if retracted <= slack + 1e-4 {
                        retracted = 0.0;
                    }
                }
                let [x, y, z] = to;
                if x.is_finite() && y.is_finite() && !bed.contains(x, y, eps) {
                    err(n, line, "move outside the bed");
                }
                if z.is_finite() && (z < -eps || z > bed.z_max + eps) {
                    err(n, line, "Z outside the build volume");
                }
            }
            // Zmiana narzędzia: nowy filament załadowany (bez retrakcji).
            c if c.starts_with('T') => retracted = 0.0,
            _ => {}
        }
    }
    if z_count != layers {
        errors.push(format!("{z_count} layer markers, expected {layers}"));
    }
    if !extruded {
        errors.push("no extrusion".into());
    }
    errors
}

/// Ścieżka migawki `tests/golden/<name>.json`.
pub fn snapshot_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(format!("{name}.json"))
}

/// Czy przepisać migawki (`PLYLINE_UPDATE_GOLDEN=1`).
pub fn update_mode() -> bool {
    std::env::var("PLYLINE_UPDATE_GOLDEN").is_ok_and(|v| !v.is_empty() && v != "0")
}

/// Tolerancja względna liczb (0.5%) i bezwzględne minimum zależne od pola.
pub const REL_TOL: f64 = 0.005;

fn abs_tol(path: &str) -> f64 {
    if path.starts_with("layer_z") || path.starts_with("extrusion_bbox") {
        0.002
    } else if path == "time_s" {
        0.5
    } else {
        0.01
    }
}

/// Porównuje streszczenie z migawką; zwraca opis różnic (pusta lista = zgodne).
pub fn compare(expected: &Value, actual: &Value) -> Vec<String> {
    let mut diffs = Vec::new();
    cmp(expected, actual, "", &mut diffs);
    diffs
}

fn cmp(e: &Value, a: &Value, path: &str, out: &mut Vec<String>) {
    let at = |p: &str| if p.is_empty() { "<root>".to_string() } else { p.to_string() };
    match (e, a) {
        (Value::Object(eo), Value::Object(ao)) => {
            for k in eo.keys().filter(|k| !ao.contains_key(*k)) {
                out.push(format!("{}: missing `{k}`", at(path)));
            }
            for k in ao.keys().filter(|k| !eo.contains_key(*k)) {
                out.push(format!("{}: unexpected `{k}` = {}", at(path), ao[k]));
            }
            for (k, ev) in eo {
                if let Some(av) = ao.get(k) {
                    let p = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
                    cmp(ev, av, &p, out);
                }
            }
        }
        (Value::Array(ea), Value::Array(aa)) => {
            if ea.len() != aa.len() {
                out.push(format!("{}: length {} → {}", at(path), ea.len(), aa.len()));
                return;
            }
            for (i, (ev, av)) in ea.iter().zip(aa).enumerate() {
                let before = out.len();
                cmp(ev, av, &format!("{path}[{i}]"), out);
                // Przy przesuniętych warstwach nie zalewaj raportu.
                if out.len() > before && out.len() > 40 {
                    out.push(format!("{}: … (more differences)", at(path)));
                    return;
                }
            }
        }
        (Value::Number(en), Value::Number(an)) => {
            let (x, y) = (en.as_f64().unwrap(), an.as_f64().unwrap());
            let tol = (REL_TOL * x.abs().max(y.abs())).max(abs_tol(path));
            if (x - y).abs() > tol {
                let rel = if x != 0.0 { format!(" ({:+.2}%)", (y / x - 1.0) * 100.0) } else { String::new() };
                out.push(format!("{}: {x} → {y}{rel}", at(path)));
            }
        }
        _ if e == a => {}
        _ => out.push(format!("{}: {e} → {a}", at(path))),
    }
}

/// Sprawdza (albo w trybie aktualizacji zapisuje) migawkę `name`.
pub fn check_snapshot(name: &str, actual: &Value) {
    let path = snapshot_path(name);
    let text = serde_json::to_string_pretty(actual).unwrap() + "\n";
    if update_mode() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        eprintln!("updated {}", path.display());
        return;
    }
    let expected: Value = match std::fs::read_to_string(&path) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
        Err(_) => panic!(
            "missing snapshot {} – run `PLYLINE_UPDATE_GOLDEN=1 cargo test -p gcode --test golden`",
            path.display()
        ),
    };
    let diffs = compare(&expected, actual);
    assert!(
        diffs.is_empty(),
        "G-code summary `{name}` differs from {} (tolerance {}%):\n  {}\n\
         If the change is intended, update the snapshots: PLYLINE_UPDATE_GOLDEN=1 cargo test -p gcode --test golden",
        path.display(),
        REL_TOL * 100.0,
        diffs.join("\n  ")
    );
}
