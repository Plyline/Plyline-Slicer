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
        extruder: None,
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
    assert!(out.warnings.iter().all(|w| !w.contains("template")), "{:?}", out.warnings);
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
    assert!(
        first.starts_with("; generated by Plyline Slicer ") && first.contains(" on ") && first.contains(" at "),
        "{first}"
    );
    // Moonraker ≥ 0.9.3+: ogólny wzorzec „generated by … on data at czas” (nazwa = Plyline Slicer);
    // starsze (K1): tylko znane nazwy – wzorzec `PrusaSlicer\s(.*)\son` musi się dopasować w nagłówku.
    let old = g.lines().take(5).find(|l| l.contains("PrusaSlicer ") && l.contains(" on ")).expect("linia zgodności");
    assert_eq!(old, "; metadata format: PrusaSlicer compatible on Plyline Slicer 0.1.0");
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

/// Każdy wzór rzadkiego wypełnienia daje ścieżki i rozsądną ilość materiału względem siatki.
#[test]
fn all_sparse_patterns_print() {
    let mesh = cube(30.0, (100.0, 100.0));
    let fil = |pattern: &str| {
        let cfg = config(
            "creality.k1.0.4",
            &[("sparse_infill_pattern", serde_json::json!(pattern)), ("sparse_infill_density", serde_json::json!(20))],
        );
        let result = slicer::slice(&mesh, &cfg).unwrap();
        assert!(!result.warnings.iter().any(|w| w.contains("not supported")), "{pattern}: {:?}", result.warnings);
        let sparse: f64 = result.layers[40]
            .paths
            .iter()
            .filter(|p| p.role == slicer::Role::SparseInfill)
            .map(|p| p.length_mm())
            .sum();
        (sparse, gcode::generate(&result, &cfg, &job()).stats.filament_mm)
    };
    let (grid, grid_total) = fil("grid");
    for pattern in ["lines", "cubic", "gyroid", "honeycomb"] {
        let (len, _) = fil(pattern);
        // Ta sama gęstość ⇒ podobna długość linii na warstwie (±35%).
        assert!((len / grid - 1.0).abs() < 0.35, "{pattern}: {len:.0} mm vs grid {grid:.0} mm");
    }
    // Lightning: kostka ma górę tylko na szczycie – w środku wysokości prawie nic, całość mniej niż grid.
    let (mid, total) = fil("lightning");
    assert!(mid < grid * 0.5, "lightning w połowie wysokości: {mid:.0} mm");
    assert!(total < grid_total * 0.9);
}

#[test]
fn ironing_adds_low_flow_pass_on_top() {
    let mesh = cube(20.0, (100.0, 100.0));
    let cfg = config("creality.k1.0.4", &[("ironing_type", serde_json::json!("topmost"))]);
    let result = slicer::slice(&mesh, &cfg).unwrap();
    let top = result.layers.last().unwrap();
    let last_role = top.paths.last().unwrap().role;
    assert_eq!(last_role, slicer::Role::Ironing, "prasowanie na końcu warstwy");
    // Tylko najwyższa warstwa.
    assert!(
        result.layers[..result.layers.len() - 1]
            .iter()
            .all(|l| l.paths.iter().all(|p| p.role != slicer::Role::Ironing))
    );
    let g = gcode::generate(&result, &cfg, &job()).text;
    assert!(g.contains(";TYPE:Ironing"));
}

#[test]
fn spiral_vase_ramps_z_continuously() {
    let mesh = cube(20.0, (100.0, 100.0));
    let cfg = config("creality.k1.0.4", &[("spiral_mode", serde_json::json!(true))]);
    let result = slicer::slice(&mesh, &cfg).unwrap();
    let bottom = cfg.f64("bottom_shell_layers").unwrap() as usize;
    let l = &result.layers[50];
    assert!(l.spiral);
    assert_eq!(l.paths.len(), 1, "jeden obwód");
    assert_eq!(l.paths[0].role, slicer::Role::OuterWall);
    assert!(!result.layers[bottom - 1].spiral);
    let g = gcode::generate(&result, &cfg, &job()).text;
    // Na warstwach spiralnych: ekstruzja z Z, Z niemalejące, brak retrakcji.
    let body = &g[g.find(";Z:5").unwrap()..g.find(";Z:15").unwrap()];
    let mut last_z = 0.0;
    let mut zs = 0;
    for line in body.lines().filter(|l| l.starts_with("G1 ") && l.contains(" E")) {
        if let Some(z) = line.split(' ').find_map(|w| w.strip_prefix('Z')) {
            let z: f64 = z.parse().unwrap();
            assert!(z + 1e-9 >= last_z, "Z maleje: {line}");
            last_z = z;
            zs += 1;
        }
    }
    assert!(zs > 100);
    assert!(!body.lines().any(|l| l.starts_with("G1 E-")), "retrakcja w trybie wazy");
}

#[test]
fn inner_outer_inner_order() {
    let mesh = cube(20.0, (100.0, 100.0));
    let cfg = config(
        "creality.k1.0.4",
        &[("wall_sequence", serde_json::json!("inner_outer_inner")), ("wall_loops", serde_json::json!(3))],
    );
    let result = slicer::slice(&mesh, &cfg).unwrap();
    let roles: Vec<slicer::Role> = result.layers[20].paths.iter().take(3).map(|p| p.role).collect();
    use slicer::Role::*;
    assert_eq!(roles, [InnerWall, OuterWall, InnerWall]);
    // Pierwszy obwód (trzeci od zewnątrz) leży głębiej niż ostatni (drugi).
    let area = |p: &slicer::ExtrusionPath| {
        let pts = &p.points;
        (0..pts.len())
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                (a.x as f64 * b.y as f64 - b.x as f64 * a.y as f64) / 2.0
            })
            .sum::<f64>()
            .abs()
    };
    let ps = &result.layers[20].paths;
    assert!(area(&ps[0]) < area(&ps[2]));
}

