// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wzory rzadkiego wypełnienia z OrcaSlicera: zygzaki (zigzag / crosszag / lockedzag), boczne
//! (lateral-lattice / lateral-honeycomb), błyskawica, wielolinia, oraz podpory z błyskawicą.

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::Vec3;
use mesh::TriangleMesh;
use serde_json::json;
use slicer::{Role, SliceResult};

fn cube(size: (f64, f64, f64), at: (f64, f64)) -> TriangleMesh {
    let p = |x: f64, y: f64, z: f64| Vec3::new(at.0 + x * size.0, at.1 + y * size.1, z * size.2);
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

fn config(set: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    config_for("creality.k1.0.4", set)
}

fn config_for(printer: &str, set: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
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

fn sliced(pattern: &str, extra: &[(&str, serde_json::Value)]) -> (SliceResult, ResolvedConfig) {
    let mut set = vec![("sparse_infill_pattern", json!(pattern)), ("sparse_infill_density", json!(20))];
    set.extend(extra.iter().cloned());
    let cfg = config(&set);
    let r = slicer::slice(&cube((30.0, 30.0, 30.0), (100.0, 100.0)), &cfg).unwrap();
    assert!(!r.warnings.iter().any(|w| w.contains("not supported")), "{pattern}: {:?}", r.warnings);
    (r, cfg)
}

fn sparse_len(r: &SliceResult, li: usize) -> f64 {
    r.layers[li].paths.iter().filter(|p| p.role == Role::SparseInfill).map(|p| p.length_mm()).sum()
}

/// Odcinek ścieżki: początek, koniec [mm] i szerokość linii.
type Segment = ((f64, f64), (f64, f64), f64);

/// Ścieżki wypełnienia rzadkiego warstwy jako odcinki (mm).
fn sparse_segments(r: &SliceResult, li: usize) -> Vec<Segment> {
    let mm = |p: core_geom::Point| (p.x as f64 / core_geom::SCALE, p.y as f64 / core_geom::SCALE);
    r.layers[li]
        .paths
        .iter()
        .filter(|p| p.role == Role::SparseInfill)
        .flat_map(|p| p.points.windows(2).map(move |w| (mm(w[0]), mm(w[1]), p.width)))
        .collect()
}

/// Wszystkie ścieżki wypełnienia w środku kostki (wewnątrz zewnętrznej ściany).
fn assert_inside(r: &SliceResult, name: &str) {
    for li in 0..r.layers.len() {
        for (a, b, _) in sparse_segments(r, li) {
            for (x, y) in [a, b] {
                assert!(
                    x > 100.4 && x < 129.6 && y > 100.4 && y < 129.6,
                    "{name}: warstwa {li}: punkt wypełnienia ({x:.2}, {y:.2}) poza wnętrzem"
                );
            }
        }
    }
}

#[test]
fn new_patterns_have_density_comparable_to_grid() {
    let (grid, _) = sliced("grid", &[]);
    let g = sparse_len(&grid, 60);
    for pattern in ["zigzag", "crosszag", "lateral-lattice", "lateral-honeycomb"] {
        let (r, _) = sliced(pattern, &[]);
        let len = sparse_len(&r, 60);
        assert!((len / g - 1.0).abs() < 0.35, "{pattern}: {len:.0} mm vs grid {g:.0} mm");
        assert_inside(&r, pattern);
    }
}

#[test]
fn zigzag_alternates_and_crosszag_shifts_lines() {
    let (zz, _) = sliced("zigzag", &[]);
    let (cz, _) = sliced("crosszag", &[("infill_shift_step", json!(0.4))]);
    // Warstwy 10 i 12: ten sam kierunek. Zygzak: te same linie; crosszag: przesunięte.
    assert!(!sparse_segments(&zz, 10).is_empty());
    let pos = |r: &SliceResult, li| {
        let mut v: Vec<i64> = sparse_segments(r, li)
            .into_iter()
            .filter(|(a, b, _)| ((a.0 - b.0).hypot(a.1 - b.1)) > 5.0)
            // Linie pod 45°: x − y stałe wzdłuż linii.
            .map(|(a, _, _)| ((a.0 - a.1) * 100.0).round() as i64)
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    assert_eq!(pos(&zz, 10), pos(&zz, 12), "zygzak: linie stałe co dwie warstwy");
    assert_ne!(pos(&cz, 10), pos(&cz, 12), "crosszag: linie przesunięte co dwie warstwy");
    assert_inside(&cz, "crosszag");
}

#[test]
fn lockedzag_prints_skin_and_skeleton_widths() {
    let (r, _) = sliced(
        "lockedzag",
        &[
            ("skin_infill_line_width", json!(0.5)),
            ("skeleton_infill_line_width", json!(0.35)),
            ("skin_infill_density", json!(30)),
            ("skeleton_infill_density", json!(15)),
            ("skin_infill_depth", json!(3)),
            ("infill_lock_depth", json!(1)),
        ],
    );
    let segs = sparse_segments(&r, 60);
    let skin: Vec<_> = segs.iter().filter(|s| (s.2 - 0.5).abs() < 1e-6).collect();
    let skeleton: Vec<_> = segs.iter().filter(|s| (s.2 - 0.35).abs() < 1e-6).collect();
    assert!(!skin.is_empty() && !skeleton.is_empty(), "skóra i szkielet");
    // Szkielet w środku: obszar wypełnienia zwężony o głębokość skóry, poszerzony o zazębienie.
    let inner = (100.0 + 0.8 + 3.0 - 1.0 - 0.3, 130.0 - 0.8 - 3.0 + 1.0 + 0.3);
    for (a, b, _) in &skeleton {
        for (x, y) in [a, b] {
            assert!(*x > inner.0 && *x < inner.1 && *y > inner.0 && *y < inner.1, "szkielet ({x:.2}, {y:.2})");
        }
    }
    // Skóra tylko w pasie przy ścianach.
    let core = (100.0 + 0.8 + 3.0 + 0.3, 130.0 - 0.8 - 3.0 - 0.3);
    for (a, b, _) in &skin {
        let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        assert!(!(mid.0 > core.0 && mid.0 < core.1 && mid.1 > core.0 && mid.1 < core.1), "skóra w środku {mid:?}");
    }
    assert_inside(&r, "lockedzag");
}

#[test]
fn lateral_lattice_moves_with_height() {
    let (r, _) =
        sliced("lateral-lattice", &[("lateral_lattice_angle_1", json!(-45)), ("lateral_lattice_angle_2", json!(45))]);
    // Ten sam kierunek linii na każdej warstwie (bez naprzemienności), położenia zmieniają się z z.
    let dirs = |li| {
        sparse_segments(&r, li)
            .into_iter()
            .filter(|(a, b, _)| (a.0 - b.0).hypot(a.1 - b.1) > 5.0)
            .map(|(a, b, _)| ((b.1 - a.1).atan2(b.0 - a.0).to_degrees().rem_euclid(180.0)).round() as i64)
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(dirs(30), dirs(31));
    assert_eq!(dirs(30).len(), 1, "{:?}", dirs(30));
    assert_ne!(sparse_segments(&r, 30), sparse_segments(&r, 32));
}

#[test]
fn lightning_supports_only_the_top() {
    let (grid, _) = sliced("grid", &[]);
    let (r, cfg) = sliced("lightning", &[]);
    let n = r.layers.len();
    // Pod górną powierzchnią drzewka, nisko w obiekcie dużo mniej (gałęzie zbiegają się).
    let top = sparse_len(&r, n - 6);
    let low = sparse_len(&r, 20);
    assert!(top > 50.0, "top {top}");
    assert!(low < 0.7 * top, "low {low} top {top}");
    // Mniej materiału niż siatka o tej samej gęstości.
    let f = |r: &SliceResult, c: &ResolvedConfig| gcode::generate(r, c, &job()).stats.filament_mm;
    let gcfg = config(&[("sparse_infill_pattern", json!("grid")), ("sparse_infill_density", json!(20))]);
    assert!(f(&r, &cfg) < f(&grid, &gcfg));
    assert_inside(&r, "lightning");
    // Deterministycznie.
    let (again, _) = sliced("lightning", &[]);
    // Bez wierszy z datą wygenerowania (dwa przebiegi mogą wypaść w różnych sekundach).
    let body = |t: String| t.lines().filter(|l| !l.ends_with(" UTC")).collect::<Vec<_>>().join("\n");
    assert_eq!(body(gcode::generate(&r, &cfg, &job()).text), body(gcode::generate(&again, &cfg, &job()).text));
}

#[test]
fn multiline_keeps_material_and_adds_parallel_lines() {
    for pattern in ["grid", "gyroid", "lines", "cubic", "honeycomb", "lightning"] {
        let (one, _) = sliced(pattern, &[]);
        let (three, _) = sliced(pattern, &[("fill_multiline", json!(3))]);
        // Błyskawica: drzewka gęste tylko tuż pod wierzchem.
        let li = if pattern == "lightning" { one.layers.len() - 6 } else { 60 };
        let (a, b) = (sparse_len(&one, li), sparse_len(&three, li));
        assert!(a > 10.0, "{pattern}: {a:.0} mm");
        // Pętle wokół linii: ścieżki zamknięte, nie otwarte z końcem w punkcie startu.
        let sparse = || three.layers[li].paths.iter().filter(|p| p.role == Role::SparseInfill);
        assert!(
            sparse().all(|p| p.closed || p.points.first() != p.points.last()),
            "{pattern}: otwarta ścieżka zamknięta w punkcie startu"
        );
        // Ta sama gęstość: grupy trzech linii trzy razy rzadziej (±35%; przycinanie przy brzegu).
        assert!((b / a - 1.0).abs() < 0.35, "{pattern}: {b:.0} mm vs {a:.0} mm");
        assert_inside(&three, pattern);
    }
}

#[test]
fn symmetric_infill_mirrors_the_pattern() {
    let (a, _) = sliced("zigzag", &[]);
    let (b, _) = sliced("zigzag", &[("symmetric_infill_y_axis", json!(true))]);
    // Odbicie względem osi x = 115 (środek kostki): kierunek 45° staje się 135°.
    let dirs = |r: &SliceResult| {
        sparse_segments(r, 40)
            .into_iter()
            .filter(|(p, q, _)| (p.0 - q.0).hypot(p.1 - q.1) > 5.0)
            .map(|(p, q, _)| ((q.1 - p.1).atan2(q.0 - p.0).to_degrees().rem_euclid(180.0)).round() as i64)
            .collect::<std::collections::BTreeSet<_>>()
    };
    let (da, db) = (dirs(&a), dirs(&b));
    assert_eq!(da.len(), 1);
    assert_eq!(db.iter().map(|d| 180 - d).collect::<std::collections::BTreeSet<_>>(), da);
    assert_inside(&b, "symmetric");
}

#[test]
fn lightning_tree_supports() {
    // Półka (nawis) nad stołem: podpory drzewiaste z błyskawicą w podstawie.
    let mut mesh = cube((10.0, 10.0, 20.0), (100.0, 100.0));
    let shelf = cube((30.0, 30.0, 4.0), (100.0, 100.0));
    let base = mesh.vertices.len() as u32;
    mesh.vertices.extend(shelf.vertices.iter().map(|v| Vec3::new(v.x, v.y, v.z + 16.0)));
    mesh.triangles.extend(shelf.triangles.iter().map(|t| t.map(|i| i + base)));
    let cfg = config(&[
        ("enable_support", json!(true)),
        ("support_type", json!("tree")),
        ("support_style", json!("tree_hybrid")),
        ("support_base_pattern", json!("lightning")),
    ]);
    let r = slicer::slice(&mesh, &cfg).unwrap();
    let support: f64 =
        r.layers.iter().flat_map(|l| &l.paths).filter(|p| p.role == Role::Support).map(|p| p.length_mm()).sum();
    assert!(support > 0.0);
    // Te same podpory z pustą podstawą: błyskawica dodaje linie w środku.
    let hollow = config(&[
        ("enable_support", json!(true)),
        ("support_type", json!("tree")),
        ("support_style", json!("tree_hybrid")),
        ("support_base_pattern", json!("hollow")),
    ]);
    let h = slicer::slice(&mesh, &hollow).unwrap();
    let hl: f64 =
        h.layers.iter().flat_map(|l| &l.paths).filter(|p| p.role == Role::Support).map(|p| p.length_mm()).sum();
    assert!(support > hl, "lightning {support:.0} mm vs hollow {hl:.0} mm");
    gcode::generate(&r, &cfg, &job());
}

#[test]
#[ignore = "large plate timing – run with `cargo test --release -p gcode --test infill_patterns -- --ignored`"]
fn lightning_large_plate_performance() {
    // Płyta 250 × 250 mm (K1 Max): 9 wysokich brył 60 × 60 × 120 mm z dachami na górze.
    let mut mesh = TriangleMesh::default();
    let mut add = |m: TriangleMesh, dz: f64| {
        let base = mesh.vertices.len() as u32;
        mesh.vertices.extend(m.vertices.iter().map(|v| Vec3::new(v.x, v.y, v.z + dz)));
        mesh.triangles.extend(m.triangles.iter().map(|t| t.map(|i| i + base)));
    };
    for i in 0..3 {
        for j in 0..3 {
            let (x, y) = (25.0 + i as f64 * 85.0, 25.0 + j as f64 * 85.0);
            add(cube((60.0, 60.0, 120.0), (x, y)), 0.0);
        }
    }
    let time = |pattern: &str, density: f64| {
        let set = [("sparse_infill_pattern", json!(pattern)), ("sparse_infill_density", json!(density))];
        let cfg = config_for("creality.k1max.0.4", &set);
        let t = std::time::Instant::now();
        let r = slicer::slice(&mesh, &cfg).unwrap();
        (t.elapsed().as_secs_f64(), r.layers.len())
    };
    let (grid, n) = time("grid", 15.0);
    let (lightning, _) = time("lightning", 15.0);
    // Duża gęstość: promień podparcia i komórka pola odległości ograniczone od dołu.
    let (dense, _) = time("lightning", 60.0);
    eprintln!("{n} layers: grid {grid:.2} s, lightning {lightning:.2} s, lightning 60% {dense:.2} s");
    assert!(lightning < 10.0 && dense < 10.0, "lightning {lightning:.2} s, 60% {dense:.2} s");
}

#[test]
fn objects_sharing_a_config_are_sliced_together() {
    // Dwie nachodzące kostki z ustawieniami obiektu (np. wyrównanie kierunków do modelu): ta sama
    // konfiguracja – jedna wyspa (jak obiekty bez ustawień), osobne – dwie nakładające się.
    let (a, b) = (cube((20.0, 20.0, 10.0), (100.0, 100.0)), cube((20.0, 20.0, 10.0), (110.0, 100.0)));
    let plate = config(&[]);
    let own = config(&[("infill_direction", json!(75))]);
    let other = config(&[("infill_direction", json!(75))]);
    let outer = |cfg_b: &ResolvedConfig| {
        let objs = [
            slicer::SliceObject { mesh: &a, config: Some(&own), ranges: Vec::new(), paint: None, layer_profile: None },
            slicer::SliceObject { mesh: &b, config: Some(cfg_b), ranges: Vec::new(), paint: None, layer_profile: None },
        ];
        let r = slicer::slice_objects(&objs, &plate).unwrap();
        r.layers[20].paths.iter().filter(|p| p.role == Role::OuterWall).count()
    };
    assert_eq!(outer(&own), 1);
    assert_eq!(outer(&other), 2);
}

#[test]
fn symmetric_infill_mirrors_each_object_about_its_own_centre() {
    // Dwie kostki w jednej grupie (bez własnych ustawień), różne szerokości: wzór każdej odbity
    // względem jej własnego środka (Orca: obwiednia obiektu), nie środka płyty.
    let (a, b) = (cube((20.0, 20.0, 10.0), (100.0, 100.0)), cube((30.0, 20.0, 10.0), (140.0, 100.0)));
    let segs = |sym: bool| {
        let cfg = config(&[
            ("sparse_infill_pattern", json!("zigzag")),
            ("sparse_infill_density", json!(20)),
            ("symmetric_infill_y_axis", json!(sym)),
        ]);
        let obj =
            |m| slicer::SliceObject { mesh: m, config: None, ranges: Vec::new(), paint: None, layer_profile: None };
        sparse_segments(&slicer::slice_objects(&[obj(&a), obj(&b)], &cfg).unwrap(), 20)
    };
    let key = |a: (f64, f64), b: (f64, f64)| {
        let r = |p: (f64, f64)| ((p.0 * 20.0).round() as i64, (p.1 * 20.0).round() as i64);
        let (a, b) = (r(a), r(b));
        if a <= b { (a, b) } else { (b, a) }
    };
    let (plain, sym) = (segs(false), segs(true));
    for (x0, x1) in [(100.0, 120.0), (140.0, 170.0)] {
        let cx = (x0 + x1) / 2.0;
        let mirror = |p: (f64, f64)| (2.0 * cx - p.0, p.1);
        // Linie wzoru (ukośne); łączniki zygzaka wzdłuż brzegu zależą od kolejności ścieżek.
        let inside =
            |s: &&Segment| s.0.0 > x0 && s.0.0 < x1 && (s.0.0 - s.1.0).abs() > 0.1 && (s.0.1 - s.1.1).abs() > 0.1;
        let mut want: Vec<_> = plain.iter().filter(inside).map(|s| key(mirror(s.0), mirror(s.1))).collect();
        let mut got: Vec<_> = sym.iter().filter(inside).map(|s| key(s.0, s.1)).collect();
        want.sort_unstable();
        got.sort_unstable();

        assert!(!got.is_empty());
        assert_eq!(got, want, "obiekt {x0}…{x1}");
    }
}
