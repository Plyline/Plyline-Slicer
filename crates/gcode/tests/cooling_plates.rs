// SPDX-License-Identifier: AGPL-3.0-or-later
//! Płyta stołu (`curr_bed_type`, temperatury płyt), wentylator wg czasu warstwy i szczególnych
//! linii, szczegóły retrakcji i ostrzeżenia o dyszy / temperaturach filamentu (jak OrcaSlicer).

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::{Point, scaled};
use serde_json::{Value, json};
use slicer::{ExtrusionPath, LayerToolpaths, Role, SliceResult};

const K1: &str = "creality.k1.0.4";

/// Konfiguracja z `set` dla wszystkich i `per[e]` tylko dla filamentu `e`.
fn config(filaments: &[&str], set: &[(&str, Value)], per: &[&[(&str, Value)]]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    let mut sel = Selection::new(K1, filaments, Some("generic.process.0.20.0.4"));
    let values = |s: &[(&str, Value)]| s.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    let mut base = vec![
        ("start_gcode", json!("")),
        ("end_gcode", json!("")),
        ("enable_arc_fitting", json!(false)),
        ("fan_speedup_time", json!(0)),
    ];
    base.extend(set.iter().cloned());
    sel.user_layers.push(UserLayer { label: "test".into(), values: values(&base), extruder: None });
    for (e, s) in per.iter().enumerate() {
        sel.user_layers.push(UserLayer { label: format!("test {e}"), values: values(s), extruder: Some(e) });
    }
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

fn path(role: Role, pts: &[(f64, f64)], extruder: usize) -> ExtrusionPath {
    let pts = pts.iter().map(|&(x, y)| Point::new(scaled(x), scaled(y))).collect();
    let mut p = ExtrusionPath::new(role, pts, false, 0.45, 0.2);
    p.extruder = extruder;
    p
}

fn layers(per_layer: Vec<Vec<ExtrusionPath>>) -> SliceResult {
    SliceResult {
        layers: per_layer
            .into_iter()
            .enumerate()
            .map(|(i, paths)| LayerToolpaths {
                index: i,
                z: 0.2 * (i + 1) as f64,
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

/// `n` warstw: jedna ściana 40 mm (filament 0).
fn walls(n: usize) -> SliceResult {
    layers((0..n).map(|_| vec![path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0)]).collect())
}

fn generate(r: &SliceResult, cfg: &ResolvedConfig) -> gcode::GcodeOutput {
    gcode::generate(r, cfg, &gcode::JobInfo::default())
}

fn footer(text: &str, key: &str) -> String {
    let prefix = format!("; {key} = ");
    text.lines().find_map(|l| l.strip_prefix(&prefix)).unwrap_or_default().to_string()
}

fn fans(text: &str) -> Vec<String> {
    text.lines().filter(|l| l.starts_with("M106 S") || *l == "M107").map(str::to_string).collect()
}

#[test]
fn plate_type_selects_the_bed_temperature() {
    let plate = [
        ("cool_plate_temp", json!(40)),
        ("cool_plate_temp_initial_layer", json!(45)),
        ("bed_temperature", json!(60)),
        ("bed_temperature_initial_layer", json!(65)),
        (
            "layer_change_gcode",
            json!(";PLATE {curr_bed_type} {bed_temperature[0]} {bed_temperature_initial_layer_single}"),
        ),
    ];
    // Drukarka bez wyboru płyty: zawsze `bed_temperature`.
    let cfg = config(
        &["generic.filament.pla"],
        &[plate.to_vec(), vec![("curr_bed_type", json!("cool_plate"))]].concat(),
        &[],
    );
    let out = generate(&walls(3), &cfg);
    assert_eq!(footer(&out.text, "bed_temperature"), "60");
    assert_eq!(footer(&out.text, "first_layer_bed_temperature"), "65");
    assert!(out.text.contains(";PLATE Cool Plate 60 65"));
    // Z wyborem płyty: temperatury płyty Cool Plate.
    let multi =
        [plate.to_vec(), vec![("support_multi_bed_types", json!(true)), ("curr_bed_type", json!("cool_plate"))]]
            .concat();
    let out = generate(&walls(3), &config(&["generic.filament.pla"], &multi, &[]));
    assert_eq!(footer(&out.text, "bed_temperature"), "40");
    assert_eq!(footer(&out.text, "first_layer_bed_temperature"), "45");
    assert!(out.text.contains(";PLATE Cool Plate 40 45"), "{}", out.text);
    assert!(out.text.lines().any(|l| l == "M140 S40"), "second layer bed temperature");
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    // Płyty bez własnej temperatury = `bed_temperature` (formuła domyślna).
    let eng =
        [plate.to_vec(), vec![("support_multi_bed_types", json!(true)), ("curr_bed_type", json!("engineering_plate"))]]
            .concat();
    let out = generate(&walls(2), &config(&["generic.filament.pla"], &eng, &[]));
    assert_eq!(footer(&out.text, "first_layer_bed_temperature"), "65");
    // 0 = filament nie nadaje się na płytę: ostrzeżenie i `bed_temperature`.
    let zero =
        [multi.clone(), vec![("cool_plate_temp", json!(0)), ("cool_plate_temp_initial_layer", json!(0))]].concat();
    let out = generate(&walls(2), &config(&["generic.filament.pla"], &zero, &[]));
    assert_eq!(footer(&out.text, "bed_temperature"), "60");
    assert!(out.warnings.iter().any(|w| w.contains("does not support the Cool Plate")), "{:?}", out.warnings);
}

#[test]
fn bed_temperature_by_highest_first_layer_filament() {
    let r = layers(vec![
        vec![
            path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0),
            path(Role::OuterWall, &[(100.0, 110.0), (140.0, 110.0)], 1),
        ],
        vec![path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0)],
    ]);
    let fils = ["generic.filament.pla", "generic.filament.petg"];
    let per: [&[(&str, Value)]; 2] = [
        &[("bed_temperature", json!(55)), ("bed_temperature_initial_layer", json!(60))],
        &[("bed_temperature", json!(75)), ("bed_temperature_initial_layer", json!(80))],
    ];
    let out = generate(&r, &config(&fils, &[], &per));
    assert_eq!(footer(&out.text, "first_layer_bed_temperature"), "60");
    let out = generate(&r, &config(&fils, &[("bed_temperature_formula", json!("by_highest_temp"))], &per));
    assert_eq!(footer(&out.text, "first_layer_bed_temperature"), "80");
    assert_eq!(footer(&out.text, "bed_temperature"), "75");
    assert_eq!(out.bed_temps, (75, 80));
    // Metadane pakietu Bambu – ta sama temperatura co w G-code.
    let cfg = config(&fils, &[("bed_temperature_formula", json!("by_highest_temp"))], &per);
    let meta = gcode::package::PlateMeta::new(&cfg, &out, &gcode::JobInfo::default());
    assert_eq!((meta.bed_temperature, meta.bed_temperature_initial), (75.0, 80.0));
}

#[test]
fn plate_temperature_with_only_one_layer_value() {
    let set = [
        ("support_multi_bed_types", json!(true)),
        ("curr_bed_type", json!("supertack_plate")),
        ("supertack_plate_temp", json!(0)),
        ("supertack_plate_temp_initial_layer", json!(50)),
        ("bed_temperature", json!(60)),
    ];
    let out = generate(&walls(2), &config(&["generic.filament.pla"], &set, &[]));
    assert_eq!(out.bed_temps, (50, 50));
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
}

#[test]
fn fan_follows_layer_time_and_ramps_up() {
    // Ściana 40 mm przy 40 mm/s ≈ 1 s na warstwę: poniżej `slow_down_layer_time` maks.,
    // między progami interpolacja, powyżej min.
    let base = [
        ("fan_min_speed", json!(20)),
        ("fan_max_speed", json!(80)),
        ("outer_wall_speed", json!(40)),
        ("initial_layer_speed", json!(40)),
        ("disable_fan_first_layers", json!(0)),
        ("slow_down_layer_time", json!(0)),
    ];
    let fan = |extra: &[(&str, Value)]| {
        let cfg = config(&["generic.filament.pla"], &[base.to_vec(), extra.to_vec()].concat(), &[]);
        let out = generate(&walls(4), &cfg);
        (fans(&out.text), out.layer_slowdown.iter().map(|l| l.fan).collect::<Vec<_>>())
    };
    // Czas warstwy daleko poniżej `fan_cooling_layer_time` – prawie maks.
    let (_, f) = fan(&[("fan_cooling_layer_time", json!(1000))]);
    assert!(f[1] > 75.0 && f[1] <= 80.0, "{f:?}");
    // Czas warstwy w połowie między progami – w połowie między maks. i min.
    let t = generate(&walls(4), &config(&["generic.filament.pla"], &base, &[])).layer_slowdown[1].time_unslowed_s;
    let (_, f) = fan(&[("fan_cooling_layer_time", json!(2.0 * t))]);
    assert!((f[1] - 50.0).abs() <= 1.0, "{f:?}");
    // Powyżej progu – min.; bez `reduce_fan_stop_start_freq` – wyłączony.
    let (_, f) = fan(&[("fan_cooling_layer_time", json!(0.1))]);
    assert_eq!(f[1], 20.0);
    let (cmds, f) = fan(&[("fan_cooling_layer_time", json!(0.1)), ("reduce_fan_stop_start_freq", json!(false))]);
    assert_eq!(f[1], 0.0);
    assert!(!cmds.iter().any(|c| c.starts_with("M106")), "{cmds:?}");
    // Narastanie do warstwy 4: 1/4, 2/4, 3/4, pełny.
    let (_, f) = fan(&[("fan_cooling_layer_time", json!(0.1)), ("full_fan_speed_layer", json!(4))]);
    assert_eq!(f, [5.0, 10.0, 15.0, 20.0]);
    // Bez `fan_cooling_layer_time` (stare presety) – jak dotąd: maks. poniżej
    // `slow_down_layer_time`, inaczej min.
    let old = |slow: f64| {
        let set = [&base[..4], &[("slow_down_layer_time", json!(slow)), ("slow_down_min_speed", json!(1000))]].concat();
        generate(&walls(3), &config(&["generic.filament.pla"], &set, &[])).layer_slowdown[1].fan
    };
    assert_eq!(old(1000.0), 80.0);
    assert_eq!(old(0.01), 20.0);
}

#[test]
fn fan_uses_the_layer_minimum_time_of_all_filaments() {
    // Dwa filamenty: minimalny czas warstwy 1000 s (B) – warstwa krótka także dla A (0.01 s).
    let r = layers(
        (0..2)
            .map(|_| {
                vec![
                    path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0),
                    path(Role::OuterWall, &[(100.0, 110.0), (140.0, 110.0)], 1),
                ]
            })
            .collect(),
    );
    let common = [("fan_min_speed", json!(20)), ("fan_max_speed", json!(80)), ("disable_fan_first_layers", json!(0))];
    let per: [&[(&str, Value)]; 2] = [
        &[("slow_down_layer_time", json!(0.01)), ("fan_cooling_layer_time", json!(0.01))],
        &[("slow_down_layer_time", json!(1000)), ("fan_cooling_layer_time", json!(1000)), ("fan_max_speed", json!(50))],
    ];
    let set =
        [common.to_vec(), vec![("single_extruder_multi_material", json!(true)), ("enable_prime_tower", json!(false))]]
            .concat();
    let out = generate(&r, &config(&["generic.filament.pla", "generic.filament.pla"], &set, &per));
    let first_fan = out.text.lines().find(|l| l.starts_with("M106 S")).map(str::to_string);
    assert_eq!(first_fan.as_deref(), Some("M106 S204"), "filament A at its maximum on a slowed layer");
}

#[test]
fn special_line_fans_and_kickstart() {
    let r = layers(
        (0..2)
            .map(|_| {
                vec![
                    path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0),
                    path(Role::SupportInterface, &[(100.0, 120.0), (140.0, 120.0)], 0),
                    path(Role::InternalBridgeInfill, &[(100.0, 130.0), (140.0, 130.0)], 0),
                    path(Role::Ironing, &[(100.0, 140.0), (140.0, 140.0)], 0),
                ]
            })
            .collect(),
    );
    let base = [
        ("fan_min_speed", json!(40)),
        ("fan_max_speed", json!(40)),
        ("overhang_fan_speed", json!(100)),
        ("disable_fan_first_layers", json!(1)),
        ("slow_down_layer_time", json!(0)),
    ];
    // Domyślnie: mosty wewnętrzne jak nawisy, reszta bez zmiany.
    let out = generate(&r, &config(&["generic.filament.pla"], &base, &[]));
    assert_eq!(fans(&out.text), ["M107", "M106 S102", "M106 S255", "M106 S102", "M107"]);
    let set = [
        base.to_vec(),
        vec![
            ("support_material_interface_fan_speed", json!(0)),
            ("internal_bridge_fan_speed", json!(60)),
            ("ironing_fan_speed", json!(20)),
        ],
    ]
    .concat();
    let out = generate(&r, &config(&["generic.filament.pla"], &set, &[]));
    assert_eq!(fans(&out.text), ["M107", "M106 S102", "M107", "M106 S153", "M106 S51", "M106 S102", "M107"]);
    // Bez wentylatora nawisów – mosty wewnętrzne bez zmiany.
    let off = [base.to_vec(), vec![("enable_overhang_bridge_fan", json!(false))]].concat();
    let out = generate(&r, &config(&["generic.filament.pla"], &off, &[]));
    assert_eq!(fans(&out.text), ["M107", "M106 S102", "M107"]);
    // Rozruch: 100% i docelowa prędkość po 0.5 s ruchów.
    let kick =
        [base.to_vec(), vec![("fan_kickstart", json!(0.5)), ("enable_overhang_bridge_fan", json!(false))]].concat();
    let out = generate(&r, &config(&["generic.filament.pla"], &kick, &[]));
    let lines: Vec<&str> = out.text.lines().collect();
    let k = lines.iter().position(|l| *l == "M106 S255").expect("kick-start");
    let target = k + lines[k..].iter().position(|l| *l == "M106 S102").expect("target speed after the kick-start");
    assert!(
        lines[k..target].iter().any(|l| l.starts_with("G1 X") || l.starts_with("G0 X")),
        "{:?}",
        &lines[k..=target]
    );
}

