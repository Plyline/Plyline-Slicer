// SPDX-License-Identifier: AGPL-3.0-or-later
//! Płukanie przy zmianie filamentu: macierz objętości, płukanie w wypełnienie / obiekty,
//! płukanie w drukarce Bambu (`flush_length`), osobne dysze i rozpuszczalne podpory.

use config::{Origin, PresetFile, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::Vec3;
use mesh::TriangleMesh;
use mesh::primitives::{cuboid, merge};
use serde_json::{Value, json};
use slicer::Role;

const FILS: [&str; 2] = ["generic.filament.pla", "generic.filament.petg"];

fn library() -> PresetLibrary {
    let mut lib = PresetLibrary::new();
    // Presety generyczne i stałe presety testowe drukarek – nie generowana biblioteka producentów.
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
        assert!(lib.load_dir(&dir, Origin::System).is_empty());
    }
    // Drukarka z dwiema osobnymi dyszami (IDEX / zmieniacz narzędzi).
    let idex: PresetFile = serde_json::from_value(json!({
        "schema": 1, "id": "test.idex", "type": "printer", "name": "Test IDEX",
        "inherits": "creality.k1.0.4",
        "settings": {"extruder_count": 2, "single_extruder_multi_material": false}
    }))
    .unwrap();
    lib.add(idex, None).unwrap();
    lib
}

/// Konfiguracja: ustawienia płyty `set` i ustawienia drugiego filamentu `second`.
fn config(printer: &str, set: &[(&str, Value)], second: &[(&str, Value)]) -> ResolvedConfig {
    let lib = library();
    let mut sel = Selection::new(printer, &FILS, Some("generic.process.0.20.0.4"));
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: set.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        extruder: None,
    });
    sel.user_layers.push(UserLayer {
        label: "filament 2".into(),
        values: second.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        extruder: Some(1),
    });
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

fn job() -> gcode::JobInfo {
    gcode::JobInfo { printer: "t".into(), filament: "t".into(), process: "t".into(), ..Default::default() }
}

fn cube(size: f64, at: (f64, f64)) -> TriangleMesh {
    cuboid(Vec3::new(at.0, at.1, 0.0), Vec3::new(size, size, size))
}

/// Dwa bloki 35 × 35 × 6 mm z gęstym wypełnieniem: pierwszy filamentem 1, drugi filamentem 2
/// (zmiana na każdej warstwie).
fn two_cubes(printer: &str, set: &[(&str, Value)], second: &[(&str, Value)]) -> (slicer::SliceResult, ResolvedConfig) {
    let mut set: Vec<(&str, Value)> = set.to_vec();
    set.push(("sparse_infill_density", json!(60)));
    let cfg = config(printer, &set, second);
    let mut set2 = set.clone();
    set2.push(("extruder", json!(2)));
    let cfg2 = config(printer, &set2, second);
    let block = |x: f64| cuboid(Vec3::new(x, 80.0, 0.0), Vec3::new(35.0, 35.0, 6.0));
    let (a, b) = (block(40.0), block(100.0));
    let objs = [
        slicer::SliceObject { mesh: &a, config: Some(&cfg), ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&cfg2), ranges: vec![], paint: None, layer_profile: None },
    ];
    (slicer::slice_objects(&objs, &cfg).unwrap(), cfg)
}

fn tower_volume(r: &slicer::SliceResult) -> f64 {
    let area = |w: f64, h: f64| (w - h) * h + std::f64::consts::PI * h * h / 4.0;
    r.layers
        .iter()
        .flat_map(|l| &l.paths)
        .filter(|p| p.role == Role::WipeTower)
        .map(|p| p.length_mm() * area(p.width, p.height))
        .sum()
}

