// SPDX-License-Identifier: AGPL-3.0-or-later
//! Testy regresji G-code („golden”): modele generowane w kodzie, cięte na presetach systemowych.
//! Zamiast porównywać tekst bajt po bajcie porównujemy streszczenie (wysokości warstw, ekstruzja
//! na typ linii, przejazdy, retrakcje, czas, filament, obrys) z migawkami w `tests/golden/*.json`
//! z tolerancją 0.5%. Każdy wynik przechodzi też walidator struktury G-code.
//!
//! Aktualizacja migawek po zamierzonej zmianie:
//! `PLYLINE_UPDATE_GOLDEN=1 cargo test -p gcode --test golden`

mod support;

use config::ResolvedConfig;
use core_geom::Vec3;
use mesh::TriangleMesh;
use mesh::primitives::{cuboid, cylinder, merge, prism};
use serde_json::{Value, json};
use support::{BedVolume, check_snapshot, config, summarize, validate};

const PLA: &[&str] = &["generic.filament.pla"];

fn job(objects: &[(&str, &TriangleMesh)]) -> gcode::JobInfo {
    gcode::JobInfo {
        printer: "golden".into(),
        filament: "PLA".into(),
        process: "0.20".into(),
        objects: objects.iter().map(|(n, m)| gcode::objects::ObjectInfo::from_mesh(n, m)).collect(),
        mesh: None,
        layer_actions: Vec::new(),
    }
}

/// Najdłuższa retrakcja spośród filamentów (dla walidatora).
fn max_retract(cfg: &ResolvedConfig) -> f64 {
    (0..cfg.extruders.max(1))
        .filter_map(|i| cfg.get_for("retraction_length", i).and_then(|e| e.value.as_f64()))
        .fold(0.0, f64::max)
}

/// Cięcie → G-code → walidacja → porównanie streszczenia z migawką.
fn run(name: &str, cfg: &ResolvedConfig, result: slicer::SliceResult, job: &gcode::JobInfo) {
    let out = gcode::generate(&result, cfg, job);
    let errors = validate(&out.text, &BedVolume::from_config(cfg), result.layers.len(), max_retract(cfg));
    assert!(errors.is_empty(), "{name}: invalid G-code:\n  {}", errors.join("\n  "));
    let mut summary = summarize(&out.text, &out.stats);
    // Wynik cięcia, niezależnie od tekstu G-code.
    summary["slice_warnings"] = json!(result.warnings.len());
    check_snapshot(name, &summary);
}

fn single(name: &str, printer: &str, set: &[(&str, Value)], mesh: &TriangleMesh) {
    let cfg = config(printer, PLA, set);
    let result = slicer::slice(mesh, &cfg).unwrap();
    run(name, &cfg, result, &job(&[]));
}

fn cube20(at: (f64, f64)) -> TriangleMesh {
    cuboid(Vec3::new(at.0, at.1, 0.0), Vec3::new(20.0, 20.0, 20.0))
}

/// Kostka 20 mm na trzech drukarkach (Klipper, Prusa, Bambu).
#[test]
fn cube_creality_k1() {
    single("cube_creality_k1", "creality.k1.0.4", &[], &cube20((100.0, 100.0)));
}

#[test]
fn cube_prusa_mk4s() {
    single("cube_prusa_mk4s", "prusa.mk4s.0.4", &[], &cube20((115.0, 95.0)));
}

#[test]
fn cube_bambu_a1() {
    single("cube_bambu_a1", "bambu.a1.0.4", &[], &cube20((118.0, 118.0)));
}

/// Walec z wypełnieniem gyroid i brimem.
#[test]
fn cylinder_gyroid_brim() {
    single(
        "cylinder_gyroid_brim",
        "creality.k1.0.4",
        &[
            ("sparse_infill_pattern", json!("gyroid")),
            ("sparse_infill_density", json!(15)),
            ("brim_type", json!("outer")),
            ("brim_width", json!(4)),
        ],
        &cylinder((110.0, 110.0), 12.0, 15.0, 96),
    );
}

/// Tryb wazy: jeden obwód, Z rośnie płynnie, bez retrakcji.
#[test]
fn cylinder_spiral_vase() {
    single(
        "cylinder_spiral_vase",
        "creality.k1.0.4",
        &[("spiral_mode", json!(true))],
        &cylinder((110.0, 110.0), 15.0, 12.0, 128),
    );
}

/// Kolumna z szeroką płytą na górze (nawis 10 mm z każdej strony) – podpory zwykłe.
fn mushroom(at: (f64, f64)) -> TriangleMesh {
    let (x, y) = at;
    merge([
        &cuboid(Vec3::new(x + 10.0, y, 0.0), Vec3::new(10.0, 10.0, 10.0)),
        &cuboid(Vec3::new(x, y, 10.0), Vec3::new(30.0, 10.0, 3.0)),
    ])
}

#[test]
fn overhang_normal_supports() {
    single("overhang_normal_supports", "prusa.mk4s.0.4", &[("enable_support", json!(true))], &mushroom((100.0, 90.0)));
}

#[test]
fn overhang_tree_supports() {
    single(
        "overhang_tree_supports",
        "creality.k1.0.4",
        &[("enable_support", json!(true)), ("support_type", json!("tree"))],
        &mushroom((100.0, 100.0)),
    );
}

/// Dwa filary i płyta między nimi – most bez podpór.
#[test]
fn bridge() {
    let (x, y) = (100.0, 100.0);
    let mesh = merge([
        &cuboid(Vec3::new(x, y, 0.0), Vec3::new(5.0, 10.0, 8.0)),
        &cuboid(Vec3::new(x + 25.0, y, 0.0), Vec3::new(5.0, 10.0, 8.0)),
        &cuboid(Vec3::new(x, y, 8.0), Vec3::new(30.0, 10.0, 2.0)),
    ]);
    single("bridge", "creality.k1.0.4", &[], &mesh);
}