/// Czas ruchów [s] (bez przyspieszeń) między wierszami `a` i `b` G-code.
fn move_time(lines: &[&str], a: usize, b: usize) -> f64 {
    let (mut x, mut y, mut f) = (f64::NAN, f64::NAN, 0.0);
    let mut t = 0.0;
    for (i, l) in lines.iter().enumerate().take(b) {
        let w: Vec<&str> = l.split(';').next().unwrap().split_whitespace().collect();
        if w.first().is_none_or(|g| *g != "G0" && *g != "G1") {
            continue;
        }
        let get = |k: char| w.iter().find_map(|s| s.strip_prefix(k).and_then(|v| v.parse::<f64>().ok()));
        if let Some(v) = get('F') {
            f = v / 60.0;
        }
        let (nx, ny) = (get('X').unwrap_or(x), get('Y').unwrap_or(y));
        if i >= a && x.is_finite() && f > 0.0 {
            t += ((nx - x).powi(2) + (ny - y).powi(2)).sqrt() / f;
        }
        (x, y) = (nx, ny);
    }
    t
}

#[test]
fn kickstart_length_and_overhang_leads() {
    // Długa ściana, potem most: wentylator nawisów 2 s wcześniej, rozruch 1 s × (100% − 40%).
    let wall = |y: f64| path(Role::OuterWall, &[(20.0, y), (220.0, y)], 0);
    let r = layers(vec![
        vec![wall(100.0)],
        vec![wall(100.0), path(Role::BridgeInfill, &[(20.0, 110.0), (220.0, 110.0)], 0), wall(120.0)],
    ]);
    let set = [
        ("fan_min_speed", json!(40)),
        ("fan_max_speed", json!(40)),
        ("overhang_fan_speed", json!(90)),
        ("disable_fan_first_layers", json!(1)),
        ("slow_down_layer_time", json!(0)),
        ("outer_wall_speed", json!(50)),
        ("bridge_speed", json!(50)),
        ("fan_speedup_time", json!(2)),
        ("fan_kickstart", json!(1)),
    ];
    let out = generate(&r, &config(&["generic.filament.pla"], &set, &[]));
    let lines: Vec<&str> = out.text.lines().collect();
    // Warstwa 1: start z 0 do 40% – rozruch co najmniej 0.4 s
    let k = lines.iter().position(|l| *l == "M106 S255").unwrap();
    let t = k + lines[k..].iter().position(|l| *l == "M106 S102").unwrap();
    // (docelowa prędkość po ruchu, w którym mija czas rozruchu – tu przejazd 1 s)
    assert!(move_time(&lines, k, t) >= 0.4 - 1e-6, "{}", move_time(&lines, k, t));
    // Most: 255 przesunięte o 2 s, docelowe 229 po 1 s × 50/100 = 0.5 s – w wyprzedzeniu.
    let k2 = k
        + 1
        + lines[k + 1..].iter().position(|l| *l == "M106 S255").unwrap_or_else(|| panic!("{}", lines[k..].join("\n")));
    let t2 = k2
        + lines[k2..]
            .iter()
            .position(|l| *l == "M106 S229")
            .unwrap_or_else(|| panic!("{}", lines[k2 - 5..].join("\n")));
    assert!((move_time(&lines, k2, t2) - 0.5).abs() < 0.05, "{}", move_time(&lines, k2, t2));
    let bridge = lines.iter().position(|l| *l == ";TYPE:Bridge infill").unwrap();
    assert!(t2 < bridge && (move_time(&lines, k2, bridge) - 2.0).abs() < 0.1, "{}", move_time(&lines, k2, bridge));
    // Długi rozruch kończy się w ścianie przed mostem: wyprzedzenie mostu i tak sięga 2 s wstecz,
    // a docelowy poziom rozruchu za nim jest usuwany (nie obniża wentylatora przed mostem).
    let long = [&set[..], &[("fan_kickstart", json!(10))]].concat();
    let out = generate(&r, &config(&["generic.filament.pla"], &long, &[]));
    let lines: Vec<&str> = out.text.lines().collect();
    let bridge = lines.iter().position(|l| *l == ";TYPE:Bridge infill").unwrap();
    let up = lines[..bridge].iter().rposition(|l| l.starts_with("M106 S")).unwrap();
    assert_eq!(lines[up], "M106 S255");
    assert!((move_time(&lines, up, bridge) - 2.0).abs() < 0.1, "{}", move_time(&lines, up, bridge));
    assert!(!lines[up..bridge].iter().any(|l| l.starts_with("M106 S1")), "{:?}", &lines[up..bridge]);
    // Podniesienie o mniej niż 10% (bez wyprzedzenia) – bez rozruchu.
    let small = [&set[..], &[("fan_speedup_time", json!(0)), ("overhang_fan_speed", json!(45))]].concat();
    let cmds = fans(&generate(&r, &config(&["generic.filament.pla"], &small, &[])).text);
    assert_eq!(cmds.iter().filter(|c| *c == "M106 S255").count(), 1, "{cmds:?}");
    assert!(cmds.contains(&"M106 S115".to_string()), "{cmds:?}");
}

