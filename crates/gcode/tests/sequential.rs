// SPDX-License-Identifier: AGPL-3.0-or-later
//! Druk po obiekcie (`print_sequence = by_object`): kolejność warstw, przejazdy między obiektami,
//! pierwsza warstwa każdego obiektu, skirt, kolizje.

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::{Vec3, unscaled};
use mesh::TriangleMesh;
use serde_json::json;
use slicer::{Role, SliceError, SliceObject};

fn cube(size: f64, height: f64, at: (f64, f64)) -> TriangleMesh {
    mesh::primitives::cuboid(Vec3::new(at.0, at.1, 0.0), Vec3::new(size, size, height))
}

fn config(set: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    let mut sel = Selection::new("prusa.mk4s.0.4", &["generic.filament.pla"], Some("generic.process.0.20.0.4"));
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: set.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        extruder: None,
    });
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

fn by_object(extra: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    let mut set = vec![
        ("print_sequence", json!("by_object")),
        ("nozzle_temperature_initial_layer", json!(220)),
        ("nozzle_temperature", json!(210)),
        ("skirt_loops", json!(1)),
    ];
    set.extend(extra.iter().cloned());
    config(&set)
}

fn objects<'a>(meshes: &'a [TriangleMesh]) -> Vec<SliceObject<'a>> {
    meshes
        .iter()
        .map(|m| SliceObject { mesh: m, config: None, ranges: vec![], paint: None, layer_profile: None })
        .collect()
}

fn slice(meshes: &[TriangleMesh], names: &[&str], cfg: &ResolvedConfig) -> Result<slicer::SliceResult, SliceError> {
    slicer::slice_named_with_progress(&objects(meshes), names, cfg, &|_, _| {})
}

fn job(meshes: &[TriangleMesh], names: &[&str]) -> gcode::JobInfo {
    gcode::JobInfo {
        objects: meshes.iter().zip(names).map(|(m, n)| gcode::objects::ObjectInfo::from_mesh(n, m)).collect(),
        ..Default::default()
    }
}

/// Z kolejnych ruchów G-code (`G0/G1 … Z…`) z numerem linii.
fn z_moves(g: &str) -> Vec<(usize, f64)> {
    g.lines()
        .enumerate()
        .filter(|(_, l)| l.starts_with("G1 ") || l.starts_with("G0 "))
        .filter_map(|(i, l)| {
            let z = l.split_whitespace().find_map(|w| w.strip_prefix('Z'))?;
            Some((i, z.parse().ok()?))
        })
        .collect()
}

