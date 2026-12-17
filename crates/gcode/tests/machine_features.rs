// SPDX-License-Identifier: AGPL-3.0-or-later
//! Funkcje drukarek przeniesione z OrcaSlicera: rodzaj nagrywania poklatkowego i zdjęcie
//! w najdalszym punkcie, wznawianie po zaniku zasilania, skan pierwszej warstwy (Bambu Lab),
//! wykrywanie oblepienia dyszy, wcześniejsze grzanie następnej dyszy, koszt godziny pracy,
//! masa wydruku (ruchomy stół), drukowalność filamentu w ekstruderze, granulat i nieobsługiwane
//! rodzaje drukarek.

use config::{Origin, PresetFile, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::Vec3;
use mesh::primitives::cuboid;
use serde_json::{Value, json};

fn library() -> PresetLibrary {
    let mut lib = PresetLibrary::new();
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
        assert!(lib.load_dir(&dir, Origin::System).is_empty());
    }
    // Drukarka z dwiema osobnymi dyszami.
    let idex: PresetFile = serde_json::from_value(json!({
        "schema": 1, "id": "test.idex", "type": "printer", "name": "Test IDEX",
        "inherits": "creality.k1.0.4",
        "settings": {"extruder_count": 2, "single_extruder_multi_material": false}
    }))
    .unwrap();
    lib.add(idex, None).unwrap();
    lib
}

fn config_with(printer: &str, set: &[(&str, Value)], second: &[(&str, Value)]) -> ResolvedConfig {
    let lib = library();
    let fils: &[&str] = if printer == "test.idex" {
        &["generic.filament.pla", "generic.filament.petg"]
    } else {
        &["generic.filament.pla"]
    };
    let mut sel = Selection::new(printer, fils, Some("generic.process.0.20.0.4"));
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: set.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        extruder: None,
    });
    if !second.is_empty() {
        sel.user_layers.push(UserLayer {
            label: "filament 2".into(),
            values: second.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            extruder: Some(1),
        });
    }
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

fn config(set: &[(&str, Value)]) -> ResolvedConfig {
    config_with("creality.k1.0.4", set, &[])
}

fn job() -> gcode::JobInfo {
    gcode::JobInfo { printer: "t".into(), filament: "t".into(), process: "t".into(), ..Default::default() }
}

/// Kostka 10 mm (50 warstw po 0.2 mm).
fn cube(cfg: &ResolvedConfig) -> (slicer::SliceResult, gcode::GcodeOutput) {
    let m = cuboid(Vec3::new(100.0, 100.0, 0.0), Vec3::new(10.0, 10.0, 10.0));
    let r = slicer::slice(&m, cfg).unwrap();
    let out = gcode::generate(&r, cfg, &job());
    (r, out)
}

/// Dwa bloki: pierwszy filamentem 1, drugi filamentem 2 (zmiana dyszy na każdej warstwie).
fn two_blocks(set: &[(&str, Value)], second: &[(&str, Value)]) -> (ResolvedConfig, gcode::GcodeOutput) {
    let cfg = config_with("test.idex", set, second);
    let mut set2 = set.to_vec();
    set2.push(("extruder", json!(2)));
    let cfg2 = config_with("test.idex", &set2, second);
    let a = cuboid(Vec3::new(40.0, 80.0, 0.0), Vec3::new(30.0, 30.0, 4.0));
    let b = cuboid(Vec3::new(100.0, 80.0, 0.0), Vec3::new(30.0, 30.0, 4.0));
    let objs = [
        slicer::SliceObject { mesh: &a, config: Some(&cfg), ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&cfg2), ranges: vec![], paint: None, layer_profile: None },
    ];
    let r = slicer::slice_objects(&objs, &cfg).unwrap();
    let out = gcode::generate(&r, &cfg, &job());
    (cfg, out)
}

fn count(text: &str, needle: &str) -> usize {
    text.lines().filter(|l| l.starts_with(needle)).count()
}

