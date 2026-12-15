// SPDX-License-Identifier: AGPL-3.0-or-later
//! Malowanie kolorów (segmentacja wielomateriałowa) i ramming przed zmianą filamentu.

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::{Vec3, unscaled};
use mesh::TriangleMesh;
use mesh::paint::FacetPaint;
use slicer::{Role, SliceObject, SliceResult};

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

fn config(set: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
    assert!(lib.load_dir(&dir, Origin::System).is_empty());
    let mut sel = Selection::new(
        "creality.k1.0.4",
        &["generic.filament.pla", "generic.filament.pla"],
        Some("generic.process.0.20.0.4"),
    );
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

/// Kostka 20 mm w (100, 100) z ścianą x = 120 pomalowaną filamentem 2.
fn painted_cube() -> (TriangleMesh, FacetPaint) {
    let m = cube(20.0, (100.0, 100.0));
    let mut paint = FacetPaint::default();
    for i in 0..m.triangles.len() {
        if m.triangle(i).iter().all(|v| (v.x - 120.0).abs() < 1e-9) {
            FacetPaint::set(&mut paint.color, i, 2);
        }
    }
    (m, paint)
}

fn slice(m: &TriangleMesh, paint: &FacetPaint, cfg: &ResolvedConfig) -> SliceResult {
    slicer::slice_objects(
        &[SliceObject { mesh: m, config: None, ranges: vec![], paint: Some(paint), layer_profile: None }],
        cfg,
    )
    .unwrap()
}

#[test]
fn painted_face_is_printed_with_painted_filament() {
    let cfg = config(&[]);
    let (m, paint) = painted_cube();
    let r = slice(&m, &paint, &cfg);
    assert_eq!(r.used_extruders(), vec![0, 1]);
    let li = r.layers.len() / 2;
    let layer = &r.layers[li];
    let pts = |tool: usize, role: Role| -> Vec<(f64, f64)> {
        layer
            .paths
            .iter()
            .filter(|p| p.extruder == tool && p.role == role)
            .flat_map(|p| &p.points)
            .map(|p| (unscaled(p.x), unscaled(p.y)))
            .collect()
    };
    // Ściana zewnętrzna filamentu 2 leży przy pomalowanej ścianie, w pasie 3 mm.
    let painted_walls = pts(1, Role::OuterWall);
    assert!(!painted_walls.is_empty());
    assert!(painted_walls.iter().all(|&(x, _)| x > 116.9), "{painted_walls:?}");
    assert!(painted_walls.iter().any(|&(x, _)| x > 119.7));
    // Filament 1: reszta kostki, w tym przeciwległa ściana x = 100.
    let plain_walls = pts(0, Role::OuterWall);
    assert!(plain_walls.iter().any(|&(x, _)| x < 100.3));
    // …a przy pomalowanej ścianie tylko w narożnikach (sąsiednie ściany są niepomalowane,
    // granica biegnie po przekątnej narożnika).
    assert!(plain_walls.iter().all(|&(x, y)| x < 117.3 || !(103.3..116.7).contains(&y)), "{plain_walls:?}");
    // Wypełnienie pomalowanego regionu też filamentem 2.
    assert!(layer.paths.iter().any(|p| p.extruder == 1 && matches!(p.role, Role::SparseInfill | Role::SolidInfill)));
    // Jedna zmiana na warstwę (warstwa zaczyna się bieżącym filamentem) i wieża czyszcząca.
    for l in &r.layers {
        let tools: Vec<usize> = l.paths.iter().filter(|p| p.role != Role::WipeTower).map(|p| p.extruder).collect();
        let switches = tools.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(switches <= 1, "warstwa {}: {tools:?}", l.index);
        assert!(l.paths.iter().any(|p| p.role == Role::WipeTower));
    }
    // Wnętrze bez sztucznych powierzchni górnych na granicy kolorów: pełne wypełnienie tylko
    // w powłokach (dół i góra kostki).
    let solid_mid = r.layers[li].paths.iter().filter(|p| p.role == Role::TopSolidInfill).count();
    assert_eq!(solid_mid, 0);
    let out = gcode::generate(&r, &cfg, &job());
    assert_eq!(out.stats.tool_changes, r.layers.len());
    // Bez rammingu (domyślnie wyłączony).
    assert!(!out.text.contains("CP TOOLCHANGE UNLOAD"));
}

#[test]
fn colour_of_object_filament_adds_no_changes() {
    // Ściana pomalowana filamentem obiektu (1) – nic do podziału.
    let cfg = config(&[]);
    let m = cube(20.0, (100.0, 100.0));
    let mut paint = FacetPaint::default();
    FacetPaint::set(&mut paint.color, 0, 1);
    let r = slice(&m, &paint, &cfg);
    assert_eq!(r.used_extruders(), vec![0]);
}

#[test]
fn ramming_before_change_on_single_nozzle_printer() {
    let cfg = config(&[
        ("single_extruder_multi_material", serde_json::json!(true)),
        ("enable_filament_ramming", serde_json::json!(true)),
    ]);
    let (m, paint) = painted_cube();
    let r = slice(&m, &paint, &cfg);
    let lanes: Vec<_> = r.layers.iter().flat_map(|l| &l.paths).filter(|p| p.ramming).collect();
    // Pas rammingu przed każdą zmianą, drukowany starym filamentem.
    for l in &r.layers {
        for w in l.paths.windows(2) {
            if w[0].extruder != w[1].extruder {
                assert!(w[0].ramming, "warstwa {}: zmiana bez rammingu", l.index);
            }
        }
    }
    let out = gcode::generate(&r, &cfg, &job());
    let t = &out.text;
    assert_eq!(lanes.len(), out.stats.tool_changes);
    assert_eq!(t.matches("; CP TOOLCHANGE UNLOAD").count(), out.stats.tool_changes);
    assert_eq!(t.matches("; CP TOOLCHANGE LOAD").count(), out.stats.tool_changes);
    // Objętość rammingu = suma prędkości profilu × 0,25 s (domyślny profil PrusaSlicera ≈ 20,6 mm³).
    let profile = slicer::params::ramming_profile(&cfg, 0).unwrap();
    let vol = profile.volume();
    assert!((vol - 20.575).abs() < 0.01, "{vol}");
    let fil_area = std::f64::consts::PI * 1.75f64.powi(2) / 4.0;
    let block = t.split("; CP TOOLCHANGE UNLOAD").nth(1).unwrap();
    let ram_e: f64 = block
        .lines()
        .skip(1)
        .take_while(|l| l.starts_with("G1 X"))
        .filter_map(|l| l.split_whitespace().find(|w| w.starts_with('E')).and_then(|w| w[1..].parse::<f64>().ok()))
        .sum();
    assert!((ram_e * fil_area - vol).abs() < 0.05 * vol, "E {ram_e} → {} mm³", ram_e * fil_area);
    // Wyciągnięcie: 15 mm, potem 70/20/10% reszty do rurki chłodzącej (91,5 + 5/2 − 15 = 79 mm),
    // 4 ruchy chłodzące ±5 mm i odstawienie do pozycji parkowania.
    let after = &block[..block.find("T1").or(block.find("T0")).unwrap()];
    assert!(after.contains("G1 E-15 F6000"), "{after}");
    assert!(after.contains("G1 E-55.3 F5400"), "{after}");
    let cooling = after.lines().filter(|l| l.starts_with("G1 X") && l.contains(" E5 ")).count();
    assert_eq!(cooling, 4, "{after}");
    // Ładowanie po zmianie: 0,2 + 0,7 + 0,1 × (92 − 2) mm.
    let load = t.split("; CP TOOLCHANGE LOAD").nth(1).unwrap();
    assert!(load.lines().nth(1).unwrap().starts_with("G1 E18 "), "{load}");
    // Wieża nadal ma czyszczenie nowym filamentem po każdej zmianie.
    assert!(r.layers.iter().all(|l| l.paths.iter().any(|p| p.role == Role::WipeTower && !p.ramming)));
    // Bambu: AMS tnie filament sam – bez rammingu.
    let bambu = config(&[
        ("single_extruder_multi_material", serde_json::json!(true)),
        ("enable_filament_ramming", serde_json::json!(true)),
        ("gcode_flavor", serde_json::json!("bambu")),
    ]);
    let r = slice(&m, &paint, &bambu);
    assert!(r.layers.iter().flat_map(|l| &l.paths).all(|p| !p.ramming));
}