#[test]
fn two_cubes_print_one_after_another() {
    let meshes = [cube(20.0, 10.0, (60.0, 100.0)), cube(20.0, 6.0, (150.0, 100.0))];
    let names = ["A", "B"];
    let cfg = by_object(&[("printing_by_object_gcode", json!("; between {current_object_idx} {layer_num} {layer_z}"))]);
    let r = slice(&meshes, &names, &cfg).unwrap();
    // Wszystkie warstwy A, potem wszystkie B; numery warstw od 0 dla każdego obiektu.
    let objs: Vec<Option<usize>> = r.layers.iter().map(|l| l.object).collect();
    let na = objs.iter().filter(|o| **o == Some(0)).count();
    let nb = objs.iter().filter(|o| **o == Some(1)).count();
    assert_eq!(na + nb, r.layers.len());
    assert!(objs[..na].iter().all(|o| *o == Some(0)) && objs[na..].iter().all(|o| *o == Some(1)));
    assert_eq!((na, nb), (50, 30));
    assert_eq!(r.layers[na].index, 0);
    assert!((r.layers[na].z - r.layers[0].z).abs() < 1e-9);
    // Ścieżki warstw A tylko po lewej, B tylko po prawej.
    for l in &r.layers {
        let right = l.object == Some(1);
        for p in l.paths.iter().filter(|p| p.points.len() >= 2) {
            assert_eq!(unscaled(p.points[0].x) > 110.0, right, "{:?} at layer {}", p.role, l.index);
        }
    }

    let out = gcode::generate(&r, &cfg, &job(&meshes, &names));
    let g = &out.text;
    assert_eq!(g.matches(";LAYER_CHANGE").count(), 80);
    assert_eq!(out.stats.layers, 80);
    // Przejście: podniesienie nad A (10 mm + co najmniej 1 mm), przejazd, zejście na 1. warstwę B.
    let at = g.find(";PRINT_NEXT_OBJECT").expect("transition");
    let line_no = g[..at].lines().count();
    let zs = z_moves(g);
    let lift = zs.iter().find(|(i, _)| *i >= line_no).unwrap();
    assert!(lift.1 >= 11.0 - 1e-6, "lift to {}", lift.1);
    let travel = g[at..].lines().find(|l| l.starts_with("G0 X")).unwrap();
    let x: f64 = travel.split_whitespace().find_map(|w| w.strip_prefix('X')).unwrap().parse().unwrap();
    assert!(x > 140.0, "{travel}");
    let travel_line = line_no + g[at..].lines().position(|l| l.starts_with("G0 X")).unwrap();
    let down = zs.iter().find(|(i, _)| *i > travel_line).unwrap();
    assert!((down.1 - r.layers[na].z).abs() < 0.01, "first layer of B at {}", down.1);
    // Nigdy nie schodzi w dół przed przejazdem nad B.
    assert!(zs.iter().filter(|(i, _)| *i > lift.0 && *i < travel_line).all(|(_, z)| *z >= lift.1 - 1e-6));
    // G-code między obiektami ze zmiennymi; temperatura pierwszej warstwy przed B, potem zwykła.
    assert!(g.contains("; between 1 50 10"), "{}", &g[at..at + 600]);
    let before_b = &g[at..];
    let t220 = before_b.find("M104 S220").expect("first layer temperature for B");
    let t210 = before_b.find("M104 S210").expect("normal temperature on B's second layer");
    assert!(t220 < t210);
    // Pierwsza warstwa B z prędkością pierwszej warstwy (jak pierwsza warstwa A).
    let speeds_a = &out.path_speeds[0];
    let speeds_b = &out.path_speeds[na];
    let max = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    assert!((max(speeds_a) - max(speeds_b)).abs() < 1e-6, "{} vs {}", max(speeds_a), max(speeds_b));
    assert!(max(&out.path_speeds[na + 5]) > max(speeds_b));
    // Postęp M73 rośnie przez cały wydruk.
    let pct: Vec<u32> =
        g.lines().filter_map(|l| l.strip_prefix("M73 P")?.split_whitespace().next()?.parse().ok()).collect();
    assert!(pct.len() >= 80 && pct.windows(2).all(|w| w[0] <= w[1]), "{pct:?}");
    // Najwyższa warstwa to A, choć drukowana pierwsza.
    assert!(g.contains("; max_z_height: 10"));
}

#[test]
fn combined_skirt_goes_around_all_objects_with_the_first() {
    let meshes = [cube(20.0, 4.0, (60.0, 100.0)), cube(20.0, 4.0, (150.0, 100.0))];
    let r = slice(&meshes, &["A", "B"], &by_object(&[])).unwrap();
    let skirt_x = |l: &slicer::LayerToolpaths| -> Option<(f64, f64)> {
        let xs: Vec<f64> =
            l.paths.iter().filter(|p| p.role == Role::Skirt).flat_map(|p| &p.points).map(|q| unscaled(q.x)).collect();
        (!xs.is_empty()).then(|| xs.iter().fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(*x), b.max(*x))))
    };
    let first_b = r.layers.iter().position(|l| l.object == Some(1)).unwrap();
    let (x0, x1) = skirt_x(&r.layers[0]).expect("skirt");
    assert!(x0 < 60.0 && x1 > 170.0, "{x0}..{x1}");
    assert!(skirt_x(&r.layers[first_b]).is_none());

    // Skirt każdego obiektu osobno.
    let r = slice(&meshes, &["A", "B"], &by_object(&[("skirt_type", json!("perobject"))])).unwrap();
    let first_b = r.layers.iter().position(|l| l.object == Some(1)).unwrap();
    let (a0, a1) = skirt_x(&r.layers[0]).unwrap();
    let (b0, b1) = skirt_x(&r.layers[first_b]).unwrap();
    assert!(a0 < 60.0 && a1 > 80.0 && a1 < 100.0, "{a0}..{a1}");
    assert!(b0 > 130.0 && b0 < 150.0 && b1 > 170.0, "{b0}..{b1}");
}

