// SPDX-License-Identifier: AGPL-3.0-or-later
//! Funkcje ścian z OrcaSlicera: szew szalowy, zwalnianie na nawisach, dodatkowe obwody
//! nad nawisami, odwracanie na parzystych warstwach, nawisy drukowalne, jedna ściana na górze,
//! fuzzy skin – całe cięcie + G-code + walidator.

mod support;

use core_geom::{Polygon, Vec3, unscaled};
use mesh::TriangleMesh;
use mesh::primitives::{cuboid, merge, uv_sphere};
use serde_json::{Value, json};
use slicer::{Role, SliceResult};
use support::{BedVolume, config, validate};

const PLA: &[&str] = &["generic.filament.pla"];

fn slice(printer: &str, set: &[(&str, Value)], mesh: &TriangleMesh) -> (SliceResult, gcode::GcodeOutput) {
    let cfg = config(printer, PLA, set);
    let result = slicer::slice(mesh, &cfg).unwrap();
    let out = gcode::generate(&result, &cfg, &gcode::JobInfo::default());
    let errors = validate(&out.text, &BedVolume::from_config(&cfg), result.layers.len(), 5.0);
    assert!(errors.is_empty(), "invalid G-code:\n  {}", errors.join("\n  "));
    (result, out)
}

fn mushroom() -> TriangleMesh {
    merge([
        &cuboid(Vec3::new(110.0, 100.0, 0.0), Vec3::new(10.0, 10.0, 10.0)),
        &cuboid(Vec3::new(100.0, 100.0, 10.0), Vec3::new(30.0, 10.0, 3.0)),
    ])
}

fn cube() -> TriangleMesh {
    cuboid(Vec3::new(100.0, 100.0, 0.0), Vec3::new(20.0, 20.0, 10.0))
}

fn walls(r: &SliceResult, li: usize, role: Role) -> Vec<&slicer::ExtrusionPath> {
    r.layers[li].paths.iter().filter(|p| p.role == role).collect()
}

#[test]
fn overhang_speeds_by_degree() {
    let set = [
        ("slow_down_layer_time", json!(0)),
        ("overhang_1_4_speed", json!(41)),
        ("overhang_2_4_speed", json!(31)),
        ("overhang_3_4_speed", json!(21)),
        ("overhang_4_4_speed", json!(11)),
        ("bridge_speed", json!(7)),
    ];
    let sphere = uv_sphere(Vec3::new(115.0, 115.0, 10.0), 10.0, 48, 96);
    let (r, out) = slice("creality.k1.0.4", &set, &sphere);
    let mut seen = [false; 6];
    for (layer, speeds) in r.layers.iter().zip(&out.path_speeds) {
        for (p, &v) in layer.paths.iter().zip(speeds) {
            if !matches!(p.role, Role::OuterWall | Role::InnerWall) {
                continue;
            }
            seen[p.overhang as usize] = true;
            let want = [None, Some(41.0), Some(31.0), Some(21.0), Some(11.0), Some(7.0)][p.overhang as usize];
            if let Some(w) = want {
                assert!((v - w).abs() < 1e-9 || v < w, "layer {} level {}: {v} mm/s", layer.index, p.overhang);
            }
        }
    }
    // Dolna półkula: nawisy różnego stopnia; pierwsza warstwa bez podziału.
    assert!(seen[1] && seen[2] && seen[4], "{seen:?}");
    assert!(walls(&r, 0, Role::OuterWall).iter().all(|p| p.overhang == 0));
    // Prędkość wypisana w G-code.
    assert!(out.text.contains(" F420\n") || out.text.contains(" F420 "), "bridge speed 7 mm/s");

    // Wyłączone (także krótkie mosty i podwinięte krawędzie, które też dzielą ściany): bez podziału.
    let off = [
        ("enable_overhang_speed", json!(false)),
        ("short_overhang_bridge", json!(false)),
        ("slowdown_for_curled_perimeters", json!(false)),
    ];
    let (r, _) = slice("creality.k1.0.4", &off, &sphere);
    assert!(r.layers.iter().flat_map(|l| &l.paths).all(|p| p.overhang == 0));
}

