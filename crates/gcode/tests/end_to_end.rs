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
    // Presety generyczne i stałe presety testowe drukarek (`tests/fixtures/legacy-profiles`:
    // dawne ręcznie pisane Bambu A1, Prusa MK4S, Creality K1/K1 Max) – testy nie zależą od
    // generowanej biblioteki producentów.
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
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
    // Dwie pierwsze linie zawierają datę wygenerowania.
    let body = |s: &str| s.splitn(3, '\n').nth(2).unwrap().to_string();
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
    assert!(
        old.starts_with(concat!(
            "; metadata format: PrusaSlicer via Plyline Slicer ",
            env!("CARGO_PKG_VERSION"),
            " on "
        )),
        "{old}"
    );
    // Wersja, którą Moonraker wyłuskuje wzorcem `PrusaSlicer\s(.*)\son` (`.*` zachłanne, w obrębie linii).
    let version = old.split_once("PrusaSlicer ").unwrap().1.rsplit_once(" on").unwrap().0;
    assert_eq!(version, concat!("via Plyline Slicer ", env!("CARGO_PKG_VERSION")));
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
    let (grid, _) = fil("grid");
    for pattern in ["lines", "cubic", "gyroid", "honeycomb"] {
        let (len, _) = fil(pattern);
        // Ta sama gęstość ⇒ podobna długość linii na warstwie (±35%).
        assert!((len / grid - 1.0).abs() < 0.35, "{pattern}: {len:.0} mm vs grid {grid:.0} mm");
    }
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
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&dense), ranges: vec![], paint: None, layer_profile: None },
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
    let plain = [slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None }];
    let r1 = slicer::slice_objects(&plain, &cfg).unwrap();
    let r2 = slicer::slice(&a, &cfg).unwrap();
    assert_eq!(
        gcode::generate(&r1, &cfg, &job()).text.lines().skip(2).collect::<Vec<_>>(),
        gcode::generate(&r2, &cfg, &job()).text.lines().skip(2).collect::<Vec<_>>()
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
        layer_profile: None,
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

/// Ścieżki ścian obiektu po lewej (x < 100) lub po prawej stronie płyty.
fn side_walls(l: &slicer::LayerToolpaths, right: bool, role: slicer::Role) -> Vec<&slicer::ExtrusionPath> {
    l.paths.iter().filter(|p| p.role == role && (core_geom::unscaled(p.points[0].x) > 100.0) == right).collect()
}

/// Szew szalowy z ustawień obiektu: tylko obiekt, który go ma; także w zakresie wysokości.
#[test]
fn per_object_scarf_seam() {
    use serde_json::json;
    let a = cube(20.0, (60.0, 100.0));
    let b = cube(20.0, (140.0, 100.0));
    let cfg = config("creality.k1.0.4", &[]);
    let scarf = config("creality.k1.0.4", &[("seam_slope_type", json!("external"))]);
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&scarf), ranges: vec![], paint: None, layer_profile: None },
    ];
    let result = slicer::slice_objects(&objs, &cfg).unwrap();
    let l = &result.layers[10];
    let (left, right) = (side_walls(l, false, slicer::Role::OuterWall), side_walls(l, true, slicer::Role::OuterWall));
    assert!(!left.is_empty() && !right.is_empty());
    // Bez szwu szalowego: bez atrybutów (pętla otwarta tylko przez przerwę w szwie, `seam_gap`).
    assert!(left.iter().all(|p| p.attrs.is_empty()), "no scarf on the plain object");
    assert!(right.iter().all(|p| !p.attrs.is_empty()), "scarf on the object with the setting");
    let out = gcode::generate(&result, &cfg, &job());
    assert!(out.text.lines().any(|l| l.starts_with("G1 X") && l.contains(" Z") && l.contains(" E")));

    // Odwrotnie: szew szalowy na płycie, obiekt go wyłącza; zakres wysokości włącza go od 10 mm.
    let cfg = config("creality.k1.0.4", &[("seam_slope_type", json!("external"))]);
    let off = config("creality.k1.0.4", &[("seam_slope_type", json!("none"))]);
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject {
            mesh: &b,
            config: Some(&off),
            ranges: vec![slicer::HeightRange { from_z: 10.0, to_z: 20.0, config: &cfg }],
            paint: None,
            layer_profile: None,
        },
    ];
    let result = slicer::slice_objects(&objs, &cfg).unwrap();
    let has_scarf = |li: usize, right: bool| {
        side_walls(&result.layers[li], right, slicer::Role::OuterWall).iter().all(|p| !p.attrs.is_empty())
    };
    assert!(has_scarf(10, false) && !has_scarf(10, true));
    assert!(has_scarf(70, false) && has_scarf(70, true));
}

/// Prędkości nawisów i odwracanie ścian z ustawień obiektu.
#[test]
fn per_object_overhang_settings() {
    use mesh::primitives::uv_sphere;
    use serde_json::json;
    let a = uv_sphere(Vec3::new(70.0, 100.0, 10.0), 10.0, 48, 96);
    let b = uv_sphere(Vec3::new(130.0, 100.0, 10.0), 10.0, 48, 96);
    let cfg = config("creality.k1.0.4", &[("slow_down_layer_time", json!(0))]);
    let slow = config(
        "creality.k1.0.4",
        &[
            ("slow_down_layer_time", json!(0)),
            ("overhang_1_4_speed", json!(11)),
            ("overhang_2_4_speed", json!(11)),
            ("overhang_3_4_speed", json!(11)),
            ("overhang_4_4_speed", json!(11)),
        ],
    );
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&slow), ranges: vec![], paint: None, layer_profile: None },
    ];
    let result = slicer::slice_objects(&objs, &cfg).unwrap();
    let out = gcode::generate(&result, &cfg, &job());
    // Prędkości ścian ze stopniem nawisu 1–4 po każdej stronie.
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for (layer, speeds) in result.layers.iter().zip(&out.path_speeds) {
        for (p, &v) in layer.paths.iter().zip(speeds) {
            if matches!(p.role, slicer::Role::OuterWall | slicer::Role::InnerWall) && (1..=4).contains(&p.overhang) {
                if core_geom::unscaled(p.points[0].x) > 100.0 { right.push(v) } else { left.push(v) }
            }
        }
    }
    assert!(!left.is_empty() && !right.is_empty());
    assert!(right.iter().all(|&v| v <= 11.0 + 1e-9), "{right:?}");
    assert!(left.iter().all(|&v| v > 11.0 + 1e-9), "plate setting: no change of the wall speed");

    // Odwracanie (próg 0 = wszystkie ściany) tylko w obiekcie z ustawieniem.
    let a = cube(20.0, (60.0, 100.0));
    let b = cube(20.0, (140.0, 100.0));
    let rev = config("creality.k1.0.4", &[("overhang_reverse", json!(true)), ("overhang_reverse_threshold", json!(0))]);
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&rev), ranges: vec![], paint: None, layer_profile: None },
    ];
    let result = slicer::slice_objects(&objs, &cfg).unwrap();
    let ccw = |li: usize, right: bool| {
        let w = side_walls(&result.layers[li], right, slicer::Role::OuterWall);
        assert_eq!(w.len(), 1);
        core_geom::Polygon::new(w[0].points.clone()).is_ccw()
    };
    assert!(ccw(21, false) && !ccw(21, true));
    assert!(ccw(22, false) && ccw(22, true));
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
    // Jakość 75%: przy 50% skos 45° dostaje prawie bazowe 0.2 mm (schodek 0.7·0.2 mm).
    let on = config(
        "creality.k1.0.4",
        &[("adaptive_layer_height", serde_json::json!(true)), ("adaptive_layer_quality", serde_json::json!(75))],
    );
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
    // Do jakości 80% warstwy grubieją aż do max_layer_height drukarki.
    assert!(g.text.contains(";HEIGHT:0.3\n"));
}

/// Ręczny profil wysokości warstw: warstwy idą za profilem (interpolacja), w granicach
/// drukarki, przed automatyczną wysokością i zakresem z inną wysokością warstwy.
#[test]
fn manual_layer_profile_drives_layers() {
    use serde_json::json;
    let a = cube(20.0, (100.0, 100.0));
    let set = [
        ("adaptive_layer_height", json!(true)),
        ("min_layer_height", json!(0.08)),
        ("max_layer_height", json!(0.28)),
        ("initial_layer_height", json!(0.2)),
    ];
    let cfg = config("creality.k1.0.4", &set);
    let range = config("creality.k1.0.4", &[("layer_height", json!(0.12))]);
    let profile = [0.0, 0.05, 10.0, 0.2, 20.0, 0.5];
    let objs = [slicer::SliceObject {
        mesh: &a,
        config: None,
        ranges: vec![slicer::HeightRange { from_z: 15.0, to_z: 20.0, config: &range }],
        paint: None,
        layer_profile: Some(&profile),
    }];
    let r = slicer::slice_objects(&objs, &cfg).unwrap();
    let l = &r.layers;
    assert!((l[0].height - 0.2).abs() < 1e-9, "first layer keeps its height");
    for w in l.windows(2) {
        assert!(w[1].z > w[0].z, "z monotonic");
        assert!(w[1].height >= 0.08 - 1e-6 && w[1].height <= 0.28 + 1e-6, "{}", w[1].height);
        assert!((w[1].z - w[0].z - w[1].height).abs() < 1e-6);
    }
    let at = |z: f64| l.iter().find(|x| x.z >= z).unwrap().height;
    assert!((at(2.0) - 0.08).abs() < 1e-6, "clamped to min: {}", at(2.0));
    assert!((at(10.0) - 0.2).abs() < 0.02, "interpolated: {}", at(10.0));
    assert!((at(18.0) - 0.28).abs() < 1e-6, "profile wins over the range: {}", at(18.0));
    assert!((l.last().unwrap().z - 20.0).abs() < 0.3);
    // Ten sam obiekt bez profilu: zakres i automat działają jak dotąd.
    let objs = [slicer::SliceObject { layer_profile: None, ..objs.into_iter().next().unwrap() }];
    let plain = slicer::slice_objects(&objs, &cfg).unwrap();
    assert!((plain.layers.iter().find(|x| x.z >= 18.0).unwrap().height - 0.12).abs() < 1e-6);
}

