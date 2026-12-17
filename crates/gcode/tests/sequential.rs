// SPDX-License-Identifier: AGPL-3.0-or-later
//! Druk po obiekcie (`print_sequence = by_object`): kolejność warstw, przejazdy między obiektami,
//! pierwsza warstwa każdego obiektu, skirt, kolizje.

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::{Vec3, unscaled};
use mesh::TriangleMesh;
use serde_json::json;
use slicer::{Role, SliceError, SliceObject};

fn cube(size: f64, height: f64, at: (f64, f64)) -> TriangleMesh {
    mesh::primitives::cuboid(Vec3::new(at.0, at.1, 0.0), Vec3::new(size, size, height))
}

fn config(set: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    config_with(&["generic.filament.pla"], set)
}

fn config_with(filaments: &[&str], set: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    let mut sel = Selection::new("prusa.mk4s.0.4", filaments, Some("generic.process.0.20.0.4"));
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: set.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        extruder: None,
    });
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

fn by_object(extra: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    let mut set = vec![
        ("print_sequence", json!("by_object")),
        ("nozzle_temperature_initial_layer", json!(220)),
        ("nozzle_temperature", json!(210)),
        ("skirt_loops", json!(1)),
    ];
    set.extend(extra.iter().cloned());
    config(&set)
}

fn objects<'a>(meshes: &'a [TriangleMesh]) -> Vec<SliceObject<'a>> {
    meshes
        .iter()
        .map(|m| SliceObject { mesh: m, config: None, ranges: vec![], paint: None, layer_profile: None })
        .collect()
}

fn slice(meshes: &[TriangleMesh], names: &[&str], cfg: &ResolvedConfig) -> Result<slicer::SliceResult, SliceError> {
    slicer::slice_named_with_progress(&objects(meshes), names, cfg, &|_, _| {})
}

fn job(meshes: &[TriangleMesh], names: &[&str]) -> gcode::JobInfo {
    gcode::JobInfo {
        objects: meshes.iter().zip(names).map(|(m, n)| gcode::objects::ObjectInfo::from_mesh(n, m)).collect(),
        ..Default::default()
    }
}

/// Z kolejnych ruchów G-code (`G0/G1 … Z…`) z numerem linii.
fn z_moves(g: &str) -> Vec<(usize, f64)> {
    g.lines()
        .enumerate()
        .filter(|(_, l)| l.starts_with("G1 ") || l.starts_with("G0 "))
        .filter_map(|(i, l)| {
            let z = l.split_whitespace().find_map(|w| w.strip_prefix('Z'))?;
            Some((i, z.parse().ok()?))
        })
        .collect()
}

/// Ruchy głowicy poza bezpiecznym obszarem: od linii `from` do `to` każdy ruch XY poniżej
/// `safe_z` musi zaczynać się i kończyć w obszarze `ok` (obszar drukowanego obiektu, z dala od
/// wydrukowanych). Symulacja G90/G91, `G0/G1/G2/G3 X Y Z`.
fn unsafe_moves(g: &str, from: usize, to: usize, safe_z: f64, ok: impl Fn(f64, f64) -> bool) -> Vec<String> {
    let (mut x, mut y, mut z, mut rel) = (f64::NAN, f64::NAN, f64::NAN, false);
    let mut bad = Vec::new();
    for (i, line) in g.lines().enumerate().take(to) {
        let cmd = line.split(';').next().unwrap_or("").trim();
        let mut words = cmd.split_whitespace();
        match words.next() {
            Some("G90") => rel = false,
            Some("G91") => rel = true,
            Some("G0" | "G1" | "G2" | "G3") => {
                let (mut nx, mut ny, mut nz) = (x, y, z);
                for w in words {
                    let v = |w: &str| w[1..].parse::<f64>().ok();
                    match w.as_bytes().first() {
                        Some(b'X') => nx = v(w).map_or(nx, |d| if rel { x + d } else { d }),
                        Some(b'Y') => ny = v(w).map_or(ny, |d| if rel { y + d } else { d }),
                        Some(b'Z') => nz = v(w).map_or(nz, |d| if rel { z + d } else { d }),
                        _ => {}
                    }
                }
                let moved_xy = (nx - x).abs() > 1e-6 || (ny - y).abs() > 1e-6 || x.is_nan();
                if i >= from && moved_xy && !(z >= safe_z - 1e-6 && nz >= safe_z - 1e-6) && !(ok(x, y) && ok(nx, ny)) {
                    bad.push(format!("{}: {line} (from X{x} Y{y} Z{z})", i + 1));
                }
                (x, y, z) = (nx, ny, nz);
            }
            _ => {}
        }
    }
    bad
}

