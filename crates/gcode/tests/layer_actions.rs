// SPDX-License-Identifier: AGPL-3.0-or-later
//! Akcje z suwaka warstw: pauza, zmiana koloru, przejście na inny filament i własny G-code –
//! miejsce w G-code, zmienne szablonów, domyślne polecenia wg firmware i zużycie kolorów.

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::Vec3;
use mesh::TriangleMesh;
use serde_json::json;
use slicer::{ActionKind, LayerAction};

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

fn config(printer: &str, filaments: &[&str], set: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    let mut sel = Selection::new(printer, filaments, Some("generic.process.0.20.0.4"));
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: set.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        extruder: None,
    });
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

const PLA: &[&str] = &["generic.filament.pla"];

fn act(z: f64, kind: ActionKind) -> LayerAction {
    LayerAction { z, kind }
}

/// G-code kostki 10 mm (warstwy 0,2 mm) z akcjami.
fn run(cfg: &ResolvedConfig, actions: Vec<LayerAction>) -> gcode::GcodeOutput {
    let mesh = cube(10.0, (100.0, 100.0));
    let objs = [slicer::SliceObject { mesh: &mesh, config: None, ranges: vec![], paint: None, layer_profile: None }];
    let r = slicer::slice_plate(&objs, cfg, &actions, &|_, _| {}).unwrap();
    let job = gcode::JobInfo { layer_actions: actions, ..Default::default() };
    gcode::generate(&r, cfg, &job)
}

/// Wiersze G-code warstwy o górze `z` (od `;Z:` do następnej zmiany warstwy).
fn layer_lines(g: &str, z: &str) -> Vec<String> {
    let start = g.find(&format!(";Z:{z}\n")).unwrap_or_else(|| panic!("brak warstwy {z}"));
    let rest = &g[start..];
    let end = rest.find(";BEFORE_LAYER_CHANGE").unwrap_or(rest.len());
    rest[..end].lines().map(str::to_string).collect()
}

fn pos(lines: &[String], pred: impl Fn(&str) -> bool) -> usize {
    lines.iter().position(|l| pred(l)).unwrap_or_else(|| panic!("brak wiersza w {lines:#?}"))
}

#[test]
fn pause_is_emitted_after_layer_change_before_printing() {
    let cfg = config("prusa.mk4s.0.4", PLA, &[]);
    let out = run(&cfg, vec![act(2.0, ActionKind::Pause { message: "Insert magnets".into() })]);
    let g = &out.text;
    assert_eq!(g.matches(";PAUSE_PRINT").count(), 1);
    let l = layer_lines(g, "2");
    let tag = pos(&l, |s| s == ";PAUSE_PRINT");
    // Po przejściu na wysokość warstwy, z retrakcją przed pauzą, komunikat przed poleceniem.
    let z_move = pos(&l, |s| s.starts_with("G1 Z2"));
    assert!(z_move < tag, "{l:#?}");
    assert_eq!(l[tag + 1], "M117 Insert magnets");
    assert_eq!(l[tag + 2], "M601");
    let first_extrusion = pos(&l, |s| s.starts_with("G1 X") && s.contains(" E") && !s.contains(" E-"));
    assert!(tag < first_extrusion);
    // Retrakcja przed pauzą (zmiana warstwy też ją robi) – w chwili pauzy filament cofnięty:
    // po pauzie pierwszy ruch E jest powrotem (dodatni bez XY albo z ruchem).
    let before = &l[..tag];
    let last_e = before.iter().rev().find(|s| s.starts_with("G1") && s.contains(" E")).unwrap();
    assert!(last_e.contains(" E-"), "ostatni ruch E przed pauzą: {last_e}");
    // Czas wydruku bez doliczonej pauzy (jak Orca).
    let plain = run(&cfg, vec![]);
    assert!((out.stats.time_s - plain.stats.time_s).abs() < 5.0, "{} vs {}", out.stats.time_s, plain.stats.time_s);
}