#[test]
fn power_loss_recovery_is_set_on_the_second_layer_and_disabled_at_the_end() {
    let (_, out) = cube(&config(&[("gcode_flavor", json!("bambu")), ("enable_power_loss_recovery", json!("enable"))]));
    assert_eq!(count(&out.text, "M1003 S1 ; set Power-loss Recovery"), 1);
    let on = out.text.find("M1003 S1").unwrap();
    let layer2 = out.text.match_indices(";LAYER_CHANGE").nth(1).unwrap().0;
    let layer3 = out.text.match_indices(";LAYER_CHANGE").nth(2).unwrap().0;
    assert!(on > layer2 && on < layer3, "na początku drugiej warstwy");
    let off = out.text.find("M1003 S0 ; set Power-loss Recovery").expect("wyłączenie po wydruku");
    assert!(off > out.text.rfind(";LAYER_CHANGE").unwrap());

    // Prusa ma własny power panic – jak w Orca bez polecenia.
    let (_, out) = cube(&config(&[("gcode_flavor", json!("prusa")), ("enable_power_loss_recovery", json!("enable"))]));
    assert!(!out.text.contains("M413"));
    // Marlin 2: M413; „wyłącz” – bez wyłączenia na końcu; ustawienie drukarki – nic.
    let (_, out) =
        cube(&config(&[("gcode_flavor", json!("marlin2")), ("enable_power_loss_recovery", json!("disable"))]));
    assert_eq!(count(&out.text, "M413 S0 ; set Power-loss Recovery"), 1);
    let (_, out) = cube(&config(&[("gcode_flavor", json!("marlin2"))]));
    assert!(!out.text.contains("M413"));
    // Klipper nie ma takiego polecenia (Orca: tylko Bambu Lab i Marlin 2).
    let (_, out) = cube(&config(&[("enable_power_loss_recovery", json!("enable"))]));
    assert!(!out.text.contains("M413") && !out.text.contains("M1003"));
}

#[test]
fn bambu_scans_the_first_layer_before_the_second() {
    let (_, out) = cube(&config(&[("gcode_flavor", json!("bambu")), ("scan_first_layer", json!(true))]));
    assert_eq!(count(&out.text, "M976 S1 P1 ; scan model before printing 2nd layer"), 1);
    let at = out.text.find("M976 S1 P1").unwrap();
    assert!(out.text[at..].starts_with("M976 S1 P1 ; scan model before printing 2nd layer\nM400 P100\n"));
    // Inne drukarki nie znają `M976`.
    let (_, out) = cube(&config(&[("scan_first_layer", json!(true))]));
    assert!(!out.text.contains("M976"));
}

#[test]
fn timelapse_type_drives_bambu_snapshots_and_template_variable() {
    let tl = ("time_lapse_gcode", json!("; TL {timelapse_type}"));
    let bambu = ("gcode_flavor", json!("bambu"));
    // Bez nagrywania (domyślnie): Bambu Lab nie dostaje G-code zdjęć.
    let (r, out) = cube(&config(&[bambu.clone(), tl.clone()]));
    assert_eq!(count(&out.text, "; TL"), 0);
    let (_, out2) = cube(&config(&[bambu.clone(), tl.clone(), ("timelapse_type", json!("traditional"))]));
    assert_eq!(count(&out2.text, "; TL 0"), r.layers.len());
    // Płynne bez wieży czyszczącej – ostrzeżenie jak w Orca.
    let (_, out3) =
        cube(&config(&[bambu, tl, ("timelapse_type", json!("smooth")), ("enable_prime_tower", json!(false))]));
    assert_eq!(count(&out3.text, "; TL 1"), r.layers.len());
    assert!(out3.warnings.iter().any(|w| w.contains("prime tower")), "{:?}", out3.warnings);
    // Inne drukarki: G-code zdjęcia jak dotąd, zmienna −1 bez nagrywania.
    let (_, out4) = cube(&config(&[("time_lapse_gcode", json!("; TL {timelapse_type}"))]));
    assert_eq!(count(&out4.text, "; TL -1"), r.layers.len());
}