#[test]
fn matrix_sets_purge_volume_per_change() {
    let (none, _) = two_cubes("creality.k1.0.4", &[], &[]);
    let (low, _) = two_cubes("creality.k1.0.4", &[("flush_volumes_matrix", json!("0, 45, 45, 0"))], &[]);
    let (high, cfg) = two_cubes("creality.k1.0.4", &[("flush_volumes_matrix", json!("0, 245, 245, 0"))], &[]);
    // Bez macierzy – `prime_volume` (45 mm³), jak z macierzą 45.
    assert!((tower_volume(&none) - tower_volume(&low)).abs() / tower_volume(&low) < 0.02);
    let changes = high.layers.len() as f64;
    let extra = (tower_volume(&high) - tower_volume(&low)) / changes;
    assert!((170.0..240.0).contains(&extra), "dodatkowe płukanie na zmianę {extra} mm³");
    // Mnożnik.
    let (doubled, _) = two_cubes(
        "creality.k1.0.4",
        &[("flush_volumes_matrix", json!("0, 245, 245, 0")), ("flush_multiplier", json!(2.0))],
        &[],
    );
    assert!(tower_volume(&doubled) > tower_volume(&high) * 1.5);
    // Statystyka: filament wieży w mm (objętość przez pole przekroju filamentu).
    let out = gcode::generate(&high, &cfg, &job());
    let fil_area = std::f64::consts::PI * 1.75f64.powi(2) / 4.0;
    let tower_mm = tower_volume(&high) / fil_area;
    assert!((out.stats.purge.tower_mm - tower_mm).abs() / tower_mm < 0.1, "{} {tower_mm}", out.stats.purge.tower_mm);
    assert_eq!(out.stats.purge.objects_mm, 0.0);
    // Statystyka płukania trafia do interfejsu (`SliceSummary.stats.purge`).
    let json = serde_json::to_value(&out.stats).unwrap();
    for k in ["tower_mm", "tower_g", "objects_mm", "objects_g", "nozzle_mm", "nozzle_g"] {
        assert!(json["purge"][k].is_number(), "{k}: {json}");
    }
    assert!(json["purge"]["tower_mm"].as_f64().unwrap() > 0.0);
}

#[test]
fn purge_into_infill_reduces_tower_and_keeps_order() {
    let matrix = ("flush_volumes_matrix", json!("0, 300, 300, 0"));
    let (plain, _) = two_cubes("creality.k1.0.4", std::slice::from_ref(&matrix), &[]);
    let (wiped, cfg) = two_cubes("creality.k1.0.4", &[matrix.clone(), ("flush_into_infill", json!(true))], &[]);
    assert!(tower_volume(&wiped) < tower_volume(&plain) * 0.8, "{} {}", tower_volume(&wiped), tower_volume(&plain));
    let purged: Vec<&slicer::ExtrusionPath> = wiped.layers.iter().flat_map(|l| &l.paths).filter(|p| p.purge).collect();
    assert!(!purged.is_empty());
    // Tylko rzadkie wypełnienie (niewidoczne), nigdy ściany ani powierzchnie.
    assert!(
        purged.iter().all(|p| p.role == Role::SparseInfill),
        "{:?}",
        purged.iter().map(|p| p.role).collect::<Vec<_>>()
    );
    for l in &wiped.layers {
        // Płukanie w wypełnienie zaraz po wieży nowego filamentu.
        if let Some(i) = l.paths.iter().position(|p| p.purge) {
            assert!(
                l.paths[..i]
                    .iter()
                    .rev()
                    .take_while(|p| p.extruder == l.paths[i].extruder)
                    .any(|p| p.role == Role::WipeTower)
            );
            let first_new = l.paths.iter().position(|p| p.extruder == l.paths[i].extruder && i > 0).unwrap();
            assert!(l.paths[first_new..i].iter().all(|p| p.role == Role::WipeTower || p.purge), "warstwa {}", l.index);
        }
    }
    let out = gcode::generate(&wiped, &cfg, &job());
    assert!(out.stats.purge.objects_mm > 0.0);
    assert!(out.stats.purge.tower_mm > 0.0);
    // Najmniejsze płukanie na wieży: nawet przy dużym wypełnieniu każda zmiana zostawia pas.
    let (min_only, _) = two_cubes(
        "creality.k1.0.4",
        &[("flush_volumes_matrix", json!("0, 15, 15, 0")), ("flush_into_infill", json!(true))],
        &[],
    );
    assert!(min_only.layers.iter().all(|l| l.paths.iter().all(|p| !p.purge)));
}