#[test]
fn default_commands_follow_the_gcode_flavor() {
    let cases = [
        ("prusa.mk4s.0.4", ";PAUSE_PRINT", "M601", ";COLOR_CHANGE,T0,#FF0000", "M600"),
        ("creality.k1.0.4", ";PAUSE_PRINT", "PAUSE", ";COLOR_CHANGE,T0,#FF0000", "M600"),
        ("bambu.a1.0.4", "; PAUSE_PRINTING", "M400 U1", "; COLOR_CHANGE,T0,#FF0000", "M400 U1"),
    ];
    for (printer, ptag, pause, ctag, change) in cases {
        let cfg = config(printer, PLA, &[]);
        let out = run(
            &cfg,
            vec![
                act(1.0, ActionKind::Pause { message: String::new() }),
                act(3.0, ActionKind::ColorChange { extruder: 0, color: "#FF0000".into() }),
            ],
        );
        let l = layer_lines(&out.text, "1");
        let i = pos(&l, |s| s == ptag);
        assert_eq!(l[i + 1], pause, "{printer}");
        let l = layer_lines(&out.text, "3");
        let i = pos(&l, |s| s == ctag);
        assert_eq!(l[i + 1], change, "{printer}");
    }
    assert_eq!(gcode::default_action_gcode("pause_gcode", "reprapfirmware"), "M226");
    // Własne polecenie z ustawień drukarki ma pierwszeństwo; puste – domyślne wg firmware.
    let cfg = config("creality.k1.0.4", PLA, &[("pause_gcode", json!("M25")), ("color_change_gcode", json!(""))]);
    let out = run(
        &cfg,
        vec![
            act(1.0, ActionKind::Pause { message: String::new() }),
            act(3.0, ActionKind::ColorChange { extruder: 0, color: "#00FF00".into() }),
        ],
    );
    assert!(out.text.contains(";PAUSE_PRINT\nM25\n"));
    assert!(out.text.contains(";COLOR_CHANGE,T0,#00FF00\nM600\n"));
}

#[test]
fn placeholders_in_action_templates() {
    let cfg = config(
        "creality.k1.0.4",
        PLA,
        &[
            ("color_change_gcode", json!("M600 T{color_change_extruder} ; L{layer_num} Z{layer_z} max {max_layer_z}")),
            ("template_custom_gcode", json!("M117 template at {layer_z}")),
        ],
    );
    let out = run(
        &cfg,
        vec![
            act(2.0, ActionKind::ColorChange { extruder: 0, color: "#123456".into() }),
            act(4.0, ActionKind::Template),
            act(6.0, ActionKind::Custom { gcode: "G4 S2\nM117 own".into() }),
        ],
    );
    let g = &out.text;
    // `max_layer_z` – najwyższa dotąd warstwa (Orca `m_max_layer_z`), nie wierzch wydruku.
    assert!(
        g.contains(";COLOR_CHANGE,T0,#123456\nM600 T0 ; L9 Z2 max 2\n"),
        "{}",
        &g[g.find(";COLOR").unwrap()..][..80]
    );
    assert!(g.contains(";CUSTOM_GCODE\nM117 template at 4\n"));
    assert!(g.contains(";CUSTOM_GCODE\nG4 S2\nM117 own\n"));
}

#[test]
fn color_change_splits_filament_usage_by_colour() {
    let cfg = config("prusa.mk4s.0.4", PLA, &[("filament_colour", json!("#FFFFFF"))]);
    let out = run(&cfg, vec![act(5.0, ActionKind::ColorChange { extruder: 0, color: "#FF0000".into() })]);
    let c = &out.stats.colors;
    assert_eq!(c.len(), 2, "{c:?}");
    assert_eq!((c[0].color.as_str(), c[0].from_layer), ("#FFFFFF", 0));
    assert_eq!((c[1].color.as_str(), c[1].from_layer), ("#FF0000", 24));
    let sum: f64 = c.iter().map(|x| x.filament_mm).sum();
    assert!((sum - out.stats.filament_mm).abs() < 1e-6);
    // Mniej więcej połowa filamentu przed zmianą (kostka, zmiana w połowie wysokości).
    let ratio = c[0].filament_mm / sum;
    assert!((0.4..0.6).contains(&ratio), "{ratio}");
    // Po `M600` filament jest w dyszy – bez powrotu retrakcji przed pierwszą linią.
    let l = layer_lines(&out.text, "5");
    let tag = pos(&l, |s| s.starts_with(";COLOR_CHANGE"));
    let next_e = l[tag + 2..].iter().find(|s| s.starts_with("G1") && s.contains(" E")).unwrap();
    assert!(next_e.contains(" X"), "po M600 bez osobnego powrotu filamentu: {next_e}");
    assert!(run(&cfg, vec![]).stats.colors.is_empty());
}

#[test]
fn actions_above_the_last_layer_are_skipped_with_a_warning() {
    let cfg = config("prusa.mk4s.0.4", PLA, &[]);
    let out = run(&cfg, vec![act(25.0, ActionKind::Pause { message: String::new() })]);
    assert!(!out.text.contains(";PAUSE_PRINT"));
    assert!(out.warnings.iter().any(|w| w.contains("above the last layer")), "{:?}", out.warnings);
    // Akcja między warstwami: następna warstwa (Orca `assign_custom_gcodes`).
    let out = run(&cfg, vec![act(2.05, ActionKind::Pause { message: String::new() })]);
    assert!(layer_lines(&out.text, "2.2").iter().any(|l| l == ";PAUSE_PRINT"));
}