#[test]
fn farthest_point_timelapse_takes_the_photo_while_printing() {
    let set = [
        ("time_lapse_gcode", json!("; SNAP {timelapse_inline_photo} {farthest_point_timelapse_enabled}")),
        ("timelapse_type", json!("traditional")),
        ("farthest_point_timelapse", json!(true)),
        ("kinematics", json!("corexy")),
        ("gcode_flavor", json!("bambu")),
    ];
    let (r, out) = cube(&config(&set));
    assert_eq!(count(&out.text, "; SNAP true true"), r.layers.len(), "zdjęcie w trakcie ekstruzji na każdej warstwie");
    // Zdjęcie po ekstruzji w najdalszym punkcie (110, 110), nie na początku warstwy.
    let lines: Vec<&str> = out.text.lines().collect();
    for (i, _) in lines.iter().enumerate().filter(|(_, l)| l.starts_with("; SNAP")) {
        let prev =
            lines[..i].iter().rev().find(|l| l.starts_with("G1 ") || l.starts_with("G2 ") || l.starts_with("G3 "));
        assert!(prev.is_some_and(|l| l.contains(" E")), "przed zdjęciem ekstruzja: {prev:?}");
    }
    // Drukarka z ruchomym stołem (Orca `psI3`) – zwykłe zdjęcie.
    let mut set2 = set.to_vec();
    set2[3] = ("kinematics", json!("cartesian"));
    let (_, out) = cube(&config(&set2));
    assert_eq!(count(&out.text, "; SNAP false false"), r.layers.len());
    // Inne firmware – zdjęcie w trakcie ściany bez odjazdu byłoby niebezpieczne: zwykłe zdjęcie.
    let mut set3 = set.to_vec();
    set3[4] = ("gcode_flavor", json!("klipper"));
    let (_, out) = cube(&config(&set3));
    assert_eq!(count(&out.text, "; SNAP false false"), r.layers.len());
}

#[test]
fn clumping_detection_gcode_runs_once_per_layer() {
    let set = [
        ("enable_wrapping_detection", json!(true)),
        (
            "wrapping_detection_gcode",
            json!("; WRAP {layer_num} {most_used_physical_extruder_id} {curr_physical_extruder_id}"),
        ),
    ];
    let (r, out) = cube(&config(&set));
    assert_eq!(count(&out.text, "; WRAP"), r.layers.len());
    assert!(out.text.contains("; WRAP 0 0 0") && out.text.contains("; WRAP 1 0 0"));
    // Wyłączone – bez G-code.
    let (_, out) = cube(&config(&set[1..]));
    assert_eq!(count(&out.text, "; WRAP"), 0);
}

#[test]
fn clumping_detection_area_warns_about_objects_on_it() {
    let set =
        [("enable_wrapping_detection", json!(true)), ("wrapping_exclude_area", json!("95x95,105x95,105x105,95x105"))];
    let (r, _) = cube(&config(&set));
    assert!(r.warnings.iter().any(|w| w.contains("clumping detection area")), "{:?}", r.warnings);
    let far = [("enable_wrapping_detection", json!(true)), ("wrapping_exclude_area", json!("0x0,10x0,10x10,0x10"))];
    let (r, _) = cube(&config(&far));
    assert!(!r.warnings.iter().any(|w| w.contains("clumping detection area")));
}

#[test]
fn head_wrap_zone_variable_reports_first_layer_overlap() {
    let tpl = ("start_gcode", json!("; ZONE {in_head_wrap_detect_zone}"));
    let (_, out) = cube(&config(&[tpl.clone(), ("head_wrap_detect_zone", json!("105x105,200x105,200x200,105x200"))]));
    assert!(out.text.contains("; ZONE true"));
    let (_, out) = cube(&config(&[tpl, ("head_wrap_detect_zone", json!("150x150,200x150,200x200,150x200"))]));
    assert!(out.text.contains("; ZONE false"));
}