#[test]
fn soluble_filament_is_never_purged_into_objects() {
    let set = [("flush_volumes_matrix", json!("0, 300, 300, 0")), ("flush_into_infill", json!(true))];
    let (r, _) = two_cubes("creality.k1.0.4", &set, &[("filament_soluble", json!(true))]);
    assert!(r.layers.iter().all(|l| l.paths.iter().all(|p| !p.purge)));
}

#[test]
fn bambu_flush_length_follows_matrix_minus_purge_into_infill() {
    let tc = ("toolchange_gcode", json!("; FLUSH {flush_length} {flush_length_1} {flush_length_2}\nT{next_extruder}"));
    let matrix = ("flush_volumes_matrix", json!("0, 400, 400, 0"));
    let flushes = |set: &[(&str, Value)]| -> (Vec<f64>, gcode::PrintStats) {
        let (r, cfg) = two_cubes("bambu.a1.0.4", set, &[]);
        let out = gcode::generate(&r, &cfg, &job());
        let v = out
            .text
            .lines()
            .filter_map(|l| l.strip_prefix("; FLUSH "))
            .map(|l| l.split(' ').next().unwrap().parse::<f64>().unwrap())
            .collect();
        (v, out.stats)
    };
    let (full, stats) = flushes(&[tc.clone(), matrix.clone()]);
    let fil_area = std::f64::consts::PI * 1.75f64.powi(2) / 4.0;
    assert!(!full.is_empty() && full.iter().all(|&f| (f - 400.0 / fil_area).abs() < 0.01), "{full:?}");
    // Płukanie w drukarce liczy się do zużycia filamentu.
    assert!((stats.purge.nozzle_mm - full.iter().sum::<f64>()).abs() < 0.5);
    let (reduced, _) = flushes(&[tc.clone(), matrix.clone(), ("flush_into_infill", json!(true))]);
    assert_eq!(reduced.len(), full.len());
    assert!(reduced.iter().sum::<f64>() < full.iter().sum::<f64>() * 0.9);
    assert!(reduced.iter().all(|&f| f <= 400.0 / fil_area + 1e-3), "{reduced:?} {full:?}");
    // Podział na odcinki jak w Orca: 400 mm³ → 3 odcinki po 135 mm³.
    let seg = gcode::flush_segments(400.0, 120.0);
    assert_eq!(seg, [40.0, 40.0, 40.0, 0.0]);
    assert_eq!(gcode::flush_segments(50.0, 20.0), [0.0; 4]);
}

#[test]
fn separate_nozzles_prime_on_tower_with_ooze_prevention() {
    let set = [
        ("flush_volumes_matrix", json!("0, 400, 400, 0")),
        ("prime_volume", json!(30)),
        ("ooze_prevention", json!(true)),
        ("standby_temperature_delta", json!(-40)),
    ];
    let (r, cfg) = two_cubes("test.idex", &set, &[]);
    assert_eq!(cfg.extruders, 2);
    let (plain, _) = two_cubes("test.idex", &[("prime_volume", json!(30))], &[]);
    // Macierz płukania nie dotyczy osobnych dysz – tylko napełnienie `prime_volume`.
    assert!((tower_volume(&r) - tower_volume(&plain)).abs() / tower_volume(&plain) < 0.02);
    assert!(r.layers.iter().all(|l| l.paths.iter().any(|p| p.role == Role::WipeTower)));
    let out = gcode::generate(&r, &cfg, &job());
    let t0 = cfg.get_for("nozzle_temperature", 0).unwrap().value.as_f64().unwrap() as i64;
    assert!(out.text.contains(&format!("M104 T0 S{}", t0 - 40)), "czekanie w niższej temperaturze");
    let t1 = cfg.get_for("nozzle_temperature", 1).unwrap().value.as_f64().unwrap() as i64;
    assert!(out.text.contains(&format!("T1\nM109 S{t1}")) || out.text.contains(&format!("M109 S{t1}")));
}

