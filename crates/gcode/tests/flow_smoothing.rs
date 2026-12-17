// SPDX-License-Identifier: AGPL-3.0-or-later
//! Ustawienia OrcaSlicera z grupy przepływu: wygładzanie przepływu (`PressureEqualizer`),
//! adaptacyjna prędkość objętościowa, nadpisania prasowania w filamencie i wygładzanie spirali
//! wazy – od ścieżek (albo cięcia) do tekstu G-code, czasu i prędkości odcinków podglądu.

mod support;

use core_geom::{Point, Vec3, scaled};
use mesh::TriangleMesh;
use serde_json::{Value, json};
use slicer::{ExtrusionPath, LayerToolpaths, Role, SliceResult};
use support::config;

const PRINTER: &str = "creality.k1.0.4";
const PLA: &[&str] = &["generic.filament.pla"];

fn path(role: Role, pts: &[(f64, f64)], closed: bool) -> ExtrusionPath {
    let pts = pts.iter().map(|&(x, y)| Point::new(scaled(x), scaled(y))).collect();
    ExtrusionPath::new(role, pts, closed, 0.45, 0.2)
}

/// Warstwy testu nad pierwszą (pierwsza ma własne prędkości): pierwsza – krótka linia.
fn result(layers: Vec<Vec<ExtrusionPath>>) -> SliceResult {
    let first = vec![path(Role::SolidInfill, &[(40.0, 40.0), (45.0, 40.0)], false)];
    SliceResult {
        layers: std::iter::once(first)
            .chain(layers)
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

/// Bez chłodzenia warstwy i limitu przepływu (prędkości z ustawień), względne E.
fn cfg(set: &[(&str, Value)]) -> ::config::ResolvedConfig {
    let mut all: Vec<(&str, Value)> = vec![
        ("slow_down_layer_time", json!(0)),
        ("filament_max_volumetric_speed", json!(0)),
        ("use_relative_e", json!(true)),
        ("enable_arc_fitting", json!(false)),
        ("wipe", json!(false)),
        ("outer_wall_speed", json!(30)),
        ("sparse_infill_speed", json!(250)),
        ("ironing_speed", json!(20)),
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

/// Ruchy z ekstruzją nad pierwszą warstwą: (F aktywne w chwili ruchu, E).
fn extrusions(text: &str) -> Vec<(f64, f64)> {
    let mut f = 0.0;
    let mut out = Vec::new();
    let body = &text[text
        .find(";LAYER_CHANGE")
        .map(|i| i + 1)
        .and_then(|i| text[i..].find(";LAYER_CHANGE").map(|j| i + j))
        .unwrap_or(0)..];
    for l in body.lines() {
        let code = l.split(';').next().unwrap_or("");
        if !code.starts_with("G1") {
            continue;
        }
        if let Some(v) = word(code, 'F') {
            f = v;
        }
        if code.contains(" X") || code.contains(" Y") {
            if let Some(e) = word(code, 'E').filter(|e| *e > 0.0) {
                out.push((f, e));
            }
        }
    }
    out
}

/// Linia z punktami co 5 mm (jak zwykłe ścieżki z wieloma ruchami).
fn dense(role: Role, y: f64, rev: bool) -> ExtrusionPath {
    let mut pts: Vec<(f64, f64)> = (0..=12).map(|k| (50.0 + 5.0 * k as f64, y)).collect();
    if rev {
        pts.reverse();
    }
    path(role, &pts, false)
}

/// Wolna ściana zewnętrzna, potem szybkie wypełnienie – skok przepływu.
fn wall_then_infill() -> Vec<Vec<ExtrusionPath>> {
    vec![vec![dense(Role::OuterWall, 50.0, false), dense(Role::SparseInfill, 52.0, true)]]
}

#[test]
fn extrusion_rate_smoothing_ramps_speed_and_keeps_material() {
    let plain = generate(&[], wall_then_infill());
    let smooth = generate(&[("max_volumetric_extrusion_rate_slope", json!(20))], wall_then_infill());
    let (a, b) = (extrusions(&plain.text), extrusions(&smooth.text));
    // Ten sam materiał, ale ruchy podzielone na odcinki o pośrednich prędkościach.
    let (ea, eb): (f64, f64) = (a.iter().map(|x| x.1).sum(), b.iter().map(|x| x.1).sum());
    assert!((ea - eb).abs() < 1e-3, "E {ea} → {eb}");
    assert!(b.len() > a.len() + 5, "{} → {} ruchów", a.len(), b.len());
    let (lo, hi) = (30.0 * 60.0, 250.0 * 60.0);
    let mid = b.iter().filter(|(f, _)| *f > lo + 60.0 && *f < hi - 60.0).count();
    assert!(mid >= 3, "rampa: {b:?}");
    assert!(a.iter().all(|(f, _)| (*f - lo).abs() < 1.0 || (*f - hi).abs() < 1.0));
    // Czas rośnie (wolniejsze rampy), a podgląd dostaje prędkości odcinków ścieżki wypełnienia.
    assert!(smooth.stats.time_s > plain.stats.time_s);
    assert!(plain.path_seg_speeds.iter().all(|l| l.is_empty()));
    let segs = &smooth.path_seg_speeds[1];
    assert!(segs.iter().flatten().any(|v| *v > 31.0 && *v < 249.0), "{segs:?}");
    // Tylko ściany zewnętrzne: wypełnienie nie jest spowalniane, ściana jest.
    let ext = generate(
        &[
            ("max_volumetric_extrusion_rate_slope", json!(20)),
            ("extrusion_rate_smoothing_external_perimeter_only", json!(true)),
        ],
        wall_then_infill(),
    );
    let c = extrusions(&ext.text);
    assert!(c.iter().filter(|(f, _)| *f > lo + 60.0).all(|(f, _)| (*f - hi).abs() < 1.0), "{c:?}");
}

#[test]
fn extrusion_rate_smoothing_leaves_bridges_and_ironing() {
    let layers = || vec![vec![dense(Role::BridgeInfill, 50.0, false), dense(Role::Ironing, 52.0, true)]];
    let a = extrusions(&generate(&[], layers()).text);
    let b = extrusions(&generate(&[("max_volumetric_extrusion_rate_slope", json!(20))], layers()).text);
    assert_eq!(a, b);
}

#[test]
fn adaptive_volumetric_speed_caps_by_fitted_formula() {
    let layers = || vec![vec![path(Role::SparseInfill, &[(50.0, 50.0), (110.0, 50.0)], false)]];
    // Limit = f (stała) = 4 mm³/s: przy przekroju ~0,08 mm² około 50 mm/s.
    let set =
        [("filament_adaptive_volumetric_speed", json!(true)), ("volumetric_speed_coefficients", json!("0 0 0 0 0 4"))];
    let capped = generate(&set, layers());
    let speed = capped.path_speeds[1][0];
    let area = (0.45 - 0.2) * 0.2 + std::f64::consts::PI * 0.04 / 4.0;
    assert!((speed * area - 4.0).abs() < 0.05, "{speed} mm/s");
    // Bez włącznika albo z samymi zerami – bez limitu.
    let off = generate(&[("volumetric_speed_coefficients", json!("0 0 0 0 0 4"))], layers());
    assert!((off.path_speeds[1][0] - 250.0).abs() < 1e-6);
    let zeros = generate(
        &[("filament_adaptive_volumetric_speed", json!(true)), ("volumetric_speed_coefficients", json!("0 0 0 0 0 0"))],
        layers(),
    );
    assert!((zeros.path_speeds[1][0] - 250.0).abs() < 1e-6);
    // Wzór ujemny (poza zakresem dopasowania): zostaje limit filamentu, nie znika.
    let neg = generate(
        &[
            ("filament_adaptive_volumetric_speed", json!(true)),
            ("volumetric_speed_coefficients", json!("0 0 0 0 0 -5")),
            ("filament_max_volumetric_speed", json!(6)),
        ],
        layers(),
    );
    assert!((neg.path_speeds[1][0] * area - 6.0).abs() < 0.05, "{}", neg.path_speeds[1][0]);
}

#[test]
fn filament_ironing_speed_and_flow_override_process() {
    let layers = || vec![vec![path(Role::Ironing, &[(50.0, 50.0), (110.0, 50.0)], false)]];
    let base = generate(&[], layers());
    let own = generate(&[("filament_ironing_speed", json!(7)), ("filament_ironing_flow", json!(20))], layers());
    assert!((base.path_speeds[1][0] - 20.0).abs() < 1e-6);
    assert!((own.path_speeds[1][0] - 7.0).abs() < 1e-6);
    let e = |o: &gcode::GcodeOutput| extrusions(&o.text).iter().map(|x| x.1).sum::<f64>();
    let flow = cfg(&[]).f64("ironing_flow").unwrap();
    assert!((e(&own) / e(&base) - 20.0 / flow).abs() < 0.02, "{} / {}", e(&own), e(&base));
}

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
fn smooth_spiral_shifts_points_within_limit() {
    let mesh = pyramid((100.0, 100.0));
    let run = |smooth: bool| {
        let cfg = config(
            PRINTER,
            PLA,
            &[
                ("spiral_mode", json!(true)),
                ("spiral_mode_smooth", json!(smooth)),
                ("spiral_mode_max_xy_smoothing", json!("200%")),
            ],
        );
        let r = slicer::slice(&mesh, &cfg).unwrap();
        gcode::generate(&r, &cfg, &gcode::JobInfo::default()).text
    };
    let (plain, smooth) = (run(false), run(true));
    assert_ne!(plain, smooth);
    // Punkty spirali (ruchy z Z) – po wygładzeniu blisko ścieżki bez wygładzania (≤ 200% dyszy).
    let pts = |t: &str| -> Vec<(f64, f64)> {
        t.lines()
            .map(|l| l.split(';').next().unwrap_or(""))
            .filter(|c| c.starts_with("G1 ") && c.contains(" Z") && c.contains(" E"))
            .filter_map(|c| Some((word(c, 'X')?, word(c, 'Y')?)))
            .collect()
    };
    let (a, b) = (pts(&plain), pts(&smooth));
    assert!(a.len() > 50 && b.len() > 50);
    let dist = |p: (f64, f64)| {
        a.windows(2)
            .map(|w| {
                let (s, e) = (w[0], w[1]);
                let (dx, dy) = (e.0 - s.0, e.1 - s.1);
                let l2 = dx * dx + dy * dy;
                let t = if l2 > 0.0 { (((p.0 - s.0) * dx + (p.1 - s.1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
                (p.0 - s.0 - t * dx).hypot(p.1 - s.1 - t * dy)
            })
            .fold(f64::INFINITY, f64::min)
    };
    assert!(b.iter().all(|&p| dist(p) < 0.8 + 0.05), "punkt poza zakresem wygładzania");
    // Każda warstwa spirali kończy się na swojej wysokości (ostatni punkt nie jest pomijany).
    let ends = |t: &str| -> Vec<f64> {
        t.split(";LAYER_CHANGE")
            .filter_map(|l| {
                l.lines()
                    .map(|x| x.split(';').next().unwrap_or(""))
                    .filter(|c| c.starts_with("G1 ") && c.contains(" E"))
                    .filter_map(|c| word(c, 'Z'))
                    .next_back()
            })
            .collect()
    };
    assert_eq!(ends(&plain), ends(&smooth));
}

#[test]
fn extrusion_rate_smoothing_on_a_sliced_model_keeps_material() {
    let mesh = pyramid((100.0, 100.0));
    let run_e = |slope: f64, relative: bool| {
        let cfg = config(
            PRINTER,
            PLA,
            &[("max_volumetric_extrusion_rate_slope", json!(slope)), ("use_relative_e", json!(relative))],
        );
        let r = slicer::slice(&mesh, &cfg).unwrap();
        gcode::generate(&r, &cfg, &gcode::JobInfo::default())
    };
    let run = |slope: f64| run_e(slope, true);
    let (plain, smooth) = (run(0.0), run(30.0));
    let e = |t: &str| -> f64 {
        t.lines()
            .map(|l| l.split(';').next().unwrap_or(""))
            .filter(|c| c.starts_with("G1 "))
            .filter_map(|c| word(c, 'E'))
            .sum()
    };
    let (ea, eb) = (e(&plain.text), e(&smooth.text));
    assert!((ea - eb).abs() < 1e-3 * ea, "E {ea} → {eb}");
    assert!(smooth.text.lines().count() > plain.text.lines().count());
    assert!(smooth.stats.time_s >= plain.stats.time_s);
    assert!(!smooth.text.contains(" ;_PE"), "znaczniki wygładzania w wyniku");
    assert_eq!(smooth.path_seg_speeds.len(), plain.path_speeds.len());
    // Bezwzględne E: ta sama największa wartość E.
    let max_e = |t: &str| -> f64 {
        t.lines()
            .map(|l| l.split(';').next().unwrap_or(""))
            .filter(|c| c.starts_with("G1 "))
            .filter_map(|c| word(c, 'E'))
            .fold(0.0, f64::max)
    };
    let (a, b) = (max_e(&run_e(0.0, false).text), max_e(&run_e(30.0, false).text));
    assert!((a - b).abs() < 1e-3 * a, "E {a} → {b}");
}

#[test]
fn segment_speeds_index_the_preview_segments_of_closed_loops() {
    // Zamknięta pętla ściany (punkty co 5 mm) po szybkim wypełnieniu: odcinek k podglądu to ruch
    // z punktu k do k+1, a ostatni – powrót do punktu 0.
    let mut pts: Vec<(f64, f64)> = (0..8).map(|k| (50.0 + 5.0 * k as f64, 54.0)).collect();
    pts.extend((0..8).map(|k| (90.0 - 5.0 * k as f64, 64.0)));
    let wall = path(Role::OuterWall, &pts, true);
    let layers = vec![vec![dense(Role::SparseInfill, 52.0, true), wall]];
    let out = generate(&[("max_volumetric_extrusion_rate_slope", json!(20))], layers);
    let r = result(vec![vec![dense(Role::SparseInfill, 52.0, true), path(Role::OuterWall, &pts, true)]]);
    for (layer, segs) in r.layers.iter().zip(&out.path_seg_speeds) {
        for (p, s) in layer.paths.iter().zip(segs) {
            let n = if p.closed { p.points.len() } else { p.points.len() - 1 };
            assert!(s.len() <= n, "{} odcinków, {} prędkości", n, s.len());
        }
    }
    // Wypełnienie hamuje przed wolną ścianą: wolniejsze są jego ostatnie odcinki (indeksy końca
    // ścieżki – prędkość maleje ku końcowi).
    let infill = &out.path_seg_speeds[1][0];
    assert_eq!(infill.len(), 12, "{infill:?}");
    assert!(infill.windows(2).all(|w| w[1] <= w[0]) && infill[11] < infill[0] - 50.0, "{infill:?}");
}

/// Czas generowania G-code dużego modelu z wygładzaniem i bez (uruchamiane ręcznie:
/// `cargo test --release -p gcode --test flow_smoothing timing -- --ignored --nocapture`).
#[test]
#[ignore]
fn timing_large_model() {
    let mesh = mesh::primitives::uv_sphere(Vec3::new(110.0, 110.0, 40.0), 40.0, 128, 256);
    let base = config(PRINTER, PLA, &[]);
    let r = slicer::slice(&mesh, &base).unwrap();
    for slope in [0.0, 30.0] {
        let cfg = config(PRINTER, PLA, &[("max_volumetric_extrusion_rate_slope", json!(slope))]);
        let t = std::time::Instant::now();
        let out = gcode::generate(&r, &cfg, &gcode::JobInfo::default());
        println!("slope {slope}: {:.2} s, {} lines", t.elapsed().as_secs_f64(), out.text.lines().count());
    }
}