#[test]
fn outer_walls_not_slowed_and_gradual_first_layers() {
    let r = layers(
        (0..4)
            .map(|_| {
                vec![
                    path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0),
                    path(Role::InnerWall, &[(100.0, 110.0), (140.0, 110.0)], 0),
                ]
            })
            .collect(),
    );
    let base = [
        ("outer_wall_speed", json!(100)),
        ("inner_wall_speed", json!(100)),
        ("initial_layer_speed", json!(20)),
        ("slow_down_layer_time", json!(10)),
        ("slow_down_min_speed", json!(1)),
    ];
    let speeds = |extra: &[(&str, Value)]| {
        let cfg = config(&["generic.filament.pla"], &[base.to_vec(), extra.to_vec()].concat(), &[]);
        generate(&r, &cfg).path_speeds
    };
    let s = speeds(&[]);
    assert!(s[2][0] < 20.0 && s[2][1] < 20.0, "{s:?}");
    let s = speeds(&[("dont_slow_down_outer_wall", json!(true))]);
    assert_eq!(s[2][0], 100.0);
    let both = speeds(&[]);
    assert!(s[2][1] < both[2][1], "the rest is slowed down more: {s:?}");
    // Stopniowe przyspieszanie: warstwa 1 z 4 – 20 + (100 − 20) / 4.
    let s = speeds(&[("slow_down_layer_time", json!(0)), ("slow_down_layers", json!(4))]);
    assert_eq!(s.iter().map(|l| l[0]).collect::<Vec<_>>(), [20.0, 40.0, 60.0, 80.0]);
}

