// SPDX-License-Identifier: AGPL-3.0-or-later
//! Dodatkowy (boczny) wentylator części, temperatura komory i wentylator wyciągowy
//! (`auxiliary_fan`, `support_chamber_temp_control`, `support_air_filtration` jak w OrcaSlicerze).

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::{Point, scaled};
use serde_json::{Value, json};
use slicer::{ExtrusionPath, LayerToolpaths, Role, SliceResult};

const K1: &str = "creality.k1.0.4";
const MK4S: &str = "prusa.mk4s.0.4";

/// Konfiguracja z `set` dla wszystkich i `per[e]` tylko dla filamentu `e`.
fn config(printer: &str, filaments: &[&str], set: &[(&str, Value)], per: &[&[(&str, Value)]]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    // Presety generyczne i stałe presety testowe drukarek (`tests/fixtures/legacy-profiles`:
    // dawne ręcznie pisane Bambu A1, Prusa MK4S, Creality K1/K1 Max) – testy nie zależą od
    // generowanej biblioteki producentów.
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    let mut sel = Selection::new(printer, filaments, Some("generic.process.0.20.0.4"));
    let values = |s: &[(&str, Value)]| s.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    sel.user_layers.push(UserLayer { label: "test".into(), values: values(set), extruder: None });
    for (e, s) in per.iter().enumerate() {
        sel.user_layers.push(UserLayer { label: format!("test {e}"), values: values(s), extruder: Some(e) });
    }
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

fn path(role: Role, pts: &[(f64, f64)], overhang: u8, extruder: usize) -> ExtrusionPath {
    let pts = pts.iter().map(|&(x, y)| Point::new(scaled(x), scaled(y))).collect();
    let mut p = ExtrusionPath::new(role, pts, false, 0.45, 0.2);
    p.overhang = overhang;
    p.extruder = extruder;
    p
}

/// Warstwy z podanymi ścieżkami (indeksy 0, 1, 2…).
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

/// Trzy warstwy jednej ściany (filament 0).
fn three_layers() -> SliceResult {
    layers((0..3).map(|_| vec![path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0, 0)]).collect())
}

fn slice_gcode(r: &SliceResult, cfg: &ResolvedConfig) -> gcode::GcodeOutput {
    gcode::generate(r, cfg, &gcode::JobInfo::default())
}

fn pos(lines: &[&str], pred: impl Fn(&str) -> bool) -> usize {
    lines.iter().position(|l| pred(l)).expect("line not found")
}

fn word(line: &str, c: char) -> Option<f64> {
    line.split_whitespace().find_map(|w| w.strip_prefix(c)?.parse().ok())
}

fn aux_lines<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    lines.iter().copied().filter(|l| l.starts_with("M106 P2") || l.starts_with("SET_FAN_SPEED")).collect()
}

#[test]
fn aux_fan_off_at_start_off_for_first_layers_and_off_at_the_end() {
    let set = [
        ("auxiliary_fan", json!(true)),
        ("additional_cooling_fan_speed", json!(40)),
        ("disable_fan_first_layers", json!(2)),
    ];
    let cfg = config(K1, &["generic.filament.pla"], &set, &[]);
    let out = slice_gcode(&three_layers(), &cfg);
    let lines: Vec<&str> = out.text.lines().collect();
    // Zero przed G-code startowym, 40% od trzeciej warstwy, zero przed G-code końcowym – bez powtórzeń.
    assert_eq!(aux_lines(&lines), ["M106 P2 S0", "M106 P2 S102", "M106 P2 S0"]);
    let start = pos(&lines, |l| l.starts_with("START_PRINT"));
    let end = pos(&lines, |l| l.starts_with("END_PRINT"));
    let on = pos(&lines, |l| l == "M106 P2 S102");
    assert!(pos(&lines, |l| l == "M106 P2 S0") < start);
    let third = lines.iter().enumerate().filter(|(_, l)| **l == ";LAYER_CHANGE").nth(2).unwrap().0;
    assert!(on > third, "aux fan before the third layer");
    let off = lines.iter().rposition(|l| *l == "M106 P2 S0").unwrap();
    assert!(off > on && off < end);
    // Podgląd: wartość warstw.
    let aux: Vec<Option<f64>> = out.layer_slowdown.iter().map(|l| l.aux_fan).collect();
    assert_eq!(aux, [Some(0.0), Some(0.0), Some(40.0)]);
}