/// Numer linii pierwszego wystąpienia `pat` (od 0).
fn line_of(g: &str, pat: &str) -> usize {
    g.lines().position(|l| l.contains(pat)).unwrap_or_else(|| panic!("no {pat}"))
}

/// Obszar drugiego obiektu (B przy x 150–170), z dala od A (x 60–80) o promień głowicy.
fn over_b(x: f64, _y: f64) -> bool {
    x > 100.0
}

#[test]
fn two_cubes_print_one_after_another() {
    let meshes = [cube(20.0, 10.0, (60.0, 100.0)), cube(20.0, 6.0, (150.0, 100.0))];
    let names = ["A", "B"];
    let cfg = by_object(&[("printing_by_object_gcode", json!("; between {current_object_idx} {layer_num} {layer_z}"))]);
    let r = slice(&meshes, &names, &cfg).unwrap();
    // Wszystkie warstwy A, potem wszystkie B; numery warstw od 0 dla każdego obiektu.
    let objs: Vec<Option<usize>> = r.layers.iter().map(|l| l.object).collect();
    let na = objs.iter().filter(|o| **o == Some(0)).count();
    let nb = objs.iter().filter(|o| **o == Some(1)).count();
    assert_eq!(na + nb, r.layers.len());
    assert!(objs[..na].iter().all(|o| *o == Some(0)) && objs[na..].iter().all(|o| *o == Some(1)));
    assert_eq!((na, nb), (50, 30));
    assert_eq!(r.layers[na].index, 0);
    assert!((r.layers[na].z - r.layers[0].z).abs() < 1e-9);
    // Ścieżki warstw A tylko po lewej, B tylko po prawej.
    for l in &r.layers {
        let right = l.object == Some(1);
        for p in l.paths.iter().filter(|p| p.points.len() >= 2) {
            assert_eq!(unscaled(p.points[0].x) > 110.0, right, "{:?} at layer {}", p.role, l.index);
        }
    }

    let out = gcode::generate(&r, &cfg, &job(&meshes, &names));
    let g = &out.text;
    assert_eq!(g.matches(";LAYER_CHANGE").count(), 80);
    assert_eq!(out.stats.layers, 80);
    // Przejście: podniesienie nad A (10 mm + co najmniej 2 mm), przejazd, zejście na 1. warstwę B.
    let at = g.find(";PRINT_NEXT_OBJECT").expect("transition");
    let line_no = g[..at].lines().count();
    let zs = z_moves(g);
    let lift = zs.iter().find(|(i, _)| *i >= line_no).unwrap();
    assert!(lift.1 >= 12.0 - 1e-6, "lift to {}", lift.1);
    let travel = g[at..].lines().find(|l| l.starts_with("G0 X")).unwrap();
    let x: f64 = travel.split_whitespace().find_map(|w| w.strip_prefix('X')).unwrap().parse().unwrap();
    assert!(x > 140.0, "{travel}");
    // Pierwsze zejście poniżej bezpiecznej wysokości – na pierwszą warstwę B, nad B.
    let down = zs.iter().find(|(i, z)| *i > lift.0 && *z < 12.0 - 1e-6).unwrap();
    assert!((down.1 - r.layers[na].z).abs() < 0.01, "first layer of B at {}", down.1);
    assert!(
        unsafe_moves(g, line_no, usize::MAX, 12.0, over_b).is_empty(),
        "{:?}",
        unsafe_moves(g, line_no, usize::MAX, 12.0, over_b)
    );
    // G-code między obiektami ze zmiennymi, po nim `G90` i powrót nad B.
    assert!(g.contains("; between 1 50 10"), "{}", &g[at..at + 600]);
    assert!(g[at..].lines().skip_while(|l| !l.starts_with("; between")).nth(1) == Some("G90"));
    // Temperatura pierwszej warstwy przed B (wzrost o 10 °C – z czekaniem), potem zwykła.
    let before_b = &g[at..];
    let t220 = before_b.find("M109 S220").expect("first layer temperature for B");
    let t210 = before_b.find("M104 S210").expect("normal temperature on B's second layer");
    assert!(t220 < t210);
    // Pierwsza warstwa B z prędkością pierwszej warstwy (jak pierwsza warstwa A).
    let speeds_a = &out.path_speeds[0];
    let speeds_b = &out.path_speeds[na];
    let max = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    assert!((max(speeds_a) - max(speeds_b)).abs() < 1e-6, "{} vs {}", max(speeds_a), max(speeds_b));
    assert!(max(&out.path_speeds[na + 5]) > max(speeds_b));
    // Postęp M73 rośnie przez cały wydruk.
    let pct: Vec<u32> =
        g.lines().filter_map(|l| l.strip_prefix("M73 P")?.split_whitespace().next()?.parse().ok()).collect();
    assert!(pct.len() >= 80 && pct.windows(2).all(|w| w[0] <= w[1]), "{pct:?}");
    // Najwyższa warstwa to A, choć drukowana pierwsza.
    assert!(g.contains("; max_z_height: 10"));
}