/// Profil automatyczny (przycisk „Adaptive” edytora) daje warstwy jak automatyczna wysokość warstw.
#[test]
fn adaptive_profile_matches_adaptive_slicing() {
    let pyr = pyramid((100.0, 100.0));
    // Jakość 75: przy 50 skos 45° dostaje prawie bazowe 0.2 mm (schodek 0.7 · lh).
    let p = slicer::adaptive::AdaptiveParams { quality: 0.75, min_height: 0.08, max_height: 0.3 };
    let profile = slicer::layer_profile::adaptive_profile(&pyr, 0.2, 0.2, &p);
    assert!(profile.len() >= 4 && profile.len() % 2 == 0);
    assert_eq!(profile[0], 0.0);
    assert!(profile.chunks(2).zip(profile.chunks(2).skip(1)).all(|(a, b)| b[0] > a[0]));
    assert!(profile.chunks(2).all(|c| c[1] >= 0.08 - 1e-9 && c[1] <= 0.3 + 1e-9));
    // Skos 45° – cieńsze niż bazowe 0.2 mm w połowie wysokości.
    assert!(slicer::layer_profile::height_at(&profile, 5.0).unwrap() < 0.19);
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
    // Klasyczny generator obwodów (Arachne – osobny test niżej).
    let classic = ("wall_generator", serde_json::json!("classic"));
    let cfg = config("creality.k1.0.4", std::slice::from_ref(&classic));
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
    let off = config("creality.k1.0.4", &[classic.clone(), ("detect_thin_wall", serde_json::json!(false))]);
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
fn arachne_walls_replace_gap_fill() {
    let make = |g: &str| config("creality.k1.0.4", &[("wall_generator", serde_json::json!(g))]);
    let (arachne, classic) = (make("arachne"), make("classic"));
    let layer = |mesh: &TriangleMesh, cfg: &ResolvedConfig| {
        let r = slicer::slice(mesh, cfg).unwrap();
        r.layers[r.layers.len() / 2].clone()
    };
    let len = |l: &slicer::LayerToolpaths, role| {
        l.paths.iter().filter(|p| p.role == role).map(|p| p.length_mm()).sum::<f64>()
    };
    // Kostka: te same obwody co w klasycznym generatorze.
    let c = cube(20.0, (100.0, 100.0));
    let (a, k) = (layer(&c, &arachne), layer(&c, &classic));
    for role in [slicer::Role::OuterWall, slicer::Role::InnerWall] {
        assert!((len(&a, role) - len(&k, role)).abs() < 1e-6, "{role:?}");
    }
    // Klin 0.2 → 1.2 mm: obwody o zmiennej szerokości zamiast wypełnienia szczelin.
    let wedge = prism(&[(100.0, 99.9), (130.0, 99.4), (130.0, 100.6), (100.0, 100.1)], 5.0);
    let (a, k) = (layer(&wedge, &arachne), layer(&wedge, &classic));
    assert!(len(&k, slicer::Role::GapFill) > 2.0);
    assert!(len(&a, slicer::Role::GapFill) < 0.5, "{}", len(&a, slicer::Role::GapFill));
    assert!(len(&a, slicer::Role::OuterWall) > 40.0, "{}", len(&a, slicer::Role::OuterWall));
    let widths: std::collections::BTreeSet<i64> = a.paths.iter().map(|p| (p.width * 100.0).round() as i64).collect();
    assert!(widths.len() > 3, "{widths:?}");
    // Ścianki 0.5 / 0.8 / 1.2 mm: wypełnione obwodami, bez szczelin i bez dziur.
    for t in [0.5, 0.8, 1.2] {
        let wall = prism(&[(100.0, 100.0), (130.0, 100.0), (130.0, 100.0 + t), (100.0, 100.0 + t)], 5.0);
        let l = layer(&wall, &arachne);
        assert_eq!(len(&l, slicer::Role::GapFill), 0.0, "{t}");
        let h = 0.2;
        let area: f64 =
            l.paths.iter().map(|p| p.length_mm() * (p.width - h * (1.0 - std::f64::consts::PI / 4.0))).sum();
        let ratio = area / (30.0 * t);
        assert!((0.85..1.08).contains(&ratio), "{t}: {ratio}");
    }
    let fill = |l: &slicer::LayerToolpaths| {
        l.paths.iter().map(|p| p.length_mm() * (p.width - 0.2 * (1.0 - std::f64::consts::PI / 4.0))).sum::<f64>()
    };
    // Przekrój klina 21 mm²: Arachne bliżej (bez nakładania szczelin na obwody).
    assert!((fill(&a) / 21.0 - 1.0).abs() < (fill(&k) / 21.0 - 1.0).abs() + 0.01, "{} vs {}", fill(&a), fill(&k));
    assert!((0.92..1.05).contains(&(fill(&a) / 21.0)), "{}", fill(&a));
    // G-code: oba generatory dają poprawny wynik o podobnym zużyciu.
    let ga = gcode::generate(&slicer::slice(&wedge, &arachne).unwrap(), &arachne, &job());
    let gk = gcode::generate(&slicer::slice(&wedge, &classic).unwrap(), &classic, &job());
    let r = ga.stats.filament_cm3 / gk.stats.filament_cm3;
    assert!((0.85..1.05).contains(&r), "{r}");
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
    // Kotwice wypełnienia łączą linie w kilka łamanych na warstwę – bez ograniczania retrakcji
    // zostaje ich jeszcze co najmniej pół na warstwę więcej.
    assert!(on + layers / 2 < off && on <= layers + 10, "retrakcje: {on} vs {off}, warstwy {layers}");
}

/// Wartość słowa G-code (`X12.5`).
fn gword(code: &str, c: char) -> Option<f64> {
    code.split_whitespace().skip(1).find_map(|w| w.strip_prefix(c)).and_then(|v| v.parse().ok())
}

/// Przyspieszenie ustawione poleceniem (Klipper `SET_VELOCITY_LIMIT ACCEL=`, Marlin `M204 S`).
fn accel_cmd(code: &str) -> Option<f64> {
    if let Some(rest) = code.strip_prefix("SET_VELOCITY_LIMIT") {
        return rest.split_whitespace().find_map(|w| w.strip_prefix("ACCEL=")).and_then(|v| v.parse().ok());
    }
    if code.starts_with("M204") { gword(code, 'S') } else { None }
}

/// Przyspieszenie w chwili każdej ekstruzji (wg `;TYPE:`), przejazdów i liczba poleceń
/// powtarzających bieżącą wartość.
fn accels_by_role(text: &str) -> (std::collections::BTreeMap<String, Vec<f64>>, Vec<f64>, usize) {
    let mut by_role: std::collections::BTreeMap<String, Vec<f64>> = Default::default();
    let (mut travel, mut redundant) = (Vec::new(), 0);
    let (mut role, mut accel, mut layer) = (String::new(), f64::NAN, 0usize);
    for line in text.lines() {
        if let Some(t) = line.strip_prefix(";TYPE:") {
            role = t.to_string();
        } else if line.starts_with(";LAYER_CHANGE") {
            layer += 1;
        }
        let code = line.split(';').next().unwrap_or("").trim();
        if let Some(a) = accel_cmd(code) {
            if a == accel {
                redundant += 1;
            }
            accel = a;
        } else if code.starts_with("G0 ") && layer > 1 {
            travel.push(accel);
        } else if code.starts_with("G1 ") && gword(code, 'E').is_some_and(|e| e > 0.0) && gword(code, 'X').is_some() {
            let key = if layer == 1 { "first layer".to_string() } else { role.clone() };
            by_role.entry(key).or_default().push(accel);
        }
    }
    (by_role, travel, redundant)
}

#[test]
fn accelerations_per_feature() {
    let set = [
        ("default_acceleration", serde_json::json!(10000)),
        ("outer_wall_acceleration", serde_json::json!(5000)),
        ("inner_wall_acceleration", serde_json::json!(4000)),
        ("top_surface_acceleration", serde_json::json!(2000)),
        ("bridge_acceleration", serde_json::json!(2500)),
        ("sparse_infill_acceleration", serde_json::json!(8000)),
        ("internal_solid_infill_acceleration", serde_json::json!(0)),
        ("travel_acceleration", serde_json::json!(12000)),
        ("initial_layer_acceleration", serde_json::json!(1000)),
    ];
    let want = [
        ("first layer", 1000.0),
        ("External perimeter", 5000.0),
        ("Perimeter", 4000.0),
        ("Top solid infill", 2000.0),
        ("Internal bridge infill", 2500.0),
        ("Internal infill", 8000.0),
        // 0 = domyślne.
        ("Solid infill", 10000.0),
    ];
    let mesh = cube(20.0, (100.0, 100.0));
    for (printer, flavor, cmd) in
        [("creality.k1.0.4", "klipper", "SET_VELOCITY_LIMIT ACCEL="), ("creality.k1.0.4", "marlin2", "M204 S")]
    {
        let mut s = set.to_vec();
        s.push(("gcode_flavor", serde_json::json!(flavor)));
        let cfg = config(printer, &s);
        let r = slicer::slice(&mesh, &cfg).unwrap();
        let text = gcode::generate(&r, &cfg, &job()).text;
        assert!(text.contains(cmd), "{flavor}: brak {cmd}");
        let (by_role, travel, redundant) = accels_by_role(&text);
        for (role, a) in want {
            let got = by_role.get(role).unwrap_or_else(|| panic!("{flavor}: brak {role}: {:?}", by_role.keys()));
            assert!(got.iter().all(|g| *g == a), "{flavor} {role}: {a} vs {got:?}");
        }
        assert!(!travel.is_empty() && travel.iter().all(|a| *a == 12000.0), "{flavor} przejazdy: {travel:?}");
        assert_eq!(redundant, 0, "{flavor}: powtórzone polecenia przyspieszenia");
    }
}

#[test]
fn machine_limits_at_start() {
    let mesh = cube(10.0, (100.0, 100.0));
    let start_of = |set: &[(&str, serde_json::Value)]| {
        let cfg = config("creality.k1.0.4", set);
        let r = slicer::slice(&mesh, &cfg).unwrap();
        let t = gcode::generate(&r, &cfg, &job()).text;
        // Tylko część przed pierwszą warstwą.
        t[..t.find(";LAYER_CHANGE").unwrap()].to_string()
    };
    let k = start_of(&[
        ("machine_square_corner_velocity", serde_json::json!(8)),
        ("machine_min_cruise_ratio", serde_json::json!(30)),
    ]);
    assert!(k.contains("SET_VELOCITY_LIMIT SQUARE_CORNER_VELOCITY=8 MINIMUM_CRUISE_RATIO=0.3"), "{k}");
    // Po makrze startowym (nie nadpisze go).
    assert!(k.find("SQUARE_CORNER_VELOCITY").unwrap() > k.find("START_PRINT").unwrap());
    let m = start_of(&[
        ("gcode_flavor", serde_json::json!("marlin2")),
        ("machine_max_jerk_x", serde_json::json!(9)),
        ("machine_max_jerk_y", serde_json::json!(7)),
    ]);
    assert!(m.lines().any(|l| l.starts_with("M205 X9 Y7 ")), "{m}");
    assert!(m.lines().any(|l| l.starts_with("M201 X20000 Y20000 ")), "{m}");
    assert!(!m.contains("SQUARE_CORNER_VELOCITY"));
    let off = start_of(&[("emit_machine_limits_to_gcode", serde_json::json!(false))]);
    assert!(!off.contains("SQUARE_CORNER_VELOCITY") && !off.contains("M205"), "{off}");
}

#[test]
fn travel_detour_limit() {
    // Litera U: przejazdy między ramionami objeżdżają wycięcie (ok. 2× dłużej niż na wprost).
    let u = prism(
        &[
            (100., 100.),
            (140., 100.),
            (140., 140.),
            (130., 140.),
            (130., 110.),
            (110., 110.),
            (110., 140.),
            (100., 140.),
        ],
        3.0,
    );
    let run = |set: &[(&str, serde_json::Value)]| {
        let cfg = config("creality.k1.0.4", set);
        let r = slicer::slice(&u, &cfg).unwrap();
        let t = gcode::generate(&r, &cfg, &job()).text;
        let mut detours = 0;
        let mut run_len = 0;
        for l in t.lines() {
            if l.starts_with("G0 ") {
                run_len += 1;
            } else if l.starts_with("G1 X") {
                detours += usize::from(run_len > 1);
                run_len = 0;
            }
        }
        let retracts = t.lines().filter(|l| l.starts_with("G1 E-")).count();
        (detours, retracts)
    };
    let (d0, r0) = run(&[]);
    assert!(d0 > 0, "brak objazdów");
    // Limit w mm i w % – objazd dłuższy: prosto, z retrakcją.
    for set in
        [("max_travel_detour_distance", serde_json::json!(2.0)), ("max_travel_detour_percent", serde_json::json!(20.0))]
    {
        let (d, r) = run(std::slice::from_ref(&set));
        assert!(d < d0 && r > r0, "{set:?}: objazdy {d} vs {d0}, retrakcje {r} vs {r0}");
    }
    // Hojny limit – bez zmian.
    assert_eq!(run(&[("max_travel_detour_percent", serde_json::json!(900.0))]), (d0, r0));
}

#[test]
fn wipe_moves_back_along_the_path_while_retracting() {
    let mesh = cube(20.0, (100.0, 100.0));
    let set = [
        ("wipe", serde_json::json!(true)),
        ("wipe_distance", serde_json::json!(2.0)),
        ("retract_before_wipe", serde_json::json!(70)),
        ("retraction_length", serde_json::json!(0.8)),
        ("use_relative_e", serde_json::json!(true)),
        ("z_hop", serde_json::json!(0.4)),
    ];
    let cfg = config("creality.k1.0.4", &set);
    let r = slicer::slice(&mesh, &cfg).unwrap();
    let out = gcode::generate(&r, &cfg, &job());
    let lines: Vec<&str> = out.text.lines().collect();
    let (mut wipes, mut full) = (0, 0);
    let mut extruded: Vec<(f64, f64)> = Vec::new();
    let (mut x, mut y) = (f64::NAN, f64::NAN);
    let mut i = 0;
    while i < lines.len() {
        let code = lines[i].split(';').next().unwrap_or("").trim();
        if lines[i] == ";WIPE_START" {
            wipes += 1;
            // Przed wycieraniem: 70% retrakcji w miejscu.
            let before = lines[..i].iter().rev().find(|l| l.starts_with("G1 E-")).unwrap();
            assert!((gword(before, 'E').unwrap() + 0.56).abs() < 1e-4, "{before}");
            let (mut len, mut e) = (0.0, 0.0);
            i += 1;
            let first_target = (gword(lines[i], 'X').unwrap(), gword(lines[i], 'Y').unwrap());
            // Pierwszy cel leży na wydrukowanej drodze (wstecz).
            assert!(
                extruded.iter().rev().take(50).any(|p| (p.0 - first_target.0).hypot(p.1 - first_target.1) < 2.01),
                "{first_target:?}"
            );
            while lines[i] != ";WIPE_END" {
                let (nx, ny) = (gword(lines[i], 'X').unwrap(), gword(lines[i], 'Y').unwrap());
                len += (nx - x).hypot(ny - y);
                e += gword(lines[i], 'E').unwrap_or(0.0);
                (x, y) = (nx, ny);
                i += 1;
            }
            assert!(len <= 2.0 + 1e-2, "droga wycierania {len}");
            // Ruch bez retrakcji za resztę – reszta po wycieraniu w miejscu.
            let after = lines[i + 1];
            let rest = if after.starts_with("G1 E-") { gword(after, 'E').unwrap() } else { 0.0 };
            assert!((e + rest + 0.24).abs() < 2e-3, "retrakcja w trakcie {e} + reszta {rest}");
            if (len - 2.0).abs() < 1e-2 {
                full += 1;
                assert!((e + 0.24).abs() < 2e-3, "{e}");
            }
            // Kolejność: wycieranie, podniesienie Z, dopiero potem przejazd (poza zjazdem w bok
            // na końcu wydruku – ten celowo bez podnoszenia).
            let upto = lines[i + 1..]
                .iter()
                .position(|l| l.starts_with("G0") || l.starts_with(";WIPE_START") || *l == ";END_MOVE_AWAY");
            if let Some(k) = upto.filter(|&k| lines[i + 1 + k].starts_with("G0")) {
                assert!(lines[i + 1..i + 1 + k].iter().any(|l| l.starts_with("G1 Z")), "{:?}", &lines[i..i + 2 + k]);
            }
            extruded.clear();
        } else if code.starts_with("G0") || code.starts_with("G1") {
            if let (Some(nx), Some(ny)) = (gword(code, 'X'), gword(code, 'Y')) {
                if gword(code, 'E').is_some_and(|e| e > 0.0) {
                    if extruded.is_empty() {
                        extruded.push((x, y));
                    }
                    extruded.push((nx, ny));
                }
                (x, y) = (nx, ny);
            }
        }
        i += 1;
    }
    let retracts = lines.iter().filter(|l| l.starts_with("G1 E-")).count();
    assert!(wipes > 0 && wipes == retracts, "wycierania {wipes}, retrakcje {retracts}");
    assert!(full * 2 > wipes, "pełna droga wycierania: {full} z {wipes}");
    // Wycieranie liczy się jako ruch jałowy (czas dłuższy niż bez niego).
    let plain = config("creality.k1.0.4", &set[1..]);
    let t0 = gcode::generate(&slicer::slice(&mesh, &plain).unwrap(), &plain, &job()).stats;
    assert!(out.stats.travel_s > t0.travel_s);
    assert!((out.stats.filament_mm - t0.filament_mm).abs() < 1e-6);
}

fn r_layers(mesh: &TriangleMesh) -> usize {
    slicer::slice(mesh, &config("creality.k1.0.4", &[])).unwrap().layers.len()
}

/// Obiekt kalibracji pocięty z zakresami wysokości i ustawieniami obiektu (jak w aplikacji).
fn slice_calib(o: &slicer::calib::CalibObject, printer: &str, at: (f64, f64)) -> (slicer::SliceResult, String) {
    slice_calib_on(o, printer, at, &config(printer, &[]))
}

fn slice_calib_on(
    o: &slicer::calib::CalibObject,
    printer: &str,
    at: (f64, f64),
    base: &ResolvedConfig,
) -> (slicer::SliceResult, String) {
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
        paint: (!o.paint.is_empty()).then_some(&o.paint),
        layer_profile: None,
    }];
    let r = slicer::slice_objects(&objs, base).unwrap();
    let g = gcode::generate(&r, base, &job()).text;
    (r, g)
}

