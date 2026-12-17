// SPDX-License-Identifier: AGPL-3.0-or-later
//! Jakość krótkich nawisów (sufity wnęk, np. wgłębione litery na kostce kalibracyjnej): krótkie
//! nawisy jak mosty, zwalnianie nad podwiniętymi krawędziami, wcześniejszy wentylator, szew
//! i wycieranie poza nawisem, ściany wewnętrzne najpierw, sufity jako dach 45°.

mod support;

use core_geom::{Point, Vec3, scaled, unscaled};
use mesh::TriangleMesh;
use mesh::primitives::{cuboid, merge};
use serde_json::{Value, json};
use slicer::{ExtrusionPath, LayerToolpaths, Role, SliceResult};
use support::{BedVolume, config, validate};

const PRINTER: &str = "creality.k1.0.4";
const PLA: &[&str] = &["generic.filament.pla"];

/// Wnęka w przedniej ścianie (y = 100): X 108…112, Z 8…10, głęboka na 1 mm.
const NOTCH: (f64, f64) = (108.0, 112.0);

/// Kostka 20 mm z prostokątną wnęką w przedniej ścianie (jak wgłębiona litera).
fn notched_cube() -> TriangleMesh {
    merge([
        &cuboid(Vec3::new(100.0, 100.0, 0.0), Vec3::new(20.0, 20.0, 8.0)),
        &cuboid(Vec3::new(100.0, 100.0, 10.0), Vec3::new(20.0, 20.0, 10.0)),
        &cuboid(Vec3::new(100.0, 101.0, 8.0), Vec3::new(20.0, 19.0, 2.0)),
        &cuboid(Vec3::new(100.0, 100.0, 8.0), Vec3::new(8.0, 1.5, 2.0)),
        &cuboid(Vec3::new(112.0, 100.0, 8.0), Vec3::new(8.0, 1.5, 2.0)),
    ])
}

/// Kolumna 10 × 10 z szerszym „kapeluszem” 30 × 10 od Z 10.
fn mushroom() -> TriangleMesh {
    merge([
        &cuboid(Vec3::new(110.0, 100.0, 0.0), Vec3::new(10.0, 10.0, 10.0)),
        &cuboid(Vec3::new(100.0, 100.0, 10.0), Vec3::new(30.0, 10.0, 3.0)),
    ])
}

/// Kostka 20 × 20 × 10 z płetwą szerokości jednej linii na górze (Z 10…12, Y 109.825…110.175),
/// wystającą 3 mm za prawą krawędź kostki (X 105…123).
fn fin_model() -> TriangleMesh {
    merge([
        &cuboid(Vec3::new(100.0, 100.0, 0.0), Vec3::new(20.0, 20.0, 10.0)),
        &cuboid(Vec3::new(105.0, 109.825, 10.0), Vec3::new(18.0, 0.35, 2.0)),
    ])
}

fn slice(set: &[(&str, Value)], mesh: &TriangleMesh) -> (SliceResult, gcode::GcodeOutput) {
    let cfg = config(PRINTER, PLA, set);
    let result = slicer::slice(mesh, &cfg).unwrap();
    let out = gcode::generate(&result, &cfg, &gcode::JobInfo::default());
    let errors = validate(&out.text, &BedVolume::from_config(&cfg), result.layers.len(), 5.0);
    assert!(errors.is_empty(), "invalid G-code:\n  {}", errors.join("\n  "));
    (result, out)
}

fn layer_at(r: &SliceResult, z: f64) -> usize {
    r.layers.iter().position(|l| (l.z - z).abs() < 1e-6).unwrap()
}

fn wall(p: &ExtrusionPath) -> bool {
    matches!(p.role, Role::OuterWall | Role::InnerWall)
}

/// Środek ścieżki [mm].
fn mid(p: &ExtrusionPath) -> (f64, f64) {
    let n = p.points.len() as f64;
    let (sx, sy) = p.points.iter().fold((0.0, 0.0), |a, q| (a.0 + unscaled(q.x), a.1 + unscaled(q.y)));
    (sx / n, sy / n)
}