#[test]
fn fully_hanging_walls_use_bridge_speed_by_default() {
    let set = [("slow_down_layer_time", json!(0)), ("bridge_speed", json!(9))];
    let (r, out) = slice("creality.k1.0.4", &set, &mushroom());
    // Pierwsza warstwa kapelusza (z = 10.2): zewnętrzna ściana poza kolumną wisi w powietrzu.
    let li = r.layers.iter().position(|l| (l.z - 10.2).abs() < 1e-6).unwrap();
    let hanging: Vec<f64> = r.layers[li]
        .paths
        .iter()
        .zip(&out.path_speeds[li])
        .filter(|(p, _)| p.role == Role::OuterWall && p.overhang == 5)
        .map(|(_, &v)| v)
        .collect();
    assert!(!hanging.is_empty());
    assert!(hanging.iter().all(|&v| (v - 9.0).abs() < 1e-9), "{hanging:?}");
}

#[test]
fn scarf_seam_ramps_z_and_flow() {
    // Bez przerwy w szwie (`seam_gap`) – pętle zamknięte, rampa pełnej długości.
    let set = [("seam_slope_type", json!("external")), ("seam_slope_min_length", json!(10)), ("seam_gap", json!("0"))];
    let (r, out) = slice("creality.k1.0.4", &set, &cube());
    let li = 10;
    let outer = walls(&r, li, Role::OuterWall);
    assert_eq!(outer.len(), 1);
    let p = outer[0];
    assert!(!p.closed && p.attrs.len() == p.points.len());
    assert!((p.attrs[0].dz + r.layers[li].height).abs() < 1e-9);
    // Długość: obwód + rampa 10 mm.
    let perim = 4.0 * (20.0 - 0.42);
    assert!((p.length_mm() - perim - 10.0).abs() < 0.5, "{}", p.length_mm());
    // Pierwsza warstwa i ściany wewnętrzne bez rampy.
    assert!(walls(&r, 0, Role::OuterWall).iter().all(|p| p.attrs.is_empty()));
    assert!(walls(&r, li, Role::InnerWall).iter().all(|p| p.attrs.is_empty() && p.closed));
    // G-code: ruchy XYZ z ekstruzją, Z w zakresie warstwy.
    let (z_lo, z_hi) = (r.layers[li].z - r.layers[li].height, r.layers[li].z);
    let ramp: Vec<f64> = out
        .text
        .lines()
        .filter(|l| l.starts_with("G1 X") && l.contains(" Z") && l.contains(" E"))
        .filter_map(|l| l.split_whitespace().find_map(|w| w.strip_prefix('Z')).and_then(|z| z.parse().ok()))
        .filter(|z: &f64| *z > z_lo - 1e-6 && *z < z_hi + 1e-6)
        .collect();
    assert!(ramp.len() >= 10, "{}", ramp.len());

    // Także ściany wewnętrzne.
    let set = [("seam_slope_type", json!("all")), ("seam_slope_inner_walls", json!(true))];
    let (r, _) = slice("creality.k1.0.4", &set, &cube());
    assert!(walls(&r, li, Role::InnerWall).iter().all(|p| !p.attrs.is_empty()));
}

#[test]
fn fuzzy_skin_outer_wall_only_and_deterministic() {
    let set = [("fuzzy_skin", json!("external")), ("fuzzy_skin_point_distance", json!(0.5))];
    let (a, out_a) = slice("creality.k1.0.4", &set, &cube());
    let (_, out_b) = slice("creality.k1.0.4", &set, &cube());
    assert_eq!(out_a.text.lines().count(), out_b.text.lines().count());
    assert_eq!(out_a.stats.filament_mm, out_b.stats.filament_mm);
    let outer = walls(&a, 5, Role::OuterWall);
    assert!(outer[0].points.len() > 100, "{}", outer[0].points.len());
    assert!(walls(&a, 5, Role::InnerWall).iter().all(|p| p.points.len() < 20));
    assert!(walls(&a, 0, Role::OuterWall).iter().all(|p| p.points.len() < 20));
    // Wszystkie ściany.
    let (b, _) = slice("creality.k1.0.4", &[("fuzzy_skin", json!("allwalls"))], &cube());
    assert!(walls(&b, 5, Role::InnerWall).iter().all(|p| p.points.len() > 50));
}