/// Dwa obiekty: drugi z własnym wypełnieniem 100% i więcej obwodów.
#[test]
fn per_object_settings() {
    let a = cube(20.0, (60.0, 100.0));
    let b = cube(20.0, (140.0, 100.0));
    let cfg = config("creality.k1.0.4", &[("sparse_infill_density", serde_json::json!(15))]);
    let dense = config(
        "creality.k1.0.4",
        &[("sparse_infill_density", serde_json::json!(100)), ("wall_loops", serde_json::json!(4))],
    );
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None },
        slicer::SliceObject { mesh: &b, config: Some(&dense), ranges: vec![], paint: None },
    ];
    let result = slicer::slice_objects(&objs, &cfg).unwrap();
    let l = &result.layers[50];
    // Długość wypełnienia i liczba obwodów po lewej (x < 100) i po prawej.
    let side = |right: bool, role: slicer::Role| -> (usize, f64) {
        let ps: Vec<_> = l
            .paths
            .iter()
            .filter(|p| p.role == role && (core_geom::unscaled(p.points[0].x) > 100.0) == right)
            .collect();
        (ps.len(), ps.iter().map(|p| p.length_mm()).sum())
    };
    use slicer::Role::*;
    let (walls_a, _) = side(false, InnerWall);
    let (walls_b, _) = side(true, InnerWall);
    assert!(walls_a < walls_b, "{walls_a} vs {walls_b}");
    assert_eq!(walls_b + 1, 4);
    let (_, fill_a) = side(false, SparseInfill);
    let (_, fill_b) = side(true, SparseInfill);
    let (_, solid_b) = side(true, SolidInfill);
    assert!(fill_a > 0.0);
    // 100% → pełne linie (rzadkie przy gęstości 100% liczone jak pełne) – dużo więcej materiału.
    assert!(fill_b + solid_b > 4.0 * fill_a, "a={fill_a:.0} b={:.0}", fill_b + solid_b);
    // Bez zmian ustawień wynik identyczny jak z `slice`.
    let plain = [slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None }];
    let r1 = slicer::slice_objects(&plain, &cfg).unwrap();
    let r2 = slicer::slice(&a, &cfg).unwrap();
    assert_eq!(
        gcode::generate(&r1, &cfg, &job()).text.lines().skip(1).collect::<Vec<_>>(),
        gcode::generate(&r2, &cfg, &job()).text.lines().skip(1).collect::<Vec<_>>()
    );
}

/// Zakres wysokości: od 10 mm warstwa 0.1 mm i 0% wypełnienia.
#[test]
fn height_range_changes_layer_height_and_infill() {
    let a = cube(20.0, (100.0, 100.0));
    let cfg = config("creality.k1.0.4", &[]);
    let range = config(
        "creality.k1.0.4",
        &[("layer_height", serde_json::json!(0.1)), ("sparse_infill_density", serde_json::json!(0))],
    );
    let objs = [slicer::SliceObject {
        mesh: &a,
        config: None,
        ranges: vec![slicer::HeightRange { from_z: 10.0, to_z: 20.0, config: &range }],
        paint: None,
    }];
    let result = slicer::slice_objects(&objs, &cfg).unwrap();
    // 0–10 mm po 0.2 (50 warstw), 10–20 mm po 0.1 (100 warstw).
    assert_eq!(result.layers.len(), 150);
    assert!((result.layers[49].z - 10.0).abs() < 1e-6);
    assert!((result.layers[60].height - 0.1).abs() < 1e-9);
    let sparse = |l: &slicer::LayerToolpaths| l.paths.iter().filter(|p| p.role == slicer::Role::SparseInfill).count();
    assert!(sparse(&result.layers[20]) > 0);
    assert_eq!(sparse(&result.layers[80]), 0);
}