#[test]
fn restart_extra_and_firmware_retraction() {
    // Przejazd między ścianami z retrakcją 0.8 mm.
    let r = layers(vec![vec![
        path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0),
        path(Role::OuterWall, &[(100.0, 150.0), (140.0, 150.0)], 0),
    ]]);
    let set = [("retraction_length", json!(0.8)), ("retract_restart_extra", json!(0.2)), ("wipe", json!(false))];
    let text = generate(&r, &config(&["generic.filament.pla"], &set, &[])).text;
    assert!(text.lines().any(|l| l.starts_with("G1 E-0.8 ")), "{text}");
    assert!(text.lines().any(|l| l.starts_with("G1 E1 ")), "deretraction with the extra length");
    let fw = [set.to_vec(), vec![("use_firmware_retraction", json!(true))]].concat();
    let text = generate(&r, &config(&["generic.filament.pla"], &fw, &[])).text;
    assert!(text.contains("G10 ; retract") && text.contains("G11 ; unretract"));
    assert!(!text.lines().any(|l| l.starts_with("G1 E-")), "no E retraction with firmware retraction");
}

#[test]
fn tool_change_retraction_with_separate_nozzles() {
    let r = layers(vec![vec![
        path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0),
        path(Role::OuterWall, &[(100.0, 110.0), (140.0, 110.0)], 1),
        path(Role::OuterWall, &[(100.0, 120.0), (140.0, 120.0)], 0),
    ]]);
    let set = [
        ("single_extruder_multi_material", json!(false)),
        ("enable_prime_tower", json!(false)),
        ("toolchange_gcode", json!("")),
        ("retraction_length", json!(0.8)),
        ("retract_length_toolchange", json!(5)),
        ("retract_restart_extra_toolchange", json!(0.5)),
        ("wipe", json!(false)),
    ];
    let text = generate(&r, &config(&["generic.filament.pla", "generic.filament.pla"], &set, &[])).text;
    let lines: Vec<&str> = text.lines().collect();
    let t1 = lines.iter().position(|l| *l == "T1").unwrap();
    let t0 = lines.iter().rposition(|l| *l == "T0").unwrap();
    // Przed T1: retrakcja 0.8 i dopełnienie do 5 mm.
    assert!(lines[..t1].iter().any(|l| l.starts_with("G1 E-4.2 ")), "{:?}", &lines[..t1]);
    // Po powrocie do T0: 5 mm + 0.5 mm.
    assert!(lines[t0..].iter().any(|l| l.starts_with("G1 E5.5 ")), "{:?}", &lines[t0..]);
}

