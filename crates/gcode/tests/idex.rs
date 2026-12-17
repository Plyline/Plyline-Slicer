// SPDX-License-Identifier: AGPL-3.0-or-later
//! Drukarki z kilkoma głowicami: tryby kopii i lustra IDEX/IQEX (OrcaSlicer `imex_*`),
//! przesunięcie ekstrudera (`extruder_offset`) i zasięg ekstruderów (`extruder_printable_area`,
//! `extruder_printable_height`).

use config::{Origin, PresetFile, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::Vec3;
use mesh::TriangleMesh;
use mesh::primitives::cuboid;
use serde_json::{Value, json};
use std::path::Path;

fn library() -> PresetLibrary {
    let mut lib = PresetLibrary::new();
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    // IDEX 400 × 300 mm (Klipper) z tabelą trybów jak Vivedino Xplorer IDEX w OrcaSlicerze.
    let idex: PresetFile = serde_json::from_value(json!({
        "schema": 1, "id": "test.idex", "type": "printer", "name": "Test IDEX",
        "inherits": "creality.k1.0.4",
        "settings": {
            "extruder_count": 2, "single_extruder_multi_material": false,
            "bed_size_x": 400, "bed_size_y": 300,
            "start_gcode": "G28 ; start {imex_mode} {imex_mode_index} {if is_extruder_used[1]}T1 used{endif}",
            "is_imex": true, "imex_nozzle_clearance_x": 40,
            "imex_mode_names": "primary\ncopy\nmirror",
            "imex_mode_active_tools": "0:P\n0:P,1:C\n0:P,1:M",
            "imex_mode_gcodes": "SET_PRINT_MODE MODE=PRIMARY\nSET_PRINT_MODE MODE=COPY ; {imex_mode_index}\nSET_PRINT_MODE MODE=MIRROR\\nM400"
        }
    }))
    .unwrap();
    lib.add(idex, None).unwrap();
    // Dwie głowice o różnym zasięgu (jak Bambu Lab H2D).
    let dual: PresetFile = serde_json::from_value(json!({
        "schema": 1, "id": "test.dual", "type": "printer", "name": "Test dual",
        "inherits": "creality.k1.0.4",
        "settings": {
            "extruder_count": 2, "single_extruder_multi_material": false,
            "bed_size_x": 350, "bed_size_y": 320,
            "extruder_printable_area": ["0x0,325x0,325x320,0x320", "25x0,350x0,350x320,25x320"],
            "extruder_printable_height": [320, 8]
        }
    }))
    .unwrap();
    lib.add(dual, None).unwrap();
    lib
}

fn config(printer: &str, filaments: &[&str], set: &[(&str, Value)]) -> ResolvedConfig {
    let lib = library();
    let mut sel = Selection::new(printer, filaments, Some("generic.process.0.20.0.4"));
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: set.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        extruder: None,
    });
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

fn cube(at: (f64, f64), h: f64) -> TriangleMesh {
    cuboid(Vec3::new(at.0, at.1, 0.0), Vec3::new(20.0, 20.0, h))
}

fn job(objects: &[(&str, &TriangleMesh)]) -> gcode::JobInfo {
    gcode::JobInfo {
        printer: "t".into(),
        filament: "t".into(),
        process: "t".into(),
        objects: objects.iter().map(|(n, m)| gcode::objects::ObjectInfo::from_mesh(n, m)).collect(),
        mesh: None,
        layer_actions: Vec::new(),
    }
}

/// G-code jednej kostki 20 mm w punkcie `at` na drukarce IDEX w trybie `mode`.
fn idex(mode: &str, at: (f64, f64), set: &[(&str, Value)]) -> gcode::GcodeOutput {
    let mut set = set.to_vec();
    set.push(("imex_parallel_mode", json!(mode)));
    let cfg = config("test.idex", &["generic.filament.pla"], &set);
    let mesh = cube(at, 4.0);
    let result = slicer::slice(&mesh, &cfg).unwrap();
    gcode::generate(&result, &cfg, &job(&[("cube", &mesh)]))
}