/// Ostrosłup 20×20 mm, wysokość 10 mm: ściany pochylone pod 45°.
fn pyramid(at: (f64, f64)) -> TriangleMesh {
    let (x, y) = at;
    TriangleMesh {
        vertices: vec![
            Vec3::new(x - 10.0, y - 10.0, 0.0),
            Vec3::new(x + 10.0, y - 10.0, 0.0),
            Vec3::new(x + 10.0, y + 10.0, 0.0),
            Vec3::new(x - 10.0, y + 10.0, 0.0),
            Vec3::new(x, y, 10.0),
        ],
        triangles: vec![[0, 2, 1], [0, 3, 2], [0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
    }
}

#[test]
fn adaptive_layers_follow_slope() {
    let pyr = pyramid((100.0, 100.0));
    let box_ = cube(10.0, (150.0, 100.0));
    let on = config("creality.k1.0.4", &[("adaptive_layer_height", serde_json::json!(true))]);
    let off = config("creality.k1.0.4", &[]);
    // Skos 45°: warstwy cieńsze niż bazowe 0.2 mm.
    let r = slicer::slice(&pyr, &on).unwrap();
    let mid = &r.layers[r.layers.len() / 2];
    assert!(mid.height < 0.19, "{}", mid.height);
    assert!(r.layers.len() > slicer::slice(&pyr, &off).unwrap().layers.len());
    // Pionowe ściany: grubsze, więc mniej warstw.
    let r = slicer::slice(&box_, &on).unwrap();
    assert!(r.layers.len() < slicer::slice(&box_, &off).unwrap().layers.len());
    assert!((r.layers.last().unwrap().z - 10.0).abs() < 0.2);
    let g = gcode::generate(&r, &on, &job());
    assert!(g.text.contains(";HEIGHT:0.25"));
}

fn prism(points: &[(f64, f64)], height: f64) -> TriangleMesh {
    let n = points.len() as u32;
    let mut vertices: Vec<Vec3> = points.iter().map(|&(x, y)| Vec3::new(x, y, 0.0)).collect();
    vertices.extend(points.iter().map(|&(x, y)| Vec3::new(x, y, height)));
    let mut triangles = Vec::new();
    for i in 1..n - 1 {
        triangles.push([0, i + 1, i]);
        triangles.push([n, n + i, n + i + 1]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        triangles.push([i, j, n + j]);
        triangles.push([i, n + j, n + i]);
    }
    TriangleMesh { vertices, triangles }
}

#[test]
fn thin_walls_and_gap_fill() {
    let cfg = config("creality.k1.0.4", &[]);
    let layer_roles = |mesh: &TriangleMesh, cfg: &ResolvedConfig| {
        let r = slicer::slice(mesh, cfg).unwrap();
        let l = &r.layers[r.layers.len() / 2];
        let len = |role| l.paths.iter().filter(|p| p.role == role).map(|p| p.length_mm()).sum::<f64>();
        let widths: Vec<f64> = l.paths.iter().map(|p| p.width).collect();
        (len(slicer::Role::OuterWall), len(slicer::Role::GapFill), widths, r.warnings)
    };
    // Ścianka 0.3 mm (węższa niż linia 0.42): jedna linia środkowa na całej długości.
    let wall = prism(&[(100.0, 100.0), (130.0, 100.0), (130.0, 100.3), (100.0, 100.3)], 5.0);
    let (outer, _, widths, warnings) = layer_roles(&wall, &cfg);
    assert!(outer > 28.0 && outer < 31.0, "{outer}");
    assert!(widths.iter().all(|w| *w < 0.42), "{widths:?}");
    assert!(warnings.iter().all(|w| !w.contains("skipped")), "{warnings:?}");
    // Bez wykrywania cienkich ścian – pominięta.
    let off = config("creality.k1.0.4", &[("detect_thin_wall", serde_json::json!(false))]);
    let (outer, _, _, warnings) = layer_roles(&wall, &off);
    assert_eq!(outer, 0.0);
    assert!(warnings.iter().any(|w| w.contains("skipped")));
    // Klin 0.2 → 1.2 mm: cienka część linią środkową, szersza – obwód i wypełnienie szczeliny.
    let wedge = prism(&[(100.0, 99.9), (130.0, 99.4), (130.0, 100.6), (100.0, 100.1)], 5.0);
    let (outer, gap, widths, _) = layer_roles(&wedge, &cfg);
    assert!(outer > 30.0, "{outer}");
    assert!(gap > 2.0, "{gap}");
    let distinct: std::collections::BTreeSet<i64> = widths.iter().map(|w| (w * 100.0).round() as i64).collect();
    assert!(distinct.len() > 5, "zmienna szerokość: {distinct:?}");
    let g = gcode::generate(&slicer::slice(&wedge, &cfg).unwrap(), &cfg, &job());
    assert!(g.text.contains(";TYPE:Gap fill"));
}

#[test]
fn travel_inside_island_without_retraction() {
    // Sześcian 30 mm: przejazdy między liniami wypełnienia i do obwodów są w obrębie wyspy.
    // Zostaje retrakcja przy zmianie warstwy (ok. jedna na warstwę).
    let outer = cube(30.0, (100.0, 100.0));
    let count = |set: &[(&str, serde_json::Value)]| {
        let cfg = config("creality.k1.0.4", set);
        let r = slicer::slice(&outer, &cfg).unwrap();
        let g = gcode::generate(&r, &cfg, &job());
        g.text.lines().filter(|l| l.starts_with("G1 E-")).count()
    };
    let off = count(&[
        ("reduce_infill_retraction", serde_json::json!(false)),
        ("reduce_crossing_wall", serde_json::json!(false)),
    ]);
    let on = count(&[]);
    let layers = r_layers(&outer);
    assert!(on * 2 < off && on <= layers + 10, "retrakcje: {on} vs {off}, warstwy {layers}");
}

fn r_layers(mesh: &TriangleMesh) -> usize {
    slicer::slice(mesh, &config("creality.k1.0.4", &[])).unwrap().layers.len()
}

/// Obiekt kalibracji pocięty z zakresami wysokości i ustawieniami obiektu (jak w aplikacji).
fn slice_calib(o: &slicer::calib::CalibObject, printer: &str, at: (f64, f64)) -> (slicer::SliceResult, String) {
    let base = config(printer, &[]);
    let set = |m: &serde_json::Map<String, serde_json::Value>, extra: &serde_json::Map<String, serde_json::Value>| {
        let v: Vec<(&str, serde_json::Value)> =
            m.iter().chain(extra.iter()).map(|(k, v)| (k.as_str(), v.clone())).collect();
        config(printer, &v)
    };
    let empty = serde_json::Map::new();
    let obj_cfg = (!o.changes.is_empty()).then(|| set(&o.changes, &empty));
    let range_cfgs: Vec<ResolvedConfig> = o.ranges.iter().map(|r| set(&o.changes, &r.changes)).collect();
    let mut m = o.mesh.clone();
    m.translate(Vec3::new(at.0, at.1, 0.0));
    let objs = [slicer::SliceObject {
        mesh: &m,
        config: obj_cfg.as_ref(),
        ranges: o
            .ranges
            .iter()
            .zip(&range_cfgs)
            .map(|(r, c)| slicer::HeightRange { from_z: r.from_z, to_z: r.to_z, config: c })
            .collect(),
        paint: None,
    }];
    let r = slicer::slice_objects(&objs, &base).unwrap();
    let g = gcode::generate(&r, &base, &job()).text;
    (r, g)
}

#[test]
fn calibration_models_change_gcode() {
    use slicer::calib::{CalibKind, CalibRequest, generate};
    let req = |kind, start, end, step| generate(&CalibRequest { kind, start, end, step }).unwrap();

    // Wieża temperatur: M104 przy granicach sekcji, malejąco od dołu.
    let c = req(CalibKind::Temperature, 200.0, 210.0, 5.0);
    let (_, g) = slice_calib(&c.objects[0], "creality.k1.0.4", (150.0, 150.0));
    let temps: Vec<&str> = g.lines().filter(|l| l.starts_with("M104 S")).collect();
    assert_eq!(temps, ["M104 S210", "M104 S205", "M104 S200"], "{temps:?}");

    // Wieża PA (Klipper): kolejne wartości co 2 mm.
    let c = req(CalibKind::PressureAdvance, 0.0, 0.04, 0.01);
    let (_, g) = slice_calib(&c.objects[0], "creality.k1.0.4", (150.0, 150.0));
    let pa: Vec<&str> = g.lines().filter(|l| l.starts_with("SET_PRESSURE_ADVANCE")).collect();
    assert_eq!(pa.len(), 5, "{pa:?}");
    assert_eq!(pa[4], "SET_PRESSURE_ADVANCE ADVANCE=0.04");
    // Preset z własnym PA – po wieży wraca do niego przed G-code końcowym.
    let base_pa = config("creality.k1.0.4", &[("pressure_advance", serde_json::json!(0.025))]);
    let r = slice_calib(&c.objects[0], "creality.k1.0.4", (150.0, 150.0)).0;
    let g2 = gcode::generate(&r, &base_pa, &job()).text;
    let last = g2.lines().rev().find(|l| l.starts_with("SET_PRESSURE_ADVANCE")).unwrap();
    assert_eq!(last, "SET_PRESSURE_ADVANCE ADVANCE=0.025");

    // Wieża retrakcji: długość retrakcji rośnie z wysokością.
    let c = req(CalibKind::Retraction, 0.5, 1.5, 0.5);
    let (_, g) = slice_calib(&c.objects[0], "creality.k1.0.4", (150.0, 150.0));
    let mut lens: Vec<String> = g
        .lines()
        .filter(|l| l.starts_with("G1 E-"))
        .map(|l| l.split_whitespace().nth(1).unwrap().to_string())
        .collect();
    lens.dedup();
    assert_eq!(lens, ["E-0.5", "E-1", "E-1.5"], "{lens:?}");

    // Test przepływu: płytka z większym przepływem zużywa proporcjonalnie więcej filamentu.
    let c = req(CalibKind::Flow, 0.9, 1.1, 0.2);
    let used = |o: &slicer::calib::CalibObject| {
        let (r, _) = slice_calib(o, "creality.k1.0.4", (150.0, 150.0));
        gcode::generate(&r, &config("creality.k1.0.4", &[]), &job()).stats.filament_mm
    };
    let (lo, hi) = (used(&c.objects[0]), used(&c.objects[1]));
    let ratio = hi / lo;
    assert!((ratio - 1.1 / 0.9).abs() < 0.02, "{lo} {hi} {ratio}");
}

fn config_fils(printer: &str, filaments: &[&str], set: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
    assert!(lib.load_dir(&dir, Origin::System).is_empty());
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

#[test]
fn two_filaments_with_prime_tower() {
    let fils = ["generic.filament.pla", "generic.filament.petg"];
    let cfg = config_fils("creality.k1.0.4", &fils, &[]);
    assert_eq!(cfg.extruders, 2);
    let second = config_fils("creality.k1.0.4", &fils, &[("extruder", serde_json::json!(2))]);
    let (a, b) = (cube(10.0, (100.0, 100.0)), cube(10.0, (130.0, 100.0)));
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None },
        slicer::SliceObject { mesh: &b, config: Some(&second), ranges: vec![], paint: None },
    ];
    let r = slicer::slice_objects(&objs, &cfg).unwrap();
    assert_eq!(r.used_extruders(), vec![0, 1]);
    // Każda warstwa: oba filamenty, zmiana co warstwę; wieża do ostatniej warstwy.
    for l in &r.layers {
        let tools: Vec<usize> = l.paths.iter().map(|p| p.extruder).collect();
        let switches = tools.windows(2).filter(|w| w[0] != w[1]).count();
        assert_eq!(switches, 1, "warstwa {}: {tools:?}", l.index);
        assert!(l.paths.iter().any(|p| p.role == slicer::Role::WipeTower), "wieża na warstwie {}", l.index);
    }
    // Wieża nie nachodzi na kostki.
    let tower: Vec<_> = r.layers[3].paths.iter().filter(|p| p.role == slicer::Role::WipeTower).collect();
    for p in tower.iter().flat_map(|p| &p.points) {
        let (x, y) = (core_geom::unscaled(p.x), core_geom::unscaled(p.y));
        assert!(!((97.0..143.0).contains(&x) && (97.0..113.0).contains(&y)), "wieża w {x},{y}");
    }
    let out = gcode::generate(&r, &cfg, &job());
    let t = &out.text;
    let changes = t.lines().filter(|l| *l == "T0" || *l == "T1").count();
    // Jedna zmiana na warstwę (każda zaczyna bieżącym filamentem).
    assert_eq!(out.stats.tool_changes, r.layers.len());
    std::fs::write(std::env::temp_dir().join("two_filaments.gcode"), t).unwrap();
    assert!(changes >= out.stats.tool_changes, "T w G-code: {changes}");
    // PETG drukowany w swojej temperaturze.
    let petg = cfg.get_for("nozzle_temperature", 1).unwrap().value.as_f64().unwrap() as i64;
    assert!(t.contains(&format!("M109 S{petg}")), "temperatura PETG");
    assert_eq!(out.stats.extruders.len(), 2);
    assert!(out.stats.extruders.iter().all(|e| e.filament_mm > 100.0));
    assert!(t.contains("; filament used [mm] = ") && t.contains(", "));
    assert!(out.warnings.iter().any(|w| w.contains("filament change")), "{:?}", out.warnings);
    // Wyłączona wieża: zmiany bez wieży.
    let off = config_fils("creality.k1.0.4", &fils, &[("enable_prime_tower", serde_json::json!(false))]);
    let r2 = slicer::slice_objects(&objs, &off).unwrap();
    assert!(r2.layers.iter().all(|l| l.paths.iter().all(|p| p.role != slicer::Role::WipeTower)));
}

#[test]
fn lightning_supports_top_and_is_anchored() {
    let cfg = config("creality.k1.0.4", &[("sparse_infill_pattern", serde_json::json!("lightning"))]);
    let mesh = cube(20.0, (100.0, 100.0));
    let r = slicer::slice(&mesh, &cfg).unwrap();
    let top_shells = cfg.f64("top_shell_layers").unwrap() as usize;
    let under_top = &r.layers[r.layers.len() - top_shells - 1];
    let lines: Vec<Vec<(f64, f64)>> = under_top
        .paths
        .iter()
        .filter(|p| p.role == slicer::Role::SparseInfill)
        .map(|p| p.points.iter().map(|q| (core_geom::unscaled(q.x), core_geom::unscaled(q.y))).collect())
        .collect();
    assert!(!lines.is_empty());
    let seg_d = |p: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
        (p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t)
    };
    let dist =
        |p: (f64, f64)| lines.iter().flat_map(|l| l.windows(2)).map(|w| seg_d(p, w[0], w[1])).fold(f64::MAX, f64::min);
    // Odstęp linii przy 15–20%: ~2–3 mm; żaden punkt pod górą nie jest dalej niż odstęp.
    let mut worst: f64 = 0.0;
    for i in 0..15 {
        for j in 0..15 {
            let p = (102.5 + i as f64, 102.5 + j as f64);
            worst = worst.max(dist(p));
        }
    }
    assert!(worst < 3.5, "najdalszy punkt powierzchni od linii lightning: {worst:.2} mm");
    // Każda linia kończy się przy ścianie albo na innej linii (nic nie wisi w powietrzu).
    let wall = |p: (f64, f64)| (p.0 - 100.0).min(120.0 - p.0).min(p.1 - 100.0).min(120.0 - p.1);
    for (k, l) in lines.iter().enumerate() {
        let touches = |p: (f64, f64)| {
            wall(p) < 1.6
                || lines.iter().enumerate().any(|(m, o)| m != k && o.windows(2).any(|w| seg_d(p, w[0], w[1]) < 0.1))
        };
        assert!(touches(l[0]) || touches(*l.last().unwrap()), "linia {k} bez oparcia: {l:?}");
    }
}

#[test]
fn grid_does_not_shift_with_layer_height() {
    // Zmienne wysokości warstw: linie siatki muszą leżeć w tych samych miejscach (daleko od 0 stołu).
    let cfg = config(
        "creality.k1.0.4",
        &[("sparse_infill_pattern", serde_json::json!("grid")), ("adaptive_layer_height", serde_json::json!(true))],
    );
    let mut mesh = cube(20.0, (200.0, 200.0));
    // Pochyła góra (z 20 do 12 mm) wymusza cieńsze warstwy w górnej części wydruku.
    for v in mesh.vertices.iter_mut() {
        if v.z > 10.0 && v.x > 210.0 {
            v.z = 12.0;
        }
    }
    let r = slicer::slice(&mesh, &cfg).unwrap();
    let mut heights = std::collections::BTreeSet::new();
    let mut offsets: Vec<std::collections::BTreeSet<i64>> = Vec::new();
    for l in &r.layers {
        heights.insert((l.height * 1000.0).round() as i64);
        let mut set = std::collections::BTreeSet::new();
        for p in l.paths.iter().filter(|p| p.role == slicer::Role::SparseInfill) {
            for w in p.points.windows(2) {
                let (a, b) = (w[0], w[1]);
                let (dx, dy) = (core_geom::unscaled(b.x - a.x), core_geom::unscaled(b.y - a.y));
                let len = dx.hypot(dy);
                if len > 3.0 && (dx.abs() - dy.abs()).abs() < 0.05 * len {
                    let (x, y) = (core_geom::unscaled(a.x), core_geom::unscaled(a.y));
                    let c = if dx * dy > 0.0 { x - y } else { x + y };
                    set.insert((c / std::f64::consts::SQRT_2 * 10.0).round() as i64);
                }
            }
        }
        if !set.is_empty() {
            offsets.push(set);
        }
    }
    assert!(heights.len() > 2, "test wymaga zmiennych wysokości: {heights:?}");
    // Siatka z pierwszej warstwy wypełnienia; w kolejnych warstwach linie mają leżeć na tej samej
    // siatce (pojedyncze łączniki przy zwężającej się górze dopuszczalne).
    let base = &offsets[0];
    let off =
        offsets.iter().filter(|s| s.iter().filter(|c| !(-1..=1).any(|d| base.contains(&(*c + d)))).count() > 0).count();
    assert!(off * 10 <= offsets.len(), "linie siatki przesuwają się w {off} z {} warstw", offsets.len());
}

#[test]
fn gcode_contains_full_settings() {
    let cfg = config("creality.k1.0.4", &[("sparse_infill_density", serde_json::json!(23))]);
    let r = slicer::slice(&cube(10.0, (100.0, 100.0)), &cfg).unwrap();
    let out = gcode::generate(&r, &cfg, &job());
    let g = &out.text;
    let start = g.find("; slicer_config = begin").expect("blok ustawień");
    let block = &g[start..g.find("; slicer_config = end").unwrap()];
    assert!(block.contains("; sparse_infill_density = 23\n"));
    assert!(block.contains("; start_gcode = "));
    assert_eq!(block.lines().count(), cfg.entries.len() + 1);
}

fn wizard_object(kind: slicer::calib::CalibKind, name: &str) -> TriangleMesh {
    let c = slicer::calib::generate(&slicer::calib::CalibRequest { kind, start: 0.0, end: 0.0, step: 0.0 }).unwrap();
    let mut m = c.objects.into_iter().find(|o| o.name == name).unwrap().mesh;
    m.translate(core_geom::Vec3::new(120.0, 120.0, 0.0));
    m
}

/// Rozpiętość X/Y pętli zewnętrznych obwodów warstwy `li` (największa i najmniejsza pętla).
fn loops_extent(r: &slicer::SliceResult, li: usize) -> Vec<(f64, f64)> {
    let mut v: Vec<(f64, f64)> = r.layers[li]
        .paths
        .iter()
        .filter(|p| p.role == slicer::Role::OuterWall)
        .map(|p| {
            let xs = p.points.iter().map(|q| core_geom::unscaled(q.x));
            let ys = p.points.iter().map(|q| core_geom::unscaled(q.y));
            let (x0, x1) = xs.fold((f64::MAX, f64::MIN), |a, x| (a.0.min(x), a.1.max(x)));
            let (y0, y1) = ys.fold((f64::MAX, f64::MIN), |a, y| (a.0.min(y), a.1.max(y)));
            (x1 - x0, y1 - y0)
        })
        .collect();
    v.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    v
}

#[test]
fn shrink_and_contour_compensation() {
    use slicer::calib::CalibKind::Dimensions;
    let bar = wizard_object(Dimensions, "X size");
    let ext = |set: &[(&str, serde_json::Value)]| {
        let cfg = config("creality.k1.0.4", set);
        let r = slicer::slice(&bar, &cfg).unwrap();
        (loops_extent(&r, 10)[0], r.layers.last().unwrap().z)
    };
    let ((x0, y0), z0) = ext(&[]);
    let ((x1, _), z1) = ext(&[
        ("filament_shrink", serde_json::json!(98)),
        ("filament_shrinkage_compensation_z", serde_json::json!(98)),
    ]);
    assert!((x1 - x0 - 60.0 * (100.0 / 98.0 - 1.0)).abs() < 0.05, "skurcz XY: {x0} → {x1}");
    assert!(z1 > z0 + 0.2, "skurcz Z: {z0} → {z1}");
    let ((x2, y2), _) = ext(&[("xy_contour_compensation", serde_json::json!(-0.1))]);
    assert!((x0 - x2 - 0.2).abs() < 0.02 && (y0 - y2 - 0.2).abs() < 0.02, "kontur: {x0}×{y0} → {x2}×{y2}");
}

#[test]
fn hole_compensation() {
    let tile = wizard_object(slicer::calib::CalibKind::Dimensions, "Hole Ø10");
    let ext = |set: &[(&str, serde_json::Value)]| {
        let cfg = config("creality.k1.0.4", set);
        let r = slicer::slice(&tile, &cfg).unwrap();
        let l = loops_extent(&r, 10);
        (l[0].0, l.last().unwrap().0)
    };
    let (o0, h0) = ext(&[]);
    let (o1, h1) = ext(&[("xy_hole_compensation", serde_json::json!(0.15))]);
    assert!((o1 - o0).abs() < 0.01, "kontur zewnętrzny bez zmian: {o0} → {o1}");
    assert!((h1 - h0 - 0.3).abs() < 0.03, "otwór: {h0} → {h1}");
}

#[test]
fn horizontal_hole_roof_raise() {
    let block = wizard_object(slicer::calib::CalibKind::HorizontalHoles, "Horizontal hole Ø10");
    let split = |set: &[(&str, serde_json::Value)]| {
        let cfg = config("creality.k1.0.4", set);
        let r = slicer::slice(&block, &cfg).unwrap();
        // Warstwy, w których otwór rozdziela blok na dwie części.
        r.layers.iter().filter(|l| l.paths.iter().filter(|p| p.role == slicer::Role::OuterWall).count() >= 2).count()
    };
    let base = split(&[]);
    let raised = split(&[("horizontal_hole_compensation", serde_json::json!(0.6))]);
    assert!(raised >= base + 2 && raised <= base + 4, "warstwy z otworem: {base} → {raised}");
}

#[test]
fn sparse_links_follow_edges() {
    // Obszar wypełnienia zmienia kształt z warstwy na warstwę (otwór poziomy) – łączniki linii
    // siatki mają biec wzdłuż krawędzi, a nie na skos przez wnętrze.
    let mut block = wizard_object(slicer::calib::CalibKind::HorizontalHoles, "Horizontal hole Ø14");
    // Większy blok: 3× szerszy w X, żeby wnętrze było wyraźne.
    for v in block.vertices.iter_mut() {
        v.x = 120.0 + (v.x - 120.0) * 3.0;
    }
    let cfg = config("creality.k1.0.4", &[("sparse_infill_pattern", serde_json::json!("grid"))]);
    let r = slicer::slice(&block, &cfg).unwrap();
    let bb = block.bounding_box().unwrap();
    let (cx, cz) = ((bb.min.x + bb.max.x) / 2.0, bb.max.z / 2.0);
    let mut bad = Vec::new();
    for l in &r.layers {
        for p in l.paths.iter().filter(|p| p.role == slicer::Role::SparseInfill) {
            for w in p.points.windows(2) {
                let (a, b) = (w[0], w[1]);
                let (dx, dy) = (core_geom::unscaled(b.x - a.x), core_geom::unscaled(b.y - a.y));
                let len = dx.hypot(dy);
                if len < 0.5 || (dx.abs() - dy.abs()).abs() < 0.05 * len {
                    continue;
                }
                let (mx, my) = (core_geom::unscaled(a.x + b.x) / 2.0, core_geom::unscaled(a.y + b.y) / 2.0);
                let wall = (mx - bb.min.x).min(bb.max.x - mx).min(my - bb.min.y).min(bb.max.y - my);
                // Krawędź otworu w tej warstwie: |x − cx| = √(r² − (z − cz)²).
                let half = (49.0 - (l.z - cz).powi(2)).max(0.0).sqrt() * 3.0;
                let hole = ((mx - cx).abs() - half).abs();
                if wall > 2.0 && (half == 0.0 || hole > 2.0) {
                    bad.push((l.z, mx, my, len));
                }
            }
        }
    }
    assert!(bad.len() <= 8, "łączniki przez wnętrze ({}): {bad:?}", bad.len());
}

#[test]
fn top_surface_patterns_differ() {
    // Liczba ścieżek górnej powierzchni na ostatniej warstwie i kolejność ich początków.
    let top = |pattern: &str| {
        let cfg = config("creality.k1.0.4", &[("top_surface_pattern", serde_json::json!(pattern))]);
        let r = slicer::slice(&cube(20.0, (100.0, 100.0)), &cfg).unwrap();
        let last = r.layers.last().unwrap();
        last.paths
            .iter()
            .filter(|p| p.role == slicer::Role::TopSolidInfill && p.points.len() > 5)
            .map(|p| p.points.len())
            .collect::<Vec<_>>()
    };
    let (mono, lines, rect) = (top("monotonic"), top("monotonic_lines"), top("rectilinear"));
    // Zygzak: niewiele długich ścieżek; „monotonic_lines”: każda linia osobno.
    assert!(!mono.is_empty() && mono.len() <= 3, "monotonic: {mono:?}");
    let lines_count = {
        let cfg = config("creality.k1.0.4", &[("top_surface_pattern", serde_json::json!("monotonic_lines"))]);
        let r = slicer::slice(&cube(20.0, (100.0, 100.0)), &cfg).unwrap();
        r.layers.last().unwrap().paths.iter().filter(|p| p.role == slicer::Role::TopSolidInfill).count()
    };
    assert!(lines_count > 20, "monotonic_lines: {lines_count} ścieżek, {lines:?}");
    assert!(!rect.is_empty(), "rectilinear: {rect:?}");
}

/// Temperatura każdej warstwy (dla podglądu): jedna wartość na warstwę jednego filamentu.
fn layer_temps(out: &gcode::GcodeOutput) -> Vec<u16> {
    out.path_temps
        .iter()
        .map(|l| {
            assert!(l.windows(2).all(|w| w[0] == w[1]), "jedna temperatura w warstwie: {l:?}");
            l[0]
        })
        .collect()
}

#[test]
fn preview_temperatures_follow_gcode() {
    use slicer::calib::{CalibKind, CalibRequest, generate};
    let base = config("creality.k1.0.4", &[]);
    let t0 = base.get_for("nozzle_temperature_initial_layer", 0).unwrap().value.as_f64().unwrap() as u16;

    // Wieża temperatur: malejąco co 10 mm (pierwsza warstwa w temperaturze pierwszej warstwy).
    let c = generate(&CalibRequest { kind: CalibKind::Temperature, start: 200.0, end: 210.0, step: 5.0 }).unwrap();
    let tower = &c.objects[0];
    let (r, _) = slice_calib(tower, "creality.k1.0.4", (150.0, 150.0));
    let out = gcode::generate(&r, &base, &job());
    assert_eq!(out.path_temps.len(), r.layers.len());
    for (t, l) in out.path_temps.iter().zip(&r.layers) {
        assert_eq!(t.len(), l.paths.len());
    }
    let temps = layer_temps(&out);
    assert_eq!(temps[0], t0);
    let section = |z: f64| temps[r.layers.iter().position(|l| l.z > z).unwrap()];
    assert_eq!([section(5.0), section(15.0), section(25.0)], [210, 205, 200]);
    assert!(temps[1..].windows(2).all(|w| w[1] <= w[0]), "malejąco: {temps:?}");

    // Zakresy w odwrotnej kolejności: temperatura rośnie z wysokością.
    let mut rising = tower.clone();
    let vals: Vec<serde_json::Value> =
        rising.ranges.iter().rev().map(|r| r.changes["nozzle_temperature"].clone()).collect();
    for (rg, v) in rising.ranges.iter_mut().zip(vals) {
        rg.changes.insert("nozzle_temperature".into(), v);
    }
    let (r, _) = slice_calib(&rising, "creality.k1.0.4", (150.0, 150.0));
    let temps = layer_temps(&gcode::generate(&r, &base, &job()));
    let section = |z: f64| temps[r.layers.iter().position(|l| l.z > z).unwrap()];
    assert_eq!([section(5.0), section(15.0), section(25.0)], [200, 205, 210]);
    assert!(temps[1..].windows(2).all(|w| w[1] >= w[0]), "rosnąco: {temps:?}");

    // Inna temperatura pierwszej warstwy.
    let cfg = config(
        "creality.k1.0.4",
        &[("nozzle_temperature", serde_json::json!(210)), ("nozzle_temperature_initial_layer", serde_json::json!(225))],
    );
    let r = slicer::slice(&cube(10.0, (100.0, 100.0)), &cfg).unwrap();
    let temps = layer_temps(&gcode::generate(&r, &cfg, &job()));
    assert_eq!(temps[0], 225);
    assert!(temps[1..].iter().all(|&t| t == 210), "{temps:?}");

    // Dwa filamenty: każda ścieżka w temperaturze swojego filamentu.
    let fils = ["generic.filament.pla", "generic.filament.petg"];
    let cfg = config_fils("creality.k1.0.4", &fils, &[]);
    let second = config_fils("creality.k1.0.4", &fils, &[("extruder", serde_json::json!(2))]);
    let (a, b) = (cube(10.0, (100.0, 100.0)), cube(10.0, (130.0, 100.0)));
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None },
        slicer::SliceObject { mesh: &b, config: Some(&second), ranges: vec![], paint: None },
    ];
    let r = slicer::slice_objects(&objs, &cfg).unwrap();
    let out = gcode::generate(&r, &cfg, &job());
    let want = |key: &str, e: usize| cfg.get_for(key, e).unwrap().value.as_f64().unwrap() as u16;
    assert_ne!(want("nozzle_temperature", 0), want("nozzle_temperature", 1));
    for (l, temps) in r.layers.iter().zip(&out.path_temps) {
        for (p, &t) in l.paths.iter().zip(temps) {
            let key = if l.index == 0 { "nozzle_temperature_initial_layer" } else { "nozzle_temperature" };
            assert_eq!(t, want(key, p.extruder), "warstwa {} filament {}", l.index, p.extruder);
        }
    }
}

