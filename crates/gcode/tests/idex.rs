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
            "imex_mode_names": "primary\ncopy\nmirror\nswap",
            "imex_mode_active_tools": "0:P\n0:P,1:C\n0:P,1:M\n1:P,0:C",
            "imex_mode_gcodes": "SET_PRINT_MODE MODE=PRIMARY\nSET_PRINT_MODE MODE=COPY ; {imex_mode_index}\nSET_PRINT_MODE MODE=MIRROR\\nM400\nSET_PRINT_MODE MODE=SWAP"
        }
    }))
    .unwrap();
    lib.add(idex, None).unwrap();
    // IQEX 2 × 2 (tył: T0, T1) z trybem wielokolorowym: T1 – narzędzie S na suwnicy głównej.
    let iqex: PresetFile = serde_json::from_value(json!({
        "schema": 1, "id": "test.iqex", "type": "printer", "name": "Test IQEX",
        "inherits": "creality.k1.0.4",
        "settings": {
            "extruder_count": 2, "single_extruder_multi_material": false,
            "bed_size_x": 400, "bed_size_y": 340,
            "is_imex": true, "imex_gantry_count": 2, "imex_tool_layout": "rear-left",
            "imex_mode_names": "primary\nmc",
            "imex_mode_active_tools": "0:P\n0:P,1:S,2:M,3:M",
            "imex_mode_gcodes": "SET_PRINT_MODE MODE=PRIMARY\nSET_PRINT_MODE MODE=MC"
        }
    }))
    .unwrap();
    lib.add(iqex, None).unwrap();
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

/// Kostka 20 mm w punkcie `at` na drukarce IDEX w trybie `mode`: sprawdzenie i G-code.
fn idex_run(
    mode: &str,
    at: (f64, f64),
    set: &[(&str, Value)],
    edit: impl Fn(&mut slicer::SliceResult),
) -> (Result<(), String>, gcode::GcodeOutput) {
    let mut set = set.to_vec();
    set.push(("imex_parallel_mode", json!(mode)));
    let cfg = config("test.idex", &["generic.filament.pla"], &set);
    let mesh = cube(at, 4.0);
    let mut result = slicer::slice(&mesh, &cfg).unwrap();
    edit(&mut result);
    let job = job(&[("cube", &mesh)]);
    (gcode::validate(&result, &cfg, &job), gcode::generate(&result, &cfg, &job))
}

/// G-code jednej kostki (wydruk dozwolony).
fn idex(mode: &str, at: (f64, f64), set: &[(&str, Value)]) -> gcode::GcodeOutput {
    let (ok, out) = idex_run(mode, at, set, |_| {});
    assert_eq!(ok, Ok(()));
    out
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
    // PA głowicy głównej z numerem głowicy; na końcu druga głowica wyłączona.
    assert!(g.contains("SET_PRESSURE_ADVANCE ADVANCE=0.04 EXTRUDER=extruder\n"));
    let end = g.find("M104 T1 S0 ; turn off IMEX tool").expect("T1 off");
    assert!(end > g.rfind("; set IMEX tool temperature").unwrap());
}

#[test]
fn secondary_head_follows_layer_temperature_and_pressure_advance() {
    let (ok, out) = idex_run("copy", (60.0, 100.0), &[("pressure_advance", json!(0.04))], |r| {
        for l in &mut r.layers[3..] {
            l.overrides.nozzle_temperature = Some(222.0);
            l.overrides.pressure_advance = Some(0.07);
        }
    });
    assert_eq!(ok, Ok(()));
    let g = &out.text;
    assert!(g.contains("M104 T1 S222 ; set IMEX tool temperature"), "temperature tower");
    assert!(g.contains("SET_PRESSURE_ADVANCE ADVANCE=0.07 EXTRUDER=extruder1"));
    assert!(g.contains("SET_PRESSURE_ADVANCE ADVANCE=0.07 EXTRUDER=extruder\n"));
}