#[test]
fn aux_fan_klipper_command_and_fallbacks() {
    let set = [
        ("auxiliary_fan", json!(true)),
        ("auxiliary_fan_command", json!("set_fan_speed")),
        ("auxiliary_fan_name", json!("side_fan")),
        ("additional_cooling_fan_speed", json!(40)),
        ("disable_fan_first_layers", json!(1)),
    ];
    let cfg = config(K1, &["generic.filament.pla"], &set, &[]);
    let lines_owned = slice_gcode(&three_layers(), &cfg).text;
    let lines: Vec<&str> = lines_owned.lines().collect();
    assert_eq!(
        aux_lines(&lines),
        [
            "SET_FAN_SPEED FAN=side_fan SPEED=0.00",
            "SET_FAN_SPEED FAN=side_fan SPEED=0.40",
            "SET_FAN_SPEED FAN=side_fan SPEED=0.00"
        ]
    );
    // Odmiana inna niż Klipper: standardowe M106 P2.
    let cfg = config(MK4S, &["generic.filament.pla"], &set, &[]);
    let text = slice_gcode(&three_layers(), &cfg).text;
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(aux_lines(&lines), ["M106 P2 S0", "M106 P2 S102", "M106 P2 S0"]);
    // Drukarka bez dodatkowego wentylatora – żadnych poleceń, brak wartości w podglądzie.
    let cfg = config(MK4S, &["generic.filament.pla"], &[("additional_cooling_fan_speed", json!(40))], &[]);
    let out = slice_gcode(&three_layers(), &cfg);
    assert!(!out.text.contains("M106 P2") && !out.text.contains("SET_FAN_SPEED"));
    assert!(out.layer_slowdown.iter().all(|l| l.aux_fan.is_none()));
}

#[test]
fn aux_fan_follows_the_active_filament() {
    let fils = ["generic.filament.pla", "generic.filament.petg"];
    let set = [("auxiliary_fan", json!(true)), ("disable_fan_first_layers", json!(0))];
    let per: [&[(&str, Value)]; 2] =
        [&[("additional_cooling_fan_speed", json!(80))], &[("additional_cooling_fan_speed", json!(20))]];
    let cfg = config(K1, &fils, &set, &per);
    let r = layers(vec![vec![
        path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0, 0),
        path(Role::OuterWall, &[(100.0, 110.0), (140.0, 110.0)], 0, 1),
    ]]);
    let out = slice_gcode(&r, &cfg);
    let lines: Vec<&str> = out.text.lines().collect();
    let t1 = pos(&lines, |l| l == "T1");
    let pla = pos(&lines, |l| l == "M106 P2 S204");
    let petg = pos(&lines, |l| l == "M106 P2 S51");
    assert!(pla < t1 && petg > t1, "pla {pla}, T1 {t1}, petg {petg}");
    assert!(lines[petg..].iter().position(|l| l.starts_with("G1 X140 Y110")).is_some());
    assert_eq!(out.layer_slowdown[0].aux_fan, Some(80.0));
}

#[test]
fn aux_fan_boost_on_overhangs_with_lead() {
    // 30 mm ściany podpartej (60 mm/s) i krótki nawis jak most.
    let mut bridge = path(Role::OuterWall, &[(130.0, 100.0), (134.0, 100.0)], 5, 0);
    bridge.bridge = true;
    bridge.retract = false;
    let r = layers(vec![
        vec![path(Role::OuterWall, &[(100.0, 90.0), (140.0, 90.0)], 0, 0)],
        vec![
            path(Role::OuterWall, &[(100.0, 100.0), (130.0, 100.0)], 0, 0),
            bridge,
            path(Role::OuterWall, &[(134.0, 100.0), (140.0, 100.0)], 0, 0),
        ],
    ]);
    let base = [
        ("auxiliary_fan", json!(true)),
        ("additional_cooling_fan_speed", json!(20)),
        ("additional_fan_overhang_speed", json!(100)),
        ("fan_min_speed", json!(30)),
        ("fan_max_speed", json!(30)),
        ("slow_down_layer_time", json!(0)),
        ("outer_wall_speed", json!(60)),
        ("disable_fan_first_layers", json!(1)),
        ("enable_arc_fitting", json!(false)),
        ("fan_speedup_time", json!(0.25)),
    ];
    // Wentylator części bez podbicia (30% = 30%): sam boczny nadmuch, 0.25 s przed nawisem
    // (30 mm z 60 mm/s → w połowie ruchu do X130).
    let set = [base.to_vec(), vec![("overhang_fan_speed", json!(30))]].concat();
    let cfg = config(K1, &["generic.filament.pla"], &set, &[]);
    let out = slice_gcode(&r, &cfg);
    let lines: Vec<&str> = out.text.lines().collect();
    let k = pos(&lines, |l| l == "M106 P2 S255");
    assert_eq!(word(lines[k - 1], 'X'), Some(115.0), "{:?}", &lines[k - 1..k + 2]);
    assert!(lines[k + 1].starts_with("G1 X130 Y100"), "{:?}", &lines[k - 1..k + 2]);
    let after = k + lines[k..].iter().position(|l| *l == "M106 P2 S51").expect("aux fan back to base");
    assert!(lines[k..after].iter().any(|l| l.starts_with("G1 X134 ")));
    assert!(!lines[k..after].iter().any(|l| l.starts_with("M106 S")), "part fan unchanged");
    assert_eq!(out.layer_slowdown[1].aux_fan, Some(100.0));
    assert_eq!(out.layer_slowdown[0].aux_fan, Some(0.0));
    // Oba wentylatory podnoszone razem, w tym samym miejscu.
    let set = [base.to_vec(), vec![("overhang_fan_speed", json!(100))]].concat();
    let cfg = config(K1, &["generic.filament.pla"], &set, &[]);
    let text = slice_gcode(&r, &cfg).text;
    let lines: Vec<&str> = text.lines().collect();
    let k = pos(&lines, |l| l == "M106 S255");
    assert_eq!(lines[k + 1], "M106 P2 S255");
    // Bez podbicia (0): boczny nadmuch stały.
    let set = [base.to_vec(), vec![("additional_fan_overhang_speed", json!(0))]].concat();
    let cfg = config(K1, &["generic.filament.pla"], &set, &[]);
    let text = slice_gcode(&r, &cfg).text;
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(aux_lines(&lines), ["M106 P2 S0", "M106 P2 S51", "M106 P2 S0"]);
}