#[test]
fn combined_skirt_goes_around_all_objects_with_the_first() {
    let meshes = [cube(20.0, 4.0, (60.0, 100.0)), cube(20.0, 4.0, (150.0, 100.0))];
    let r = slice(&meshes, &["A", "B"], &by_object(&[])).unwrap();
    let skirt_x = |l: &slicer::LayerToolpaths| -> Option<(f64, f64)> {
        let xs: Vec<f64> =
            l.paths.iter().filter(|p| p.role == Role::Skirt).flat_map(|p| &p.points).map(|q| unscaled(q.x)).collect();
        (!xs.is_empty()).then(|| xs.iter().fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(*x), b.max(*x))))
    };
    let first_b = r.layers.iter().position(|l| l.object == Some(1)).unwrap();
    let (x0, x1) = skirt_x(&r.layers[0]).expect("skirt");
    assert!(x0 < 60.0 && x1 > 170.0, "{x0}..{x1}");
    assert!(skirt_x(&r.layers[first_b]).is_none());

    // Skirt każdego obiektu osobno.
    let r = slice(&meshes, &["A", "B"], &by_object(&[("skirt_type", json!("perobject"))])).unwrap();
    let first_b = r.layers.iter().position(|l| l.object == Some(1)).unwrap();
    let (a0, a1) = skirt_x(&r.layers[0]).unwrap();
    let (b0, b1) = skirt_x(&r.layers[first_b]).unwrap();
    assert!(a0 < 60.0 && a1 > 80.0 && a1 < 100.0, "{a0}..{a1}");
    assert!(b0 > 130.0 && b0 < 150.0 && b1 > 170.0, "{b0}..{b1}");
}