#[test]
fn fuzzy_extrusion_mode_varies_width_on_uniform_arachne_walls() {
    // Kostka: Arachne daje same pętle stałej szerokości – tryb `extrusion` i tak zmienia szerokość.
    let set = [
        ("wall_generator", json!("arachne")),
        ("fuzzy_skin", json!("external")),
        ("fuzzy_skin_mode", json!("extrusion")),
        ("fuzzy_skin_point_distance", json!(0.5)),
    ];
    let (r, _) = slice("creality.k1.0.4", &set, &cube());
    let outer = walls(&r, 5, Role::OuterWall);
    let mut w: Vec<f64> = outer.iter().map(|p| p.width).collect();
    w.sort_by(f64::total_cmp);
    w.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    assert!(w.len() >= 3, "{w:?}");
    // Położenie bez zmian: punkty na obrysie kostki (± pół linii).
    for p in &outer {
        for q in &p.points {
            let (x, y) = (unscaled(q.x), unscaled(q.y));
            let edge = (x - 100.0).abs().min((x - 120.0).abs()).min((y - 100.0).abs()).min((y - 120.0).abs());
            assert!(edge < 0.5, "{x},{y}");
        }
    }
}

#[test]
fn overhang_walls_reversed_on_even_layers() {
    // Kolumna 10.2 mm: pierwsza warstwa kapelusza ma indeks 51 (parzysta w numeracji od 1).
    let mesh = merge([
        &cuboid(Vec3::new(110.0, 100.0, 0.0), Vec3::new(10.0, 10.0, 10.2)),
        &cuboid(Vec3::new(100.0, 100.0, 10.2), Vec3::new(30.0, 10.0, 3.0)),
    ]);
    let set = [
        ("overhang_reverse", json!(true)),
        ("enable_overhang_speed", json!(false)),
        ("short_overhang_bridge", json!(false)),
        ("slowdown_for_curled_perimeters", json!(false)),
        ("seam_gap", json!("0")),
    ];
    let (r, _) = slice("creality.k1.0.4", &set, &mesh);
    let ccw = |r: &SliceResult, li: usize| {
        let p = walls(r, li, Role::OuterWall)[0];
        assert!(p.closed);
        Polygon::new(p.points.clone()).is_ccw()
    };
    let li = r.layers.iter().position(|l| (l.z - 10.4).abs() < 1e-6).unwrap();
    assert_eq!(li % 2, 1);
    assert!(!ccw(&r, li), "overhanging wall reversed");
    // Kolejna nieparzysta warstwa leży już na kapeluszu, kolumna też bez nawisu.
    assert!(ccw(&r, li + 2) && ccw(&r, 21) && ccw(&r, 22));
    // Bez opcji – zawsze ten sam kierunek.
    let (plain, _) = slice("creality.k1.0.4", &set[1..], &mesh);
    assert!(ccw(&plain, li));
    // Próg 0: wszystkie ściany na nieparzystych warstwach.
    let set = [set.to_vec(), vec![("overhang_reverse_threshold", json!(0))]].concat();
    let (all, _) = slice("creality.k1.0.4", &set, &mesh);
    assert!(!ccw(&all, 21) && ccw(&all, 22));
}

#[test]
fn only_one_wall_on_top_surface() {
    let set = [("only_one_wall_top", json!(true)), ("wall_loops", json!(3))];
    let (r, _) = slice("creality.k1.0.4", &set, &cube());
    let last = r.layers.len() - 1;
    assert_eq!(walls(&r, last, Role::OuterWall).len(), 1);
    assert!(walls(&r, last, Role::InnerWall).is_empty());
    assert_eq!(walls(&r, last - 1, Role::InnerWall).len(), 2);
}

#[test]
fn extra_perimeters_replace_bridge_over_overhang() {
    let (plain, _) = slice("creality.k1.0.4", &[], &mushroom());
    let (extra, _) = slice("creality.k1.0.4", &[("extra_perimeters_on_overhangs", json!(true))], &mushroom());
    let li = plain.layers.iter().position(|l| (l.z - 10.2).abs() < 1e-6).unwrap();
    let len = |r: &SliceResult, f: &dyn Fn(&slicer::ExtrusionPath) -> bool| -> f64 {
        r.layers[li].paths.iter().filter(|p| f(p)).map(|p| p.length_mm()).sum()
    };
    let bridge = |p: &slicer::ExtrusionPath| p.role == Role::BridgeInfill;
    let open_inner = |p: &slicer::ExtrusionPath| p.role == Role::InnerWall && !p.closed;
    assert!(len(&plain, &bridge) > 100.0);
    assert!(len(&extra, &bridge) < len(&plain, &bridge) * 0.5);
    assert!(len(&extra, &open_inner) > 100.0);
}