/// Ścieżka nad wnęką (sufit).
fn over_notch(p: &ExtrusionPath) -> bool {
    let (x, y) = mid(p);
    x > NOTCH.0 && x < NOTCH.1 && y < 101.0
}

fn word(code: &str, c: char) -> Option<f64> {
    code.split_whitespace().skip(1).find(|w| w.starts_with(c)).and_then(|w| w[1..].parse().ok())
}

/// Wiersze G-code warstwy o górze `z` (od `;Z:` do następnej zmiany warstwy).
fn layer_lines(text: &str, z: f64) -> Vec<&str> {
    let tag = format!(";Z:{}", gcode_num(z));
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| *l == tag).unwrap();
    let end =
        lines[start + 1..].iter().position(|l| l.starts_with(";LAYER_CHANGE")).map_or(lines.len(), |k| start + 1 + k);
    lines[start..end].to_vec()
}

fn gcode_num(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[test]
fn short_cavity_ceiling_is_printed_as_bridge() {
    let set = [
        ("slow_down_layer_time", json!(0)),
        ("bridge_speed", json!(17)),
        ("bridge_flow", json!(0.8)),
        ("use_relative_e", json!(true)),
        ("enable_arc_fitting", json!(false)),
    ];
    let (r, out) = slice(&set, &notched_cube());
    let li = layer_at(&r, 10.2);
    let layer = &r.layers[li];
    let bridges: Vec<usize> = (0..layer.paths.len()).filter(|&k| layer.paths[k].bridge).collect();
    assert!(!bridges.is_empty(), "no bridge-like wall over the cavity");
    for &k in &bridges {
        let p = &layer.paths[k];
        assert!(wall(p) && over_notch(p), "{:?}", mid(p));
        assert!((out.path_speeds[li][k] - 17.0).abs() < 1e-9, "{}", out.path_speeds[li][k]);
    }
    // Obie ściany wiszą nad wnęką (głębokość 1 mm > dwie linie).
    assert!(bridges.iter().any(|&k| layer.paths[k].role == Role::OuterWall));
    assert!(bridges.iter().any(|&k| layer.paths[k].role == Role::InnerWall));
    // Nigdzie indziej nie ma mostów ze ścian ani linii pojedynczych.
    assert!(r.layers.iter().enumerate().all(|(i, l)| i == li || l.paths.iter().all(|p| !p.bridge)));

    // Przepływ mostu: E na mm nad wnęką 0.8 × zwykłej ściany zewnętrznej.
    let (mut x, mut y) = (f64::NAN, f64::NAN);
    let (mut over, mut plain) = (Vec::new(), Vec::new());
    for l in layer_lines(&out.text, 10.2) {
        let code = l.split(';').next().unwrap().trim();
        if !(code.starts_with("G1 ") || code.starts_with("G0 ")) {
            continue;
        }
        let (nx, ny) = (word(code, 'X').unwrap_or(x), word(code, 'Y').unwrap_or(y));
        if let Some(e) = word(code, 'E').filter(|e| *e > 0.0) {
            let len = (nx - x).hypot(ny - y);
            let (mx, my) = ((nx + x) / 2.0, (ny + y) / 2.0);
            // Zewnętrzna ściana przy przedniej krawędzi: nad wnęką i obok niej.
            if (my - 100.21).abs() < 0.05 && len > 0.5 {
                if mx > NOTCH.0 + 0.6 && mx < NOTCH.1 - 0.6 {
                    over.push(e / len);
                } else if mx < NOTCH.0 - 1.0 || mx > NOTCH.1 + 1.0 {
                    plain.push(e / len);
                }
            }
        }
        (x, y) = (nx, ny);
    }
    assert!(!over.is_empty() && !plain.is_empty(), "{over:?} {plain:?}");
    let ratio = over[0] / plain[0];
    assert!((ratio - 0.8).abs() < 0.01, "{ratio}");

    // Wyłączone: zwykłe ściany nawisu.
    let (r, _) = slice(&[set.to_vec(), vec![("short_overhang_bridge", json!(false))]].concat(), &notched_cube());
    assert!(r.layers.iter().flat_map(|l| &l.paths).all(|p| !p.bridge));
    // Za krótki próg: wnęka 4 mm nie jest „krótka”.
    let (r, _) = slice(&[set.to_vec(), vec![("short_overhang_bridge_max_length", json!(2))]].concat(), &notched_cube());
    assert!(r.layers.iter().flat_map(|l| &l.paths).all(|p| !p.bridge));
}

/// Średnie E na mm ruchów warstwy `z` wzdłuż płetwy (y ≈ 110) o środku w przedziale X.
fn fin_e_per_mm(text: &str, z: f64, x0: f64, x1: f64) -> Option<f64> {
    let (mut x, mut y) = (f64::NAN, f64::NAN);
    let (mut e_sum, mut len_sum) = (0.0, 0.0);
    for l in layer_lines(text, z) {
        let code = l.split(';').next().unwrap().trim();
        if !(code.starts_with("G1 ") || code.starts_with("G0 ")) {
            continue;
        }
        let (nx, ny) = (word(code, 'X').unwrap_or(x), word(code, 'Y').unwrap_or(y));
        if let Some(e) = word(code, 'E').filter(|e| *e > 0.0) {
            let mx = (nx + x) / 2.0;
            if (ny - 110.0).abs() < 0.1 && (y - 110.0).abs() < 0.1 && mx > x0 && mx < x1 {
                e_sum += e;
                len_sum += (nx - x).hypot(ny - y);
            }
        }
        (x, y) = (nx, ny);
    }
    (len_sum > 0.5).then(|| e_sum / len_sum)
}

#[test]
fn single_line_hanging_off_one_side_is_a_bridge_from_the_anchor() {
    for generator in ["arachne", "classic"] {
        let set = [
            ("slow_down_layer_time", json!(0)),
            ("bridge_speed", json!(17)),
            ("bridge_flow", json!(0.8)),
            ("outer_wall_speed", json!(80)),
            ("use_relative_e", json!(true)),
            ("enable_arc_fitting", json!(false)),
            ("wall_generator", json!(generator)),
        ];
        let (r, out) = slice(&set, &fin_model());
        let li = layer_at(&r, 10.2);
        let layer = &r.layers[li];
        let on_fin =
            |p: &ExtrusionPath| p.points.len() >= 2 && p.points.iter().all(|q| (unscaled(q.y) - 110.0).abs() < 0.3);
        let fin: Vec<usize> = (0..layer.paths.len()).filter(|&k| on_fin(&layer.paths[k])).collect();
        assert!(!fin.is_empty(), "{generator}: no single line on the fin");
        assert!(fin.iter().all(|&k| layer.paths[k].role == Role::OuterWall && !layer.paths[k].closed));
        // Jedna linia od podpartego końca (nad kostką) w powietrze, części stykają się końcami.
        let (first, last) = (&layer.paths[fin[0]], &layer.paths[*fin.last().unwrap()]);
        assert!(unscaled(first.first().x) < 110.0, "{generator}: starts in the air at {:?}", first.first());
        assert!(unscaled(last.end().x) > 121.5, "{generator}: ends at {:?}", last.end());
        assert!(fin.windows(2).all(|w| w[1] == w[0] + 1 && layer.paths[w[0]].end() == layer.paths[w[1]].first()));
        // Część za krawędzią kostki: most (prędkość i przepływ mostu), część nad kostką – nie.
        let bridges: Vec<usize> = fin.iter().copied().filter(|&k| layer.paths[k].bridge).collect();
        assert!(!bridges.is_empty(), "{generator}: hanging tip is not a bridge");
        for &k in &fin {
            let p = &layer.paths[k];
            if p.bridge {
                assert!(unscaled(p.end().x) > 120.0, "{generator}: {:?}", mid(p));
                assert!((out.path_speeds[li][k] - 17.0).abs() < 1e-9, "{}", out.path_speeds[li][k]);
            } else if unscaled(p.end().x) < 119.5 {
                assert_eq!(p.overhang, 0);
            }
        }
        let over = fin_e_per_mm(&out.text, 10.2, 120.5, 122.5);
        let plain = fin_e_per_mm(&out.text, 10.2, 108.0, 118.0);
        let (Some(over), Some(plain)) = (over, plain) else { panic!("{generator}: {over:?} {plain:?}") };
        let ratio = over / plain;
        assert!((ratio - 0.8).abs() < 0.05, "{generator}: bridge flow ratio {ratio}");
        // Warstwa wyżej: płetwa nad podwiniętym końcem wolniej, nad kostką – nie.
        let lj = layer_at(&r, 10.4);
        let next = &r.layers[lj];
        let curled: Vec<usize> = (0..next.paths.len()).filter(|&k| next.paths[k].curled).collect();
        assert!(!curled.is_empty(), "{generator}: next layer not slowed over the curled tip");
        for &k in &curled {
            assert!(mid(&next.paths[k]).0 > 119.0, "{generator}: {:?}", mid(&next.paths[k]));
            assert!(out.path_speeds[lj][k] < 80.0 - 1e-6, "{}", out.path_speeds[lj][k]);
        }
        // Bez krótkich mostów: zwykły nawis, kolejność od bliższego końca.
        let (r, _) = slice(&[set.to_vec(), vec![("short_overhang_bridge", json!(false))]].concat(), &fin_model());
        assert!(r.layers.iter().flat_map(|l| &l.paths).all(|p| !p.bridge));
    }
}

#[test]
fn inner_walls_first_on_overhanging_islands() {
    let set = [("wall_sequence", json!("outer_inner"))];
    let (r, _) = slice(&set, &notched_cube());
    let first = |li: usize, role: Role| r.layers[li].paths.iter().position(|p| p.role == role).unwrap();
    let li = layer_at(&r, 10.2);
    assert!(first(li, Role::InnerWall) < first(li, Role::OuterWall), "overhang layer: inner first");
    // Warstwy bez nawisu: zgodnie z profilem (zewnętrzna najpierw).
    for z in [5.0, 9.0, 15.0] {
        let lj = layer_at(&r, z);
        assert!(first(lj, Role::OuterWall) < first(lj, Role::InnerWall), "z {z}");
    }
    // Wyłączone: zewnętrzna najpierw także nad wnęką.
    let (r, _) = slice(&[set[0].clone(), ("overhang_inner_walls_first", json!(false))], &notched_cube());
    let first = |li: usize, role: Role| r.layers[li].paths.iter().position(|p| p.role == role).unwrap();
    assert!(first(li, Role::OuterWall) < first(li, Role::InnerWall));
}

#[test]
fn teardrop_ceiling_removes_the_overhang() {
    let hanging = |r: &SliceResult| {
        r.layers.iter().flat_map(|l| &l.paths).filter(|p| wall(p) && p.overhang >= 3 && over_notch(p)).count()
    };
    let (plain, _) = slice(&[], &notched_cube());
    assert!(hanging(&plain) > 0);
    let (r, _) = slice(&[("ceiling_teardrop", json!(true))], &notched_cube());
    assert_eq!(hanging(&r), 0);
    assert!(r.layers.iter().flat_map(|l| &l.paths).all(|p| !p.bridge));
    // Wnęka płytsza niż próg głębokości – przy progu 0.5 mm zostaje.
    let (r, _) =
        slice(&[("ceiling_teardrop", json!(true)), ("ceiling_teardrop_max_depth", json!(0.5))], &notched_cube());
    assert!(hanging(&r) > 0);
}

#[test]
fn seam_is_moved_off_the_overhang() {
    // Szew „z tyłu” wypadałby w lewym tylnym narożniku kapelusza – nad powietrzem.
    let (r, _) = slice(&[("seam_position", json!("rear"))], &mushroom());
    let li = layer_at(&r, 10.2);
    let outer = r.layers[li].paths.iter().find(|p| p.role == Role::OuterWall).unwrap();
    let seam = (unscaled(outer.first().x), unscaled(outer.first().y));
    assert!(seam.0 > 110.0 && seam.0 < 120.0, "seam {seam:?} above the column");
    assert!(seam.1 > 109.0, "still at the rear: {seam:?}");
    // Warstwy kapelusza wyżej – podparte, szew wraca do narożnika.
    let li = layer_at(&r, 11.0);
    let outer = r.layers[li].paths.iter().find(|p| p.role == Role::OuterWall).unwrap();
    assert!(unscaled(outer.first().x) < 101.0);
}

#[test]
fn curled_edges_slow_down_the_next_layer() {
    let set = [("slow_down_layer_time", json!(0)), ("outer_wall_speed", json!(80))];
    let (r, out) = slice(&set, &mushroom());
    let li = layer_at(&r, 10.4);
    let layer = &r.layers[li];
    let curled: Vec<usize> = (0..layer.paths.len()).filter(|&k| layer.paths[k].curled).collect();
    assert!(!curled.is_empty());
    for &k in &curled {
        assert!(wall(&layer.paths[k]));
        if layer.paths[k].role == Role::OuterWall && layer.paths[k].overhang == 0 {
            assert!((out.path_speeds[li][k] - 40.0).abs() < 1e-9, "{}", out.path_speeds[li][k]);
        }
    }
    // Zwykła ściana zewnętrzna dalej z pełną prędkością.
    assert!((0..layer.paths.len()).any(|k| layer.paths[k].role == Role::OuterWall
        && !layer.paths[k].curled
        && (out.path_speeds[li][k] - 80.0).abs() < 1e-9));
    // Warstwa dalej – bez podwinięć.
    let lj = layer_at(&r, 11.0);
    assert!(r.layers[lj].paths.iter().all(|p| !p.curled));
    let (r, _) = slice(&[set.to_vec(), vec![("slowdown_for_curled_perimeters", json!(false))]].concat(), &mushroom());
    assert!(r.layers.iter().flat_map(|l| &l.paths).all(|p| !p.curled));
}

fn path(role: Role, pts: &[(f64, f64)], overhang: u8) -> ExtrusionPath {
    let pts = pts.iter().map(|&(x, y)| Point::new(scaled(x), scaled(y))).collect();
    let mut p = ExtrusionPath::new(role, pts, false, 0.45, 0.2);
    p.overhang = overhang;
    if overhang > 0 {
        p.retract = false;
    }
    p
}

fn one_layer(paths: Vec<ExtrusionPath>) -> SliceResult {
    SliceResult {
        layers: vec![LayerToolpaths {
            index: 3,
            z: 0.8,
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

/// Czas ruchów [s] od wiersza `from` do chwili, gdy dysza dochodzi do punktu `to` (bez
/// przyspieszeń, jak w `fan_speedup_time`).
fn time_until(lines: &[&str], from: usize, start: (f64, f64), feed0: f64, to: (f64, f64)) -> f64 {
    let (mut x, mut y, mut f, mut t) = (start.0, start.1, feed0, 0.0);
    for l in &lines[from..] {
        let code = l.split(';').next().unwrap().trim();
        if !(code.starts_with("G1") || code.starts_with("G0")) {
            continue;
        }
        if let Some(v) = word(code, 'F') {
            f = v / 60.0;
        }
        let (nx, ny) = (word(code, 'X').unwrap_or(x), word(code, 'Y').unwrap_or(y));
        let d = (nx - x).hypot(ny - y);
        t += if d > 1e-9 { d / f } else { word(code, 'E').or(word(code, 'Z')).unwrap_or(0.0).abs() / f };
        (x, y) = (nx, ny);
        if (x - to.0).abs() < 1e-3 && (y - to.1).abs() < 1e-3 {
            return t;
        }
    }
    panic!("point {to:?} not reached");
}

/// Stan (pozycja, prędkość) po wierszach `lines[..upto]`.
fn state_at(lines: &[&str], upto: usize) -> ((f64, f64), f64) {
    let (mut x, mut y, mut f) = (f64::NAN, f64::NAN, 1.0);
    for l in &lines[..upto] {
        let code = l.split(';').next().unwrap().trim();
        if code.starts_with("G1") || code.starts_with("G0") {
            x = word(code, 'X').unwrap_or(x);
            y = word(code, 'Y').unwrap_or(y);
            if let Some(v) = word(code, 'F') {
                f = v / 60.0;
            }
        }
    }
    ((x, y), f)
}

#[test]
fn fan_spins_up_before_the_overhang() {
    // 30 mm ściany podpartej (60 mm/s) i krótki nawis „w powietrzu”.
    let mut bridge = path(Role::OuterWall, &[(130.0, 100.0), (134.0, 100.0)], 5);
    bridge.bridge = true;
    let paths = vec![
        path(Role::OuterWall, &[(100.0, 100.0), (130.0, 100.0)], 0),
        bridge,
        path(Role::OuterWall, &[(134.0, 100.0), (140.0, 100.0)], 0),
    ];
    let result = one_layer(paths);
    let base = [
        ("fan_min_speed", json!(30)),
        ("fan_max_speed", json!(30)),
        ("overhang_fan_speed", json!(100)),
        ("slow_down_layer_time", json!(0)),
        ("outer_wall_speed", json!(60)),
        ("disable_fan_first_layers", json!(0)),
        ("enable_arc_fitting", json!(false)),
    ];
    for lead in [0.5, 0.2] {
        let cfg = config(PRINTER, PLA, &[base.to_vec(), vec![("fan_speedup_time", json!(lead))]].concat());
        let text = gcode::generate(&result, &cfg, &gcode::JobInfo::default()).text;
        let lines: Vec<&str> = text.lines().collect();
        let k = lines.iter().position(|l| *l == "M106 S255").expect("overhang fan");
        let (pos, f) = state_at(&lines, k);
        let t = time_until(&lines, k, pos, f, (130.0, 100.0));
        assert!((t - lead).abs() < 0.01, "fan {t} s before the overhang (lead {lead})");
        // Po nawisie wentylator wraca do zwykłej prędkości.
        let down = lines[k..].iter().position(|l| *l == "M106 S77").unwrap();
        assert!(lines[k..k + down].iter().any(|l| l.starts_with("G1 X134 ")));
    }
    // 0 = bez wyprzedzenia: polecenie tuż przed nawisem.
    let cfg = config(PRINTER, PLA, &[base.to_vec(), vec![("fan_speedup_time", json!(0))]].concat());
    let text = gcode::generate(&result, &cfg, &gcode::JobInfo::default()).text;
    let lines: Vec<&str> = text.lines().collect();
    let k = lines.iter().position(|l| *l == "M106 S255").unwrap();
    let (pos, _) = state_at(&lines, k);
    assert!((pos.0 - 130.0).abs() < 1e-6, "{pos:?}");
}

#[test]
fn wipe_stops_before_the_overhang() {
    // Podparta ściana, nawis i krótka (0.6 mm) podparta końcówka, potem daleki przejazd.
    let paths = vec![
        path(Role::OuterWall, &[(100.0, 100.0), (110.0, 100.0)], 0),
        path(Role::OuterWall, &[(110.0, 100.0), (113.0, 100.0)], 5),
        path(Role::OuterWall, &[(113.0, 100.0), (113.6, 100.0)], 0),
        path(Role::OuterWall, &[(150.0, 150.0), (160.0, 150.0)], 0),
    ];
    let result = one_layer(paths);
    let set = [
        ("wipe", json!(true)),
        ("wipe_distance", json!(2.0)),
        ("retract_before_wipe", json!(0)),
        ("retraction_length", json!(0.8)),
        ("use_relative_e", json!(true)),
        ("enable_arc_fitting", json!(false)),
    ];
    let cfg = config(PRINTER, PLA, &set);
    let text = gcode::generate(&result, &cfg, &gcode::JobInfo::default()).text;
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| *l == ";WIPE_START").expect("wipe");
    let end = start + lines[start..].iter().position(|l| *l == ";WIPE_END").unwrap();
    for l in &lines[start + 1..end] {
        let x = word(l, 'X').unwrap();
        assert!(x >= 113.0 - 1e-6, "wipe went back over the overhang: {l}");
    }
    // Reszta retrakcji w miejscu (razem 0.8 mm).
    let e: f64 = lines[start..end + 2]
        .iter()
        .filter(|l| l.starts_with("G1"))
        .filter_map(|l| word(l, 'E'))
        .filter(|e| *e < 0.0)
        .sum();
    assert!((e + 0.8).abs() < 1e-3, "{e}");
}

#[test]
fn curled_travel_respects_z_hop_settings() {
    // Przejazd nad podwiniętą krawędzią (`hop`) w obrębie wyspy (bez zwykłej retrakcji).
    let mut far = path(Role::OuterWall, &[(150.0, 150.0), (160.0, 150.0)], 0);
    far.hop = true;
    far.retract = false;
    let result = one_layer(vec![path(Role::OuterWall, &[(100.0, 100.0), (110.0, 100.0)], 0), far]);
    let lifted = |z_hop: f64, types: &str| {
        let set = [("z_hop", json!(z_hop)), ("z_hop_types", json!(types)), ("enable_arc_fitting", json!(false))];
        let cfg = config(PRINTER, PLA, &set);
        let text = gcode::generate(&result, &cfg, &gcode::JobInfo::default()).text;
        let lines: Vec<&str> = text.lines().collect();
        let a = lines.iter().position(|l| l.starts_with("G1 X110 ")).unwrap();
        let b = a + lines[a..].iter().position(|l| l.starts_with("G1 X160 ")).unwrap();
        let zs: Vec<f64> = lines[a..b].iter().filter(|l| l.starts_with("G1 Z")).filter_map(|l| word(l, 'Z')).collect();
        let retracted = lines[a..b].iter().any(|l| l.starts_with("G1") && word(l, 'E').is_some_and(|e| e < 0.0));
        (zs.iter().any(|z| *z > 0.8 + 1e-6), retracted)
    };
    // Z-hop 0.4 mm: podniesienie o tyle (nie mniej niż ustawienie, nie wymuszone 0.2).
    assert_eq!(lifted(0.4, "normal"), (true, true));
    // Z-hop wyłączony: tylko retrakcja, bez podnoszenia dyszy.
    assert_eq!(lifted(0.0, "normal"), (false, true));
}

#[test]
fn overhang_fan_stays_up_across_short_gaps() {
    // Nawis, 1 mm podpartej ściany (stopień 4 → 0 → 5), znowu nawis, potem długa ściana.
    let mut a = path(Role::OuterWall, &[(130.0, 100.0), (133.0, 100.0)], 5);
    a.bridge = true;
    let b = path(Role::OuterWall, &[(133.0, 100.0), (134.0, 100.0)], 0);
    let mut c = path(Role::GapFill, &[(134.0, 100.0), (136.0, 100.0)], 5);
    c.bridge = true;
    let paths = vec![
        path(Role::OuterWall, &[(100.0, 100.0), (130.0, 100.0)], 0),
        a,
        b,
        c,
        path(Role::OuterWall, &[(136.0, 100.0), (180.0, 100.0)], 0),
    ];
    let set = [
        ("fan_min_speed", json!(30)),
        ("fan_max_speed", json!(30)),
        ("overhang_fan_speed", json!(100)),
        ("slow_down_layer_time", json!(0)),
        ("disable_fan_first_layers", json!(0)),
        ("fan_speedup_time", json!(0.2)),
        ("enable_arc_fitting", json!(false)),
    ];
    let cfg = config(PRINTER, PLA, &set);
    let out = gcode::generate(&one_layer(paths), &cfg, &gcode::JobInfo::default());
    let lines: Vec<&str> = out.text.lines().collect();
    let up = lines.iter().filter(|l| **l == "M106 S255").count();
    assert_eq!(up, 1, "fan toggled between the two overhangs");
    let k = lines.iter().position(|l| *l == "M106 S255").unwrap();
    let down = k + lines[k..].iter().position(|l| *l == "M106 S77").expect("fan back down");
    assert!(lines[k..down].iter().any(|l| l.starts_with("G1 X136 ")), "fan down before the second overhang");
    // Podgląd: wentylator warstwy z mostami ścian i linii pojedynczych.
    assert!((out.layer_slowdown[0].fan - 100.0).abs() < 1e-9, "{}", out.layer_slowdown[0].fan);
}