#[test]
fn tool_change_at_layer_switches_filament_with_prime_tower() {
    let fils = ["generic.filament.pla", "generic.filament.petg"];
    let cfg = config("creality.k1.0.4", &fils, &[]);
    let out = run(&cfg, vec![act(4.0, ActionKind::ToolChange { extruder: 1 })]);
    let g = &out.text;
    // Jedna zmiana filamentu – na warstwie akcji, potem do końca drugim filamentem.
    assert_eq!(out.stats.tool_changes, 1);
    let l = layer_lines(g, "4");
    assert!(l.iter().any(|s| s == "T1"), "{l:#?}");
    assert!(l.iter().any(|s| s == ";TYPE:Wipe tower"), "wieża na warstwie zmiany");
    let before = layer_lines(g, "3.8");
    assert!(!before.iter().any(|s| s == "T1"));
    assert_eq!(out.stats.extruders.len(), 2);
    assert!(out.stats.extruders[1].filament_mm > 0.0);
    // Filament spoza drukarki: ostrzeżenie, bez zmiany.
    let mesh = cube(10.0, (100.0, 100.0));
    let objs = [slicer::SliceObject { mesh: &mesh, config: None, ranges: vec![], paint: None, layer_profile: None }];
    let one = config("creality.k1.0.4", PLA, &[]);
    let r = slicer::slice_plate(&objs, &one, &[act(4.0, ActionKind::ToolChange { extruder: 3 })], &|_, _| {}).unwrap();
    assert_eq!(r.used_extruders(), vec![0]);
    assert!(r.warnings.iter().any(|w| w.contains("filament the printer does not have")));
}

#[test]
fn one_action_per_layer_and_sanitised_values() {
    let cfg = config("prusa.mk4s.0.4", PLA, &[]);
    let out = run(
        &cfg,
        vec![
            act(2.0, ActionKind::Pause { message: "a\r\nb".into() }),
            act(1.95, ActionKind::Custom { gcode: "M117 second".into() }),
            act(4.0, ActionKind::ColorChange { extruder: 0, color: "#FF0000\nM104 S0".into() }),
        ],
    );
    let g = &out.text;
    // 1.95 i 2.0 to ta sama warstwa – zostaje pierwsza wg wysokości (własny G-code).
    assert!(g.contains("M117 second"));
    assert!(!g.contains(";PAUSE_PRINT"));
    assert!(out.warnings.iter().any(|w| w.contains("already has one")), "{:?}", out.warnings);
    // Nieprawidłowy kolor nie trafia do G-code.
    assert!(g.contains(";COLOR_CHANGE,T0,\nM600\n"), "zmiana koloru");
    assert!(!g.contains("M104 S0\n;"));
    let out = run(&cfg, vec![act(2.0, ActionKind::Pause { message: "a\r\nb".into() })]);
    assert!(out.text.contains("M117 a  b\n"));
}

#[test]
fn filament_switch_keeps_explicit_filaments() {
    let fils = ["generic.filament.pla", "generic.filament.petg"];
    let cfg = config("creality.k1.0.4", &fils, &[]);
    let second = config("creality.k1.0.4", &fils, &[("extruder", json!(2))]);
    let (a, b) = (cube(10.0, (100.0, 100.0)), cube(10.0, (130.0, 100.0)));
    let objs = [
        slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None },
        slicer::SliceObject { mesh: &b, config: Some(&second), ranges: vec![], paint: None, layer_profile: None },
    ];
    let switch = [act(4.0, ActionKind::ToolChange { extruder: 1 })];
    let plain = slicer::slice_objects(&objs, &cfg).unwrap();
    let r = slicer::slice_plate(&objs, &cfg, &switch, &|_, _| {}).unwrap();
    // Obiekty już kilkoma filamentami: przełączenie pominięte z ostrzeżeniem (jak PrusaSlicer / Orca).
    let tools = |r: &slicer::SliceResult| -> Vec<Vec<usize>> {
        r.layers.iter().map(|l| l.paths.iter().map(|p| p.extruder).collect()).collect()
    };
    assert_eq!(tools(&r), tools(&plain));
    assert!(r.warnings.iter().any(|w| w.contains("already use several filaments")), "{:?}", r.warnings);
}