/// Grzybek: filar i półka z nawisem na wysokości 10 mm.
fn mushroom() -> TriangleMesh {
    let (x, y) = (90.0, 90.0);
    merge([
        &cuboid(Vec3::new(x + 10.0, y, 0.0), Vec3::new(10.0, 10.0, 10.0)),
        &cuboid(Vec3::new(x, y, 10.0), Vec3::new(30.0, 10.0, 3.0)),
    ])
}

fn top_interface_z(r: &slicer::SliceResult) -> f64 {
    r.layers
        .iter()
        .filter(|l| l.paths.iter().any(|p| p.role == Role::SupportInterface))
        .map(|l| l.z)
        .fold(0.0, f64::max)
}

#[test]
fn soluble_interface_touches_the_model() {
    let base = [("enable_support", json!(true)), ("support_interface_filament", json!(2))];
    let normal = config("creality.k1.0.4", &base, &[]);
    let soluble = config("creality.k1.0.4", &base, &[("filament_soluble", json!(true))]);
    let sp = slicer::params::support_params(&soluble);
    assert_eq!((sp.top_z, sp.interface_spacing), (0.0, 0.0));
    // Podstawa nierozpuszczalna – odstęp od dołu bez zmian.
    assert!(sp.bottom_z > 0.0);
    let m = mushroom();
    let r_normal = slicer::slice(&m, &normal).unwrap();
    let r_soluble = slicer::slice(&m, &soluble).unwrap();
    // Styk bez przerwy: ostatnia warstwa styku zaraz pod półką (z = 10), zwykły – o warstwę niżej.
    assert!((top_interface_z(&r_soluble) - 10.0).abs() < 1e-6, "{}", top_interface_z(&r_soluble));
    assert!(top_interface_z(&r_normal) < 10.0 - 0.1);
    // Pełna warstwa styku (gęściej niż zwykła).
    let len = |r: &slicer::SliceResult| -> f64 {
        r.layers.iter().flat_map(|l| &l.paths).filter(|p| p.role == Role::SupportInterface).map(|p| p.length_mm()).sum()
    };
    assert!(len(&r_soluble) > len(&r_normal) * 1.3);
    assert!(
        r_soluble
            .layers
            .iter()
            .flat_map(|l| &l.paths)
            .filter(|p| p.role == Role::SupportInterface)
            .all(|p| p.extruder == 1)
    );

    // Całe podpory rozpuszczalne (styk „0 = bieżący”): styk też z filamentu podpór, bez odstępu od dołu.
    let whole = config(
        "creality.k1.0.4",
        &[("enable_support", json!(true)), ("support_filament", json!(2))],
        &[("filament_soluble", json!(true))],
    );
    let sp = slicer::params::support_params(&whole);
    assert_eq!((sp.top_z, sp.bottom_z), (0.0, 0.0));
    let r = slicer::slice(&m, &whole).unwrap();
    assert!(
        r.layers
            .iter()
            .flat_map(|l| &l.paths)
            .filter(|p| matches!(p.role, Role::Support | Role::SupportInterface))
            .all(|p| p.extruder == 1)
    );
}

#[test]
fn soluble_support_without_tower_warns() {
    let cfg = config(
        "creality.k1.0.4",
        &[("enable_support", json!(true)), ("support_filament", json!(2)), ("enable_prime_tower", json!(false))],
        &[("filament_soluble", json!(true))],
    );
    let r = slicer::slice(&mushroom(), &cfg).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("soluble") && w.contains("prime tower")), "{:?}", r.warnings);
    let bad = config("creality.k1.0.4", &[("flush_volumes_matrix", json!("0, 1, 2"))], &[]);
    let r = slicer::slice(&cube(10.0, (100.0, 100.0)), &bad).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("purge volume matrix")), "{:?}", r.warnings);
    // Numer filamentu podpór spoza listy filamentów.
    let beyond = config("creality.k1.0.4", &[("enable_support", json!(true)), ("support_filament", json!(3))], &[]);
    let r = slicer::slice(&mushroom(), &beyond).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("higher than the number of filaments")), "{:?}", r.warnings);
}