#[test]
fn objects_too_close_or_too_tall_are_rejected() {
    // 25 mm między kostkami < promień głowicy 40 mm.
    let close = [cube(20.0, 10.0, (60.0, 100.0)), cube(20.0, 10.0, (105.0, 100.0))];
    match slice(&close, &["Left", "Right"], &by_object(&[])) {
        Err(SliceError::Sequential(msg)) => assert!(msg.contains("Right") && msg.contains("too close"), "{msg}"),
        other => panic!("{:?}", other.map(|r| r.layers.len())),
    }
    // Większy odstęp głowicy z ustawień.
    let ok = [cube(20.0, 10.0, (40.0, 100.0)), cube(20.0, 10.0, (150.0, 100.0))];
    assert!(slice(&ok, &["A", "B"], &by_object(&[])).is_ok());
    assert!(matches!(
        slice(&ok, &["A", "B"], &by_object(&[("extruder_clearance_radius", json!(100))])),
        Err(SliceError::Sequential(_))
    ));

    // Wyższy niż prowadnica (40 mm) w tym samym pasie Y: drukowany po drugim obiekcie.
    let cfg = by_object(&[("extruder_clearance_height_to_rod", json!(30))]);
    let tall_first = [cube(20.0, 40.0, (40.0, 100.0)), cube(20.0, 10.0, (150.0, 100.0))];
    let r = slice(&tall_first, &["Tall", "Low"], &cfg).unwrap();
    assert_eq!(r.layers.first().unwrap().object, Some(1));
    assert_eq!(r.layers.last().unwrap().object, Some(0));
    assert!(r.warnings.iter().any(|w| w.contains("Tall")), "{:?}", r.warnings);
    // Dwa wysokie – tylko ostatni może przekroczyć wysokość prowadnicy.
    let both = [cube(20.0, 40.0, (40.0, 100.0)), cube(20.0, 40.0, (150.0, 100.0))];
    match slice(&both, &["T1", "T2"], &cfg) {
        Err(SliceError::Sequential(msg)) => assert!(msg.contains("T1") && msg.contains("too tall"), "{msg}"),
        other => panic!("{:?}", other.map(|r| r.layers.len())),
    }
}

#[test]
fn single_object_and_by_layer_are_unchanged() {
    let one = [cube(20.0, 10.0, (100.0, 100.0))];
    let seq = slice(&one, &["A"], &by_object(&[])).unwrap();
    let plain = slicer::slice(&one[0], &by_object(&[("print_sequence", json!("by_layer"))])).unwrap();
    assert_eq!(seq.layers, plain.layers);
    assert!(seq.layers.iter().all(|l| l.object.is_none()));
    // Druk warstwami: warstwy wspólne, bez obiektu.
    let two = [cube(20.0, 10.0, (60.0, 100.0)), cube(20.0, 6.0, (150.0, 100.0))];
    let r = slice(&two, &["A", "B"], &by_object(&[("print_sequence", json!("by_layer"))])).unwrap();
    assert_eq!(r.layers.len(), 50);
    assert!(r.layers.iter().all(|l| l.object.is_none()));
}

#[test]
fn prime_tower_is_dropped_with_a_warning() {
    let meshes = [cube(20.0, 4.0, (60.0, 100.0)), cube(20.0, 4.0, (150.0, 100.0))];
    let mut lib = PresetLibrary::new();
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    let mut sel = Selection::new(
        "prusa.mk4s.0.4",
        &["generic.filament.pla", "generic.filament.pla"],
        Some("generic.process.0.20.0.4"),
    );
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: [("print_sequence".to_string(), json!("by_object")), ("enable_prime_tower".to_string(), json!(true))]
            .into_iter()
            .collect(),
        extruder: None,
    });
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    let r = slice(&meshes, &["A", "B"], &cfg).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("prime tower")), "{:?}", r.warnings);
    assert!(r.layers.iter().flat_map(|l| &l.paths).all(|p| p.role != Role::WipeTower));
}

/// Wysoki A (10 mm) drukowany pierwszy, niski B (6 mm) ostatni – G-code poza obiektem nie może
/// przejeżdżać nisko nad A.
fn tall_then_low() -> [TriangleMesh; 2] {
    [cube(20.0, 10.0, (60.0, 100.0)), cube(20.0, 6.0, (150.0, 100.0))]
}