/// Wiersz G-code zaczynający się od `prefix` (bez komentarzy, np. zapisu konfiguracji).
fn has_line(text: &str, prefix: &str) -> bool {
    text.lines().any(|l| l.starts_with(prefix))
}

fn line_index(text: &str, needle: &str) -> Option<usize> {
    text.lines().position(|l| l.contains(needle))
}

/// Zakres X ruchów z ekstruzją (`G1 X… E…`).
fn extrude_x_range(text: &str) -> (f64, f64) {
    let mut r = (f64::MAX, f64::MIN);
    for l in text.lines().filter(|l| l.starts_with("G1 X") && l.contains(" E")) {
        let x: f64 = l.split_whitespace().nth(1).unwrap()[1..].parse().unwrap();
        r = (r.0.min(x), r.1.max(x));
    }
    r
}

#[test]
fn copy_mode_emits_mode_gcode_and_drives_the_second_carriage() {
    let out = idex("copy", (60.0, 100.0), &[("pressure_advance", json!(0.04))]);
    let g = &out.text;
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    // G-code trybu (z rozwiniętą zmienną) przed G-code startowym, który widzi `imex_mode`.
    let mode = line_index(g, "SET_PRINT_MODE MODE=COPY ; 1").expect("mode G-code");
    let start = line_index(g, "G28 ; start copy 1 T1 used").expect("start G-code");
    assert!(mode < start);
    // (Tabela trybów jest też w zapisie konfiguracji na końcu pliku – sprawdzane polecenia.)
    assert!(!has_line(g, "SET_PRINT_MODE MODE=PRIMARY"));
    // Druga karetka: rozgrzanie, czekanie, PA i temperatura od drugiej warstwy – jawnie przez T1.
    assert!(g.contains("M104 T1 S"), "heat T1");
    assert!(g.contains("M109 T1 S"), "wait for T1");
    assert!(g.contains("SET_PRESSURE_ADVANCE ADVANCE=0.04 EXTRUDER=extruder1"));
    assert!(g.lines().any(|l| l.starts_with("M104 T1 S") && l.ends_with("; set IMEX tool temperature")));
    // Bez polecenia wyboru narzędzia (wybiera je tryb).
    assert!(!g.lines().any(|l| l.trim() == "T0" || l.trim() == "T1"));
}

#[test]
fn primary_mode_uses_one_carriage() {
    let out = idex("primary", (300.0, 100.0), &[]);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    assert!(has_line(&out.text, "SET_PRINT_MODE MODE=PRIMARY"));
    assert!(has_line(&out.text, "G28 ; start primary 0"));
    assert!(!has_line(&out.text, "G28 ; start primary 0 T1 used"));
    // Druga głowica nieużywana (poza komentarzami i zapisem konfiguracji).
    assert!(!out.text.lines().any(|l| !l.starts_with(';') && l.contains("T1")));
}

#[test]
fn unknown_mode_falls_back_to_primary_with_warning() {
    let out = idex("duplicate", (60.0, 100.0), &[]);
    assert!(out.warnings.iter().any(|w| w.contains("duplicate")), "{:?}", out.warnings);
    assert!(has_line(&out.text, "SET_PRINT_MODE MODE=PRIMARY"));
    assert!(!out.text.contains("M104 T1"));
}

#[test]
fn models_must_stay_in_the_primary_zone() {
    // Kopia: lewa połowa stołu (0–200 mm) – kostka na granicy wchodzi w strefę drugiej głowicy.
    let out = idex("copy", (190.0, 100.0), &[]);
    assert!(out.warnings.iter().any(|w| w.contains("cube") && w.contains("X 0–200 mm")), "{:?}", out.warnings);
    // Lustro: dodatkowo pas kolizji karetek 40 mm przy środku stołu (160–200 mm).
    let out = idex("mirror", (150.0, 100.0), &[]);
    assert!(out.warnings.iter().any(|w| w.contains("cube")), "{:?}", out.warnings);
    let out = idex("mirror", (100.0, 100.0), &[]);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    // Wieloliniowy G-code trybu (`\n` w wierszu tabeli).
    assert!(out.text.contains("SET_PRINT_MODE MODE=MIRROR\nM400\n"));
}

