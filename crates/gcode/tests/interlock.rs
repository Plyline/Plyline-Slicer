// SPDX-License-Identifier: AGPL-3.0-or-later
//! Struktura zazębiająca: dwie stykające się kostki z różnymi filamentami.

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::unscaled;
use serde_json::json;

fn config(set: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    // Presety generyczne i stałe presety testowe drukarek (`tests/fixtures/legacy-profiles`:
    // dawne ręcznie pisane Bambu A1, Prusa MK4S, Creality K1/K1 Max) – testy nie zależą od
    // generowanej biblioteki producentów.
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    let fils = ["generic.filament.pla", "generic.filament.petg"];
    let mut sel = Selection::new("creality.k1.0.4", &fils, Some("generic.process.0.20.0.4"));
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: set.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        extruder: None,
    });
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

/// Ścieżki filamentu `tool` w warstwie `li` po stronie x > `x` (środek linii).
fn extrusion_beyond(r: &slicer::SliceResult, li: usize, tool: usize, x: f64, right: bool) -> usize {
    r.layers[li]
        .paths
        .iter()
        .filter(|p| p.extruder == tool && p.role != slicer::Role::WipeTower && p.role != slicer::Role::Skirt)
        .flat_map(|p| p.points.iter())
        .filter(|pt| if right { unscaled(pt.x) > x } else { unscaled(pt.x) < x })
        .count()
}

#[test]
fn adjacent_boxes_interlock_only_when_enabled() {
    // Kostki 20 mm stykają się w x = 120.
    let a = mesh::primitives::cuboid(core_geom::Vec3::new(100.0, 100.0, 0.0), core_geom::Vec3::new(20.0, 20.0, 10.0));
    let b = mesh::primitives::cuboid(core_geom::Vec3::new(120.0, 100.0, 0.0), core_geom::Vec3::new(20.0, 20.0, 10.0));
    let run = |on: bool, second_tool: i64| {
        let base = config(&[("interlocking_beam", json!(on)), ("enable_prime_tower", json!(false))]);
        let second = config(&[
            ("interlocking_beam", json!(on)),
            ("enable_prime_tower", json!(false)),
            ("extruder", json!(second_tool)),
        ]);
        let objs = [
            slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
            slicer::SliceObject { mesh: &b, config: Some(&second), ranges: vec![], paint: None, layer_profile: None },
        ];
        slicer::slice_objects(&objs, &base).unwrap()
    };
    let off = run(false, 2);
    let on = run(true, 2);
    let mid = on.layers.len() / 2;
    // Bez zazębienia każdy filament zostaje po swojej stronie granicy.
    assert_eq!(extrusion_beyond(&off, mid, 0, 120.3, true), 0);
    assert_eq!(extrusion_beyond(&off, mid, 1, 119.7, false), 0);
    // Z zazębieniem oba materiały wchodzą na drugą stronę.
    assert!(extrusion_beyond(&on, mid, 0, 120.3, true) > 0);
    assert!(extrusion_beyond(&on, mid, 1, 119.7, false) > 0);
    // Pierwsza warstwa (odstęp od powierzchni) bez zmian.
    assert_eq!(extrusion_beyond(&on, 0, 0, 120.3, true), 0);
    // Jeden filament: włączona opcja nic nie zmienia.
    let same_off = run(false, 1);
    let same_on = run(true, 1);
    for (x, y) in same_off.layers.iter().zip(&same_on.layers) {
        assert_eq!(x.paths, y.paths);
    }
}