#[test]
fn purge_into_supports_and_sacrificial_object() {
    let matrix = ("flush_volumes_matrix", json!("0, 300, 300, 0"));
    // Obiekt ofiarny: trzecia kostka (filament 1) z `flush_into_objects` – drukowana też nowym filamentem.
    let cfg = config("creality.k1.0.4", std::slice::from_ref(&matrix), &[]);
    let cfg2 = config("creality.k1.0.4", &[matrix.clone(), ("extruder", json!(2))], &[]);
    let sac = config("creality.k1.0.4", &[matrix.clone(), ("flush_into_objects", json!(true))], &[]);
    let (a, b, c) = (cube(15.0, (60.0, 80.0)), cube(15.0, (110.0, 80.0)), cube(15.0, (85.0, 120.0)));
    let objs = [
        slicer::SliceObject { mesh: &a, config: Some(&cfg), ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&cfg2), ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &c, config: Some(&sac), ranges: vec![], paint: None, layer_profile: None },
    ];
    let r = slicer::slice_objects(&objs, &cfg).unwrap();
    let purged: Vec<&slicer::ExtrusionPath> = r.layers.iter().flat_map(|l| &l.paths).filter(|p| p.purge).collect();
    assert!(purged.iter().any(|p| p.role == Role::OuterWall), "ściany obiektu ofiarnego");
    assert!(purged.iter().any(|p| p.extruder == 1) && purged.iter().any(|p| p.extruder == 0));
    // Wszystkie ścieżki płukania leżą w obiekcie ofiarnym.
    assert!(purged.iter().flat_map(|p| &p.points).all(|q| core_geom::unscaled(q.y) > 115.0));
}

#[test]
fn separate_nozzles_without_ooze_prevention_wait_only_when_temperature_changes() {
    let base = config("test.idex", &[], &[]);
    let t = |k: &str| json!(base.get_for(k, 0).unwrap().value.as_f64().unwrap());
    let (t0, t0i) = (t("nozzle_temperature"), t("nozzle_temperature_initial_layer"));
    let same: Vec<(&str, Value)> = vec![("nozzle_temperature", t0), ("nozzle_temperature_initial_layer", t0i)];
    let (r, cfg) = two_cubes("test.idex", &[], &same);
    let out = gcode::generate(&r, &cfg, &job());
    let lines: Vec<&str> = out.text.lines().collect();
    let changes: Vec<usize> =
        lines.iter().enumerate().filter(|(_, l)| matches!(**l, "T0" | "T1")).map(|(i, _)| i).collect();
    assert!(changes.len() > 2);
    for &i in &changes[1..] {
        assert!(
            lines[i + 1..(i + 6).min(lines.len())].iter().all(|l| !l.starts_with("M109")),
            "M109 po zmianie bez zmiany temperatury: {:?}",
            &lines[i..i + 6]
        );
    }
}

#[test]
fn bambu_stats_count_emitted_flush_segments() {
    let fil_area = std::f64::consts::PI * 1.75f64.powi(2) / 4.0;
    let run = |tpl: &str, matrix: &str| {
        let set = [("toolchange_gcode", json!(tpl)), ("flush_volumes_matrix", json!(matrix))];
        let (r, cfg) = two_cubes("bambu.a1.0.4", &set, &[]);
        let changes = r.layers.len() as f64;
        (gcode::generate(&r, &cfg, &job()).stats.purge.nozzle_mm, changes)
    };
    // 50 mm³ < pół odcinka 135 mm³: odcinki zerowe – drukarka nic nie płucze.
    let (mm, _) = run("; F {flush_length_1} {flush_length_2}\nT{next_extruder}", "0, 50, 50, 0");
    assert_eq!(mm, 0.0);
    // Szablon z samą `flush_length`: cała długość.
    let (mm, changes) = run("; F {flush_length}\nT{next_extruder}", "0, 50, 50, 0");
    assert!((mm - changes * 50.0 / fil_area).abs() < 1.0, "{mm} {changes}");
}