#[test]
fn timelapse_parks_above_finished_objects() {
    let meshes = tall_then_low();
    // Parkowanie jak w typowym G-code zdjęcia: nad warstwą, w rogu stołu (przez A).
    let tpl = "G1 Z{layer_z + 0.4}\nG1 X5 Y200 F9000\n;SNAP {layer_z} {max_layer_z}";
    for at_end in [false, true] {
        // Ruchomy stół – zdjęcie na końcu warstwy; CoreXY – przy zmianie warstwy.
        let kin = if at_end { "cartesian" } else { "corexy" };
        let cfg = by_object(&[("time_lapse_gcode", json!(tpl)), ("kinematics", json!(kin))]);
        let r = slice(&meshes, &["A", "B"], &cfg).unwrap();
        let g = gcode::generate(&r, &cfg, &job(&meshes, &["A", "B"])).text;
        let from = line_of(&g, ";PRINT_NEXT_OBJECT");
        let bad = unsafe_moves(&g, from, usize::MAX, 12.0, over_b);
        assert!(bad.is_empty(), "at_end={at_end}: {bad:?}");
        // `layer_z` poza obiektem – bezpieczna wysokość; `max_layer_z` – najwyższa dotąd warstwa.
        assert!(g[g.find(";PRINT_NEXT_OBJECT").unwrap()..].contains(";SNAP 12 10"), "at_end={at_end}");
        assert!(g.contains(";SNAP 0.2 0.2"), "first object keeps Orca's values");
    }
}