// Ścianki między otworami rozdzielają obrys belki na maksymalnie cztery pętle.
fn check_bar_seams(result: &slicer::SliceResult) {
    use core_geom::scaled;
    for layer in result.layers.iter().filter(|l| l.z > 4.001 && l.z <= 20.001) {
        let mut count = 0;
        let mut end = None;
        for path in &layer.paths {
            let start = path.points[0];
            // Zmiana prędkości nawisu lub szerokości ścieżki nie tworzy nowego szwu.
            let continued = end == Some(start);
            end = if path.closed { Some(start) } else { path.points.last().copied() };
            if continued || path.role != slicer::Role::OuterWall || start.x >= scaled(149.) || start.y < scaled(166.) {
                continue;
            }
            if layer.z > 19. && start.y > scaled(167.) && start.y < scaled(178.) {
                continue; // cyfry na górze belki
            }
            assert!(
                start.y < scaled(167.) && (scaled(102.5)..scaled(146.6)).contains(&start.x),
                "bar seam at {start:?}, Z={}",
                layer.z
            );
            count += 1;
        }
        assert!((1..=4).contains(&count), "{count} bar seams at Z={}", layer.z);
    }
}

#[test]
fn plyline_one_horizontal_hole_layers_keep_pa_steps() {
    use slicer::calib::{CalibKind, CalibRequest, generate};
    let c = generate(&CalibRequest { kind: CalibKind::PlylineOne, start: 0., end: 0., step: 0. }).unwrap();
    let o = &c.objects[0];
    let printer = "creality.k1max.0.4";
    let mut settings = o.changes.iter().map(|(k, v)| (k.as_str(), v.clone())).collect::<Vec<_>>();
    settings.push(("horizontal_hole_layers", serde_json::json!(true)));
    let (result, _) = slice_calib_on(o, printer, (150., 150.), &config(printer, &settings));
    check_bar_seams(&result);
    for z in [5.08, 7.08, 9.08, 14.96, 16.96, 18.96] {
        assert!(result.layers.iter().any(|l| (l.z - z).abs() < 1e-6 && (l.height - 0.08).abs() < 1e-6));
    }
    let pa = result.layers.iter().filter(|l| l.z > 24.0001).collect::<Vec<_>>();
    assert_eq!(pa.len(), 120);
    assert!(pa.iter().all(|l| l.height == 0.2));
}

#[test]
fn plyline_one_pa_only_above_measurements() {
    use slicer::calib::{CalibKind, CalibRequest, generate};
    let c = generate(&CalibRequest { kind: CalibKind::PlylineOne, start: 0., end: 0., step: 0. }).unwrap();
    assert_eq!(c.steps.len(), 11);
    let o = &c.objects[0];
    assert_eq!(o.mesh.bounding_box().unwrap().size(), Vec3::new(100., 60., 48.));
    for (i, step) in c.steps.iter().enumerate() {
        let height = 20 + i * 2;
        assert_eq!(step.place, format!("{}–{} mm", height, height + 2));
        assert_eq!(o.ranges[i].from_z, height as f64 + 4.);
        assert_eq!(o.ranges[i].to_z, height as f64 + 6.);
    }
    // Długie kreski na lewej ścianie mają środek 20, 30 i 40 mm nad płytą o grubości 4 mm.
    let mut marks: Vec<_> = o
        .mesh
        .vertices
        .iter()
        .filter(|p| (p.x - 4.6).abs() < 1e-4 && (p.y - 8.).abs() < 1e-4)
        .map(|p| ((p.z - 4.) * 10.).round() as i32)
        .collect();
    marks.sort_unstable();
    assert_eq!(marks, [198, 202, 298, 302, 398, 402]);
    let printer = "creality.k1max.0.4";
    let settings = o.changes.iter().map(|(k, v)| (k.as_str(), v.clone())).collect::<Vec<_>>();
    let cfg = config(printer, &settings);
    let (result, g) = slice_calib_on(o, printer, (150., 150.), &cfg);
    assert!(result.layers.iter().flat_map(|l| &l.paths).any(|p| p.role == slicer::Role::BridgeInfill));
    assert!(result.layers.iter().flat_map(|l| &l.paths).all(|p| p.extruder == 0
        && !matches!(p.role, slicer::Role::Support | slicer::Role::SupportInterface | slicer::Role::Ironing)));
    assert_eq!(result.layers.len(), 240);
    check_bar_seams(&result);
    // Przekrój przez przednią ściankę wieży PA (0,90 mm). Obie pętle Arachne
    // zaczynają się w ostatniej warstwie podstawy, bez pełnego wypełnienia na ich osi.
    let tower = |layer: usize| {
        let mut edges = Vec::new();
        for path in &result.layers[layer - 1].paths {
            for pair in path.points.windows(2) {
                let [a, b] = [pair[0], pair[1]];
                if a.y == b.y
                    && (a.x.min(b.x)..a.x.max(b.x)).contains(&core_geom::scaled(175.))
                    && (136.0..136.9).contains(&core_geom::unscaled(a.y))
                {
                    assert_eq!(path.role, slicer::Role::OuterWall);
                    edges.push(a.y);
                }
            }
        }
        edges.sort_unstable();
        edges
    };
    assert_eq!(tower(20).len(), 2);
    assert_eq!(tower(20), tower(21));
    let mut layer = 0;
    let mut pa = Vec::new();
    for line in g.lines() {
        if line == ";LAYER_CHANGE" {
            layer += 1;
        }
        if let Some(v) = line.strip_prefix("SET_PRESSURE_ADVANCE ADVANCE=") {
            pa.push((layer, v.parse::<f64>().unwrap()));
        }
    }
    let mut expected = vec![(1, 0.)];
    expected.extend((1..=10).map(|i| (121 + i * 10, i as f64 / 100.)));
    expected.push((231, 0.));
    assert_eq!(pa, expected);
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
    // Presety generyczne i stałe presety testowe drukarek (`tests/fixtures/legacy-profiles`:
    // dawne ręcznie pisane Bambu A1, Prusa MK4S, Creality K1/K1 Max) – testy nie zależą od
    // generowanej biblioteki producentów.
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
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
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&second), ranges: vec![], paint: None, layer_profile: None },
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