#[test]
fn no_purge_into_objects_when_the_tower_does_not_fit() {
    let set = [
        ("flush_volumes_matrix", json!("0, 300, 300, 0")),
        ("flush_into_infill", json!(true)),
        ("prime_tower_width", json!(400)),
    ];
    let (r, _) = two_cubes("creality.k1.0.4", &set, &[]);
    assert!(r.warnings.iter().any(|w| w.contains("no room on the bed")), "{:?}", r.warnings);
    assert!(r.layers.iter().all(|l| l.paths.iter().all(|p| !p.purge && p.role != Role::WipeTower)));
}

#[test]
fn matrix_of_other_size_falls_back_with_warning() {
    // Macierz 3 × 3 przy 2 filamentach (np. po usunięciu filamentu) – numery nie pasują.
    let set = [("flush_volumes_matrix", json!("0, 400, 400, 400, 0, 400, 400, 400, 0"))];
    let (r, _) = two_cubes("creality.k1.0.4", &set, &[]);
    assert!(r.warnings.iter().any(|w| w.contains("purge volume matrix")), "{:?}", r.warnings);
    let (plain, _) = two_cubes("creality.k1.0.4", &[], &[]);
    assert!((tower_volume(&r) - tower_volume(&plain)).abs() / tower_volume(&plain) < 0.02);
}

#[test]
fn purge_outside_the_tower_goes_to_the_printer() {
    // Orca `purge_in_prime_tower` = 0: cała objętość z macierzy w G-code zmiany
    // (`flush_length`), na wieży tylko `prime_volume`, bez płukania w obiekty.
    let tc = ("toolchange_gcode", json!("; FLUSH {flush_length}\nT{next_extruder}"));
    let matrix = ("flush_volumes_matrix", json!("0, 400, 400, 0"));
    let set = [tc.clone(), matrix.clone(), ("purge_in_prime_tower", json!(false)), ("flush_into_infill", json!(true))];
    let (r, cfg) = two_cubes("creality.k1.0.4", &set, &[]);
    let (primed, _) = two_cubes("creality.k1.0.4", &[tc, ("flush_volumes_matrix", json!("0, 45, 45, 0"))], &[]);
    assert!((tower_volume(&r) - tower_volume(&primed)).abs() / tower_volume(&primed) < 0.02);
    assert!(r.layers.iter().flat_map(|l| &l.paths).all(|p| !p.purge));
    let out = gcode::generate(&r, &cfg, &job());
    let fil_area = std::f64::consts::PI * 1.75f64.powi(2) / 4.0;
    let flushes: Vec<f64> =
        out.text.lines().filter_map(|l| l.strip_prefix("; FLUSH ")).map(|v| v.parse().unwrap()).collect();
    assert!(!flushes.is_empty() && flushes.iter().all(|&f| (f - 400.0 / fil_area).abs() < 0.01), "{flushes:?}");
    // `grab_length`: drukarka płucze o 2,4 mm³ na mm mniej (Orca, Bambu H2/X2).
    let (r, cfg) = two_cubes(
        "creality.k1.0.4",
        &[set[0].clone(), set[1].clone(), set[2].clone(), ("grab_length", json!(10))],
        &[],
    );
    let out = gcode::generate(&r, &cfg, &job());
    let f: f64 = out.text.lines().find_map(|l| l.strip_prefix("; FLUSH ")).unwrap().parse().unwrap();
    assert!((f - 376.0 / fil_area).abs() < 0.01, "{f}");
}