#[test]
fn tool_change_lifts_above_finished_objects() {
    let meshes = tall_then_low();
    let cfg = config_with(
        &["generic.filament.pla", "generic.filament.pla"],
        &[
            ("print_sequence", json!("by_object")),
            ("wall_filament", json!(2)),
            ("toolchange_gcode", json!("G1 Z{toolchange_z + 1}\nG1 X5 Y5 F9000\n;TC {toolchange_z} {max_layer_z}")),
        ],
    );
    let r = slice(&meshes, &["A", "B"], &cfg).unwrap();
    let g = gcode::generate(&r, &cfg, &job(&meshes, &["A", "B"])).text;
    let from = line_of(&g, ";PRINT_NEXT_OBJECT");
    assert!(g.lines().skip(from).any(|l| l.starts_with(";TC 12 ")), "tool change on B");
    let bad = unsafe_moves(&g, from, usize::MAX, 12.0, over_b);
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn end_gcode_starts_above_the_tallest_object() {
    let meshes = tall_then_low();
    let cfg = by_object(&[("end_gcode", json!(";END {layer_z} {max_layer_z}\nG1 X5 Y200 F9000\nG1 Z{layer_z + 5}"))]);
    let r = slice(&meshes, &["A", "B"], &cfg).unwrap();
    let g = gcode::generate(&r, &cfg, &job(&meshes, &["A", "B"])).text;
    let end = line_of(&g, ";END ");
    assert!(g.lines().nth(end).unwrap().starts_with(";END 12 10"), "{}", g.lines().nth(end).unwrap());
    let bad = unsafe_moves(&g, end.saturating_sub(40), usize::MAX, 12.0, over_b);
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn macro_between_objects_is_followed_by_a_safe_return() {
    let meshes = tall_then_low();
    // Makro bez G0/G1 (np. czyszczenie dyszy) – też mogło przesunąć głowicę.
    let cfg = by_object(&[("printing_by_object_gcode", json!("CLEAN_NOZZLE"))]);
    let r = slice(&meshes, &["A", "B"], &cfg).unwrap();
    let g = gcode::generate(&r, &cfg, &job(&meshes, &["A", "B"])).text;
    let at = line_of(&g, "CLEAN_NOZZLE");
    let after: Vec<&str> = g.lines().skip(at + 1).take(3).collect();
    assert_eq!(after[0], "G90", "{after:?}");
    assert!(after[1].starts_with("G1 Z12"), "{after:?}");
    assert!(after[2].starts_with("G0 X"), "{after:?}");
    // Po makrze głowica nie wie, gdzie jest – nie zjeżdża w dół, zanim nie wróci nad B.
    let bad = unsafe_moves(&g, at + 1, usize::MAX, 12.0, over_b);
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn brim_widens_the_clearance_check() {
    // 41 mm między kostkami: bez brimu mieści się w promieniu 40 mm, z brimem 5 mm już nie.
    let meshes = [cube(20.0, 10.0, (60.0, 100.0)), cube(20.0, 10.0, (121.0, 100.0))];
    assert!(slice(&meshes, &["A", "B"], &by_object(&[("brim_type", json!("none"))])).is_ok());
    let wide = by_object(&[("brim_type", json!("outer")), ("brim_width", json!(5))]);
    assert!(matches!(slice(&meshes, &["A", "B"], &wide), Err(SliceError::Sequential(_))));
    // Brim tylko w ustawieniach jednego obiektu.
    let plain = by_object(&[("brim_type", json!("none"))]);
    let objs = [
        SliceObject { mesh: &meshes[0], config: Some(&wide), ranges: vec![], paint: None, layer_profile: None },
        SliceObject { mesh: &meshes[1], config: None, ranges: vec![], paint: None, layer_profile: None },
    ];
    assert!(matches!(
        slicer::slice_named_with_progress(&objs, &["A", "B"], &plain, &|_, _| {}),
        Err(SliceError::Sequential(_))
    ));
    let list = [("A", &meshes[0], Some(&wide)), ("B", &meshes[1], None)];
    assert_eq!(slicer::sequential::check(&list, &plain).unwrap().errors.len(), 1);
}

#[test]
fn max_layer_z_is_the_running_maximum() {
    let meshes = [cube(20.0, 2.0, (100.0, 100.0))];
    let cfg = by_object(&[("before_layer_change_gcode", json!(";MZ {max_layer_z}"))]);
    let r = slice(&meshes, &["A"], &cfg).unwrap();
    let g = gcode::generate(&r, &cfg, &job(&meshes, &["A"])).text;
    let first = g.lines().find(|l| l.starts_with(";MZ ")).unwrap();
    assert_eq!(first, ";MZ 0.2");
}

#[test]
fn layer_actions_apply_in_each_object_above_finished_ones() {
    use slicer::{ActionKind, LayerAction};
    let meshes = tall_then_low();
    let names = ["A", "B"];
    // Pauza parkuje głowicę w rogu stołu (przez A) – w B musi to zrobić nad A.
    let cfg = by_object(&[("pause_gcode", json!("G1 X5 Y200 F9000\n;PARK {layer_z} {max_layer_z}\nM601"))]);
    let actions = vec![
        LayerAction { z: 3.0, kind: ActionKind::Pause { message: String::new() } },
        LayerAction { z: 8.0, kind: ActionKind::Custom { gcode: ";ONLY_A".into() } },
        LayerAction { z: 20.0, kind: ActionKind::Template },
    ];
    let objs = objects(&meshes);
    let r = slicer::slice_plate_named(&objs, &names, &cfg, &actions, &|_, _| {}).unwrap();
    let job = gcode::JobInfo { layer_actions: actions, ..job(&meshes, &names) };
    let out = gcode::generate(&r, &cfg, &job);
    let g = &out.text;
    let next = line_of(g, ";PRINT_NEXT_OBJECT");
    // Pauza na wysokości 3 mm w każdym obiekcie, własny G-code przy 8 mm – tylko w wyższym A.
    let parks: Vec<usize> = g.lines().enumerate().filter(|(_, l)| l.starts_with(";PARK ")).map(|(i, _)| i).collect();
    assert_eq!(parks.len(), 2, "{parks:?}");
    assert!(parks[0] < next && parks[1] > next);
    assert!(g.lines().nth(parks[0]).unwrap().starts_with(";PARK 3 3"));
    // W B: `layer_z` nad A (10 mm + 2 mm), `max_layer_z` – najwyższa dotąd warstwa.
    assert!(g.lines().nth(parks[1]).unwrap().starts_with(";PARK 12 10"), "{}", g.lines().nth(parks[1]).unwrap());
    assert_eq!(g.matches(";ONLY_A").count(), 1);
    assert!(line_of(g, ";ONLY_A") < next);
    let bad = unsafe_moves(g, next, usize::MAX, 12.0, over_b);
    assert!(bad.is_empty(), "{bad:?}");
    // Akcja ponad oboma obiektami – ostrzeżenie; zastosowanie w obu obiektach – informacja.
    assert!(out.warnings.iter().any(|w| w.contains("above the last layer")), "{:?}", out.warnings);
    assert!(out.warnings.iter().any(|w| w.contains("every object")), "{:?}", out.warnings);
}
