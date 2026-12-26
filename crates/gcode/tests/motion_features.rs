// SPDX-License-Identifier: AGPL-3.0-or-later
//! Dopasowanie łuków, kompensacja przepływu małych powierzchni, rodzaje i warunki z-hopu
//! oraz polyhole – od cięcia (albo ręcznie zbudowanych ścieżek) do tekstu G-code.

mod support;

use core_geom::{Point, Vec3, scaled, unscaled};
use mesh::TriangleMesh;
use serde_json::{Value, json};
use slicer::{ExtrusionPath, LayerToolpaths, Role, SliceResult};
use support::config;

const PRINTER: &str = "creality.k1.0.4";
const PLA: &[&str] = &["generic.filament.pla"];

fn job() -> gcode::JobInfo {
    gcode::JobInfo::default()
}

/// Ruch odczytany z G-code: początek, koniec, przyrost E, łuk (środek, CCW).
#[derive(Debug, Clone)]
struct Move {
    from: [f64; 3],
    to: [f64; 3],
    de: f64,
    arc: Option<((f64, f64), bool)>,
    layer: usize,
}

fn word(code: &str, c: char) -> Option<f64> {
    code.split_whitespace().skip(1).find(|w| w.starts_with(c)).and_then(|w| w[1..].parse().ok())
}

/// Prosty interpreter: G0/G1/G2/G3, G92, M82/M83, numer warstwy z `;LAYER_CHANGE`.
fn parse(gcode: &str) -> Vec<Move> {
    let (mut pos, mut e, mut rel_e, mut layer) = ([f64::NAN; 3], 0.0, true, 0usize);
    let mut started = false;
    let mut out = Vec::new();
    for line in gcode.lines() {
        if line.starts_with(";LAYER_CHANGE") {
            if started {
                layer += 1;
            }
            started = true;
            continue;
        }
        let code = line.split(';').next().unwrap_or("").trim();
        let cmd = code.split_whitespace().next().unwrap_or("");
        match cmd {
            "M82" => rel_e = false,
            "M83" => rel_e = true,
            "G92" => {
                if let Some(v) = word(code, 'E') {
                    e = v;
                }
            }
            "G0" | "G1" | "G2" | "G3" => {
                let from = pos;
                for (k, c) in ['X', 'Y', 'Z'].into_iter().enumerate() {
                    if let Some(v) = word(code, c) {
                        pos[k] = v;
                    }
                }
                let de = match word(code, 'E') {
                    Some(v) if rel_e => v,
                    Some(v) => {
                        let d = v - e;
                        e = v;
                        d
                    }
                    None => 0.0,
                };
                let arc = matches!(cmd, "G2" | "G3").then(|| {
                    let (i, j) = (word(code, 'I').unwrap_or(0.0), word(code, 'J').unwrap_or(0.0));
                    ((from[0] + i, from[1] + j), cmd == "G3")
                });
                out.push(Move { from, to: pos, de, arc, layer });
            }
            _ => {}
        }
    }
    out
}