#[test]
fn objects_too_close_or_too_tall_are_rejected() {
    // 25 mm między kostkami < promień głowicy 40 mm.
    let close = [cube(20.0, 10.0, (60.0, 100.0)), cube(20.0, 10.0, (105.0, 100.0))];
    match slice(&close, &["Left", "Right"], &by_object(&[])) {
        Err(SliceError::Sequential(msg)) => assert!(msg.contains("Right") && msg.contains("too close"), "{msg}"),
        other => panic!("{:?}", other.map(|r| r.layers.len())),
    }
    // Większy odstęp głowicy z ustawień.
    let ok = [cube(20.0, 10.0, (40.0, 100.0)), cube(20.0, 10.0, (150.0, 100.0))];
    assert!(slice(&ok, &["A", "B"], &by_object(&[])).is_ok());
    assert!(matches!(
        slice(&ok, &["A", "B"], &by_object(&[("extruder_clearance_radius", json!(100))])),
        Err(SliceError::Sequential(_))
    ));

    // Wyższy niż prowadnica (40 mm) w tym samym pasie Y: drukowany po drugim obiekcie.
    let cfg = by_object(&[("extruder_clearance_height_to_rod", json!(30))]);
    let tall_first = [cube(20.0, 40.0, (40.0, 100.0)), cube(20.0, 10.0, (150.0, 100.0))];
    let r = slice(&tall_first, &["Tall", "Low"], &cfg).unwrap();
    assert_eq!(r.layers.first().unwrap().object, Some(1));
    assert_eq!(r.layers.last().unwrap().object, Some(0));
    assert!(r.warnings.iter().any(|w| w.contains("Tall")), "{:?}", r.warnings);
    // Dwa wysokie – tylko ostatni może przekroczyć wysokość prowadnicy.
    let both = [cube(20.0, 40.0, (40.0, 100.0)), cube(20.0, 40.0, (150.0, 100.0))];
    match slice(&both, &["T1", "T2"], &cfg) {
        Err(SliceError::Sequential(msg)) => assert!(msg.contains("T1") && msg.contains("too tall"), "{msg}"),
        other => panic!("{:?}", other.map(|r| r.layers.len())),
    }
}

#[test]
fn single_object_and_by_layer_are_unchanged() {
    let one = [cube(20.0, 10.0, (100.0, 100.0))];
    let seq = slice(&one, &["A"], &by_object(&[])).unwrap();
    let plain = slicer::slice(&one[0], &by_object(&[("print_sequence", json!("by_layer"))])).unwrap();
    assert_eq!(seq.layers, plain.layers);
    assert!(seq.layers.iter().all(|l| l.object.is_none()));
    // Druk warstwami: warstwy wspólne, bez obiektu.
    let two = [cube(20.0, 10.0, (60.0, 100.0)), cube(20.0, 6.0, (150.0, 100.0))];
    let r = slice(&two, &["A", "B"], &by_object(&[("print_sequence", json!("by_layer"))])).unwrap();
    assert_eq!(r.layers.len(), 50);
    assert!(r.layers.iter().all(|l| l.object.is_none()));
}

#[test]
fn prime_tower_is_dropped_with_a_warning() {
    let meshes = [cube(20.0, 4.0, (60.0, 100.0)), cube(20.0, 4.0, (150.0, 100.0))];
    let mut lib = PresetLibrary::new();
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    let mut sel = Selection::new(
        "prusa.mk4s.0.4",
        &["generic.filament.pla", "generic.filament.pla"],
        Some("generic.process.0.20.0.4"),
    );
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: [("print_sequence".to_string(), json!("by_object")), ("enable_prime_tower".to_string(), json!(true))]
            .into_iter()
            .collect(),
        extruder: None,
    });
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    let r = slice(&meshes, &["A", "B"], &cfg).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("prime tower")), "{:?}", r.warnings);
    assert!(r.layers.iter().flat_map(|l| &l.paths).all(|p| p.role != Role::WipeTower));
}