#[test]
fn nozzle_hardness_and_temperature_range_warnings() {
    let abrasive = [("filament_abrasive", json!(true))];
    let warn = |set: &[(&str, Value)]| generate(&walls(2), &config(&["generic.filament.pla"], set, &[])).warnings;
    // Dysza nieokreślona – bez sprawdzania.
    assert!(!warn(&abrasive).iter().any(|w| w.contains("HRC")));
    let pla = [("nozzle_type", json!("brass")), ("required_nozzle_HRC", json!(3))];
    assert!(!warn(&pla).iter().any(|w| w.contains("HRC")));
    let filled = [pla.to_vec(), abrasive.to_vec()].concat();
    assert!(warn(&filled).iter().any(|w| w.contains("at least 40 HRC")));
    let explicit = [("nozzle_type", json!("brass")), ("required_nozzle_HRC", json!(20))];
    assert!(warn(&explicit).iter().any(|w| w.contains("at least 20 HRC")));
    let brass = [abrasive.to_vec(), vec![("nozzle_type", json!("brass"))]].concat();
    assert!(warn(&brass).iter().any(|w| w.contains("at least 40 HRC") && w.contains("brass")));
    let hardened = [abrasive.to_vec(), vec![("nozzle_type", json!("hardened_steel"))]].concat();
    assert!(!warn(&hardened).iter().any(|w| w.contains("HRC")));
    // `nozzle_hrc` ma pierwszeństwo, `required_nozzle_HRC` – przed ściernością.
    let hrc = [hardened.clone(), vec![("nozzle_hrc", json!(30)), ("required_nozzle_HRC", json!(50))]].concat();
    assert!(warn(&hrc).iter().any(|w| w.contains("at least 50 HRC")));
    // Temperatura poza zalecanym zakresem.
    let range = [
        ("nozzle_temperature", json!(250)),
        ("nozzle_temperature_initial_layer", json!(250)),
        ("nozzle_temperature_range_low", json!(190)),
        ("nozzle_temperature_range_high", json!(230)),
    ];
    assert!(warn(&range).iter().any(|w| w.contains("outside its recommended range 190–230")));
}