/// Światło otworu na osi X = 120 mm, z uwzględnieniem rzeczywistej szerokości ścian.
fn opening_widths(result: &slicer::SliceResult, y: f64) -> Vec<(f64, f64, u8)> {
    let mid = core_geom::scaled(y);
    let mut rows = Vec::new();
    for layer in &result.layers {
        let mut sides = Vec::new();
        for path in layer.paths.iter().filter(|p| p.role == slicer::Role::OuterWall) {
            for pair in path.points.windows(2) {
                let [a, b] = [pair[0], pair[1]];
                if a.x == b.x && (a.y.min(b.y)..a.y.max(b.y)).contains(&mid) {
                    let gap = (core_geom::unscaled(a.x) - 120.).abs() - path.width / 2.;
                    if gap < 8. {
                        sides.push((gap, path.overhang));
                    }
                }
            }
        }
        if !sides.is_empty() {
            assert_eq!(sides.len(), 2);
            rows.push((layer.z, sides[0].0 + sides[1].0, sides[0].1.max(sides[1].1)));
        }
    }
    rows
}

#[test]
fn horizontal_hole_layers_round_both_arcs_and_support_the_last_wall() {
    use serde_json::json;
    let hole = wizard_object(slicer::calib::CalibKind::HorizontalHoles, "Horizontal hole Ø14");
    let set = [
        ("initial_layer_height", json!(0.20)),
        ("layer_height", json!(0.24)),
        ("outer_wall_line_width", json!(0.45)),
        ("horizontal_hole_layers", json!(true)),
    ];
    let cfg = config("creality.k1.0.4", &set);
    let r = slicer::slice(&hole, &cfg).unwrap();
    let base = slicer::slice(&hole, &config("creality.k1.0.4", &set[..3])).unwrap();
    let a = opening_widths(&base, 120.);
    let c = opening_widths(&r, 120.);
    assert!((a.first().unwrap().1 - 2.556).abs() < 0.02);
    assert!((a.last().unwrap().1 - 3.293).abs() < 0.02);
    assert!((c.first().unwrap().1 - 1.424).abs() < 0.02);
    assert!((c.last().unwrap().1 - 2.071).abs() < 0.02);
    assert!((c.last().unwrap().0 - 18.96).abs() < 1e-6);
    assert!((c.first().unwrap().0 - 5.08).abs() < 1e-6);
    assert_eq!(a.iter().filter(|e| e.2 == 5).count(), 3);
    assert!(c.iter().all(|e| e.2 < 5));
    assert!(r.layers.iter().all(|l| l.height >= 0.08 - 1e-8 && l.height <= 0.24 + 1e-8));
    assert_eq!(r.layers.last().unwrap().z, base.layers.last().unwrap().z);
    assert!(r.layers.iter().filter(|l| (6.0..17.0).contains(&l.z)).all(|l| l.height == 0.24));
    let g = gcode::generate(&r, &cfg, &job());
    assert_eq!(g.text.matches(";LAYER_CHANGE").count(), r.layers.len());
}

#[test]
fn compensated_arch_closes_progressively_beside_a_flat_bridge() {
    use serde_json::json;
    let hole = wizard_object(slicer::calib::CalibKind::HorizontalHoles, "Horizontal hole Ø14");
    let mut bridge = mesh::primitives::prism(
        &[(108., 0.), (114., 0.), (114., 19.), (126., 19.), (126., 0.), (132., 0.), (132., 24.), (108., 24.)],
        0.,
        10.,
    );
    for v in &mut bridge.vertices {
        *v = Vec3::new(v.x, 155. - v.z, v.y);
    }
    let cfg = config(
        "creality.k1max.0.4",
        &[
            ("layer_height", json!(0.24)),
            ("outer_wall_line_width", json!(0.42)),
            ("brick_layers", json!(true)),
            ("horizontal_hole_layers", json!(true)),
            ("horizontal_hole_compensation", json!(0.524)),
            ("filament_shrinkage_compensation_z", json!(102.25)),
            ("xy_contour_compensation", json!(-0.015)),
        ],
    );
    let result = slicer::slice(&mesh::primitives::merge([&hole, &bridge]), &cfg).unwrap();
    let arch = opening_widths(&result, 120.);
    let flat = opening_widths(&result, 150.);
    let top = 19. / 1.0225 + 0.524;
    assert!((arch.last().unwrap().0 - (top - 0.04)).abs() < 1e-5);
    for pair in arch.windows(2).filter(|p| p[0].0 > 17.5) {
        let step = (pair[0].1 - pair[1].1) / 2.;
        assert!(step > 0.01 && step < 0.42, "{pair:?}");
    }
    assert!((flat.last().unwrap().0 - top).abs() < 0.09);
    assert!(flat.last().unwrap().1 > 11.);
}

#[test]
fn horizontal_hole_layers_respect_printer_limits_and_manual_overrides() {
    use serde_json::json;
    let mut hole = wizard_object(slicer::calib::CalibKind::HorizontalHoles, "Horizontal hole Ø10");
    for v in &mut hole.vertices {
        let (x, y) = (v.x - 120., v.y - 120.);
        v.x = 120. + 0.8 * x - 0.6 * y;
        v.y = 120. + 0.6 * x + 0.8 * y;
    }
    let cfg = config(
        "creality.k1.0.4",
        &[
            ("horizontal_hole_layers", json!(true)),
            ("layer_height", json!(0.20)),
            ("min_layer_height", json!(0.16)),
            ("max_layer_height", json!(0.20)),
        ],
    );
    let mut obj = slicer::SliceObject {
        mesh: &hole,
        config: None,
        paint: None,
        layer_profile: None,
        ranges: vec![slicer::HeightRange { from_z: 4., to_z: 6., config: &cfg }],
    };
    let r = slicer::slice_objects(std::slice::from_ref(&obj), &cfg).unwrap();
    assert!(r.layers.iter().all(|l| (0.159999..=0.200001).contains(&l.height)));
    assert!(r.layers.iter().filter(|l| l.z < 6.).all(|l| l.height == 0.20));
    assert!(r.layers.iter().any(|l| l.z > 14. && l.height < 0.19));
    obj.layer_profile = Some(&[0., 0.18, 20., 0.18]);
    let manual = slicer::slice_objects(&[obj], &cfg).unwrap();
    assert!(manual.layers.iter().skip(1).all(|l| (l.height - 0.18).abs() < 1e-8));
}

#[test]
fn horizontal_hole_layers_ignore_solid_cylinders() {
    let mut cylinder = mesh::primitives::cylinder((120., 7.), 7., 10., 96);
    for v in &mut cylinder.vertices {
        *v = Vec3::new(v.x, 125. - v.z, v.y);
    }
    let layers = |enabled| {
        let cfg = config("creality.k1.0.4", &[("horizontal_hole_layers", serde_json::json!(enabled))]);
        slicer::slice(&cylinder, &cfg).unwrap().layers.into_iter().map(|l| l.z).collect::<Vec<_>>()
    };
    assert_eq!(layers(true), layers(false));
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
                // Linie siatki (45°) i łączniki wzdłuż prostokątnych krawędzi obszaru rzadkiego
                // (ściany bloku, pas pełnego wypełnienia wokół otworu) – w porządku.
                let along_edge = dx.abs() < 0.05 * len || dy.abs() < 0.05 * len;
                if len < 0.5 || (dx.abs() - dy.abs()).abs() < 0.05 * len || along_edge {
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
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&second), ranges: vec![], paint: None, layer_profile: None },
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
fn combined_infill_every_second_layer_by_default() {
    // Warstwy 0.2 mm, dysza 0.4 mm: domyślny limit (średnica dyszy) łączy po dwie warstwy.
    let cfg = config(
        "creality.k1.0.4",
        &[("infill_combination", serde_json::json!(true)), ("layer_height", serde_json::json!(0.2))],
    );
    let r = slicer::slice(&cube(20.0, (100.0, 100.0)), &cfg).unwrap();
    let has: Vec<bool> =
        r.layers[10..40].iter().map(|l| l.paths.iter().any(|p| p.role == slicer::Role::SparseInfill)).collect();
    let printed = has.iter().filter(|h| **h).count();
    assert!((13..=17).contains(&printed), "wypełnienie na {printed} z 30 warstw: {has:?}");
}

#[test]
fn combined_infill_keeps_the_amount_of_material() {
    // Łączenie zmienia liczbę i grubość linii, ale nie ilość materiału (ta sama gęstość).
    let fil = |on: bool| {
        let cfg = config("creality.k1.0.4", &[("infill_combination", serde_json::json!(on))]);
        let r = slicer::slice(&cube(40.0, (100.0, 100.0)), &cfg).unwrap();
        gcode::generate(&r, &cfg, &job()).stats.filament_mm
    };
    let (off, on) = (fil(false), fil(true));
    assert!((on / off - 1.0).abs() < 0.02, "bez łączenia {off:.0} mm, z łączeniem {on:.0} mm");
}