/// Cienka ścianka 0.3 mm i klin 0.2 → 1.2 mm: linia środkowa i wypełnianie szczelin.
#[test]
fn thin_walls() {
    let mesh = merge([
        &prism(&[(100.0, 100.0), (130.0, 100.0), (130.0, 100.3), (100.0, 100.3)], 0.0, 5.0),
        &prism(&[(100.0, 109.9), (130.0, 109.4), (130.0, 110.6), (100.0, 110.1)], 0.0, 5.0),
    ]);
    single("thin_walls", "creality.k1.0.4", &[], &mesh);
}

/// Trzy obiekty na K1 Max (etykiety EXCLUDE_OBJECT), jeden z własnymi ustawieniami.
#[test]
fn multi_object_per_object_settings() {
    let a = cuboid(Vec3::new(80.0, 120.0, 0.0), Vec3::new(15.0, 15.0, 12.0));
    let b = cuboid(Vec3::new(120.0, 120.0, 0.0), Vec3::new(15.0, 15.0, 12.0));
    let c = cylinder((170.0, 127.5), 8.0, 18.0, 64);
    let cfg = config("creality.k1max.0.4", PLA, &[("sparse_infill_density", json!(15))]);
    let dense = config("creality.k1max.0.4", PLA, &[("sparse_infill_density", json!(100)), ("wall_loops", json!(4))]);
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&dense), ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &c, config: None, ranges: vec![], paint: None, layer_profile: None },
    ];
    let result = slicer::slice_objects(&objs, &cfg).unwrap();
    run("multi_object_per_object_settings", &cfg, result, &job(&[("A", &a), ("B", &b), ("C", &c)]));
}

/// Dwa filamenty z wieżą czyszczącą.
#[test]
fn two_filaments_prime_tower() {
    let fils = ["generic.filament.pla", "generic.filament.petg"];
    let cfg = config("creality.k1.0.4", &fils, &[]);
    let second = config("creality.k1.0.4", &fils, &[("extruder", json!(2))]);
    let a = cuboid(Vec3::new(100.0, 100.0, 0.0), Vec3::new(10.0, 10.0, 6.0));
    let b = cuboid(Vec3::new(130.0, 100.0, 0.0), Vec3::new(10.0, 10.0, 6.0));
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&second), ranges: vec![], paint: None, layer_profile: None },
    ];
    let result = slicer::slice_objects(&objs, &cfg).unwrap();
    run("two_filaments_prime_tower", &cfg, result, &job(&[]));
}

/// Walidator wykrywa typowe błędy.
#[test]
fn validator_catches_broken_gcode() {
    let bed = BedVolume { x0: 0.0, y0: 0.0, x1: 200.0, y1: 200.0, z_max: 200.0, circle: None };
    let good = "M140 S60\nM109 S215\nG90\nM83\n;LAYER_CHANGE\n;Z:0.2\nG1 Z0.2\nG1 X10 Y10\nG1 X20 Y10 E1\n\
                G1 E-0.8\nG1 X30 Y30\nG1 E0.8\n;Z:0.4\nG1 Z0.4\nG1 X40 Y30 E1\n";
    assert_eq!(validate(good, &bed, 2, 1.0), Vec::<String>::new());
    let expect = |text: &str, what: &str| {
        let errors = validate(text, &bed, 2, 1.0);
        assert!(errors.iter().any(|e| e.contains(what)), "`{what}` not detected: {errors:?}");
    };
    expect(&good.replace("M109 S215\n", ""), "nozzle is heated");
    expect(&good.replace("M140 S60\n", ""), "bed temperature");
    expect(&good.replace(";Z:0.4", ";Z:0.1"), "layer Z does not increase");
    expect(&good.replace("X40 Y30", "X240 Y30"), "outside the bed");
    expect(&good.replace("G1 Z0.4", "G1 Z250"), "Z outside");
    expect(&good.replace("X40 Y30 E1", "X40 Y30 ENaN"), "NaN");
    expect(&good.replace("G1 E0.8\n", ""), "while retracted");
    expect(&good.replace("M83\n", ""), "before M82/M83");
    expect(&good.replace("M83", "M82\nG92 E5"), "non-zero");
    expect(&good.replace("G1 E-0.8", "G1 E-3"), "longer than");
    expect(&good.replace(";Z:0.4\n", ""), "expected 2");
}

/// Porównanie migawek: tolerancja względna i wykrywanie zmian struktury.
#[test]
fn snapshot_comparison_tolerance() {
    let a = json!({ "time_s": 1000.0, "roles": { "Perimeter": { "filament_mm": 200.0 } }, "layer_z": [0.2, 0.4] });
    let within = json!({ "time_s": 1004.0, "roles": { "Perimeter": { "filament_mm": 200.9 } }, "layer_z": [0.2, 0.4] });
    assert!(support::compare(&a, &within).is_empty());
    let off = json!({ "time_s": 1010.0, "roles": { "Perimeter": { "filament_mm": 200.0 } }, "layer_z": [0.2, 0.4] });
    assert_eq!(support::compare(&a, &off).len(), 1);
    let more_layers =
        json!({ "time_s": 1000.0, "roles": { "Perimeter": { "filament_mm": 200.0 } }, "layer_z": [0.2, 0.4, 0.6] });
    assert!(support::compare(&a, &more_layers)[0].contains("length"));
    let new_role = json!({ "time_s": 1000.0, "roles": { "Perimeter": { "filament_mm": 200.0 }, "Ironing": {} }, "layer_z": [0.2, 0.4] });
    assert!(support::compare(&a, &new_role)[0].contains("Ironing"));
}