#[test]
fn lightning_trees_reach_the_walls_on_every_layer() {
    // Każde drzewo lightning (zbiór stykających się linii) na każdej warstwie dochodzi do ściany –
    // także niżej, gdzie gałęzie są już przycięte.
    for (density, size) in [(15, (20.0, 20.0, 20.0)), (20, (30.0, 30.0, 12.0)), (10, (40.0, 25.0, 15.0))] {
        lightning_check(density, size);
    }
}

fn lightning_check(density: u32, (sx, sy, sz): (f64, f64, f64)) {
    let cfg = config(
        "creality.k1.0.4",
        &[
            ("sparse_infill_pattern", serde_json::json!("lightning")),
            ("sparse_infill_density", serde_json::json!(density)),
        ],
    );
    let mesh = mesh::primitives::cuboid(core_geom::Vec3::new(100.0, 100.0, 0.0), core_geom::Vec3::new(sx, sy, sz));
    let r = slicer::slice(&mesh, &cfg).unwrap();
    let seg_d = |p: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
        (p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t)
    };
    let wall = |p: (f64, f64)| (p.0 - 100.0).min(100.0 + sx - p.0).min(p.1 - 100.0).min(100.0 + sy - p.1);
    let mut bad = Vec::new();
    for (li, layer) in r.layers.iter().enumerate() {
        let lines: Vec<Vec<(f64, f64)>> = layer
            .paths
            .iter()
            .filter(|p| p.role == slicer::Role::SparseInfill)
            .map(|p| p.points.iter().map(|q| (core_geom::unscaled(q.x), core_geom::unscaled(q.y))).collect())
            .collect();
        let n = lines.len();
        let touch = |a: &Vec<(f64, f64)>, b: &Vec<(f64, f64)>| {
            a.iter().any(|p| b.windows(2).any(|w| seg_d(*p, w[0], w[1]) < 0.15))
                || b.iter().any(|p| a.windows(2).any(|w| seg_d(*p, w[0], w[1]) < 0.15))
        };
        let mut comp: Vec<usize> = (0..n).collect();
        fn find(c: &mut Vec<usize>, i: usize) -> usize {
            if c[i] != i {
                let r = find(c, c[i]);
                c[i] = r;
            }
            c[i]
        }
        for i in 0..n {
            for j in i + 1..n {
                if touch(&lines[i], &lines[j]) {
                    let (a, b) = (find(&mut comp, i), find(&mut comp, j));
                    comp[a] = b;
                }
            }
        }
        let mut anchored = std::collections::HashMap::<usize, bool>::new();
        for (i, line) in lines.iter().enumerate() {
            let c = find(&mut comp, i);
            let at_wall = line.iter().any(|p| wall(*p) < 1.6);
            *anchored.entry(c).or_default() |= at_wall;
        }
        for (c, ok) in anchored {
            if !ok {
                bad.push((li, lines[c].clone()));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{sx}x{sy}x{sz} {density}%: {} drzew bez oparcia, np. warstwa {}: {:?}",
        bad.len(),
        bad[0].0,
        bad[0].1
    );
}

#[test]
fn retraction_points_are_reported_per_layer() {
    // Dwa obiekty: przejazd między nimi wymaga retrakcji na każdej warstwie.
    let cfg = config("creality.k1.0.4", &[]);
    let mesh = mesh::primitives::merge([&cube(10.0, (100.0, 100.0)), &cube(10.0, (150.0, 100.0))]);
    let r = slicer::slice(&mesh, &cfg).unwrap();
    let out = gcode::generate(&r, &cfg, &job());
    assert_eq!(out.retractions.len(), r.layers.len());
    let total: usize = out.retractions.iter().map(Vec::len).sum();
    assert!(total >= r.layers.len(), "retrakcje: {total}");
    // Retrakcje leżą przy obiektach (albo na skircie wokół nich).
    for l in &out.retractions {
        for [x, y] in l {
            assert!((90.0..=170.0).contains(&(*x as f64)) && (90.0..=120.0).contains(&(*y as f64)), "{x},{y}");
        }
    }
}

#[test]
fn lightning_reaches_the_first_layers_unless_pruned() {
    // Domyślnie (kąt przycinania 0) drzewa sięgają dołu; przy 40° (Cura) dół zostaje pusty.
    let len_at = |prune: f64, li: usize| {
        let cfg = config(
            "creality.k1.0.4",
            &[
                ("sparse_infill_pattern", serde_json::json!("lightning")),
                ("lightning_infill_prune_angle", serde_json::json!(prune)),
            ],
        );
        let mesh =
            mesh::primitives::cuboid(core_geom::Vec3::new(100.0, 100.0, 0.0), core_geom::Vec3::new(30.0, 30.0, 20.0));
        let r = slicer::slice(&mesh, &cfg).unwrap();
        r.layers[li]
            .paths
            .iter()
            .filter(|p| p.role == slicer::Role::SparseInfill)
            .flat_map(|p| {
                p.points
                    .windows(2)
                    .map(|w| core_geom::unscaled(w[1].x - w[0].x).hypot(core_geom::unscaled(w[1].y - w[0].y)))
            })
            .sum::<f64>()
    };
    let bottom_default = len_at(0.0, 6);
    assert!(bottom_default > 50.0, "brak lightning przy dole: {bottom_default:.1} mm");
    assert!(len_at(40.0, 6) < bottom_default * 0.5);
}