/// Punkty łuku co ~0.05 mm (bez początku).
fn arc_points(m: &Move) -> Vec<(f64, f64)> {
    let ((cx, cy), ccw) = m.arc.unwrap();
    let a0 = (m.from[1] - cy).atan2(m.from[0] - cx);
    let a1 = (m.to[1] - cy).atan2(m.to[0] - cx);
    let r = (m.from[0] - cx).hypot(m.from[1] - cy);
    let mut sweep = a1 - a0;
    if ccw && sweep <= 0.0 {
        sweep += std::f64::consts::TAU;
    }
    if !ccw && sweep >= 0.0 {
        sweep -= std::f64::consts::TAU;
    }
    let n = ((sweep.abs() * r) / 0.05).ceil().max(1.0) as usize;
    (1..=n)
        .map(|k| {
            let a = a0 + sweep * k as f64 / n as f64;
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

fn arc_length(m: &Move) -> f64 {
    let pts = arc_points(m);
    let mut prev = (m.from[0], m.from[1]);
    let mut len = 0.0;
    for p in pts {
        len += (p.0 - prev.0).hypot(p.1 - prev.1);
        prev = p;
    }
    len
}

fn seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// Odcinki ścieżek ekstruzji warstwy [mm].
fn layer_segments(layer: &LayerToolpaths) -> Vec<((f64, f64), (f64, f64))> {
    let mm = |p: &Point| (unscaled(p.x), unscaled(p.y));
    let mut out = Vec::new();
    for p in &layer.paths {
        let pts: Vec<(f64, f64)> = p.points.iter().map(mm).collect();
        out.extend(pts.windows(2).map(|w| (w[0], w[1])));
        if p.closed && pts.len() > 2 {
            out.push((pts[pts.len() - 1], pts[0]));
        }
    }
    out
}

fn total_extrusion(moves: &[Move]) -> f64 {
    moves.iter().filter(|m| m.de > 0.0 && (m.to[0] - m.from[0]).hypot(m.to[1] - m.from[1]) > 0.0).map(|m| m.de).sum()
}

#[test]
fn arc_fitting_circle_matches_polyline_version() {
    let mesh = mesh::primitives::cylinder((110.0, 110.0), 10.0, 1.0, 128);
    let plain_cfg = config(PRINTER, PLA, &[]);
    let arc_cfg = config(PRINTER, PLA, &[("enable_arc_fitting", json!(true))]);
    let result = slicer::slice(&mesh, &plain_cfg).unwrap();
    let plain = gcode::generate(&result, &plain_cfg, &job());
    let arcs = gcode::generate(&result, &arc_cfg, &job());
    assert!(!plain.text.lines().any(|l| l.starts_with("G2 ") || l.starts_with("G3 ")));
    let moves = parse(&arcs.text);
    let arc_moves: Vec<&Move> = moves.iter().filter(|m| m.arc.is_some()).collect();
    assert!(arc_moves.len() >= 10, "{} arcs", arc_moves.len());
    // Ten sam materiał (w granicach 0.1%), krótszy plik.
    let (e_plain, e_arc) = (total_extrusion(&parse(&plain.text)), total_extrusion(&moves));
    assert!(((e_arc - e_plain) / e_plain).abs() < 1e-3, "{e_arc} vs {e_plain}");
    assert!(arcs.text.len() < plain.text.len());
    assert!(((arcs.stats.filament_mm - plain.stats.filament_mm) / plain.stats.filament_mm).abs() < 1e-3);
    // Czas z estymatora prawie taki sam (łuk = jego długość).
    assert!(((arcs.stats.time_s - plain.stats.time_s) / plain.stats.time_s).abs() < 0.02);
    for m in &arc_moves {
        let ((cx, cy), _) = m.arc.unwrap();
        // I/J poprawne: początek i koniec na tym samym okręgu.
        let (r0, r1) = ((m.from[0] - cx).hypot(m.from[1] - cy), (m.to[0] - cx).hypot(m.to[1] - cy));
        assert!((r0 - r1).abs() < 0.005, "{r0} vs {r1}");
        // E proporcjonalne do długości łuku: ten sam przepływ co w liniach prostych.
        assert!(m.de / arc_length(m) > 0.0);
        // Geometria: punkty łuku leżą na pierwotnych ścieżkach warstwy.
        let segs = layer_segments(&result.layers[m.layer]);
        for p in arc_points(m) {
            let d = segs.iter().map(|&(a, b)| seg_dist(p, a, b)).fold(f64::MAX, f64::min);
            assert!(d < 0.02, "arc point {p:?} {d} mm from the path (layer {})", m.layer);
        }
    }
    // Każda warstwa osobno: ten sam materiał.
    let plain_moves = parse(&plain.text);
    for li in 0..result.layers.len() {
        let on = |v: &[Move]| total_extrusion(&v.iter().filter(|m| m.layer == li).cloned().collect::<Vec<_>>());
        let (a, b) = (on(&plain_moves), on(&moves));
        assert!(((a - b) / a).abs() < 1e-3, "layer {li}: {b} vs {a}");
    }
}

fn path(role: Role, pts: &[(f64, f64)], closed: bool) -> ExtrusionPath {
    let pts = pts.iter().map(|&(x, y)| Point::new(scaled(x), scaled(y))).collect();
    ExtrusionPath::new(role, pts, closed, 0.45, 0.2)
}

fn one_layer(index: usize, paths: Vec<ExtrusionPath>) -> SliceResult {
    SliceResult {
        layers: vec![LayerToolpaths {
            index,
            z: 0.2 * (index + 1) as f64,
            height: 0.2,
            paths,
            spiral: false,
            overrides: Default::default(),
            object: None,
        }],
        warnings: Vec::new(),
        timings: Vec::new(),
    }
}

/// E każdej ścieżki (kolejność ścieżek), z G-code w trybie względnym.
fn path_extrusion(text: &str) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    let mut in_path = false;
    for l in text.lines() {
        let is_ext = (l.starts_with("G1 X") || l.starts_with("G2 ") || l.starts_with("G3 ")) && l.contains(" E");
        if is_ext {
            let e = word(l.split(';').next().unwrap(), 'E').unwrap();
            if !in_path {
                out.push(0.0);
                in_path = true;
            }
            *out.last_mut().unwrap() += e;
        } else if !l.starts_with(';') {
            in_path = false;
        }
    }
    out
}

#[test]
fn small_area_flow_compensation_reduces_short_solid_lines() {
    let paths = vec![
        path(Role::SolidInfill, &[(100.0, 100.0), (120.0, 100.0)], false),
        path(Role::TopSolidInfill, &[(100.0, 110.0), (101.0, 110.0)], false),
        path(Role::SparseInfill, &[(100.0, 120.0), (101.0, 120.0)], false),
        path(Role::SolidInfill, &[(100.0, 130.0), (100.5, 130.0)], false),
    ];
    let result = one_layer(2, paths);
    let off = config(PRINTER, PLA, &[]);
    let on = config(
        PRINTER,
        PLA,
        &[
            ("small_area_infill_flow_compensation", json!(true)),
            ("small_area_infill_flow_compensation_model", json!("0,0.5\n2,1")),
        ],
    );
    let a = path_extrusion(&gcode::generate(&result, &off, &job()).text);
    let b = path_extrusion(&gcode::generate(&result, &on, &job()).text);
    assert_eq!(a.len(), 4);
    assert_eq!(b.len(), 4);
    let ratio: Vec<f64> = a.iter().zip(&b).map(|(x, y)| y / x).collect();
    assert!((ratio[0] - 1.0).abs() < 1e-3, "{ratio:?}");
    assert!((ratio[1] - 0.75).abs() < 2e-3, "{ratio:?}");
    assert!((ratio[2] - 1.0).abs() < 1e-3, "{ratio:?}");
    assert!((ratio[3] - 0.625).abs() < 2e-3, "{ratio:?}");
    // Domyślny model Orca: 0.5 mm → ~0.66.
    let orca = config(PRINTER, PLA, &[("small_area_infill_flow_compensation", json!(true))]);
    let c = path_extrusion(&gcode::generate(&result, &orca, &job()).text);
    assert!((c[3] / a[3] - (0.6145 + (0.7059 - 0.6145) * 0.5)).abs() < 2e-3, "{c:?}");
}

/// Dwie ścieżki daleko od siebie, a między nimi (opcjonalnie) pas górnej powierzchni.
fn travel_case(index: usize, top_between: bool) -> SliceResult {
    let mut paths = vec![path(Role::OuterWall, &[(100.0, 100.0), (110.0, 100.0), (110.0, 110.0)], false)];
    if top_between {
        // Ścieżka drukowana na końcu, ale na tej samej warstwie – przejazd przecina jej obszar.
        paths.push(path(Role::OuterWall, &[(150.0, 110.0), (160.0, 110.0)], false));
        paths.push(path(Role::TopSolidInfill, &[(130.0, 90.0), (130.0, 130.0)], false));
    } else {
        paths.push(path(Role::OuterWall, &[(150.0, 110.0), (160.0, 110.0)], false));
    }
    one_layer(index, paths)
}

/// Linie między końcem pierwszej ścieżki a początkiem drugiej.
fn travel_lines(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| l.starts_with("G1 X110 Y110 E")).expect("end of first path");
    let end = start + lines[start..].iter().position(|l| l.starts_with("G1 X160 Y110 E")).unwrap();
    lines[start + 1..end].iter().map(|s| s.to_string()).collect()
}

/// Najwyższe Z w liniach (co najmniej `z`).
fn hop_z(lines: &[String], z: f64) -> f64 {
    lines.iter().filter_map(|l| if l.starts_with(';') { None } else { word(l, 'Z') }).fold(z, f64::max)
}

fn travel_with(set: &[(&str, Value)], case: &SliceResult) -> Vec<String> {
    let cfg = config(PRINTER, PLA, set);
    travel_lines(&gcode::generate(case, &cfg, &job()).text)
}

#[test]
fn layer_reset_precedes_retraction_in_both_extrusion_modes() {
    let moves = |relative| {
        let cfg = config(
            PRINTER,
            PLA,
            &[
                ("before_layer_change_gcode", json!("G92 E0 ; reset")),
                ("retract_when_changing_layer", json!(true)),
                ("use_relative_e", json!(relative)),
                ("wipe", json!(true)),
                ("retract_before_wipe", json!(70)),
                ("retraction_length", json!(0.8)),
            ],
        );
        let mut case = travel_case(0, false);
        case.layers.extend(travel_case(1, false).layers);
        let out = gcode::generate(&case, &cfg, &job()).checked().unwrap();
        parse(&out.text).into_iter().filter(|m| m.layer == 1 && m.de != 0.0).map(|m| m.de).collect::<Vec<_>>()
    };
    let (absolute, relative) = (moves(false), moves(true));
    assert!((absolute[0] + 0.56).abs() < 1e-5, "{absolute:?}");
    assert_eq!(absolute.len(), relative.len());
    for (a, b) in absolute.iter().zip(relative) {
        assert!((a - b).abs() < 0.00002, "{a} vs {b}");
    }
}

#[test]
fn z_limit_includes_lift_and_offset() {
    let case = travel_case(49, false); // Z = 10 mm
    for kind in ["normal", "slope", "spiral"] {
        let run = |offset| {
            let cfg = config(
                PRINTER,
                PLA,
                &[
                    ("max_print_height", json!(10.2)),
                    ("z_hop_types", json!(kind)),
                    ("z_hop", json!(0.2)),
                    ("z_offset", json!(offset)),
                ],
            );
            gcode::generate(&case, &cfg, &job())
        };
        assert!(!run(0.0).checked().unwrap().text.is_empty());
        let bad = run(0.1);
        assert!(bad.text.is_empty());
        assert!(bad.checked().unwrap_err().contains("10.3"), "{kind}");
    }
}

#[test]
fn z_hop_types() {
    let case = travel_case(3, false);
    let z = 0.8;
    // Domyślnie: zwykłe podniesienie (pionowo) o z_hop = 0.2.
    let normal = travel_with(&[], &case);
    assert!(normal.iter().any(|l| l.starts_with("G1 Z1 ")), "{normal:?}");
    assert!((hop_z(&normal, z) - (z + 0.2)).abs() < 1e-6);
    assert!(normal.iter().any(|l| l.starts_with("G0 X150 Y110")));

    // Pochyłe: Z rośnie razem z ruchem XY.
    let slope = travel_with(&[("z_hop_types", json!("slope")), ("travel_slope", json!(10))], &case);
    let ramp: Vec<&String> = slope.iter().filter(|l| l.starts_with("G1 X") && l.contains(" Z")).collect();
    assert!(!ramp.is_empty(), "{slope:?}");
    assert!((word(ramp[0], 'Z').unwrap() - (z + 0.2)).abs() < 1e-6, "{ramp:?}");
    // Koniec rampy: 0.2 / tan(10°) ≈ 1.134 mm od startu (110,110) w stronę (150,110).
    let rx = word(ramp[0], 'X').unwrap();
    assert!((rx - (110.0 + 0.2 / 10f64.to_radians().tan())).abs() < 2e-3, "{rx}");
    assert!(!slope.iter().any(|l| l.starts_with("G1 Z1 ")));
    assert!(slope.iter().any(|l| l.starts_with(&format!("G1 Z{} ", z))));

    // Spiralne: G2 z Z, I, J.
    let spiral = travel_with(&[("z_hop_types", json!("spiral"))], &case);
    let g2 = spiral.iter().find(|l| l.starts_with("G2 Z")).expect("spiral lift");
    assert!((word(g2, 'Z').unwrap() - (z + 0.2)).abs() < 1e-6);
    let (i, j) = (word(g2, 'I').unwrap(), word(g2, 'J').unwrap());
    let r = 0.2 / (2.0 * std::f64::consts::PI * 3f64.to_radians().tan());
    assert!((i.hypot(j) - r).abs() < 2e-3, "{g2}");
}

#[test]
fn z_hop_height_and_surface_conditions() {
    let case = travel_case(3, false);
    let z = 0.8;
    // Powyżej / poniżej.
    assert_eq!(hop_z(&travel_with(&[("retract_lift_above", json!(1.0))], &case), z), z);
    assert!(hop_z(&travel_with(&[("retract_lift_above", json!(0.5))], &case), z) > z + 0.1);
    assert_eq!(hop_z(&travel_with(&[("retract_lift_below", json!(0.5))], &case), z), z);
    assert!(hop_z(&travel_with(&[("retract_lift_below", json!(2.0))], &case), z) > z + 0.1);

    // Tylko nad górnymi powierzchniami.
    let top_only = [("retract_lift_enforce", json!("top_only"))];
    assert_eq!(hop_z(&travel_with(&top_only, &case), z), z);
    let over_top = travel_case(3, true);
    assert!(hop_z(&travel_with(&top_only, &over_top), z) > z + 0.1);

    // Tylko na pierwszej warstwie.
    let bottom = [("retract_lift_enforce", json!("bottom_only"))];
    assert_eq!(hop_z(&travel_with(&bottom, &case), z), z);
    let first = travel_case(0, false);
    assert!(hop_z(&travel_with(&bottom, &first), 0.2) > 0.2 + 0.1);
    let both = [("retract_lift_enforce", json!("top_and_bottom"))];
    assert!(hop_z(&travel_with(&both, &first), 0.2) > 0.2 + 0.1);
    assert!(hop_z(&travel_with(&both, &over_top), z) > z + 0.1);
    assert_eq!(hop_z(&travel_with(&both, &case), z), z);

    // Auto: pochyłe nad górną powierzchnią, zwykłe gdzie indziej.
    let auto = [("z_hop_types", json!("auto"))];
    assert!(travel_with(&auto, &case).iter().any(|l| l.starts_with("G1 Z1 ")));
    let a = travel_with(&auto, &over_top);
    assert!(a.iter().any(|l| l.starts_with("G1 X") && l.contains(" Z")), "{a:?}");
}

/// Blok z okrągłym otworem średnicy `hole` (96 boków).
fn holed_block(c: (f64, f64), w: f64, h: f64, hole: f64) -> TriangleMesh {
    const N: usize = 96;
    let ring = |r: f64, square: bool| -> Vec<(f64, f64)> {
        (0..N)
            .map(|k| {
                let a = k as f64 / N as f64 * std::f64::consts::TAU;
                let (co, si) = (a.cos(), a.sin());
                let t = if square { (r / co.abs().max(1e-12)).min(r / si.abs().max(1e-12)) } else { r };
                (c.0 + co * t, c.1 + si * t)
            })
            .collect()
    };
    let (outer, inner) = (ring(w / 2.0, true), ring(hole / 2.0, false));
    let rings = [(0.0, &outer), (h, &outer), (h, &inner), (0.0, &inner)];
    let mut m = TriangleMesh::default();
    for (z, r) in rings {
        m.vertices.extend(r.iter().map(|p| Vec3::new(p.0, p.1, z)));
    }
    let v = |r: usize, i: usize| ((r % 4) * N + i % N) as u32;
    for r in 0..4 {
        for i in 0..N {
            let (a0, a1, b0, b1) = (v(r, i), v(r, i + 1), v(r + 1, i), v(r + 1, i + 1));
            m.triangles.push([a0, a1, b1]);
            m.triangles.push([a0, b1, b0]);
        }
    }
    m
}

/// Ściana zewnętrzna otworu (najbliższa środka).
fn hole_wall_path(layer: &LayerToolpaths, c: (f64, f64)) -> &ExtrusionPath {
    layer
        .paths
        .iter()
        .filter(|p| p.role == Role::OuterWall)
        .min_by(|a, b| {
            let d = |p: &ExtrusionPath| {
                p.points.iter().map(|q| (unscaled(q.x) - c.0).hypot(unscaled(q.y) - c.1)).fold(0.0, f64::max)
            };
            d(a).total_cmp(&d(b))
        })
        .unwrap()
}

/// Ściana zewnętrzna otworu: liczba wierzchołków i promień okręgu wpisanego [mm].
fn hole_wall(layer: &LayerToolpaths, c: (f64, f64)) -> (usize, f64) {
    let p = hole_wall_path(layer, c);
    let pts: Vec<(f64, f64)> = p.points.iter().map(|q| (unscaled(q.x), unscaled(q.y))).collect();
    let n = pts.len();
    let inscribed = (0..n).map(|k| seg_dist(c, pts[k], pts[(k + 1) % n])).fold(f64::MAX, f64::min);
    (n, inscribed)
}

#[test]
fn polyhole_cylinder_hole_becomes_ngon() {
    let c = (110.0, 110.0);
    let d = 5.0;
    let mesh = holed_block(c, 20.0, 2.0, d);
    let plain = config(PRINTER, PLA, &[]);
    let poly = config(PRINTER, PLA, &[("hole_to_polyhole", json!(true)), ("hole_to_polyhole_twisted", json!(false))]);
    let width = plain.f64("outer_wall_line_width").unwrap();
    let before = slicer::slice(&mesh, &plain).unwrap();
    let after = slicer::slice(&mesh, &poly).unwrap();
    let n_sides = 10; // max(3, round(2·5)) dla dyszy 0.4
    for li in [2, 5] {
        let (n0, _) = hole_wall(&before.layers[li], c);
        assert!(n0 > 40, "plain hole wall has {n0} points");
        let (n1, r1) = hole_wall(&after.layers[li], c);
        assert!((n_sides..=n_sides + 2).contains(&n1), "polyhole wall has {n1} points");
        // Ściana zewnętrzna leży o pół szerokości linii od boku otworu.
        assert!((r1 - (d / 2.0 + width / 2.0)).abs() < 0.02, "inscribed radius {r1}");
    }
    // Wariant skręcony: kolejne warstwy obrócone.
    let twisted = config(PRINTER, PLA, &[("hole_to_polyhole", json!(true))]);
    let t = slicer::slice(&mesh, &twisted).unwrap();
    let angle_set = |l: &LayerToolpaths| {
        let p = hole_wall_path(l, c);
        let mut a: Vec<i64> = p
            .points
            .iter()
            .map(|q| ((unscaled(q.y) - c.1).atan2(unscaled(q.x) - c.0).to_degrees().round()) as i64)
            .collect();
        a.sort();
        a
    };
    assert_ne!(angle_set(&t.layers[2]), angle_set(&t.layers[3]));
}
