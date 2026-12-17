// SPDX-License-Identifier: AGPL-3.0-or-later
//! Ustawienia OrcaSlicera: prędkości (wypełnienie pierwszej warstwy, małe obwody, skirt, omijanie
//! rezonansu, ruchy Z i pierwszej warstwy, wycieranie z prędkością linii), jerk i accel_to_decel,
//! limity maszyny, mnożniki przepływu, szerokość linii pełnego wypełnienia i adaptacyjny pressure
//! advance – od ścieżek (albo cięcia) do tekstu G-code i powodów spowolnień podglądu.

mod support;

use core_geom::{Point, Vec3, scaled};
use gcode::SlowReason;
use mesh::primitives::cuboid;
use serde_json::{Value, json};
use slicer::{ExtrusionPath, LayerToolpaths, Role, SliceResult};
use support::config;

const PRINTER: &str = "creality.k1.0.4";
const PLA: &[&str] = &["generic.filament.pla"];

fn path(role: Role, pts: &[(f64, f64)], closed: bool) -> ExtrusionPath {
    let pts = pts.iter().map(|&(x, y)| Point::new(scaled(x), scaled(y))).collect();
    ExtrusionPath::new(role, pts, closed, 0.45, 0.2)
}

fn square(role: Role, x: f64, y: f64, side: f64) -> ExtrusionPath {
    let mut p = path(role, &[(x, y), (x + side, y), (x + side, y + side), (x, y + side)], true);
    p.loop_len = 4.0 * side;
    p
}

fn result(layers: Vec<Vec<ExtrusionPath>>) -> SliceResult {
    SliceResult {
        layers: layers
            .into_iter()
            .enumerate()
            .map(|(index, paths)| LayerToolpaths {
                index,
                z: 0.2 * (index + 1) as f64,
                height: 0.2,
                paths,
                spiral: false,
                overrides: Default::default(),
                object: None,
            })
            .collect(),
        warnings: Vec::new(),
        timings: Vec::new(),
    }
}

/// Ustawienia bez chłodzenia warstwy i limitu przepływu (prędkości z ustawień), względne E.
fn cfg(set: &[(&str, Value)]) -> ::config::ResolvedConfig {
    let mut all: Vec<(&str, Value)> = vec![
        ("slow_down_layer_time", json!(0)),
        ("filament_max_volumetric_speed", json!(0)),
        ("use_relative_e", json!(true)),
        ("enable_arc_fitting", json!(false)),
        ("wipe", json!(false)),
    ];
    all.extend(set.iter().cloned());
    config(PRINTER, PLA, &all)
}

fn generate(set: &[(&str, Value)], layers: Vec<Vec<ExtrusionPath>>) -> gcode::GcodeOutput {
    gcode::generate(&result(layers), &cfg(set), &gcode::JobInfo::default())
}

fn word(code: &str, c: char) -> Option<f64> {
    code.split_whitespace().skip(1).find(|w| w.starts_with(c)).and_then(|w| w[1..].parse().ok())
}