#[test]
fn physical_extruder_map_names_heads_in_heater_pa_and_offset() {
    // Filament 1 prowadzony do T1 (`physical_extruder_map` [1, 0]), tryb z główną T1.
    let set = [
        ("physical_extruder_map", json!([1, 0])),
        ("extruder_offset", json!(["0x0", "2x0"])),
        ("pressure_advance", json!(0.04)),
    ];
    let (ok, out) = idex_run("swap", (260.0, 100.0), &set, |_| {});
    assert_eq!(ok, Ok(()));
    let g = &out.text;
    // Głowica główna T1: PA z jej numerem; pomocnicza T0 – grzanie, czekanie, PA, wyłączenie.
    assert!(g.contains("SET_PRESSURE_ADVANCE ADVANCE=0.04 EXTRUDER=extruder1"));
    for l in ["M104 T0 S", "M109 T0 S", "SET_PRESSURE_ADVANCE ADVANCE=0.04 EXTRUDER=extruder\n", "M104 T0 S0"] {
        assert!(g.contains(l), "{l}");
    }
    // Przesunięcie głowicy T1 (2 mm), nie filamentu 1.
    let (plain_ok, plain) = idex_run("swap", (260.0, 100.0), &set[..1], |_| {});
    assert_eq!(plain_ok, Ok(()));
    let (a, b) = (extrude_x_range(&plain.text), extrude_x_range(g));
    assert!((b.0 - (a.0 - 2.0)).abs() < 0.002, "{a:?} {b:?}");
    // Bez mapy filament 1 drukuje T0, a tryb prowadzi T1 – błąd.
    let (err, _) = idex_run("swap", (260.0, 100.0), &[], |_| {});
    assert!(err.unwrap_err().contains("T1"));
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
    let (err, _) = idex_run("copy", (190.0, 100.0), &[], |_| {});
    let err = err.unwrap_err();
    assert!(err.contains("cube") && err.contains("X 0–200 mm"), "{err}");
    // Lustro: dodatkowo pas kolizji karetek 40 mm przy środku stołu (160–200 mm).
    let (err, _) = idex_run("mirror", (150.0, 100.0), &[], |_| {});
    assert!(err.unwrap_err().contains("cube"));
    // Brim wchodzący w pas (sam model poza nim) – też błąd.
    let brim = [("brim_type", json!("outer")), ("brim_width", json!(8)), ("skirt_loops", json!(0))];
    let (err, _) = idex_run("mirror", (134.0, 100.0), &brim, |_| {});
    assert!(err.unwrap_err().contains("brim"));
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
    let err = gcode::validate(&result, &cfg, &job(&[("cube", &mesh)])).unwrap_err();
    assert!(err.contains("Multi-colour"), "{err}");
}

#[test]
fn multicolor_with_span_tool_changes_tools_like_orca() {
    let cfg = config(
        "test.iqex",
        &["generic.filament.pla", "generic.filament.petg"],
        &[("imex_parallel_mode", json!("mc")), ("wall_filament", json!(2))],
    );
    let mesh = cube((60.0, 250.0), 4.0);
    let result = slicer::slice(&mesh, &cfg).unwrap();
    let job = job(&[("cube", &mesh)]);
    assert_eq!(gcode::validate(&result, &cfg, &job), Ok(()));
    let g = gcode::generate(&result, &cfg, &job).text;
    // Zmiany narzędzia T0 ↔ T1 na suwnicy głównej; druga suwnica (T2, T3) bez zmian narzędzia.
    assert!(g.lines().any(|l| l.trim() == "T1"));
    assert!(!g.lines().any(|l| l.trim() == "T2" || l.trim() == "T3"));
    assert!(g.contains("M104 T2 S") && g.contains("M104 T3 S"));
}