#[test]
fn multicolor_is_refused_in_parallel_modes() {
    let cfg = config(
        "test.idex",
        &["generic.filament.pla", "generic.filament.petg"],
        &[("imex_parallel_mode", json!("copy")), ("wall_filament", json!(2))],
    );
    let mesh = cube((60.0, 100.0), 4.0);
    let result = slicer::slice(&mesh, &cfg).unwrap();
    let out = gcode::generate(&result, &cfg, &job(&[("cube", &mesh)]));
    assert!(out.warnings.iter().any(|w| w.contains("Multi-colour")), "{:?}", out.warnings);
}

#[test]
fn firmware_managed_zones_center_the_primary_zone_on_origin() {
    let plain = idex("copy", (60.0, 100.0), &[]);
    let fw = idex("copy", (60.0, 100.0), &[("imex_firmware_managed_zones", json!(true))]);
    let (a, b) = (extrude_x_range(&plain.text), extrude_x_range(&fw.text));
    // Strefa główna 0–200 mm: środek X = 100 mm trafia w 0.
    assert!((b.0 - (a.0 - 100.0)).abs() < 0.01 && (b.1 - (a.1 - 100.0)).abs() < 0.01, "{a:?} {b:?}");
    // W trybie głównym bez przesunięcia.
    let p1 = idex("primary", (60.0, 100.0), &[]);
    let p2 = idex("primary", (60.0, 100.0), &[("imex_firmware_managed_zones", json!(true))]);
    assert_eq!(extrude_x_range(&p1.text), extrude_x_range(&p2.text));
}

#[test]
fn extruder_offset_shifts_gcode_coordinates() {
    let run = |offset: &str| {
        let cfg = config("creality.k1.0.4", &["generic.filament.pla"], &[("extruder_offset", json!(offset))]);
        let mesh = cube((100.0, 100.0), 2.0);
        let result = slicer::slice(&mesh, &cfg).unwrap();
        (gcode::generate(&result, &cfg, &job(&[])).text, result)
    };
    let (a, ra) = run("0x0");
    let (b, _) = run("1.5x-2");
    // Orca `point_to_gcode`: G-code = punkt − przesunięcie ekstrudera.
    let (xa, xb) = (extrude_x_range(&a), extrude_x_range(&b));
    assert!((xb.0 - (xa.0 - 1.5)).abs() < 0.002 && (xb.1 - (xa.1 - 1.5)).abs() < 0.002, "{xa:?} {xb:?}");
    let y = |t: &str| {
        t.lines()
            .filter(|l| l.starts_with("G1 X") && l.contains(" E"))
            .map(|l| l.split_whitespace().nth(2).unwrap()[1..].parse::<f64>().unwrap())
            .fold(f64::MIN, f64::max)
    };
    assert!((y(&b) - (y(&a) + 2.0)).abs() < 0.002);
    // Ścieżki podglądu zostają we współrzędnych modelu.
    assert!(ra.layers.iter().flat_map(|l| &l.paths).all(|p| p.points.iter().all(|q| core_geom::unscaled(q.x) > 90.0)));
}

#[test]
fn filaments_must_stay_within_their_extruder_reach() {
    let run = |at: (f64, f64), h: f64| {
        let cfg = config(
            "test.dual",
            &["generic.filament.pla", "generic.filament.petg"],
            &[("extruder", json!(2)), ("skirt_loops", json!(0)), ("brim_type", json!("none"))],
        );
        let mesh = cube(at, h);
        let result = slicer::slice(&mesh, &cfg).unwrap();
        gcode::generate(&result, &cfg, &job(&[])).warnings
    };
    // Prawa głowica (filament 2) nie sięga X < 25 mm.
    let w = run((10.0, 100.0), 4.0);
    assert!(w.iter().any(|w| w.contains("Filament 2") && w.contains("X 25–350 mm")), "{w:?}");
    assert!(run((150.0, 100.0), 4.0).is_empty());
    // … ani powyżej 8 mm.
    let w = run((150.0, 100.0), 12.0);
    assert!(w.iter().any(|w| w.contains("Filament 2") && w.contains("8 mm")), "{w:?}");
}