#[test]
fn filament_metadata_template_variables() {
    let tpl = ";T {nozzle_temperature_range_low[0]} {nozzle_temperature_range_high[0]} {temperature_vitrification[0]} {required_nozzle_HRC[0]} {idle_temperature[0]} {retract_length_toolchange[0]}";
    let set = [
        ("layer_change_gcode", json!(tpl)),
        ("nozzle_temperature", json!(210)),
        ("nozzle_temperature_initial_layer", json!(215)),
        ("retraction_length", json!(0.8)),
    ];
    // Bez ustawień – wartości wyliczone (±20 °C, PLA 45 °C, 3 HRC), retrakcja przy zmianie
    // narzędzia = `retraction_length`.
    let text = generate(&walls(1), &config(&["generic.filament.pla"], &set, &[])).text;
    assert!(text.contains(";T 190 235 45 3 0 0.8"), "{text}");
    let own = [
        set.to_vec(),
        vec![
            ("nozzle_temperature_range_low", json!(200)),
            ("nozzle_temperature_range_high", json!(230)),
            ("temperature_vitrification", json!(55)),
            ("required_nozzle_HRC", json!(40)),
            ("idle_temperature", json!(150)),
            ("retract_length_toolchange", json!(2)),
        ],
    ]
    .concat();
    let text = generate(&walls(1), &config(&["generic.filament.pla"], &own, &[])).text;
    assert!(text.contains(";T 200 230 55 40 150 2"), "{text}");
}