fn chamber_set<'a>(extra: &[(&'a str, Value)]) -> Vec<(&'a str, Value)> {
    let mut v = vec![("support_chamber_temp_control", json!(true))];
    v.extend(extra.iter().cloned());
    v
}

#[test]
fn chamber_temperature_before_start_gcode() {
    let fil = [("activate_chamber_temp_control", json!(true)), ("chamber_temperature", json!(45))];
    let cfg = config(K1, &["generic.filament.abs"], &chamber_set(&fil), &[]);
    let text = slice_gcode(&three_layers(), &cfg).text;
    let lines: Vec<&str> = text.lines().collect();
    let m141 = pos(&lines, |l| l.starts_with("M141 S45"));
    assert!(m141 < pos(&lines, |l| l.starts_with("START_PRINT")));
    // Bez wyłączania na końcu, bez czekania domyślnie.
    assert_eq!(text.matches("M141").count(), 1);
    assert!(!text.contains("M191"));
    // Czekanie: M191.
    let fil_wait = [fil.to_vec(), vec![("chamber_temp_wait", json!(true))]].concat();
    let text = slice_gcode(&three_layers(), &config(K1, &["generic.filament.abs"], &chamber_set(&fil_wait), &[])).text;
    // Cel przed G-code startowym, czekanie po nim (makro startowe dopiero włącza grzanie).
    let lines: Vec<&str> = text.lines().collect();
    let start = pos(&lines, |l| l.starts_with("START_PRINT"));
    assert!(pos(&lines, |l| l.starts_with("M141 S45")) < start);
    assert!(pos(&lines, |l| l.starts_with("M191 S45")) == start + 1, "{:?}", &lines[start - 2..start + 3]);
    // Klipper: SET_TEMPERATURE_FAN_TARGET (+ TEMPERATURE_WAIT po G-code startowym).
    let klip = [fil_wait.clone(), vec![("chamber_temp_command", json!("set_temperature_fan_target"))]].concat();
    let text = slice_gcode(&three_layers(), &config(K1, &["generic.filament.abs"], &chamber_set(&klip), &[])).text;
    let lines: Vec<&str> = text.lines().collect();
    let start = pos(&lines, |l| l.starts_with("START_PRINT"));
    let target = pos(&lines, |l| l == "SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=chamber_fan TARGET=45");
    let wait = pos(&lines, |l| l == "TEMPERATURE_WAIT SENSOR=\"temperature_fan chamber_fan\" MINIMUM=44");
    assert!(target < start && wait > start);
    // Odmiana inna niż Klipper: standardowe M191.
    let text = slice_gcode(&three_layers(), &config(MK4S, &["generic.filament.abs"], &chamber_set(&klip), &[])).text;
    assert!(text.contains("M191 S45") && !text.contains("SET_TEMPERATURE_FAN_TARGET"));
    // Drukarka bez sterowania komorą albo filament bez aktywacji – nic.
    let text = slice_gcode(&three_layers(), &config(K1, &["generic.filament.abs"], &fil, &[])).text;
    assert!(!text.contains("M141") && !text.contains("M191"));
    let off = [("chamber_temperature", json!(45))];
    let text = slice_gcode(&three_layers(), &config(K1, &["generic.filament.abs"], &chamber_set(&off), &[])).text;
    assert!(!text.contains("M141") && !text.contains("M191"));
}

