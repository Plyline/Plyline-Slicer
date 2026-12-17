// SPDX-License-Identifier: AGPL-3.0-or-later
//! Ręczny profil wysokości warstw w cięciu płyty (granice z ustawień obiektu).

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

/// Profil obiektu przycinany granicami z jego własnych ustawień, nie tylko płyty.
#[test]
fn profile_is_clamped_by_the_object_limits() {
    use serde_json::json;
    let a = cube(5.0, (100.0, 100.0));
    let plate = config(&[("min_layer_height", json!(0.1)), ("adaptive_layer_height", json!(false))]);
    let own = config(&[("min_layer_height", json!(0.06)), ("adaptive_layer_height", json!(false))]);
    let profile = [0.0, 0.03, 5.0, 0.03];
    let middle = |config: Option<&ResolvedConfig>| {
        let objs =
            [slicer::SliceObject { mesh: &a, config, ranges: vec![], paint: None, layer_profile: Some(&profile) }];
        let r = slicer::slice_objects(&objs, &plate).unwrap();
        r.layers[r.layers.len() / 2].height
    };
    assert!((middle(None) - 0.1).abs() < 1e-9, "{}", middle(None));
    assert!((middle(Some(&own)) - 0.06).abs() < 1e-9, "{}", middle(Some(&own)));
}