#[test]
fn firmware_retraction_with_zero_length_and_tool_changes() {
    let r = layers(vec![vec![
        path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0),
        path(Role::OuterWall, &[(100.0, 150.0), (140.0, 150.0)], 0),
        path(Role::OuterWall, &[(100.0, 110.0), (140.0, 110.0)], 1),
    ]]);
    // Długość 0 – i tak `G10`/`G11` (długość ustawia firmware, jak Orca).
    let set = [
        ("use_firmware_retraction", json!(true)),
        ("retraction_length", json!(0)),
        ("toolchange_gcode", json!("")),
        ("enable_prime_tower", json!(false)),
    ];
    let text = generate(&r, &config(&["generic.filament.pla", "generic.filament.pla"], &set, &[])).text;
    let lines: Vec<&str> = text.lines().collect();
    let t1 = lines.iter().position(|l| *l == "T1").unwrap();
    assert!(lines[..t1].iter().filter(|l| **l == "G10 ; retract").count() >= 2, "{:?}", &lines[..t1]);
    // Po zmianie filamentu `G11` przed pierwszą ekstruzją – stan firmware zgodny.
    let first = t1 + lines[t1..].iter().position(|l| l.starts_with("G1 X") && l.contains(" E")).unwrap();
    assert!(lines[t1..first].contains(&"G11 ; unretract"), "{:?}", &lines[t1..=first]);
    let g10 = lines.iter().filter(|l| **l == "G10 ; retract").count();
    let g11 = lines.iter().filter(|l| **l == "G11 ; unretract").count();
    assert!(g10 == g11 || g10 == g11 + 1, "G10 {g10}, G11 {g11}");
}