#[test]
fn range_temperature_survives_a_tool_change_mid_layer() {
    // Dwa filamenty, zmiana co warstwę; zakres 5–10 mm z temperaturą 237 °C – po każdej zmianie
    // narzędzia w tym zakresie dalej 237, a nie temperatura z presetu filamentu.
    let fils = ["generic.filament.pla", "generic.filament.petg"];
    let cfg = config_fils("creality.k1.0.4", &fils, &[]);
    let second = config_fils("creality.k1.0.4", &fils, &[("extruder", serde_json::json!(2))]);
    let range = config_fils("creality.k1.0.4", &fils, &[("nozzle_temperature", serde_json::json!(237))]);
    let (a, b) = (cube(10.0, (100.0, 100.0)), cube(10.0, (130.0, 100.0)));
    let objs = [
        slicer::SliceObject {
            mesh: &a,
            config: None,
            ranges: vec![slicer::HeightRange { from_z: 5.0, to_z: 10.0, config: &range }],
            paint: None,
            layer_profile: None,
        },
        slicer::SliceObject { mesh: &b, config: Some(&second), ranges: vec![], paint: None, layer_profile: None },
    ];
    let r = slicer::slice_objects(&objs, &cfg).unwrap();
    let t = gcode::generate(&r, &cfg, &job()).text;
    let layers: Vec<&str> = t.split(";LAYER_CHANGE").collect();
    assert!(t.contains("M104 S237"), "zakres ustawia 237 °C");
    for l in &layers[28..48] {
        for line in l.lines().filter(|l| l.starts_with("M104 S") || l.starts_with("M109 S")) {
            assert!(line.ends_with("S237"), "{line} w zakresie 237 °C");
        }
    }
}

#[test]
fn z_hop_follows_the_active_filament() {
    // PLA: z-hop drukarki 0.2 mm; PETG (generic) nadpisuje z_hop na 0.4 mm.
    let fils = ["generic.filament.pla", "generic.filament.petg"];
    let cfg = config_fils("creality.k1.0.4", &fils, &[]);
    let second = config_fils("creality.k1.0.4", &fils, &[("extruder", serde_json::json!(2))]);
    // Obiekt PETG z dwóch kostek: przejazd między nimi wymaga retrakcji i z-hopu.
    let a = mesh::primitives::merge([&cube(10.0, (100.0, 100.0)), &cube(10.0, (100.0, 130.0))]);
    let b = mesh::primitives::merge([&cube(10.0, (130.0, 100.0)), &cube(10.0, (130.0, 130.0))]);
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&second), ranges: vec![], paint: None, layer_profile: None },
    ];
    let r = slicer::slice_objects(&objs, &cfg).unwrap();
    let t = gcode::generate(&r, &cfg, &job()).text;
    let parts: Vec<&str> = t.split(";LAYER_CHANGE").collect();
    // Filament aktywny na początku warstwy: ostatnie T przed nią.
    let tool_of = |s: &str| {
        s.lines().filter_map(|l| l.trim().strip_prefix('T').and_then(|n| n.parse::<usize>().ok())).next_back()
    };
    let mut tool = parts[..20].iter().rev().find_map(|p| tool_of(p));
    // Największe podniesienie nad wysokością warstwy dla każdego filamentu.
    let (mut base, mut hop) = (f64::INFINITY, [0.0f64; 2]);
    for line in parts[20].lines() {
        let w = line.split(';').next().unwrap_or("").trim();
        if let Some(n) = w.strip_prefix('T').and_then(|n| n.parse().ok()) {
            tool = Some(n);
        }
        if !(w.starts_with("G0") || w.starts_with("G1")) {
            continue;
        }
        if let Some(z) = w.split_whitespace().find_map(|p| p.strip_prefix('Z')).and_then(|z| z.parse::<f64>().ok()) {
            base = base.min(z);
            if let Some(tl) = tool {
                hop[tl] = hop[tl].max(z - base);
            }
        }
    }
    assert!((hop[0] - 0.2).abs() < 0.02 && (hop[1] - 0.4).abs() < 0.02, "z-hop PLA/PETG: {hop:?}");
}

/// Własny G-code zmieniający przyspieszenie: następne ustawienie emitera jest wysyłane mimo tej
/// samej wartości co wcześniej (inaczej zostałoby przyspieszenie z makra).
#[test]
fn acceleration_is_set_again_after_custom_gcode() {
    let set = [
        ("default_acceleration", serde_json::json!(10000)),
        ("travel_acceleration", serde_json::json!(10000)),
        ("layer_change_gcode", serde_json::json!("M204 S500")),
    ];
    let cfg = config("creality.k1.0.4", &set);
    let r = slicer::slice(&cube(10.0, (100.0, 100.0)), &cfg).unwrap();
    let out = gcode::generate(&r, &cfg, &job());
    assert!(out.text.contains("M204 S500"));
    let (by_role, travel, _) = accels_by_role(&out.text);
    assert!(travel.iter().all(|a| *a != 500.0), "przejazd z przyspieszeniem z makra");
    for (role, v) in by_role {
        assert!(v.iter().all(|a| *a != 500.0), "{role}: przyspieszenie z makra");
    }
}

/// Po wycieraniu przejazd sprawdzony w obrębie wyspy (omijanie ścian) wraca najpierw do punktu,
/// w którym zaczęło się wycieranie; bez omijania ścian jedzie od razu do celu.
#[test]
fn travel_after_wipe_starts_where_it_was_checked() {
    let returns = |avoid: bool| {
        let set = [
            ("wipe", serde_json::json!(true)),
            ("wipe_distance", serde_json::json!(2.0)),
            ("reduce_crossing_wall", serde_json::json!(avoid)),
            ("reduce_infill_retraction", serde_json::json!(false)),
        ];
        let cfg = config("creality.k1.0.4", &set);
        let r = slicer::slice(&cube(20.0, (100.0, 100.0)), &cfg).unwrap();
        let text = gcode::generate(&r, &cfg, &job()).text;
        let lines: Vec<&str> = text.lines().collect();
        let (mut x, mut y) = (f64::NAN, f64::NAN);
        let (mut start, mut back, mut wipes) = (None, 0, 0);
        let mut after_wipe = false;
        for l in &lines {
            let code = l.split(';').next().unwrap_or("").trim();
            if *l == ";WIPE_START" {
                start = Some((x, y));
                wipes += 1;
            } else if *l == ";WIPE_END" {
                after_wipe = true;
            }
            if code.starts_with("G0 ") || code.starts_with("G1 ") {
                if let (Some(nx), Some(ny)) = (gword(code, 'X'), gword(code, 'Y')) {
                    if after_wipe && code.starts_with("G0 ") {
                        let (sx, sy) = start.unwrap();
                        if (nx - sx).hypot(ny - sy) < 1e-3 {
                            back += 1;
                        }
                        after_wipe = false;
                    }
                    (x, y) = (nx, ny);
                }
            }
        }
        (back, wipes)
    };
    let (back_on, wipes_on) = returns(true);
    let (back_off, wipes_off) = returns(false);
    assert!(wipes_on > 0 && wipes_off > 0);
    assert!(back_on > 0, "z omijaniem ścian: {back_on} z {wipes_on}");
    assert_eq!(back_off, 0);
}

#[test]
fn infill_anchors_shorten_sparse_infill() {
    // Kostka 30 mm, siatka 15%: kotwice (domyślne jak w Orce, 400% / 20 mm) zamiast długich
    // łączników wzdłuż brzegu skracają wypełnienie; `infill_anchor_max` ≥ 1000 – dawne łączniki,
    // 0 – linie bez łączenia (najkrótsze, najwięcej ścieżek).
    let c = cube(30.0, (100.0, 100.0));
    let sparse = |set: &[(&str, serde_json::Value)]| {
        let mut set = set.to_vec();
        set.push(("sparse_infill_pattern", serde_json::json!("grid")));
        set.push(("sparse_infill_density", serde_json::json!(15)));
        let r = slicer::slice(&c, &config("creality.k1.0.4", &set)).unwrap();
        let paths: Vec<_> =
            r.layers.iter().flat_map(|l| &l.paths).filter(|p| p.role == slicer::Role::SparseInfill).collect();
        (paths.iter().map(|p| p.length_mm()).sum::<f64>(), paths.len())
    };
    let (anchored, n_anchored) = sparse(&[]);
    let (legacy, _) = sparse(&[("infill_anchor_max", serde_json::json!("1000"))]);
    let (none, n_none) = sparse(&[("infill_anchor_max", serde_json::json!("0"))]);
    let (no_open, _) = sparse(&[("infill_anchor", serde_json::json!("0"))]);
    let (long_mm, _) = sparse(&[("infill_anchor", serde_json::json!("3"))]);
    assert!(none < no_open && no_open < anchored && anchored < legacy, "{none} {no_open} {anchored} {legacy}");
    // 3 mm > 400% × 0,45 mm: dłuższe kotwice.
    assert!(long_mm > anchored, "{long_mm} vs {anchored}");
    // Połączenia wzdłuż brzegu łączą linie w mniej ścieżek.
    assert!(n_anchored * 2 < n_none, "{n_anchored} vs {n_none}");
}

#[test]
fn slowdown_reasons_are_reported() {
    // Mała kostka i długi minimalny czas warstwy: warstwy zwalniają przez chłodzenie,
    // pierwsza warstwa – przez prędkość pierwszej warstwy.
    let cfg = config(
        "creality.k1.0.4",
        &[
            ("slow_down_layer_time", serde_json::json!(60)),
            ("slow_down_min_speed", serde_json::json!(5)),
            ("initial_layer_speed", serde_json::json!(20)),
        ],
    );
    let mesh = cube(10.0, (100.0, 100.0));
    let result = slicer::slice(&mesh, &cfg).unwrap();
    let out = gcode::generate(&result, &cfg, &job());
    let n = result.layers.len();
    assert_eq!(out.path_nominal.len(), n);
    assert_eq!(out.path_reasons.len(), n);
    assert_eq!(out.layer_slowdown.len(), n);
    for ((layer, nominal), reasons) in result.layers.iter().zip(&out.path_nominal).zip(&out.path_reasons) {
        assert_eq!(nominal.len(), layer.paths.len());
        assert_eq!(reasons.len(), layer.paths.len());
    }
    // Środkowa warstwa: spowolnienie chłodzeniem.
    let mid = n / 2;
    let sd = out.layer_slowdown[mid];
    assert!(sd.factor < 1.0, "{sd:?}");
    assert!(sd.time_unslowed_s < 60.0);
    assert!(out.stats.layer_times[mid] > sd.time_unslowed_s);
    let reasons = &out.path_reasons[mid];
    assert!(reasons.contains(&gcode::SlowReason::LayerTime), "{reasons:?}");
    for ((&v, &nom), &r) in out.path_speeds[mid].iter().zip(&out.path_nominal[mid]).zip(reasons) {
        if r != gcode::SlowReason::None {
            assert!(v < nom, "{v} < {nom} ({r:?})");
        }
    }
    // Pierwsza warstwa ograniczona i prędkością pierwszej warstwy, i chłodzeniem: powodem jest
    // to ograniczenie, które zabrało więcej prędkości (nie to, które działało ostatnie).
    assert!(out.layer_slowdown[0].factor < 1.0, "{:?}", out.layer_slowdown[0]);
    let mut by_first = 0;
    for ((&v, &nom), &r) in out.path_speeds[0].iter().zip(&out.path_nominal[0]).zip(&out.path_reasons[0]) {
        if v <= 0.0 || nom <= 0.0 {
            continue;
        }
        let capped = nom.min(20.0);
        let expected = if nom / capped > (capped / v).max(1.0) {
            gcode::SlowReason::FirstLayer
        } else if capped / v > 1.0 {
            gcode::SlowReason::LayerTime
        } else {
            gcode::SlowReason::None
        };
        assert_eq!(r, expected, "{v} / {nom}");
        by_first += usize::from(r == gcode::SlowReason::FirstLayer);
    }
    assert!(by_first > 0);
    // Bez minimalnego czasu warstwy: brak spowolnienia chłodzeniem, a pierwszą warstwę
    // ogranicza prędkość pierwszej warstwy.
    let fast = config(
        "creality.k1.0.4",
        &[("slow_down_layer_time", serde_json::json!(0)), ("initial_layer_speed", serde_json::json!(20))],
    );
    let out = gcode::generate(&slicer::slice(&mesh, &fast).unwrap(), &fast, &job());
    assert!(out.layer_slowdown.iter().all(|l| l.factor == 1.0));
    assert!(out.path_reasons.iter().flatten().all(|r| *r != gcode::SlowReason::LayerTime));
    let first = &out.path_reasons[0];
    assert!(first.contains(&gcode::SlowReason::FirstLayer), "{first:?}");
    assert!(out.path_reasons[1].iter().all(|r| *r != gcode::SlowReason::FirstLayer));
}