#[test]
fn purge_outside_the_tower_warns_when_nothing_uses_flush_length() {
    // Slicer nie płucze – bez `flush_length` w G-code zmiany nic nie płucze dyszy.
    let matrix = ("flush_volumes_matrix", json!("0, 400, 400, 0"));
    let off = ("purge_in_prime_tower", json!(false));
    let mixes = |w: &[String]| w.iter().any(|w| w.contains("colours may mix"));
    let (r, cfg) = two_cubes(
        "creality.k1.0.4",
        &[("toolchange_gcode", json!("T{next_extruder}")), matrix.clone(), off.clone()],
        &[],
    );
    let out = gcode::generate(&r, &cfg, &job());
    assert!(mixes(&out.warnings), "{:?}", out.warnings);
    // G-code zmiany albo G-code końca filamentu z `flush_length` – bez ostrzeżenia.
    let tc = ("toolchange_gcode", json!("; FLUSH {flush_length}\nT{next_extruder}"));
    let (r, cfg) = two_cubes("creality.k1.0.4", &[tc, matrix.clone(), off.clone()], &[]);
    assert!(!mixes(&gcode::generate(&r, &cfg, &job()).warnings));
    let fend = ("filament_end_gcode", json!("PURGE L={flush_length}"));
    let (r, cfg) = two_cubes(
        "creality.k1.0.4",
        &[("toolchange_gcode", json!("T{next_extruder}")), fend, matrix.clone(), off.clone()],
        &[],
    );
    assert!(!mixes(&gcode::generate(&r, &cfg, &job()).warnings));
    // Płukanie na wieży – bez ostrzeżenia.
    let (r, cfg) = two_cubes("creality.k1.0.4", &[("toolchange_gcode", json!("T{next_extruder}")), matrix], &[]);
    assert!(!mixes(&gcode::generate(&r, &cfg, &job()).warnings));
}

#[test]
fn excluded_bed_area_is_avoided_by_the_tower() {
    // Wieża domyślnie przy tylnym prawym rogu stołu; obszar wykluczony zajmuje całą tylną część.
    let tower_box = |set: &[(&str, Value)]| {
        let (r, _) = two_cubes("creality.k1.0.4", set, &[]);
        let pts: Vec<(f64, f64)> = r
            .layers
            .iter()
            .flat_map(|l| &l.paths)
            .filter(|p| p.role == Role::WipeTower)
            .flat_map(|p| &p.points)
            .map(|p| (core_geom::unscaled(p.x), core_geom::unscaled(p.y)))
            .collect();
        (pts, r.warnings)
    };
    let area = ("bed_exclude_area", json!("0x130,220x130,220x220,0x220"));
    let (pts, warnings) = tower_box(&[area]);
    assert!(!pts.is_empty());
    assert!(pts.iter().all(|&(_, y)| y < 130.0), "wieża w obszarze wykluczonym");
    assert!(warnings.iter().all(|w| !w.contains("excluded")), "{warnings:?}");
    // Model na wykluczonym obszarze – ostrzeżenie.
    let (_, warnings) = tower_box(&[("bed_exclude_area", json!("0x0,60x0,60x100,0x100"))]);
    assert!(warnings.iter().any(|w| w.contains("excluded area")), "{warnings:?}");
}

#[test]
fn tower_extra_flow_and_spacing() {
    let matrix = ("flush_volumes_matrix", json!("0, 200, 200, 0"));
    let (plain, _) = two_cubes("creality.k1.0.4", std::slice::from_ref(&matrix), &[]);
    let set = [matrix, ("wipe_tower_extra_flow", json!(150)), ("wipe_tower_extra_spacing", json!(150))];
    let (wide, _) = two_cubes("creality.k1.0.4", &set, &[]);
    let lw = |r: &slicer::SliceResult| {
        r.layers[3].paths.iter().filter(|p| p.role == Role::WipeTower).map(|p| p.width).fold(0.0, f64::max)
    };
    assert!((lw(&wide) / lw(&plain) - 1.5).abs() < 0.01, "{} {}", lw(&wide), lw(&plain));
    // Ta sama objętość płukania (± zaokrąglenie do całych linii i obwód wieży).
    let (a, b) = (tower_volume(&plain), tower_volume(&wide));
    assert!((b / a - 1.0).abs() < 0.25, "{a} {b}");
}
