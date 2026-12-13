// SPDX-License-Identifier: AGPL-3.0-or-later
//! Kostka → cięcie → G-code na presetach z katalogu `profiles/`.

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::Vec3;
use mesh::TriangleMesh;

fn cube(size: f64, at: (f64, f64)) -> TriangleMesh {
    let p = |x: f64, y: f64, z: f64| Vec3::new(at.0 + x * size, at.1 + y * size, z * size);
    let v = [
        p(0., 0., 0.),
        p(1., 0., 0.),
        p(1., 1., 0.),
        p(0., 1., 0.),
        p(0., 0., 1.),
        p(1., 0., 1.),
        p(1., 1., 1.),
        p(0., 1., 1.),
    ];
    let quads = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]];
    TriangleMesh::from_triangle_soup(
        quads.iter().flat_map(|q| [[v[q[0]], v[q[1]], v[q[2]]], [v[q[0]], v[q[2]], v[q[3]]]]),
    )
}

fn config(printer: &str, set: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
    assert!(lib.load_dir(&dir, Origin::System).is_empty());
    let mut sel = Selection::new(printer, &["generic.filament.pla"], Some("generic.process.0.20.0.4"));
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: set.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
    });
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

fn job() -> gcode::JobInfo {
    gcode::JobInfo { printer: "test".into(), filament: "PLA".into(), process: "0.20".into(), ..Default::default() }
}

#[test]
fn solid_cube_uses_about_its_volume_of_filament() {
    // 100% wypełnienia: zużyty filament ≈ objętość kostki.
    let cfg = config("creality.k1.0.4", &[("sparse_infill_density", serde_json::json!(100))]);
    let mesh = cube(20.0, (100.0, 100.0));
    let result = slicer::slice(&mesh, &cfg).unwrap();
    assert_eq!(result.layers.len(), 100);
    let out = gcode::generate(&result, &cfg, &job());
    let volume = 8.0; // cm³
    let ratio = out.stats.filament_cm3 / volume;
    assert!((0.9..1.1).contains(&ratio), "filament {:.2} cm³ / kostka {volume} cm³", out.stats.filament_cm3);
    assert!(out.stats.time_s > 60.0);
}

#[test]
fn gcode_structure() {
    let cfg = config("prusa.mk4s.0.4", &[]);
    let mesh = cube(20.0, (100.0, 90.0));
    let result = slicer::slice(&mesh, &cfg).unwrap();
    let out = gcode::generate(&result, &cfg, &job());
    let g = &out.text;
    assert_eq!(g.matches(";LAYER_CHANGE").count(), 100);
    for needle in [
        "M190 S60",
        "M109 S215",
        "M83",
        ";TYPE:External perimeter",
        ";TYPE:Perimeter",
        ";TYPE:Internal infill",
        ";TYPE:Solid infill",
        ";TYPE:Top solid infill",
        ";TYPE:Skirt/Brim",
        "M106",
        "; estimated printing time",
    ] {
        assert!(g.contains(needle), "brak `{needle}`");
    }
    // Wszystkie ruchy w granicach stołu, Z rośnie.
    let mut last_z = 0.0f64;
    for line in g.lines().filter(|l| l.starts_with("G0 ") || l.starts_with("G1 ")) {
        for w in line.split_whitespace() {
            let val = |s: &str| s[1..].parse::<f64>().unwrap();
            match w.as_bytes()[0] {
                b'X' => assert!((0.0..=250.0).contains(&val(w)), "{line}"),
                b'Y' => assert!((0.0..=210.0).contains(&val(w)), "{line}"),
                b'Z' => last_z = last_z.max(val(w)),
                _ => {}
            }
        }
    }
    assert!((last_z - 20.0).abs() < 0.5, "{last_z}");
    assert!(out.warnings.iter().all(|w| !w.contains("szablon")), "{:?}", out.warnings);
    // Dane dla podglądu: prędkość każdej ścieżki, czasy typów linii sumują się do całości.
    assert_eq!(out.path_speeds.len(), result.layers.len());
    for (speeds, layer) in out.path_speeds.iter().zip(&result.layers) {
        assert_eq!(speeds.len(), layer.paths.len());
    }
    let parts: f64 = out.stats.roles.iter().map(|r| r.time_s).sum::<f64>() + out.stats.travel_s;
    assert!((parts - out.stats.time_s).abs() < 1e-6 * out.stats.time_s.max(1.0));
    let fil: f64 = out.stats.roles.iter().map(|r| r.filament_mm).sum();
    assert!((fil - out.stats.filament_mm).abs() < 1e-6 * out.stats.filament_mm);
}

#[test]
fn klipper_macro_start_skips_auto_heating() {
    let cfg = config("creality.k1.0.4", &[]);
    let result = slicer::slice(&cube(10.0, (100.0, 100.0)), &cfg).unwrap();
    let out = gcode::generate(&result, &cfg, &job());
    assert!(out.text.contains("START_PRINT EXTRUDER_TEMP=215 BED_TEMP=60"), "szablon z formułą + wartość");
    assert!(!out.text.contains("M190"), "makro START_PRINT samo grzeje");
}

