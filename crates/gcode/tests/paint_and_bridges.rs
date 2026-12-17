// SPDX-License-Identifier: AGPL-3.0-or-later
//! Malowanie szwu i podpór oraz mosty – cięcie modeli na presetach z `profiles/`.

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::{Vec3, unscaled};
use mesh::TriangleMesh;
use mesh::paint::{BLOCKER, ENFORCER, FacetPaint};
use slicer::{Role, SliceObject, SliceResult};

/// Prostopadłościan [x0, x1] × [y0, y1] × [z0, z1].
fn block(min: (f64, f64, f64), max: (f64, f64, f64)) -> Vec<[Vec3; 3]> {
    let p = |x: f64, y: f64, z: f64| {
        Vec3::new(
            if x > 0.5 { max.0 } else { min.0 },
            if y > 0.5 { max.1 } else { min.1 },
            if z > 0.5 { max.2 } else { min.2 },
        )
    };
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
    quads.iter().flat_map(|q| [[v[q[0]], v[q[1]], v[q[2]]], [v[q[0]], v[q[2]], v[q[3]]]]).collect()
}

fn mesh_of(blocks: &[Vec<[Vec3; 3]>]) -> TriangleMesh {
    TriangleMesh::from_triangle_soup(blocks.iter().flatten().copied())
}

fn config(set: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    // Presety generyczne i stałe presety testowe drukarek (`tests/fixtures/legacy-profiles`:
    // dawne ręcznie pisane Bambu A1, Prusa MK4S, Creality K1/K1 Max) – testy nie zależą od
    // generowanej biblioteki producentów.
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    let mut sel = Selection::new("creality.k1.0.4", &["generic.filament.pla"], Some("generic.process.0.20.0.4"));
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: set.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        extruder: None,
    });
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

fn slice_painted(mesh: &TriangleMesh, paint: Option<&FacetPaint>, cfg: &ResolvedConfig) -> SliceResult {
    slicer::slice_objects(&[SliceObject { mesh, config: None, ranges: vec![], paint, layer_profile: None }], cfg)
        .unwrap()
}

/// Trójkąty, których wszystkie wierzchołki spełniają warunek.
fn tris_where(m: &TriangleMesh, f: impl Fn(Vec3) -> bool) -> Vec<usize> {
    (0..m.triangles.len()).filter(|&i| m.triangle(i).iter().all(|&v| f(v))).collect()
}

fn count(r: &SliceResult, role: Role) -> usize {
    r.layers.iter().flat_map(|l| &l.paths).filter(|p| p.role == role).count()
}

#[test]
fn painted_seam_is_placed_on_the_painted_face() {
    let cube = mesh_of(&[block((100.0, 100.0, 0.0), (120.0, 120.0, 10.0))]);
    // Szew „z tyłu” (y max) – malowanie przenosi go na prawą ścianę (x = 120).
    let cfg = config(&[("seam_position", serde_json::json!("rear"))]);
    let mut paint = FacetPaint::default();
    for i in tris_where(&cube, |v| (v.x - 120.0).abs() < 1e-9) {
        FacetPaint::set(&mut paint.seam, i, ENFORCER);
    }
    let start = |r: &SliceResult, li: usize| {
        let p = r.layers[li].paths.iter().find(|p| p.role == Role::OuterWall).unwrap();
        (unscaled(p.points[0].x), unscaled(p.points[0].y))
    };
    let plain = slice_painted(&cube, None, &cfg);
    let painted = slice_painted(&cube, Some(&paint), &cfg);
    for li in [1, 10, 30, 49] {
        assert!(start(&plain, li).1 > 119.0, "bez malowania szew z tyłu: {:?}", start(&plain, li));
        let (x, y) = start(&painted, li);
        assert!(x > 119.0 && y > 100.5, "szew na pomalowanej ścianie, warstwa {li}: ({x}, {y})");
    }

    // Blokada tylnej ściany: szew „z tyłu” musi z niej zejść.
    let mut block_rear = FacetPaint::default();
    for i in tris_where(&cube, |v| (v.y - 120.0).abs() < 1e-9) {
        FacetPaint::set(&mut block_rear.seam, i, BLOCKER);
    }
    let blocked = slice_painted(&cube, Some(&block_rear), &cfg);
    for li in [1, 25] {
        let (_, y) = start(&blocked, li);
        assert!(y < 119.0, "szew poza zablokowaną ścianą, warstwa {li}: y = {y}");
    }
}