#[test]
fn firmware_managed_zones_center_the_primary_zone_on_origin() {
    let plain = idex("copy", (60.0, 100.0), &[]);
    let fw = idex("copy", (60.0, 100.0), &[("imex_firmware_managed_zones", json!(true))]);
    let (a, b) = (extrude_x_range(&plain.text), extrude_x_range(&fw.text));
    // Strefa główna 0–200 mm: środek X = 100 mm trafia w 0.
    assert!((b.0 - (a.0 - 100.0)).abs() < 0.01 && (b.1 - (a.1 - 100.0)).abs() < 0.01, "{a:?} {b:?}");
    // EXCLUDE_OBJECT i obszar pierwszej warstwy w tym samym układzie (kostka 60–80 mm → −40…−20).
    assert!(fw.text.contains("EXCLUDE_OBJECT_DEFINE NAME=cube CENTER=-30.000,"), "exclude object");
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
fn bad_or_out_of_bed_extruder_offset_warns() {
    let run = |offset: &str, at: (f64, f64)| {
        let cfg = config("creality.k1.0.4", &["generic.filament.pla"], &[("extruder_offset", json!(offset))]);
        let mesh = cube(at, 2.0);
        let result = slicer::slice(&mesh, &cfg).unwrap();
        gcode::generate(&result, &cfg, &job(&[])).warnings
    };
    let w = run("abc", (100.0, 100.0));
    assert!(w.iter().any(|w| w.contains("XxY")), "{w:?}");
    // Kostka przy prawej krawędzi stołu 220 mm, przesunięcie −10 mm w X → poza stołem.
    let w = run("-10x0", (195.0, 100.0));
    assert!(w.iter().any(|w| w.contains("outside the bed")), "{w:?}");
    assert!(run("-10x0", (100.0, 100.0)).is_empty());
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

#[test]
fn concave_reach_area_is_checked_along_the_paths() {
    // Obszar z wcięciem od tyłu do Y = 150 mm między X 150 i 200: narożniki obrysu kostki
    // (165–185, 200–220) leżą w obszarze, środek kostki – we wcięciu.
    let area = "0x0,350x0,350x320,200x320,175x150,150x320,0x320";
    let cfg = config(
        "test.dual",
        &["generic.filament.pla"],
        &[("extruder_printable_area", json!([area, area])), ("skirt_loops", json!(0)), ("brim_type", json!("none"))],
    );
    let mesh = cuboid(Vec3::new(165.0, 200.0, 0.0), Vec3::new(20.0, 20.0, 2.0));
    let result = slicer::slice(&mesh, &cfg).unwrap();
    let w = gcode::generate(&result, &cfg, &job(&[])).warnings;
    assert!(w.iter().any(|w| w.contains("Filament 1")), "{w:?}");
}

/// Ruchy XY (`G0/G1 X… Y…`) od pierwszej warstwy do końca wydruku (bez G-code startowego
/// i końcowego).
fn print_xy(text: &str) -> Vec<(f64, f64)> {
    let from = line_index(text, ";LAYER_CHANGE").unwrap();
    let to = line_index(text, "M73 P100").unwrap_or(usize::MAX);
    let word = |l: &str, c: char| l.split_whitespace().find_map(|w| w.strip_prefix(c)?.parse::<f64>().ok());
    text.lines()
        .enumerate()
        .filter(|(i, l)| *i > from && *i < to && (l.starts_with("G0 ") || l.starts_with("G1 ")))
        .filter_map(|(_, l)| Some((word(l, 'X')?, word(l, 'Y')?)))
        .collect()
}

#[test]
fn copy_and_mirror_modes_print_object_by_object_in_the_primary_zone() {
    // Orca nie blokuje druku po obiekcie w trybach równoległych (`Print::validate`: tylko
    // strefy i wielokolorowość) – kolejne obiekty w strefie głównej głowicy.
    for mode in ["copy", "mirror"] {
        let set = [
            ("imex_parallel_mode", json!(mode)),
            ("print_sequence", json!("by_object")),
            ("end_move_away", json!(true)),
        ];
        let cfg = config("test.idex", &["generic.filament.pla"], &set);
        let (a, b) = (cube((20.0, 100.0), 4.0), cube((110.0, 100.0), 4.0));
        let objs: Vec<slicer::SliceObject> = [&a, &b]
            .iter()
            .map(|m| slicer::SliceObject { mesh: m, config: None, ranges: vec![], paint: None, layer_profile: None })
            .collect();
        let r = slicer::slice_named_with_progress(&objs, &["A", "B"], &cfg, &|_, _| {}).unwrap();
        assert!(r.layers.iter().any(|l| l.object == Some(1)), "printed object by object");
        let ab = job(&[("A", &a), ("B", &b)]);
        assert_eq!(gcode::validate(&r, &cfg, &ab), Ok(()), "{mode}");
        let out = gcode::generate(&r, &cfg, &ab);
        assert!(out.text.contains(";PRINT_NEXT_OBJECT") && out.text.contains(";END_MOVE_AWAY"), "{mode}");
        // Przejazdy między obiektami i zjazd na końcu – w strefie głównej, przed pasem kolizji.
        let limit = if mode == "mirror" { 160.0 } else { 200.0 };
        let xy = print_xy(&out.text);
        assert!(!xy.is_empty());
        assert!(xy.iter().all(|&(x, _)| (0.0..=limit).contains(&x)), "{mode}: {xy:?}");
        // Obiekt w strefie drugiej głowicy – błąd jak przy druku warstwami.
        let c = cube((250.0, 100.0), 4.0);
        let objs: Vec<slicer::SliceObject> = [&a, &c]
            .iter()
            .map(|m| slicer::SliceObject { mesh: m, config: None, ranges: vec![], paint: None, layer_profile: None })
            .collect();
        let r = slicer::slice_named_with_progress(&objs, &["A", "C"], &cfg, &|_, _| {}).unwrap();
        let err = gcode::validate(&r, &cfg, &job(&[("A", &a), ("C", &c)])).unwrap_err();
        assert!(err.contains('C'), "{err}");
    }
}