#[test]
fn chamber_temperature_skipped_when_start_gcode_sets_it() {
    // G-code startowy z Orca (`[chamber_temperature]` po imporcie to `{chamber_temperature[0]}`).
    let fil = [
        ("activate_chamber_temp_control", json!(true)),
        ("chamber_temperature", json!(45)),
        ("start_gcode", json!("M191 S{chamber_temperature[0]} ; max {overall_chamber_temperature}\nSTART_PRINT\n")),
    ];
    let cfg = config(K1, &["generic.filament.abs"], &chamber_set(&fil), &[]);
    let out = slice_gcode(&three_layers(), &cfg);
    assert!(out.text.contains("M191 S45 ; max 45\n"), "{}", &out.text[..800]);
    // Tylko wiersz z G-code startowego (bez dopisanego przez slicer; stopka z ustawieniami to komentarze).
    assert_eq!(out.text.lines().filter(|l| l.starts_with("M191") || l.starts_with("M141")).count(), 1);
    assert!(out.warnings.iter().all(|w| !w.contains("template")), "{:?}", out.warnings);
}

#[test]
fn chamber_temperature_is_the_max_of_used_filaments() {
    let fils = ["generic.filament.abs", "generic.filament.asa"];
    let per: [&[(&str, Value)]; 2] = [
        &[("activate_chamber_temp_control", json!(true)), ("chamber_temperature", json!(40))],
        &[("activate_chamber_temp_control", json!(true)), ("chamber_temperature", json!(55))],
    ];
    let cfg = config(K1, &fils, &chamber_set(&[]), &per);
    let both = layers(vec![vec![
        path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0, 0),
        path(Role::OuterWall, &[(100.0, 110.0), (140.0, 110.0)], 0, 1),
    ]]);
    assert!(slice_gcode(&both, &cfg).text.contains("M141 S55"));
    // Filament 2 nieużywany – tylko pierwszy.
    let first = layers(vec![vec![path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0, 0)]]);
    let text = slice_gcode(&first, &cfg).text;
    assert!(text.contains("M141 S40") && !text.contains("M141 S55"));
}

#[test]
fn exhaust_fan_during_and_after_the_print() {
    let set = [("support_air_filtration", json!(true)), ("activate_air_filtration", json!(true))];
    let cfg = config(K1, &["generic.filament.abs"], &set, &[]);
    let text = slice_gcode(&three_layers(), &cfg).text;
    let lines: Vec<&str> = text.lines().collect();
    // Orca: 60% w trakcie (po G-code startowym), 80% po G-code końcowym.
    let during = pos(&lines, |l| l == "M106 P3 S153");
    assert!(during > pos(&lines, |l| l.starts_with("START_PRINT")));
    assert!(during < pos(&lines, |l| l == ";LAYER_CHANGE"));
    assert!(pos(&lines, |l| l == "M106 P3 S204") > pos(&lines, |l| l.starts_with("END_PRINT")));
    // Bez „w trakcie”; Klipper: SET_FAN_SPEED.
    let klip = [
        set.to_vec(),
        vec![
            ("activate_air_filtration_during_print", json!(false)),
            ("exhaust_fan_command", json!("set_fan_speed")),
            ("complete_print_exhaust_fan_speed", json!(100)),
        ],
    ]
    .concat();
    let text = slice_gcode(&three_layers(), &config(K1, &["generic.filament.abs"], &klip, &[])).text;
    assert!(!text.contains("M106 P3"));
    assert_eq!(text.matches("SET_FAN_SPEED FAN=exhaust_fan").count(), 1);
    assert!(text.contains("SET_FAN_SPEED FAN=exhaust_fan SPEED=1.00\n"));
    // Filament bez filtracji: wyciąg wyłączony na starcie (mógł zostać po poprzednim wydruku),
    // na końcu bez polecenia.
    let text = slice_gcode(&three_layers(), &config(K1, &["generic.filament.abs"], &set[..1], &[])).text;
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.iter().filter(|l| l.starts_with("M106 P3")).collect::<Vec<_>>(), [&"M106 P3 S0"]);
    assert!(pos(&lines, |l| l == "M106 P3 S0") < pos(&lines, |l| l == ";LAYER_CHANGE"));
    // Tylko w trakcie: po wydruku wyłączony (jak Orca z prędkością 0).
    let during = [set.to_vec(), vec![("activate_air_filtration_on_completion", json!(false))]].concat();
    let text = slice_gcode(&three_layers(), &config(K1, &["generic.filament.abs"], &during, &[])).text;
    let lines: Vec<&str> = text.lines().collect();
    let p3: Vec<&str> = lines.iter().copied().filter(|l| l.starts_with("M106 P3")).collect();
    assert_eq!(p3, ["M106 P3 S153", "M106 P3 S0"]);
    assert!(lines.iter().rposition(|l| *l == "M106 P3 S0").unwrap() > pos(&lines, |l| l.starts_with("END_PRINT")));
    // Drukarka bez wyciągu – nic.
    let text = slice_gcode(&three_layers(), &config(MK4S, &["generic.filament.abs"], &set[1..], &[])).text;
    assert!(!text.contains("M106 P3"));
}