/// Słupek 10×10×10 mm z płytą 30×30×3 mm na górze.
fn mushroom() -> (TriangleMesh, Vec<usize>) {
    let m =
        mesh_of(&[block((105.0, 105.0, 0.0), (115.0, 115.0, 10.0)), block((95.0, 95.0, 10.0), (125.0, 125.0, 13.0))]);
    // Spód płyty (z = 10, poza słupkiem – trójkąty płyty zaczynają się od 12.).
    let bottom = tris_where(&m, |v| (v.z - 10.0).abs() < 1e-9).into_iter().filter(|&i| i >= 12).collect();
    (m, bottom)
}

#[test]
fn painted_support_blocker_and_enforcer() {
    let (m, bottom) = mushroom();
    let on = config(&[("enable_support", serde_json::json!(true))]);
    assert!(count(&slice_painted(&m, None, &on), Role::Support) > 0, "płyta ma podpory automatyczne");
    let mut block = FacetPaint::default();
    for &i in &bottom {
        FacetPaint::set(&mut block.support, i, BLOCKER);
    }
    let r = slice_painted(&m, Some(&block), &on);
    assert_eq!(count(&r, Role::Support) + count(&r, Role::SupportInterface), 0, "blokada usuwa podpory");

    // Podpory wyłączone, wymuszenie pod płytą: podpory tylko z malowania.
    let off = config(&[("enable_support", serde_json::json!(false))]);
    assert_eq!(count(&slice_painted(&m, None, &off), Role::Support), 0);
    let mut enforce = FacetPaint::default();
    for &i in &bottom {
        FacetPaint::set(&mut enforce.support, i, ENFORCER);
    }
    let r = slice_painted(&m, Some(&enforce), &off);
    assert!(count(&r, Role::Support) > 0, "wymuszenie dodaje podpory");
}

/// Odcinki ścieżki dłuższe niż `min` mm: (x0, y0, x1, y1).
fn long_segments(r: &SliceResult, li: usize, role: Role, min: f64) -> Vec<(f64, f64, f64, f64)> {
    r.layers[li]
        .paths
        .iter()
        .filter(|p| p.role == role)
        .flat_map(|p| p.points.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>())
        .map(|(a, b)| (unscaled(a.x), unscaled(a.y), unscaled(b.x), unscaled(b.y)))
        .filter(|s| (s.2 - s.0).hypot(s.3 - s.1) > min)
        .collect()
}

#[test]
fn bridge_between_pillars_spans_the_gap() {
    // Dwa słupki (x 100–110 i 130–140) połączone płytą na wysokości 10 mm; przerwa 20 mm wzdłuż X.
    let m = mesh_of(&[
        block((100.0, 100.0, 0.0), (110.0, 130.0, 10.0)),
        block((130.0, 100.0, 0.0), (140.0, 130.0, 10.0)),
        block((100.0, 100.0, 10.0), (140.0, 130.0, 13.0)),
    ]);
    let cfg = config(&[]);
    let r = slice_painted(&m, None, &cfg);
    let li = r.layers.iter().position(|l| l.z > 10.0 + 1e-6).unwrap();
    let segs = long_segments(&r, li, Role::BridgeInfill, 15.0);
    assert!(segs.len() >= 20, "linie mostu: {}", segs.len());
    for s in &segs {
        // Prostopadle do krawędzi przerwy: wzdłuż X, od słupka do słupka (z zakotwieniem).
        assert!((s.3 - s.1).abs() < 0.05 * (s.2 - s.0).abs(), "linia mostu nie wzdłuż X: {s:?}");
        assert!(s.0.min(s.2) <= 109.0 && s.0.max(s.2) >= 131.0, "linia nie sięga obu słupków: {s:?}");
    }
    // Stały kierunek z ustawienia.
    let fixed = slice_painted(&m, None, &config(&[("bridge_angle", serde_json::json!(90))]));
    let segs = long_segments(&fixed, li, Role::BridgeInfill, 15.0);
    assert!(!segs.is_empty() && segs.iter().all(|s| (s.2 - s.0).abs() < 0.05 * (s.3 - s.1).abs()));
    // Rzadsze linie mostu: mniej linii.
    let sparse = slice_painted(&m, None, &config(&[("bridge_density", serde_json::json!(50))]));
    let n = long_segments(&sparse, li, Role::BridgeInfill, 15.0).len();
    let full = long_segments(&r, li, Role::BridgeInfill, 15.0).len();
    assert!(n * 10 < full * 7, "gęstość 50%: {n} linii wobec {full}");
    // G-code: osobny typ i nawiew mostów.
    let out = gcode::generate(&r, &cfg, &gcode::JobInfo::default());
    assert!(out.text.contains(";TYPE:Bridge infill"));
}