#[test]
fn deterministic_output() {
    let cfg = config("bambu.a1.0.4", &[("seam_position", serde_json::json!("random"))]);
    let mesh = cube(15.0, (120.0, 120.0));
    let a = gcode::generate(&slicer::slice(&mesh, &cfg).unwrap(), &cfg, &job()).text;
    let b = gcode::generate(&slicer::slice(&mesh, &cfg).unwrap(), &cfg, &job()).text;
    // Pierwsza linia zawiera datę wygenerowania.
    let body = |s: &str| s.split_once('\n').unwrap().1.to_string();
    assert_eq!(body(&a), body(&b));
}

#[test]
fn outside_bed_is_rejected() {
    let cfg = config("creality.k1.0.4", &[]);
    let err = slicer::slice(&cube(20.0, (210.0, 10.0)), &cfg).unwrap_err();
    assert!(matches!(err, slicer::SliceError::OutsideBed(_)));
}

/// Metadane czytane przez Moonrakera (te same wzorce co jego parser PrusaSlicera),
/// miniatury, definicje obiektów dla KAMP / anulowania i licznik warstw Klippera.
#[test]
fn klipper_metadata_objects_and_thumbnails() {
    let cfg = config("creality.k1max.0.4", &[]);
    let a = cube(10.0, (100.0, 100.0));
    let b = cube(10.0, (130.0, 100.0));
    let mut plate = a.clone();
    let base = plate.vertices.len() as u32;
    plate.vertices.extend(b.vertices.iter().copied());
    plate.triangles.extend(b.triangles.iter().map(|t| t.map(|i| i + base)));
    let result = slicer::slice(&plate, &cfg).unwrap();
    let job = gcode::JobInfo {
        objects: vec![
            gcode::objects::ObjectInfo::from_mesh("kostka A.stl", &a),
            gcode::objects::ObjectInfo::from_mesh("kostka B.stl", &b),
        ],
        mesh: Some(std::sync::Arc::new(plate)),
        ..job()
    };
    let g = gcode::generate(&result, &cfg, &job).text;
    let first = g.lines().next().unwrap();
    assert!(first.starts_with("; generated by Slicer ") && first.contains(" on ") && first.contains(" at "), "{first}");
    // Moonraker ≥ 0.9.3+: ogólny wzorzec „generated by … on data at czas” (nazwa = Slicer);
    // starsze (K1): tylko znane nazwy – wzorzec `PrusaSlicer\s(.*)\son` musi się dopasować w nagłówku.
    let old = g.lines().take(5).find(|l| l.contains("PrusaSlicer ") && l.contains(" on ")).expect("linia zgodności");
    assert_eq!(old, "; metadata format: PrusaSlicer compatible on Slicer 0.1.0");
    assert!(g.contains("; extruder_colour = "));
    for needle in [
        "; thumbnail begin 96x96 ",
        "; thumbnail begin 300x300 ",
        "; estimated printing time (normal mode) = ",
        "; filament used [mm] = ",
        "; total filament used [g] = ",
        "; total layers count = 50",
        "; max_z_height: 10",
        "; layer_height = 0.2",
        "; first_layer_height = 0.2",
        "; nozzle_diameter = 0.4",
        "; filament_type = PLA",
        "; first_layer_temperature = 215",
        "; first_layer_bed_temperature = 60",
        "EXCLUDE_OBJECT_DEFINE NAME=kostka_A.stl CENTER=105.000,105.000 POLYGON=[[100.000,100.000],",
        "EXCLUDE_OBJECT_DEFINE NAME=kostka_B.stl",
        "SET_PRINT_STATS_INFO TOTAL_LAYER=50",
        "SET_PRINT_STATS_INFO CURRENT_LAYER=50",
    ] {
        assert!(g.contains(needle), "brak `{needle}`");
    }
    // Definicje przed makrem START_PRINT (KAMP liczy z nich siatkę i Smart Park).
    assert!(g.find("EXCLUDE_OBJECT_DEFINE").unwrap() < g.find("START_PRINT").unwrap());
    // Każda warstwa drukuje oba obiekty w parach START/END.
    assert_eq!(g.matches("EXCLUDE_OBJECT_START NAME=kostka_A.stl").count(), 50);
    assert_eq!(g.matches("EXCLUDE_OBJECT_START").count(), g.matches("EXCLUDE_OBJECT_END").count());
    // Skirt poza obiektami.
    let skirt = g.find(";TYPE:Skirt/Brim").unwrap();
    let before = &g[..skirt];
    assert_eq!(before.matches("EXCLUDE_OBJECT_START").count(), before.matches("EXCLUDE_OBJECT_END").count());
}

#[test]
fn marlin_labels_with_m486_and_prusa_qoi_thumbnails() {
    let cfg = config("prusa.mk4s.0.4", &[]);
    let a = cube(10.0, (100.0, 90.0));
    let result = slicer::slice(&a, &cfg).unwrap();
    let job = gcode::JobInfo {
        objects: vec![gcode::objects::ObjectInfo::from_mesh("A", &a)],
        mesh: Some(std::sync::Arc::new(a)),
        ..job()
    };
    let g = gcode::generate(&result, &cfg, &job).text;
    assert!(g.contains("; thumbnail_QOI begin 16x16 "));
    assert!(g.contains("; thumbnail begin 300x300 "));
    assert!(g.contains("M486 T1") && g.contains("M486 S0 A\"A\"") && g.contains("M486 S-1"));
    assert!(!g.contains("EXCLUDE_OBJECT"));
}