#[test]
fn raft_lifts_the_object_and_prints_under_it() {
    use slicer::Role;
    let mesh = cube(20.0, (100.0, 100.0));
    let cfg =
        config("creality.k1.0.4", &[("raft_layers", serde_json::json!(3)), ("brim_type", serde_json::json!("outer"))]);
    let result = slicer::slice(&mesh, &cfg).unwrap();
    // Tratwa: pierwsza warstwa 0,2 mm, dalej max(0,2; ¾·0,4) = 0,3 mm; obiekt 0,1 mm nad tratwą,
    // jego pierwsza warstwa – zwykłej wysokości.
    let zs: Vec<f64> = result.layers.iter().take(4).map(|l| l.z).collect();
    for (z, want) in zs.iter().zip([0.2, 0.5, 0.8, 1.1]) {
        assert!((z - want).abs() < 1e-6, "Z warstw {zs:?}");
    }
    assert_eq!(result.layers.len(), 3 + 100);
    assert!((result.layers.last().unwrap().z - 20.9).abs() < 1e-6);
    let raft_roles = [Role::Support, Role::SupportInterface, Role::Skirt];
    for l in &result.layers[..3] {
        assert!(l.paths.iter().any(|p| matches!(p.role, Role::Support | Role::SupportInterface)));
        assert!(l.paths.iter().all(|p| raft_roles.contains(&p.role)), "warstwa tratwy {}", l.index);
    }
    // Podstawa – rzadkie linie, wierzch – gęste linie styku.
    assert!(result.layers[0].paths.iter().any(|p| p.role == Role::Support));
    assert!(result.layers[2].paths.iter().all(|p| p.role != Role::Support));
    // Z tratwą bez brimu; tratwa szersza niż kostka (poszerzenie 1,5 mm + 2 mm na pierwszej).
    assert!(result.layers.iter().all(|l| l.paths.iter().all(|p| p.role != Role::Brim)));
    let min_x = result.layers[0]
        .paths
        .iter()
        .filter(|p| p.role == Role::Support)
        .flat_map(|p| p.points.iter())
        .map(|q| q.x as f64 / core_geom::SCALE)
        .fold(f64::MAX, f64::min);
    assert!(min_x < 100.0 - 3.0, "tratwa od x = {min_x}");
    assert!(result.layers[3].paths.iter().any(|p| p.role == Role::OuterWall));
    let g = gcode::generate(&result, &cfg, &job()).text;
    assert!(g.contains(";TYPE:Support"));
}

#[test]
fn skirt_height_and_draft_shield() {
    use slicer::Role;
    let mesh = cube(10.0, (100.0, 100.0));
    let skirt_layers = |set: &[(&str, serde_json::Value)]| {
        let result = slicer::slice(&mesh, &config("creality.k1.0.4", set)).unwrap();
        result.layers.iter().filter(|l| l.paths.iter().any(|p| p.role == Role::Skirt)).count()
    };
    assert_eq!(skirt_layers(&[("skirt_loops", serde_json::json!(2))]), 1);
    assert_eq!(skirt_layers(&[("skirt_loops", serde_json::json!(2)), ("skirt_height", serde_json::json!(3))]), 3);
    assert_eq!(
        skirt_layers(&[("skirt_loops", serde_json::json!(2)), ("draft_shield", serde_json::json!("enabled"))]),
        50
    );
    // Jedna pętla nad pierwszą warstwą.
    let result = slicer::slice(
        &mesh,
        &config(
            "creality.k1.0.4",
            &[
                ("skirt_loops", serde_json::json!(2)),
                ("draft_shield", serde_json::json!("enabled")),
                ("single_loop_draft_shield", serde_json::json!(true)),
            ],
        ),
    )
    .unwrap();
    let count = |li: usize| result.layers[li].paths.iter().filter(|p| p.role == Role::Skirt).count();
    assert_eq!((count(0), count(1), count(40)), (2, 1, 1));
}

#[test]
fn brim_ears_only_at_corners() {
    use slicer::Role;
    let mesh = cube(20.0, (100.0, 100.0));
    let cfg = config(
        "creality.k1.0.4",
        &[
            ("brim_type", serde_json::json!("ears")),
            ("brim_width", serde_json::json!(5)),
            ("skirt_loops", serde_json::json!(0)),
        ],
    );
    let result = slicer::slice(&mesh, &cfg).unwrap();
    let brim: Vec<_> = result.layers[0].paths.iter().filter(|p| p.role == Role::Brim).collect();
    assert!(!brim.is_empty() && brim.iter().all(|p| !p.closed));
    // Środek boku (x = 110) bez brimu.
    let mid = brim
        .iter()
        .flat_map(|p| p.points.iter())
        .any(|q| ((q.x as f64 / core_geom::SCALE) - 110.0).abs() < 2.0 && (q.y as f64 / core_geom::SCALE) < 100.0);
    assert!(!mid, "ucho na środku boku");
}

/// Prostopadłościan (osobna bryła siatki).
fn block(lo: (f64, f64, f64), hi: (f64, f64, f64)) -> TriangleMesh {
    let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    let v = [
        p(lo.0, lo.1, lo.2),
        p(hi.0, lo.1, lo.2),
        p(hi.0, hi.1, lo.2),
        p(lo.0, hi.1, lo.2),
        p(lo.0, lo.1, hi.2),
        p(hi.0, lo.1, hi.2),
        p(hi.0, hi.1, hi.2),
        p(lo.0, hi.1, hi.2),
    ];
    let quads = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]];
    TriangleMesh::from_triangle_soup(
        quads.iter().flat_map(|q| [[v[q[0]], v[q[1]], v[q[2]]], [v[q[0]], v[q[2]], v[q[3]]]]),
    )
}

/// Grzybek: słupek 10×10×10 mm, na nim płyta 30×30×3 mm (środek w `c`).
fn mushroom(c: (f64, f64)) -> TriangleMesh {
    let stem = block((c.0 - 5.0, c.1 - 5.0, 0.0), (c.0 + 5.0, c.1 + 5.0, 10.0));
    let cap = block((c.0 - 15.0, c.1 - 15.0, 10.0), (c.0 + 15.0, c.1 + 15.0, 13.0));
    TriangleMesh::from_triangle_soup(
        [stem, cap]
            .iter()
            .flat_map(|m| m.triangles.iter().map(|t| t.map(|i| m.vertices[i as usize])).collect::<Vec<_>>()),
    )
}

fn mm(q: &core_geom::Point) -> (f64, f64) {
    (core_geom::unscaled(q.x), core_geom::unscaled(q.y))
}

#[test]
fn raft_height_is_counted_once() {
    let set = |h: f64| vec![("raft_layers", serde_json::json!(3)), ("max_print_height", serde_json::json!(h))];
    // Tratwa 0,2 + 0,3 + 0,3 + odstęp 0,1 = 0,9 mm.
    assert!(slicer::slice(&cube(19.9, (100.0, 100.0)), &config("creality.k1.0.4", &set(21.0))).is_ok());
    let err = slicer::slice(&cube(20.5, (100.0, 100.0)), &config("creality.k1.0.4", &set(21.0))).unwrap_err();
    assert!(err.to_string().contains("21.40"), "{err}");
}

#[test]
fn raft_and_brim_outside_bed_warn() {
    let warns = |set: &[(&str, serde_json::Value)], at: (f64, f64)| {
        slicer::slice(&cube(10.0, at), &config("creality.k1.0.4", set)).unwrap().warnings
    };
    let beyond = |w: &[String]| w.iter().any(|w| w.contains("extend beyond the bed"));
    assert!(!beyond(&warns(&[], (1.0, 100.0))));
    assert!(beyond(&warns(&[("raft_layers", serde_json::json!(2))], (1.0, 100.0))));
    assert!(beyond(&warns(&[("brim_type", serde_json::json!("outer"))], (1.0, 100.0))));
    assert!(!beyond(&warns(&[("raft_layers", serde_json::json!(2))], (100.0, 100.0))));
    // Okrągły stół (r = 110 mm, środek 110, 110).
    let round = [("bed_shape", serde_json::json!("circle")), ("raft_layers", serde_json::json!(2))];
    assert!(beyond(&warns(&round, (2.5, 105.0))));
    assert!(!beyond(&warns(&round, (100.0, 100.0))));
}

#[test]
fn first_layer_supports_avoid_the_brim() {
    use slicer::Role;
    let mesh = mushroom((110.0, 110.0));
    let cfg = config(
        "creality.k1.0.4",
        &[
            ("enable_support", serde_json::json!(true)),
            ("brim_type", serde_json::json!("outer")),
            ("brim_width", serde_json::json!(5)),
        ],
    );
    let r = slicer::slice(&mesh, &cfg).unwrap();
    let l0 = &r.layers[0];
    assert!(l0.paths.iter().any(|p| p.role == Role::Brim));
    let sup: Vec<(f64, f64)> = l0
        .paths
        .iter()
        .filter(|p| matches!(p.role, Role::Support | Role::SupportInterface))
        .flat_map(|p| p.points.iter().map(mm))
        .collect();
    assert!(!sup.is_empty(), "podpory na stole");
    // Odległość od słupka (kwadrat 105..115) – poza brimem 5 mm.
    for (x, y) in sup {
        let dx = (105.0 - x).max(x - 115.0).max(0.0);
        let dy = (105.0 - y).max(y - 115.0).max(0.0);
        assert!(dx.hypot(dy) > 5.0 - 0.05, "podpora w brimie: {x},{y}");
    }
}

#[test]
fn raft_under_supports_and_warnings() {
    use slicer::Role;
    let mesh = mushroom((110.0, 110.0));
    let cfg = config(
        "creality.k1.0.4",
        &[
            ("enable_support", serde_json::json!(true)),
            ("raft_layers", serde_json::json!(3)),
            ("brim_type", serde_json::json!("outer")),
        ],
    );
    let r = slicer::slice(&mesh, &cfg).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("brim is not printed with a raft")), "{:?}", r.warnings);
    // Podpory stoją na tratwie: na pierwszej warstwie obiektu są, na tratwie – tylko tratwa.
    assert!(r.layers[3].paths.iter().any(|p| p.role == Role::Support));
    assert!(r.layers.iter().all(|l| l.paths.iter().all(|p| p.role != Role::Brim)));
    // Tratwa sięga pod podpory płyty (do ±15 mm od środka) – nie tylko pod słupek.
    let far = r.layers[1]
        .paths
        .iter()
        .filter(|p| matches!(p.role, Role::Support | Role::SupportInterface))
        .flat_map(|p| p.points.iter().map(mm))
        .map(|(x, y)| (x - 110.0).abs().max((y - 110.0).abs()))
        .fold(0.0, f64::max);
    assert!(far > 13.0, "tratwa do {far} mm");
}