#[test]
fn aux_fan_at_layer_start_uses_the_first_filament_of_the_layer() {
    let fils = ["generic.filament.pla", "generic.filament.petg"];
    let set = [("auxiliary_fan", json!(true)), ("disable_fan_first_layers", json!(1))];
    let per: [&[(&str, Value)]; 2] =
        [&[("additional_cooling_fan_speed", json!(80))], &[("additional_cooling_fan_speed", json!(20))]];
    let cfg = config(K1, &fils, &set, &per);
    let two = || {
        vec![
            path(Role::OuterWall, &[(100.0, 100.0), (140.0, 100.0)], 0, 0),
            path(Role::OuterWall, &[(100.0, 110.0), (140.0, 110.0)], 0, 1),
        ]
    };
    // Warstwa 0 kończy się filamentem 2, warstwa 1 zaczyna zmianą na filament 1: bez chwilowego
    // ustawienia wentylatora filamentu 2 na początku warstwy.
    let text = slice_gcode(&layers(vec![two(), two()]), &cfg).text;
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(aux_lines(&lines), ["M106 P2 S0", "M106 P2 S204", "M106 P2 S51", "M106 P2 S0"]);
}

#[test]
fn chamber_start_gcode_detection_and_prusa_minimal_temperature() {
    let fil = [("activate_chamber_temp_control", json!(true)), ("chamber_temperature", json!(45))];
    // `SET_TEMPERATURE_FAN_TARGET` innego wentylatora i polecenie w komentarzu nie zastępują ustawienia komory.
    let start = "SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=mcu_fan TARGET=40 ; M141 S1\nSTART_PRINT\n";
    let other = [fil.to_vec(), vec![("start_gcode", json!(start))]].concat();
    let text = slice_gcode(&three_layers(), &config(K1, &["generic.filament.abs"], &chamber_set(&other), &[])).text;
    assert!(text.lines().any(|l| l.starts_with("M141 S45")));
    // Ten sam wentylator komory (inna wielkość liter) – zastępuje.
    let start = "set_temperature_fan_target temperature_fan=CHAMBER_FAN target=40\nSTART_PRINT\n";
    let own = [fil.to_vec(), vec![("start_gcode", json!(start))]].concat();
    let text = slice_gcode(&three_layers(), &config(K1, &["generic.filament.abs"], &chamber_set(&own), &[])).text;
    assert!(!text.lines().any(|l| l.starts_with("M141")));
    // PrusaSlicer CORE One: `chamber_minimal_temperature[initial_tool]` w G-code startowym.
    let start = "{if chamber_minimal_temperature[initial_tool]!=0}M191 S{chamber_minimal_temperature[initial_tool]}{endif}\nM141 S{chamber_temperature[initial_tool]}\n";
    let wait = [fil.to_vec(), vec![("chamber_temp_wait", json!(true)), ("start_gcode", json!(start))]].concat();
    let out = slice_gcode(&three_layers(), &config(MK4S, &["generic.filament.abs"], &chamber_set(&wait), &[]));
    assert!(out.text.contains("\nM191 S45\nM141 S45\n"), "{}", &out.text[..600]);
    assert!(out.warnings.iter().all(|w| !w.contains("template")), "{:?}", out.warnings);
    let nowait = [fil.to_vec(), vec![("start_gcode", json!(start))]].concat();
    let text = slice_gcode(&three_layers(), &config(MK4S, &["generic.filament.abs"], &chamber_set(&nowait), &[])).text;
    assert!(!text.lines().any(|l| l.starts_with("M191")));
}