#[test]
fn small_hole_is_bridged() {
    // Płytka 20×20×3 mm z otworem 3×3 mm, przykryta warstwą 2 mm.
    let m = mesh_of(&[
        block((100.0, 100.0, 0.0), (108.5, 120.0, 3.0)),
        block((111.5, 100.0, 0.0), (120.0, 120.0, 3.0)),
        block((108.5, 100.0, 0.0), (111.5, 108.5, 3.0)),
        block((108.5, 111.5, 0.0), (111.5, 120.0, 3.0)),
        block((100.0, 100.0, 3.0), (120.0, 120.0, 5.0)),
    ]);
    let r = slice_painted(&m, None, &config(&[]));
    let li = r.layers.iter().position(|l| l.z > 3.0 + 1e-6).unwrap();
    let segs = long_segments(&r, li, Role::BridgeInfill, 3.0);
    // Linie mostu przechodzą nad środkiem otworu i opierają się po obu stronach.
    let over_hole = segs.iter().filter(|s| {
        let (cx, cy) = ((s.0 + s.2) / 2.0, (s.1 + s.3) / 2.0);
        (cx - 110.0).abs() < 1.5 && (cy - 110.0).abs() < 1.5
    });
    assert!(over_hole.count() >= 3, "most nad małym otworem: {segs:?}");
}

#[test]
fn internal_bridge_over_sparse_infill() {
    let cube = mesh_of(&[block((100.0, 100.0, 0.0), (120.0, 120.0, 10.0))]);
    let cfg = config(&[("sparse_infill_density", serde_json::json!(15))]);
    let r = slice_painted(&cube, None, &cfg);
    let layers: Vec<usize> = r
        .layers
        .iter()
        .enumerate()
        .filter(|(_, l)| l.paths.iter().any(|p| p.role == Role::InternalBridgeInfill))
        .map(|(i, _)| i)
        .collect();
    // Dokładnie jedna warstwa: pierwsza pełna nad rzadkim wypełnieniem, pod górnymi powłokami.
    assert_eq!(layers.len(), 1, "{layers:?}");
    let li = layers[0];
    assert!(r.layers[li - 1].paths.iter().any(|p| p.role == Role::SparseInfill));
    assert!(r.layers[li].paths.iter().all(|p| p.role != Role::SparseInfill));
    let out = gcode::generate(&r, &cfg, &gcode::JobInfo::default());
    assert!(out.text.contains(";TYPE:Internal bridge infill"));

    // Własna gęstość: przy 50% linii mostu wewnętrznego jest mniej.
    let half = slice_painted(&cube, None, &config(&[("internal_bridge_density", serde_json::json!(50))]));
    let len = |r: &SliceResult| -> f64 {
        r.layers[li].paths.iter().filter(|p| p.role == Role::InternalBridgeInfill).map(|p| p.length_mm()).sum()
    };
    assert!(len(&half) < 0.7 * len(&r), "{} vs {}", len(&half), len(&r));
    // 0% wypełnienia: pod stropem jest pustka – most zewnętrzny zamiast wewnętrznego.
    let hollow = slice_painted(&cube, None, &config(&[("sparse_infill_density", serde_json::json!(0))]));
    assert_eq!(count(&hollow, Role::InternalBridgeInfill), 0);
    assert!(count(&hollow, Role::BridgeInfill) > 0);
}