#[test]
fn raft_with_prime_tower() {
    use slicer::Role;
    let fils = ["generic.filament.pla", "generic.filament.petg"];
    let cfg = config_fils("creality.k1.0.4", &fils, &[("raft_layers", serde_json::json!(2))]);
    let second = config_fils("creality.k1.0.4", &fils, &[("extruder", serde_json::json!(2))]);
    let (a, b) = (cube(10.0, (100.0, 100.0)), cube(10.0, (130.0, 100.0)));
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&second), ranges: vec![], paint: None, layer_profile: None },
    ];
    let r = slicer::slice_objects(&objs, &cfg).unwrap();
    // Wieża od pierwszej warstwy tratwy; nie wchodzi na tratwę (kostki ± poszerzenie 1,5 + 2 mm).
    for l in &r.layers[..2] {
        assert!(l.paths.iter().any(|p| p.role == Role::WipeTower), "wieża na warstwie {}", l.index);
        assert!(
            l.paths.iter().any(|p| matches!(p.role, Role::Support | Role::SupportInterface)),
            "tratwa na warstwie {}",
            l.index
        );
        for (x, y) in l.paths.iter().filter(|p| p.role == Role::WipeTower).flat_map(|p| p.points.iter().map(mm)) {
            assert!(!((96.0..144.0).contains(&x) && (96.0..114.0).contains(&y)), "wieża na tratwie: {x},{y}");
        }
    }
    let z: Vec<f64> = r.layers.iter().take(3).map(|l| l.z).collect();
    assert!((z[2] - (0.2 + 0.3 + 0.1 + 0.2)).abs() < 1e-6, "{z:?}");
}

#[test]
fn per_object_brim_and_plate_wide_warning() {
    use slicer::Role;
    let cfg = config("creality.k1.0.4", &[("skirt_loops", serde_json::json!(0))]);
    let with_brim =
        config("creality.k1.0.4", &[("skirt_loops", serde_json::json!(0)), ("brim_type", serde_json::json!("outer"))]);
    let (a, b) = (cube(10.0, (100.0, 100.0)), cube(10.0, (130.0, 100.0)));
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&with_brim), ranges: vec![], paint: None, layer_profile: None },
    ];
    let r = slicer::slice_objects(&objs, &cfg).unwrap();
    let brim: Vec<(f64, f64)> =
        r.layers[0].paths.iter().filter(|p| p.role == Role::Brim).flat_map(|p| p.points.iter().map(mm)).collect();
    assert!(!brim.is_empty());
    assert!(brim.iter().all(|&(x, _)| x > 120.0), "brim tylko wokół drugiej kostki");
    assert!(!r.warnings.iter().any(|w| w.contains("apply to the whole plate")));
    // Tratwa ustawiona w obiekcie – pomijana z ostrzeżeniem.
    let with_raft =
        config("creality.k1.0.4", &[("skirt_loops", serde_json::json!(0)), ("raft_layers", serde_json::json!(2))]);
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&with_raft), ranges: vec![], paint: None, layer_profile: None },
    ];
    let r = slicer::slice_objects(&objs, &cfg).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("apply to the whole plate")), "{:?}", r.warnings);
    assert!(
        (r.layers[0].z - 0.2).abs() < 1e-6 && r.layers.iter().all(|l| l.paths.iter().all(|p| p.role != Role::Support))
    );
}

#[test]
fn zero_threshold_warns_about_automatic_supports() {
    let mesh = mushroom((110.0, 110.0));
    let cfg = config(
        "creality.k1.0.4",
        &[("enable_support", serde_json::json!(true)), ("support_threshold_angle", serde_json::json!(0))],
    );
    let r = slicer::slice(&mesh, &cfg).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("overhang threshold 0°")), "{:?}", r.warnings);
    let cfg = config("creality.k1.0.4", &[("enable_support", serde_json::json!(true))]);
    assert!(!slicer::slice(&mesh, &cfg).unwrap().warnings.iter().any(|w| w.contains("overhang threshold 0°")));
}

fn signed_area(p: &slicer::ExtrusionPath) -> f64 {
    let n = p.points.len();
    (0..n)
        .map(|i| {
            let (a, b) = (p.points[i], p.points[(i + 1) % n]);
            a.x as f64 * b.y as f64 - b.x as f64 * a.y as f64
        })
        .sum::<f64>()
}

/// Szew i ściany (Orca: `seam_gap`, `wall_direction`, `only_one_wall_first_layer`,
/// `alternate_extra_wall`, `is_infill_first`, `wipe_before_external_loop`, `wipe_on_loops`,
/// `staggered_inner_seams`).
#[test]
fn seam_and_wall_options() {
    use serde_json::json;
    let mesh = cube(20.0, (100.0, 100.0));
    let slice = |set: &[(&str, serde_json::Value)]| {
        let cfg = config("creality.k1.0.4", set);
        (slicer::slice(&mesh, &cfg).unwrap(), cfg)
    };
    let classic = ("wall_generator", json!("classic"));
    let walls = |r: &slicer::SliceResult, li: usize, role: slicer::Role| -> Vec<slicer::ExtrusionPath> {
        r.layers[li].paths.iter().filter(|p| p.role == role).cloned().collect()
    };
    use slicer::Role::*;
    // Domyślna przerwa 10% dyszy: pętla kończy się ~0,04 mm przed szwem.
    let (r, _) = slice(std::slice::from_ref(&classic));
    for p in walls(&r, 10, OuterWall) {
        assert!(!p.closed);
        let gap = core_geom::unscaled(p.points[0].distance_to(*p.points.last().unwrap()) as i64);
        assert!((gap - 0.04).abs() < 0.01, "{gap}");
    }
    let (r, _) = slice(&[classic.clone(), ("seam_gap", json!("0"))]);
    let ccw = walls(&r, 10, OuterWall);
    assert!(ccw.iter().all(|p| p.closed && signed_area(p) > 0.0));
    let (r, _) = slice(&[classic.clone(), ("seam_gap", json!("0")), ("wall_direction", json!("cw"))]);
    assert!(walls(&r, 10, OuterWall).iter().all(|p| p.closed && signed_area(p) < 0.0));
    // Jedna ściana na pierwszej warstwie, dodatkowa co drugą.
    let (r, _) = slice(&[classic.clone(), ("only_one_wall_first_layer", json!(true))]);
    assert!(walls(&r, 0, InnerWall).is_empty() && !walls(&r, 1, InnerWall).is_empty());
    let (r, _) = slice(&[classic.clone(), ("alternate_extra_wall", json!(true))]);
    assert_eq!(walls(&r, 11, InnerWall).len(), walls(&r, 10, InnerWall).len() + 1);
    // Wypełnienie przed ścianami.
    let (r, _) = slice(&[classic.clone(), ("is_infill_first", json!(true))]);
    let ps = &r.layers[10].paths;
    let first = |role: slicer::Role| ps.iter().position(|p| p.role == role).unwrap();
    assert!(first(SparseInfill) < first(OuterWall) && first(SparseInfill) < first(InnerWall));
    // Dojazd do szwu i ruch do środka po ścianie zewnętrznej – w G-code ruchy bez wytłaczania.
    let set = [classic.clone(), ("wipe_before_external_loop", json!(true)), ("wipe_on_loops", json!(true))];
    let (r, cfg) = slice(&set);
    let outer = walls(&r, 10, OuterWall);
    assert!(outer.iter().all(|p| p.approach.is_some() && p.exit.is_some()));
    for p in &outer {
        // Oba punkty w głębi materiału (wewnątrz konturu kostki), blisko szwu.
        for q in [p.approach.unwrap(), p.exit.unwrap()] {
            let (x, y) = (core_geom::unscaled(q.x), core_geom::unscaled(q.y));
            assert!(x > 100.0 && x < 120.0 && y > 100.0 && y < 120.0, "{x} {y}");
            assert!(core_geom::unscaled(q.distance_to(p.points[0]) as i64) < 0.45);
        }
    }
    let plain = gcode::generate(&slice(std::slice::from_ref(&classic)).0, &cfg, &job()).text;
    let moved = gcode::generate(&r, &cfg, &job()).text;
    let travels = |t: &str| t.lines().filter(|l| l.starts_with("G0 ")).count();
    assert!(travels(&moved) > travels(&plain));
    // Przesunięte szwy ścian wewnętrznych.
    let starts = |r: &slicer::SliceResult| walls(r, 10, InnerWall).iter().map(|p| p.points[0]).collect::<Vec<_>>();
    let (a, _) = slice(&[classic.clone(), ("wall_loops", json!(4))]);
    let (b, _) = slice(&[classic.clone(), ("wall_loops", json!(4)), ("staggered_inner_seams", json!(true))]);
    assert_ne!(starts(&a), starts(&b));
}

/// Szczegóły wypełnienia (Orca: `thick_internal_bridges`, `extra_solid_infills`,
/// `top_surface_density`, `internal_bridge_angle`, `ironing_*`).
#[test]
fn infill_detail_options() {
    use serde_json::json;
    let mesh = cube(20.0, (100.0, 100.0));
    let slice = |set: &[(&str, serde_json::Value)]| slicer::slice(&mesh, &config("creality.k1.0.4", set)).unwrap();
    use slicer::Role::*;
    let of = |r: &slicer::SliceResult, role: slicer::Role| -> Vec<slicer::ExtrusionPath> {
        r.layers.iter().flat_map(|l| l.paths.iter().filter(|p| p.role == role).cloned()).collect()
    };
    // Mosty wewnętrzne grube domyślnie (wysokość = średnica dyszy).
    let r = slice(&[]);
    let bridges = of(&r, InternalBridgeInfill);
    assert!(!bridges.is_empty() && bridges.iter().all(|p| (p.height - 0.4).abs() < 1e-9));
    let r = slice(&[("thick_internal_bridges", json!(false))]);
    assert!(of(&r, InternalBridgeInfill).iter().all(|p| p.height < 0.39));
    // Co 10. warstwa pełna.
    let r = slice(&[("extra_solid_infills", json!("10"))]);
    let l = &r.layers[49];
    assert!(l.paths.iter().any(|p| p.role == SolidInfill) && !l.paths.iter().any(|p| p.role == SparseInfill));
    assert!(r.layers[48].paths.iter().any(|p| p.role == SparseInfill));
    // Górna powierzchnia o połowie gęstości – mniej więcej połowa linii.
    let len = |r: &slicer::SliceResult| of(r, TopSolidInfill).iter().map(|p| p.length_mm()).sum::<f64>();
    let ratio = len(&slice(&[("top_surface_density", json!(50))])) / len(&slice(&[]));
    assert!((0.4..0.65).contains(&ratio), "{ratio}");
    // Prasowanie koncentryczne i z odsunięciem od krawędzi.
    let iron = [("ironing_type", json!("top"))];
    let lines = of(&slice(&iron), Ironing);
    let rings = of(&slice(&[iron[0].clone(), ("ironing_pattern", json!("concentric"))]), Ironing);
    assert!(!lines.is_empty() && !rings.is_empty());
    let reach = |ps: &[slicer::ExtrusionPath]| {
        ps.iter().flat_map(|p| p.points.iter()).map(|q| core_geom::unscaled(q.x)).fold(f64::MAX, f64::min)
    };
    let inset = of(&slice(&[iron[0].clone(), ("ironing_inset", json!(1.0))]), Ironing);
    assert!(reach(&inset) > reach(&lines) + 0.9);
}