/// E każdej ścieżki (kolejność ścieżek), z G-code w trybie względnym.
fn path_extrusion(text: &str) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    let mut in_path = false;
    for l in text.lines() {
        let is_ext = l.starts_with("G1 X") && l.contains(" E");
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
fn small_perimeters_slow_short_wall_loops_only() {
    let small = square(Role::OuterWall, 50.0, 50.0, 5.0);
    let big = square(Role::OuterWall, 80.0, 80.0, 30.0);
    let inner = square(Role::InnerWall, 51.0, 51.0, 3.0);
    let mut hanging = square(Role::OuterWall, 60.0, 60.0, 4.0);
    hanging.overhang = 2;
    let set = [
        ("outer_wall_speed", json!(200)),
        ("inner_wall_speed", json!(150)),
        ("small_perimeter_speed", json!(40)),
        ("small_perimeter_threshold", json!(5)),
        ("enable_overhang_speed", json!(true)),
        ("overhang_2_4_speed", json!(30)),
    ];
    let paths = vec![small, big, inner, hanging];
    let out = generate(&set, vec![paths.clone(), paths.clone()]);
    let (speeds, reasons) = (&out.path_speeds[1], &out.path_reasons[1]);
    // 2π · 5 mm = 31,4 mm: kwadrat 5 mm (20 mm) i 3 mm są małe, 30 mm nie.
    assert_eq!(speeds[0], 40.0);
    assert_eq!(reasons[0], SlowReason::SmallPerimeter);
    assert_eq!(speeds[1], 200.0);
    assert_eq!(reasons[1], SlowReason::None);
    assert_eq!(speeds[2], 40.0);
    assert_eq!(reasons[2], SlowReason::SmallPerimeter);
    // Odcinek nawisu ma własną prędkość.
    assert_eq!(speeds[3], 30.0);
    assert_eq!(reasons[3], SlowReason::Overhang);
    assert_eq!(out.path_nominal[1][0], 200.0);
    // Próg 0 – wyłączone.
    let off = generate(
        &[("outer_wall_speed", json!(200)), ("small_perimeter_threshold", json!(0))],
        vec![paths.clone(), paths],
    );
    assert_eq!(off.path_speeds[1][0], 200.0);
}

#[test]
fn first_layer_infill_speed_and_skirt_speed() {
    let layer = || {
        vec![
            path(Role::Skirt, &[(10.0, 10.0), (60.0, 10.0)], false),
            square(Role::OuterWall, 50.0, 50.0, 30.0),
            path(Role::SparseInfill, &[(55.0, 55.0), (75.0, 55.0)], false),
            path(Role::SolidInfill, &[(55.0, 60.0), (75.0, 60.0)], false),
        ]
    };
    let set = [
        ("initial_layer_speed", json!(20)),
        ("initial_layer_infill_speed", json!(50)),
        ("skirt_speed", json!(15)),
        ("outer_wall_speed", json!(200)),
        ("sparse_infill_speed", json!(250)),
        ("solid_infill_speed", json!(150)),
    ];
    let out = generate(&set, vec![layer(), layer()]);
    let (s0, r0) = (&out.path_speeds[0], &out.path_reasons[0]);
    assert_eq!(s0, &vec![15.0, 20.0, 50.0, 50.0]);
    assert_eq!(r0[0], SlowReason::None);
    assert_eq!(r0[1], SlowReason::FirstLayer);
    assert_eq!(r0[2], SlowReason::FirstLayer);
    // Skirt z własną prędkością także wyżej.
    assert_eq!(out.path_speeds[1][0], 15.0);
    assert_eq!(out.path_speeds[1][2], 250.0);
    // Domyślnie wypełnienie pierwszej warstwy jak `initial_layer_speed`, skirt też.
    let def = generate(&[("initial_layer_speed", json!(20))], vec![layer(), layer()]);
    assert_eq!(def.path_speeds[0], vec![20.0, 20.0, 20.0, 20.0]);
}

#[test]
fn resonance_avoidance_clamps_or_boosts_outer_walls() {
    let paths = || vec![square(Role::OuterWall, 50.0, 50.0, 30.0), square(Role::InnerWall, 52.0, 52.0, 26.0)];
    let speed_at = |outer: f64| {
        let set = [
            ("resonance_avoidance", json!(true)),
            ("min_resonance_avoidance_speed", json!(70)),
            ("max_resonance_avoidance_speed", json!(120)),
            ("outer_wall_speed", json!(outer)),
            ("inner_wall_speed", json!(80)),
        ];
        let out = generate(&set, vec![paths(), paths()]);
        (out.path_speeds[1][0], out.path_reasons[1][0], out.path_speeds[1][1])
    };
    // Dolna połowa pasma (70…95) – do 70; górna – do 120; powyżej pasma – bez zmian.
    assert_eq!(speed_at(80.0), (70.0, SlowReason::Resonance, 80.0));
    assert_eq!(speed_at(100.0), (120.0, SlowReason::None, 80.0));
    assert_eq!(speed_at(150.0), (150.0, SlowReason::None, 80.0));
    // Poniżej pasma – bez zmian (już wolniej niż dolna granica).
    assert_eq!(speed_at(50.0), (50.0, SlowReason::None, 80.0));
    // Pierwsza warstwa bez zmian (nie przyspiesza ponad prędkość pierwszej warstwy).
    let set =
        [("resonance_avoidance", json!(true)), ("outer_wall_speed", json!(100)), ("initial_layer_speed", json!(100))];
    assert_eq!(generate(&set, vec![paths()]).path_speeds[0][0], 100.0);
}

#[test]
fn flow_ratios_scale_extrusion_per_feature() {
    let paths = || {
        vec![
            path(Role::OuterWall, &[(50.0, 50.0), (70.0, 50.0)], false),
            path(Role::InnerWall, &[(50.0, 52.0), (70.0, 52.0)], false),
            path(Role::TopSolidInfill, &[(50.0, 54.0), (70.0, 54.0)], false),
            path(Role::SparseInfill, &[(50.0, 56.0), (70.0, 56.0)], false),
            path(Role::WipeTower, &[(10.0, 10.0), (30.0, 10.0)], false),
        ]
    };
    let e = |set: &[(&str, Value)]| {
        let out = generate(set, vec![paths(), paths()]);
        let all = path_extrusion(&out.text);
        all[all.len() - 5..].to_vec()
    };
    let base = e(&[]);
    let check = |got: Vec<f64>, k: [f64; 5]| {
        for i in 0..5 {
            assert!((got[i] - base[i] * k[i]).abs() < 2e-4, "path {i}: {} vs {}", got[i], base[i] * k[i]);
        }
    };
    check(e(&[("print_flow_ratio", json!(0.9))]), [0.9, 0.9, 0.9, 0.9, 1.0]);
    check(e(&[("top_solid_infill_flow_ratio", json!(0.8))]), [1.0, 1.0, 0.8, 1.0, 1.0]);
    // Inne mnożniki tylko z `set_other_flow_ratios`.
    let other = [("outer_wall_flow_ratio", json!(0.95)), ("sparse_infill_flow_ratio", json!(1.1))];
    check(e(&other), [1.0; 5]);
    let mut on = other.to_vec();
    on.push(("set_other_flow_ratios", json!(true)));
    check(e(&on), [0.95, 1.0, 1.0, 1.1, 1.0]);
}

#[test]
fn first_layer_and_bottom_flow_ratios() {
    let layer = || {
        vec![
            path(Role::Skirt, &[(10.0, 10.0), (60.0, 10.0)], false),
            path(Role::SolidInfill, &[(50.0, 54.0), (70.0, 54.0)], false),
            path(Role::OuterWall, &[(50.0, 50.0), (70.0, 50.0)], false),
        ]
    };
    let e = |set: &[(&str, Value)]| path_extrusion(&generate(set, vec![layer()]).text);
    let base = e(&[]);
    let got = e(&[
        ("bottom_solid_infill_flow_ratio", json!(0.9)),
        ("set_other_flow_ratios", json!(true)),
        ("first_layer_flow_ratio", json!(1.2)),
    ]);
    let n = base.len();
    // Skirt bez zmian, dolna powierzchnia 0,9 · 1,2, ściana 1,2.
    for (i, k) in [1.0, 0.9 * 1.2, 1.2].into_iter().enumerate() {
        let (b, g) = (base[n - 3 + i], got[n - 3 + i]);
        assert!((g - b * k).abs() < 2e-4, "path {i}: {g} vs {}", b * k);
    }
}

#[test]
fn jerk_per_feature_klipper_and_marlin() {
    let layer = || {
        vec![
            square(Role::OuterWall, 50.0, 50.0, 30.0),
            square(Role::InnerWall, 52.0, 52.0, 26.0),
            path(Role::SparseInfill, &[(55.0, 55.0), (75.0, 55.0)], false),
        ]
    };
    let set = |flavor: &str| {
        vec![
            ("gcode_flavor", json!(flavor)),
            ("default_acceleration", json!(5000)),
            ("default_jerk", json!(8)),
            ("outer_wall_jerk", json!(5)),
            ("inner_wall_jerk", json!(6)),
            ("infill_jerk", json!(10)),
            ("travel_jerk", json!(12)),
            ("initial_layer_jerk", json!(4)),
            ("emit_machine_limits_to_gcode", json!(false)),
        ]
    };
    let k = generate(&set("klipper"), vec![layer(), layer()]).text;
    let body = &k[k.find(";LAYER_CHANGE").unwrap()..];
    for scv in ["4", "5", "6", "10", "12"] {
        assert!(body.contains(&format!("SQUARE_CORNER_VELOCITY={scv}")), "scv {scv}");
    }
    // Przyspieszenie i jerk razem, jak `set_accel_and_jerk` w Orca.
    assert!(body.lines().any(|l| l.starts_with("SET_VELOCITY_LIMIT ACCEL=") && l.contains("SQUARE_CORNER_VELOCITY=")));
    assert!(!body.contains("M205"));
    let m = generate(&set("marlin2"), vec![layer(), layer()]).text;
    let body = &m[m.find(";LAYER_CHANGE").unwrap()..];
    for j in ["4", "5", "6", "10", "12"] {
        assert!(body.contains(&format!("M205 X{j} Y{j}")), "M205 {j}");
    }
    assert!(!body.contains("SQUARE_CORNER_VELOCITY"));
    // Jerk ograniczony limitami maszyny (gdy zapisywane do G-code).
    let mut capped = set("marlin2");
    capped.extend([
        ("emit_machine_limits_to_gcode", json!(true)),
        ("machine_max_jerk_x", json!(7)),
        ("machine_max_jerk_y", json!(8)),
    ]);
    let c = generate(&capped, vec![layer(), layer()]).text;
    assert!(
        c.contains("M205 X5 Y5") && c.contains("M205 X7 Y8\n"),
        "{}",
        c.lines().filter(|l| l.starts_with("M205")).collect::<Vec<_>>().join("\n")
    );
    // Bez `default_jerk` – żadnego jerku.
    let mut off = set("klipper");
    off.push(("default_jerk", json!(0)));
    let o = generate(&off, vec![layer(), layer()]).text;
    assert!(!o[o.find(";LAYER_CHANGE").unwrap()..].contains("SQUARE_CORNER_VELOCITY"));
}

#[test]
fn klipper_accel_to_decel_and_estimate() {
    let layer = || vec![square(Role::OuterWall, 50.0, 50.0, 30.0)];
    let set = [
        ("default_acceleration", json!(4000)),
        ("outer_wall_acceleration", json!(4000)),
        ("accel_to_decel_enable", json!(true)),
        ("accel_to_decel_factor", json!(50)),
    ];
    let out = generate(&set, vec![layer(), layer()]);
    assert!(out.text.contains("SET_VELOCITY_LIMIT ACCEL=4000 ACCEL_TO_DECEL=2000 MINIMUM_CRUISE_RATIO=0.5"));
    let plain = generate(&set[..2], vec![layer(), layer()]);
    assert!(plain.text.contains("SET_VELOCITY_LIMIT ACCEL=4000\n"));
}

#[test]
fn marlin_machine_limits_and_junction_deviation() {
    let layer = || vec![square(Role::OuterWall, 50.0, 50.0, 30.0)];
    let set = [
        ("gcode_flavor", json!("marlin2")),
        ("emit_machine_limits_to_gcode", json!(true)),
        ("machine_max_acceleration_extruding", json!(3000)),
        ("machine_max_acceleration_retracting", json!(1200)),
        ("machine_max_acceleration_travel", json!(4000)),
        ("machine_max_junction_deviation", json!(0.05)),
        ("machine_min_extruding_rate", json!(2)),
        ("default_junction_deviation", json!(0.08)),
    ];
    let t = generate(&set, vec![layer(), layer()]).text;
    assert!(t.contains("M204 P3000 R1200 T4000"));
    assert!(t.contains("M205 J0.05 ; junction deviation"));
    assert!(t.contains("M205 S2 T0"));
    // Pierwsza warstwa: odchylenie złącza nie większe niż limit maszyny.
    let body = &t[t.find(";LAYER_CHANGE").unwrap()..];
    assert_eq!(body.matches("M205 J0.05\n").count(), 1);
    // Przyspieszenie 0 pominięte (w Marlinie znaczyłoby zero).
    let mut zero = set.to_vec();
    zero.push(("machine_max_acceleration_retracting", json!(0)));
    assert!(generate(&zero, vec![layer()]).text.contains("M204 P3000 T4000 "));
    // Domyślnie bez `M205 J` i `M205 S T`.
    let d = generate(&set[..5], vec![layer(), layer()]).text;
    assert!(!d.contains("M205 J") && !d.contains("M205 S"));
}

#[test]
fn travel_speeds_z_and_first_layer() {
    let layer = || {
        vec![
            path(Role::OuterWall, &[(50.0, 50.0), (70.0, 50.0)], false),
            path(Role::OuterWall, &[(90.0, 90.0), (110.0, 90.0)], false),
        ]
    };
    let set = [
        ("travel_speed", json!(300)),
        ("initial_layer_travel_speed", json!(100)),
        ("travel_speed_z", json!(8)),
        ("z_hop", json!(0)),
    ];
    let t = generate(&set, vec![layer(), layer()]).text;
    let layers: Vec<&str> = t.split(";LAYER_CHANGE").skip(1).collect();
    let feeds = |s: &str| s.lines().filter(|l| l.starts_with("G0 ")).filter_map(|l| word(l, 'F')).collect::<Vec<_>>();
    assert!(feeds(layers[0]).iter().all(|&f| f == 6000.0), "{:?}", feeds(layers[0]));
    assert!(feeds(layers[1]).iter().all(|&f| f == 18000.0), "{:?}", feeds(layers[1]));
    assert!(t.lines().filter(|l| l.starts_with("G1 Z")).all(|l| word(l, 'F') == Some(480.0)));
}

#[test]
fn role_based_wipe_uses_last_line_speed() {
    let layer = || {
        vec![
            path(Role::OuterWall, &[(50.0, 50.0), (70.0, 50.0)], false),
            path(Role::OuterWall, &[(90.0, 90.0), (110.0, 90.0)], false),
        ]
    };
    let set = |role: bool| {
        vec![
            ("wipe", json!(true)),
            ("wipe_distance", json!(2)),
            ("retraction_speed", json!(200)),
            ("outer_wall_speed", json!(40)),
            ("travel_speed", json!(300)),
            ("wipe_speed", json!(80)),
            ("role_based_wipe_speed", json!(role)),
        ]
    };
    let wipe_f = |t: &str| {
        let i = t.rfind(";WIPE_START").unwrap();
        t[i..].lines().nth(1).and_then(|l| word(l, 'F')).unwrap()
    };
    assert_eq!(wipe_f(&generate(&set(true), vec![layer(), layer()]).text), 40.0 * 60.0);
    assert_eq!(wipe_f(&generate(&set(false), vec![layer(), layer()]).text), 300.0 * 0.8 * 60.0);
}

/// Wartości PA z G-code Klippera w kolejności.
fn pa_values(text: &str) -> Vec<f64> {
    text.lines()
        .filter_map(|l| l.strip_prefix("SET_PRESSURE_ADVANCE ADVANCE="))
        .map(|v| v.split_whitespace().next().unwrap().parse().unwrap())
        .collect()
}

#[test]
fn adaptive_pressure_advance_follows_flow_and_bridges() {
    let model = "0.04,3.96,3000; 0.033,3.96,10000; 0.029,7.91,3000; 0.026,7.91,10000";
    let layer = || {
        let mut bridge = path(Role::BridgeInfill, &[(55.0, 70.0), (75.0, 70.0)], false);
        bridge.width = 0.45;
        vec![
            square(Role::OuterWall, 50.0, 50.0, 30.0),
            path(Role::SparseInfill, &[(55.0, 55.0), (75.0, 55.0)], false),
            bridge,
            path(Role::SparseInfill, &[(55.0, 57.0), (75.0, 57.0)], false),
        ]
    };
    let set = |extra: &[(&'static str, Value)]| {
        let mut v = vec![
            ("pressure_advance", json!(0.05)),
            ("adaptive_pressure_advance", json!(true)),
            ("adaptive_pressure_advance_model", json!(model)),
            ("default_acceleration", json!(3000)),
            ("outer_wall_acceleration", json!(3000)),
            ("sparse_infill_acceleration", json!(3000)),
            ("bridge_acceleration", json!(3000)),
            ("outer_wall_speed", json!(40)),
            ("sparse_infill_speed", json!(80)),
            ("bridge_speed", json!(30)),
            ("initial_layer_speed", json!(40)),
            ("initial_layer_infill_speed", json!(80)),
        ];
        v.extend(extra.iter().cloned());
        v
    };
    let out = generate(&set(&[]), vec![layer(), layer()]);
    let m = gcode::adaptive_pa::Model::parse(model);
    let area = (0.45 - 0.2) * 0.2 + std::f64::consts::PI * 0.04 / 4.0;
    let expect = |speed: f64| m.eval(area * speed, 3000.0).unwrap();
    let pas = pa_values(&out.text);
    // Ściana, wypełnienie, most (z modelu), wypełnienie – na każdej warstwie, bez stałej wartości 0,05.
    let (wall, infill, bridge) = (expect(40.0), expect(80.0), expect(30.0));
    assert!(wall > infill, "{wall} {infill}");
    assert_eq!(pas, vec![wall, infill, bridge, infill, wall, infill, bridge, infill]);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    // Stały PA mostów.
    let b = pa_values(&generate(&set(&[("adaptive_pressure_advance_bridges", json!(0.01))]), vec![layer()]).text);
    assert_eq!(b, vec![wall, infill, 0.01, infill]);
    // Model bez krzywej – stała wartość filamentu i ostrzeżenie.
    let bad = generate(&set(&[("adaptive_pressure_advance_model", json!("0.04,3.96,3000; x"))]), vec![layer()]);
    assert_eq!(pa_values(&bad.text), vec![0.05]);
    assert_eq!(bad.warnings.len(), 2, "{:?}", bad.warnings);
}

#[test]
fn adaptive_pressure_advance_on_overhangs_recalculates_within_a_role() {
    let model = "0.04,1,3000; 0.02,10,3000";
    let layer = || {
        let mut slow = path(Role::OuterWall, &[(70.0, 50.0), (80.0, 50.0)], false);
        slow.overhang = 2;
        vec![path(Role::OuterWall, &[(50.0, 50.0), (70.0, 50.0)], false), slow]
    };
    let set = |ov: bool| {
        vec![
            ("pressure_advance", json!(0.05)),
            ("adaptive_pressure_advance", json!(true)),
            ("adaptive_pressure_advance_model", json!(model)),
            ("adaptive_pressure_advance_overhangs", json!(ov)),
            ("outer_wall_speed", json!(100)),
            ("initial_layer_speed", json!(100)),
            ("enable_overhang_speed", json!(true)),
            ("overhang_2_4_speed", json!(20)),
        ]
    };
    assert_eq!(pa_values(&generate(&set(false), vec![layer()]).text).len(), 1);
    let both = pa_values(&generate(&set(true), vec![layer()]).text);
    assert_eq!(both.len(), 2);
    // Wolniejszy nawis – mniejszy przepływ – większy PA.
    assert!(both[1] > both[0], "{both:?}");
}

#[test]
fn internal_solid_infill_has_its_own_line_width() {
    let mesh = cuboid(Vec3::new(90.0, 90.0, 0.0), Vec3::new(20.0, 20.0, 4.0));
    let widths = |set: &[(&str, Value)]| {
        let cfg = cfg(set);
        let r = slicer::slice(&mesh, &cfg).unwrap();
        let mut w: Vec<f64> = r.layers[1..]
            .iter()
            .flat_map(|l| &l.paths)
            .filter(|p| p.role == Role::SolidInfill)
            .map(|p| (p.width * 1000.0).round() / 1000.0)
            .collect();
        w.sort_by(f64::total_cmp);
        w.dedup();
        w
    };
    let set = [
        ("line_width", json!(0.45)),
        ("infill_line_width", json!(0.45)),
        ("internal_solid_infill_line_width", json!(0.6)),
        ("sparse_infill_density", json!(15)),
    ];
    assert_eq!(widths(&set), vec![0.6]);
    assert_eq!(widths(&set[..2]), vec![0.45]);
}

#[test]
fn adaptive_pressure_advance_uses_each_flavors_command() {
    let layer = || {
        vec![square(Role::OuterWall, 50.0, 50.0, 30.0), path(Role::SparseInfill, &[(55.0, 55.0), (75.0, 55.0)], false)]
    };
    for (flavor, cmd) in
        [("marlin2", "M900 K"), ("reprapfirmware", "M572 D0 S"), ("prusa", "M572 S"), ("bambu", "M900 K")]
    {
        let set = [
            ("gcode_flavor", json!(flavor)),
            ("pressure_advance", json!(0.05)),
            ("adaptive_pressure_advance", json!(true)),
            ("adaptive_pressure_advance_model", json!("0.04,1,1000; 0.02,10,1000")),
            ("outer_wall_speed", json!(40)),
            ("sparse_infill_speed", json!(120)),
            ("initial_layer_speed", json!(40)),
            ("initial_layer_infill_speed", json!(120)),
        ];
        let t = generate(&set, vec![layer(), layer()]).text;
        let body = &t[t.find(";LAYER_CHANGE").unwrap()..];
        let n = body.lines().filter(|l| l.starts_with(cmd)).count();
        assert_eq!(n, 4, "{flavor}: {n}");
        assert!(!body.contains(&format!("{cmd}0.05")), "{flavor}");
    }
}