#[test]
fn next_nozzle_is_preheated_before_the_tool_change() {
    let ooze =
        [("ooze_prevention", json!(true)), ("standby_temperature_delta", json!(-40)), ("preheat_time", json!(30))];
    let (cfg, out) = two_blocks(&ooze, &[]);
    let t1 = cfg.get_for("nozzle_temperature", 1).unwrap().value.as_f64().unwrap() as i64;
    let t1_first = cfg.get_for("nozzle_temperature_initial_layer", 1).unwrap().value.as_f64().unwrap() as i64;
    let lines: Vec<&str> = out.text.lines().collect();
    let pre: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].contains("; preheat T1 time:")).collect();
    assert!(!pre.is_empty(), "wcześniejsze grzanie dyszy 2");
    for &i in &pre {
        // Grzanie przed `T1`, z temperaturą pierwszej warstwy albo zwykłą, czas ≈ 30 s.
        let next_t = lines[i..].iter().position(|l| l.trim() == "T1" || l.trim() == "T0").map(|k| lines[i + k]);
        assert_eq!(next_t, Some("T1"), "przed zmianą na T1");
        assert!(
            lines[i].starts_with(&format!("M104 S{t1} T1")) || lines[i].starts_with(&format!("M104 S{t1_first} T1")),
            "{}",
            lines[i]
        );
        let secs: i64 = lines[i].rsplit("time: ").next().unwrap().trim_end_matches('s').parse().unwrap();
        assert!((20..=40).contains(&secs), "{}", lines[i]);
    }
    // Czuwanie dyszy poza oknem grzania (zmiana z niej dawniej niż 30 s temu) zostaje.
    assert!(out.text.contains("; standby (ooze prevention)"));
    // Wyłączone (0 s) albo bez zapobiegania wyciekom – bez wstawek.
    let (_, out) = two_blocks(&[("ooze_prevention", json!(true)), ("preheat_time", json!(0))], &[]);
    assert!(!out.text.contains("; preheat T"));
    let (_, out) = two_blocks(&[("preheat_time", json!(30))], &[]);
    assert!(!out.text.contains("; preheat T"));
    // Prusa XL: `M104.1` z czasem do użycia, w krokach.
    let xl = [
        ("ooze_prevention", json!(true)),
        ("preheat_time", json!(30)),
        ("preheat_steps", json!(3)),
        ("printer_notes", json!("PRINTER_VENDOR_PRUSA3D\nPRINTER_MODEL_XL")),
    ];
    let (_, out) = two_blocks(&xl, &[]);
    let steps: Vec<&str> = out.text.lines().filter(|l| l.starts_with("M104.1 T1 P")).collect();
    assert!(steps.len() >= 3, "{steps:?}");
}

#[test]
fn filament_marked_not_printable_in_its_extruder_warns() {
    let (_, out) = two_blocks(&[], &[("filament_printable", json!(1))]);
    assert!(
        out.warnings.iter().any(|w| w.contains("Filament 2 cannot be printed by extruder 2")),
        "{:?}",
        out.warnings
    );
    let (_, out) = two_blocks(&[], &[]);
    assert!(!out.warnings.iter().any(|w| w.contains("cannot be printed by extruder")));
}

#[test]
fn printer_time_cost_is_added_to_the_total_cost() {
    let (_, plain) = cube(&config(&[("filament_cost", json!(20))]));
    let (_, timed) = cube(&config(&[("filament_cost", json!(20)), ("time_cost", json!(3.6))]));
    let expected = 3.6 * timed.stats.time_s / 3600.0;
    assert!((timed.stats.time_cost - expected).abs() < 1e-9);
    assert!((timed.stats.cost - plain.stats.cost - expected).abs() < 1e-6);
    // Stopka: koszt filamentu bez czasu pracy.
    let line =
        |o: &gcode::GcodeOutput| o.text.lines().find(|l| l.starts_with("; total filament cost")).unwrap().to_string();
    assert_eq!(line(&plain), line(&timed));
}