#[test]
fn printable_overhangs_grow_cone_under_cap() {
    let (r, _) = slice("creality.k1.0.4", &[("make_overhang_printable", json!(true))], &mushroom());
    let width = |li: usize| {
        let xs: Vec<f64> =
            walls(&r, li, Role::OuterWall).iter().flat_map(|p| &p.points).map(|q| unscaled(q.x)).collect();
        xs.iter().cloned().fold(f64::MIN, f64::max) - xs.iter().cloned().fold(f64::MAX, f64::min)
    };
    let cap = r.layers.iter().position(|l| (l.z - 10.2).abs() < 1e-6).unwrap();
    // Tuż pod kapeluszem prawie jego szerokość, niżej coraz węziej, przy stole kolumna.
    assert!(width(cap - 1) > 28.0, "{}", width(cap - 1));
    assert!(width(cap - 10) < width(cap - 1));
    assert!(width(1) < 11.0, "{}", width(1));
}

/// Płytka zwężająca się z 1,15 do 0,8 mm: Arachne daje jedną pętlę o zmiennej szerokości.
fn tapered_plate() -> TriangleMesh {
    mesh::primitives::prism(&[(100.0, 100.0), (120.0, 100.0), (120.0, 101.15), (100.0, 100.8)], 0.0, 5.0)
}

/// Ściany zewnętrzne warstwy jako ciąg ścieżek drukowanych jedna po drugiej.
fn outer_chain(r: &SliceResult, li: usize) -> Vec<&slicer::ExtrusionPath> {
    let outer = walls(r, li, Role::OuterWall);
    // Kolejne części stykają się końcami (bez przejazdu).
    for w in outer.windows(2) {
        assert_eq!(*w[0].points.last().unwrap(), w[1].points[0], "parts of one loop");
    }
    outer
}

#[test]
fn variable_width_arachne_loop_keeps_scarf_and_fuzzy_skin() {
    let li = 10;
    let set = [("wall_generator", json!("arachne")), ("wall_loops", json!(2)), ("seam_gap", json!("0"))];
    let (plain, _) = slice("creality.k1.0.4", &set, &tapered_plate());
    let outer = outer_chain(&plain, li);
    let mut widths: Vec<f64> = outer.iter().map(|p| p.width).collect();
    widths.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    assert!(widths.len() >= 3, "variable-width loop: {widths:?}");
    assert!(outer.iter().all(|p| p.widths.is_empty()), "split into constant-width paths");
    let first = outer[0].points[0];
    assert_eq!(*outer.last().unwrap().points.last().unwrap(), first, "closed loop");
    let len: f64 = outer.iter().map(|p| p.length_mm()).sum();

    // Szew szalowy: rampa na początku pętli, pętla dłuższa o rampę, Z w dół na starcie.
    let scarf =
        [set[0].clone(), set[1].clone(), ("seam_slope_type", json!("external")), ("seam_slope_min_length", json!(5))];
    let (r, out) = slice("creality.k1.0.4", &scarf, &tapered_plate());
    let outer = outer_chain(&r, li);
    assert!(outer.iter().all(|p| p.attrs.len() == p.points.len()), "attributes kept on every part");
    assert!((outer[0].attrs[0].dz + r.layers[li].height).abs() < 1e-9);
    let slen: f64 = outer.iter().map(|p| p.length_mm()).sum();
    assert!((slen - len - 5.0).abs() < 0.3, "{slen} vs {len} + 5");
    let mut sw: Vec<f64> = outer.iter().map(|p| p.width).collect();
    sw.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    assert!(sw.len() >= 3, "widths kept with the scarf: {sw:?}");
    assert!(out.text.lines().any(|l| l.starts_with("G1 X") && l.contains(" Z") && l.contains(" E")));

    // Fuzzy skin: gęste punkty przesunięte w bok, szerokości dalej zmienne.
    let fuzzy =
        [set[0].clone(), set[1].clone(), ("fuzzy_skin", json!("external")), ("fuzzy_skin_point_distance", json!(0.3))];
    let (r, _) = slice("creality.k1.0.4", &fuzzy, &tapered_plate());
    let outer = outer_chain(&r, li);
    let pts: usize = outer.iter().map(|p| p.points.len()).sum();
    assert!(pts > 100, "{pts}");
    let mut fw: Vec<f64> = outer.iter().map(|p| p.width).collect();
    fw.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    assert!(fw.len() >= 3, "{fw:?}");
    // Pierwsza warstwa bez fuzzy skin.
    let p0: usize = walls(&r, 0, Role::OuterWall).iter().map(|p| p.points.len()).sum();
    assert!(p0 < 60, "{p0}");
}