#[test]
fn retraction_details_count_in_filament_and_default_tool_change() {
    let r = layers(vec![vec![
        path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0),
        path(Role::OuterWall, &[(100.0, 150.0), (140.0, 150.0)], 0),
    ]]);
    let base = [("retraction_length", json!(0.8)), ("wipe", json!(false))];
    let used = |extra: &[(&str, Value)]| {
        generate(&r, &config(&["generic.filament.pla"], &[base.to_vec(), extra.to_vec()].concat(), &[]))
            .stats
            .filament_mm
    };
    let d = used(&[("retract_restart_extra", json!(0.5))]) - used(&[]);
    assert!((d - 0.5).abs() < 1e-6, "{d}");
    // Osobne dysze bez `retract_length_toolchange` – bez dodatkowej retrakcji (jak dotąd).
    let r = layers(vec![vec![
        path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0),
        path(Role::OuterWall, &[(100.0, 110.0), (140.0, 110.0)], 1),
    ]]);
    let set = [
        ("single_extruder_multi_material", json!(false)),
        ("enable_prime_tower", json!(false)),
        ("toolchange_gcode", json!("")),
        ("retraction_length", json!(0.8)),
        ("wipe", json!(false)),
    ];
    let text = generate(&r, &config(&["generic.filament.pla", "generic.filament.pla"], &set, &[])).text;
    let t1 = text.find("\nT1\n").unwrap();
    let retracts: Vec<&str> = text[..t1].lines().filter(|l| l.starts_with("G1 E-")).collect();
    assert!(retracts.iter().all(|l| l.starts_with("G1 E-0.8 ")), "{retracts:?}");
}

#[test]
fn multi_filament_temperatures_like_orca() {
    let r = layers(vec![vec![
        path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0),
        path(Role::OuterWall, &[(100.0, 110.0), (140.0, 110.0)], 1),
    ]]);
    let warns = |per: &[&[(&str, Value)]]| {
        generate(&r, &config(&["generic.filament.pla", "generic.filament.pla"], &[], per)).warnings
    };
    // Bez zakresów – z tabeli typów Orca: PLA 180–240 °C, więc 250 °C nie pasuje.
    let pla = [("filament_type", json!("PLA")), ("nozzle_temperature", json!(210))];
    let hot = [("filament_type", json!("PETG")), ("nozzle_temperature", json!(250))];
    assert!(warns(&[&pla, &hot]).iter().any(|w| w.contains("incompatible nozzle temperatures")));
    let ok = [("filament_type", json!("PETG")), ("nozzle_temperature", json!(230))];
    assert!(!warns(&[&pla, &ok]).iter().any(|w| w.contains("incompatible nozzle temperatures")));
    // Zły zakres.
    let bad = [("nozzle_temperature_range_low", json!(250)), ("nozzle_temperature_range_high", json!(200))];
    assert!(warns(&[&pla, &bad]).iter().any(|w| w.contains("invalid recommended nozzle temperature range")));
}

#[test]
fn gradual_speed_up_has_its_own_reason() {
    let r = layers(
        (0..3)
            .map(|_| {
                vec![
                    path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0),
                    path(Role::SparseInfill, &[(100.0, 110.0), (140.0, 110.0)], 0),
                ]
            })
            .collect(),
    );
    let set = [
        ("outer_wall_speed", json!(100)),
        ("sparse_infill_speed", json!(100)),
        ("initial_layer_speed", json!(20)),
        ("initial_layer_infill_speed", json!(60)),
        ("slow_down_layer_time", json!(0)),
        ("slow_down_layers", json!(2)),
    ];
    let out = generate(&r, &config(&["generic.filament.pla"], &set, &[]));
    assert_eq!(out.path_reasons[1], [gcode::SlowReason::SlowDownLayers, gcode::SlowReason::SlowDownLayers]);
    // Ściany od `initial_layer_speed`, inne linie od `initial_layer_infill_speed`.
    assert_eq!(out.path_speeds[1], [60.0, 80.0]);
    assert_eq!(out.path_reasons[2], [gcode::SlowReason::None, gcode::SlowReason::None]);
}