#[test]
fn moving_bed_mass_limits_y_acceleration_in_layer_change_gcode() {
    let set = [
        (
            "layer_change_gcode",
            json!("; MASS {curr_y_acceleration_limit} {curr_accumulated_mass > 0} {previous_layer_mass >= 0}"),
        ),
        ("machine_max_force_Y", json!(20)),
        ("machine_bed_mass_Y", json!(1000)),
        ("machine_max_acceleration_y", json!(20000)),
    ];
    let (_, out) = cube(&config(&set));
    let masses: Vec<&str> = out.text.lines().filter(|l| l.starts_with("; MASS")).collect();
    // Pierwsza warstwa: nic jeszcze nie wydrukowano – limit maszyny; potem F / (m_stołu + m_wydruku).
    assert!(masses[0].starts_with("; MASS 20000 false"), "{}", masses[0]);
    let last: f64 = masses.last().unwrap().split_whitespace().nth(2).unwrap().parse().unwrap();
    assert!(last < 20000.0 && last > 19000.0, "{last}");
    // Masa ponad dopuszczalną – ostrzeżenie.
    let (_, out) = cube(&config(&[("machine_max_printed_mass", json!(0.5))]));
    assert!(out.warnings.iter().any(|w| w.contains("more than the printer allows")), "{:?}", out.warnings);
}

#[test]
fn pellet_printer_uses_the_flow_coefficient_as_filament_area() {
    let (_, plain) = cube(&config(&[]));
    // k = π·d²/4 dla d = 1.75 mm – ta sama objętość co zwykły filament.
    let k = std::f64::consts::PI * 1.75 * 1.75 / 4.0;
    let (_, same) = cube(&config(&[("pellet_modded_printer", json!(true)), ("pellet_flow_coefficient", json!(k))]));
    assert!((same.stats.filament_mm - plain.stats.filament_mm).abs() / plain.stats.filament_mm < 1e-3);
    // Połowa współczynnika – dwa razy więcej „filamentu” na tę samą objętość.
    let (_, half) =
        cube(&config(&[("pellet_modded_printer", json!(true)), ("pellet_flow_coefficient", json!(k / 2.0))]));
    assert!((half.stats.filament_mm / plain.stats.filament_mm - 2.0).abs() < 0.01);
    // Bez drukarki na granulat współczynnik nie działa.
    let (_, off) = cube(&config(&[("pellet_flow_coefficient", json!(k / 2.0))]));
    assert!((off.stats.filament_mm - plain.stats.filament_mm).abs() < 1e-6);
}

#[test]
fn unsupported_printer_types_warn() {
    let (_, out) = cube(&config(&[("belt_printer", json!(true))]));
    assert!(out.warnings.iter().any(|w| w.contains("Belt printers are not supported")));
    let (_, out) =
        cube(&config(&[("support_parallel_printheads", json!(true)), ("parallel_printheads_count", json!(4))]));
    assert!(out.warnings.iter().any(|w| w.contains("Parallel printheads are not supported")));
    let (_, out) = cube(&config(&[]));
    assert!(!out.warnings.iter().any(|w| w.contains("not supported")));
}

#[test]
fn exclude_object_outline_follows_the_tolerance() {
    let set = [("label_objects", json!(true))];
    let cfg = config(&set);
    let m = mesh::primitives::cylinder((100.0, 100.0), 10.0, 5.0, 64);
    let r = slicer::slice(&m, &cfg).unwrap();
    let job = gcode::JobInfo { objects: vec![gcode::objects::ObjectInfo::from_mesh("c", &m)], ..job() };
    let define = |cfg: &ResolvedConfig| {
        let out = gcode::generate(&r, cfg, &job);
        let l = out.text.lines().find(|l| l.starts_with("EXCLUDE_OBJECT_DEFINE")).unwrap().to_string();
        l.matches("],[").count() + 1
    };
    let fine = define(&config(&[set[0].clone(), ("exclude_object_tolerance", json!(0))]));
    let coarse = define(&config(&[set[0].clone(), ("exclude_object_tolerance", json!(1))]));
    assert!(coarse < fine, "{coarse} < {fine}");
}