/// Inne opcje procesu i drukarki (Orca: `z_offset`, `gcode_add_line_number`, `disable_m73`,
/// `slicing_mode`, `precise_z_height`, `elefant_foot_compensation_layers`, przepływ na
/// początku i końcu spirali).
#[test]
fn misc_process_options() {
    use serde_json::json;
    let mesh = cube(20.0, (100.0, 100.0));
    let run_g = |printer: &str, m: &TriangleMesh, set: &[(&str, serde_json::Value)]| {
        let cfg = config(printer, set);
        let r = slicer::slice(m, &cfg).unwrap();
        (gcode::generate(&r, &cfg, &job()), r)
    };
    let first_z = |t: &str| {
        let body = &t[t.find(";LAYER_CHANGE").unwrap()..];
        body.lines().find_map(|l| l.strip_prefix("G1 Z").map(|z| z.split(' ').next().unwrap().parse::<f64>().unwrap()))
    };
    let (plain, _) = run_g("creality.k1.0.4", &mesh, &[]);
    let (shifted, _) = run_g("creality.k1.0.4", &mesh, &[("z_offset", json!(0.1))]);
    assert!((first_z(&shifted.text).unwrap() - first_z(&plain.text).unwrap() - 0.1).abs() < 1e-6);
    let (numbered, _) = run_g("creality.k1.0.4", &mesh, &[("gcode_add_line_number", json!(true))]);
    assert!(numbered.text.lines().any(|l| l.starts_with("N1 ")));
    assert!(numbered.text.lines().filter(|l| l.starts_with("G1 ")).count() == 0);
    let (prusa, _) = run_g("prusa.mk4s.0.4", &mesh, &[]);
    let (no_m73, _) = run_g("prusa.mk4s.0.4", &mesh, &[("disable_m73", json!(true))]);
    assert!(prusa.text.contains("M73 P") && !no_m73.text.contains("M73 P"));
    // Dwie zagnieżdżone powłoki: zwykle jedna bryła, parzysto-nieparzyście – rura.
    let outer = cube(20.0, (100.0, 100.0));
    let inner = cube(10.0, (105.0, 105.0));
    let mut nested = outer.clone();
    let base = nested.vertices.len() as u32;
    nested.vertices.extend(inner.vertices.iter().map(|v| Vec3::new(v.x, v.y, v.z + 5.0)));
    nested.triangles.extend(inner.triangles.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
    let loops = |set: &[(&str, serde_json::Value)]| {
        let (_, r) = run_g("creality.k1.0.4", &nested, set);
        r.layers[40].paths.iter().filter(|p| p.role == slicer::Role::OuterWall).count()
    };
    assert_eq!(loops(&[]), 1);
    assert_eq!(loops(&[("slicing_mode", json!("even_odd"))]), 2);
    // Wysokość 20,1 mm: ostatnia warstwa dokładnie na górze modelu.
    let tall = prism(&[(100., 100.), (120., 100.), (120., 120.), (100., 120.)], 20.1);
    let (_, r) = run_g("creality.k1.0.4", &tall, &[("precise_z_height", json!(true))]);
    assert!((r.layers.last().unwrap().z - 20.1).abs() < 1e-6, "{}", r.layers.last().unwrap().z);
    // Stopa słonia na trzech warstwach – zmniejszenie maleje.
    let width = |r: &slicer::SliceResult, li: usize| {
        let xs: Vec<f64> = r.layers[li]
            .paths
            .iter()
            .filter(|p| p.role == slicer::Role::OuterWall)
            .flat_map(|p| p.points.iter().map(|q| core_geom::unscaled(q.x)))
            .collect();
        xs.iter().cloned().fold(f64::MIN, f64::max) - xs.iter().cloned().fold(f64::MAX, f64::min)
    };
    let set = [("elephant_foot_compensation", json!(0.3)), ("elefant_foot_compensation_layers", json!(3))];
    let (_, r) = run_g("creality.k1.0.4", &mesh, &set);
    assert!(width(&r, 0) < width(&r, 1) && width(&r, 1) < width(&r, 2) && width(&r, 2) < width(&r, 3));
    // Waza: rampa przepływu na pierwszej warstwie spirali i płaska pętla na końcu.
    let vase = |start: f64, finish: f64| {
        let set = [
            ("spiral_mode", json!(true)),
            ("spiral_starting_flow_ratio", json!(start)),
            ("spiral_finishing_flow_ratio", json!(finish)),
        ];
        run_g("creality.k1.0.4", &mesh, &set).0.stats.filament_mm
    };
    let (ramped, full, closed) = (vase(0.0, 0.0), vase(1.0, 0.0), vase(1.0, 1.0));
    assert!(ramped < full && full < closed, "{ramped} {full} {closed}");
}

/// Dojazd od środka (`wipe_before_external_loop`): ściana drukowana z własnym przyspieszeniem,
/// nie z przyspieszeniem przejazdu; przy szwie szalowym powrót filamentu na wysokości warstwy,
/// dopiero potem zejście na początek rampy.
#[test]
fn approach_keeps_wall_acceleration_and_scarf_order() {
    use serde_json::json;
    let mesh = cube(20.0, (100.0, 100.0));
    let set = [
        ("wipe_before_external_loop", json!(true)),
        ("default_acceleration", json!(5000)),
        ("outer_wall_acceleration", json!(1000)),
        ("travel_acceleration", json!(8000)),
        ("seam_slope_type", json!("external")),
    ];
    let cfg = config("creality.k1.0.4", &set);
    let r = slicer::slice(&mesh, &cfg).unwrap();
    let text = gcode::generate(&r, &cfg, &job()).text;
    let mut accel = 0.0;
    let mut outer = false;
    let mut checked = 0;
    let mut layers = 0;
    let lines: Vec<&str> = text.lines().collect();
    for (i, l) in lines.iter().enumerate() {
        layers += usize::from(*l == ";LAYER_CHANGE");
        if let Some(a) = l.split("ACCEL=").nth(1) {
            accel = a.split(' ').next().unwrap().parse().unwrap();
        }
        if l.starts_with(";TYPE:") {
            outer = *l == ";TYPE:External perimeter";
        }
        // Od drugiej warstwy (pierwsza ma własne przyspieszenie).
        if outer && layers > 1 && l.starts_with("G1 X") && l.contains(" E") {
            assert_eq!(accel, 1000.0, "line {i}: {l}");
            checked += 1;
        }
    }
    assert!(checked > 10, "{checked}");
    // Szew szalowy: przejazd do punktu obok szwu i na szew (ewentualny powrót filamentu między
    // nimi), potem przyspieszenie ściany, dopiero na końcu zejście na początek rampy.
    let layer = &text[text.find(";Z:5\n").unwrap()..];
    let lines: Vec<&str> = layer.lines().collect();
    let ty = lines.iter().position(|l| *l == ";TYPE:External perimeter").unwrap();
    let down = ty + lines[ty..].iter().position(|l| l.starts_with("G1 Z")).unwrap();
    let travels: Vec<usize> = (ty.saturating_sub(4)..down).filter(|&k| lines[k].starts_with("G0 ")).collect();
    assert!(travels.len() >= 2, "{:?}", &lines[ty.saturating_sub(4)..down + 1]);
    let accel_at = (travels[travels.len() - 1]..down).find(|&k| lines[k].contains("ACCEL=1000"));
    assert!(accel_at.is_some(), "{:?}", &lines[ty.saturating_sub(4)..down + 1]);
    assert!((travels[travels.len() - 2]..down).all(|k| !lines[k].starts_with("G1 X")));
}

/// Przerwa w szwie po podziale na odcinki nawisów: nawis przechodzący przez szew dalej
/// rozpoznawany jako jeden ciąg (pętla dzielona jak zamknięta).
#[test]
fn seam_gap_keeps_overhang_split_of_loops() {
    use serde_json::json;
    let parts = |gap: &str| {
        let cfg = config("creality.k1.0.4", &[("seam_gap", json!(gap))]);
        // Kolumna z kapeluszem: pierwsza warstwa kapelusza wisi po bokach.
        let mut mesh = prism(&[(110., 100.), (120., 100.), (120., 110.), (110., 110.)], 10.0);
        let cap = prism(&[(100., 100.), (130., 100.), (130., 110.), (100., 110.)], 3.0);
        let base = mesh.vertices.len() as u32;
        mesh.vertices.extend(cap.vertices.iter().map(|v| Vec3::new(v.x, v.y, v.z + 10.0)));
        mesh.triangles.extend(cap.triangles.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
        let r = slicer::slice(&mesh, &cfg).unwrap();
        r.layers
            .iter()
            .map(|l| {
                let ps: Vec<_> = l.paths.iter().filter(|p| p.role == slicer::Role::OuterWall).collect();
                (
                    ps.len(),
                    ps.iter().map(|p| p.length_mm()).sum::<f64>(),
                    ps.iter().map(|p| p.overhang).collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>()
    };
    let (closed, gapped) = (parts("0"), parts("10%"));
    assert_eq!(closed.len(), gapped.len());
    let mut split = 0;
    for ((n0, l0, o0), (n1, l1, o1)) in closed.iter().zip(&gapped) {
        if *n0 == 0 {
            continue;
        }
        // Te same odcinki (ten sam podział), tylko krótsze o przerwę.
        assert_eq!(o0, o1);
        assert!(l0 - l1 > 0.0 && l0 - l1 < 0.05 * *n0 as f64 + 1e-6, "{l0} {l1}");
        let _ = n1;
        split += usize::from(*n0 > 1);
    }
    assert!(split > 0, "no overhang split in the test model");
}

/// Ostrzeżenia dokładnej wysokości Z i przesunięcia Z.
#[test]
fn precise_z_and_z_offset_warnings() {
    use serde_json::json;
    let tall = prism(&[(100., 100.), (120., 100.), (120., 120.), (100., 120.)], 20.1);
    let cfg = config("creality.k1.0.4", &[("precise_z_height", json!(true)), ("adaptive_layer_height", json!(true))]);
    let r = slicer::slice(&tall, &cfg).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("precise Z height")), "{:?}", r.warnings);
    let cfg = config("creality.k1.0.4", &[("z_offset", json!(-0.3))]);
    let r = slicer::slice(&tall, &cfg).unwrap();
    let out = gcode::generate(&r, &cfg, &job());
    assert!(out.warnings.iter().any(|w| w.contains("Z offset")), "{:?}", out.warnings);
    assert!(out.text.is_empty());
    assert!(out.checked().unwrap_err().contains("Z offset"));
}
