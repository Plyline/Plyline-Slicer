// SPDX-License-Identifier: AGPL-3.0-or-later
use config::*;
use indexmap::IndexMap;
use serde_json::json;

fn preset(v: serde_json::Value) -> PresetFile {
    let mut v = v;
    v["schema"] = json!(1);
    serde_json::from_value(v).expect("poprawny preset testowy")
}

/// Mała biblioteka: wspólna baza drukarki → wariant 0.4 i 0.6, filament generyczny
/// i producencki, proces bazowy i wariant.
fn lib() -> PresetLibrary {
    let mut lib = PresetLibrary::new();
    let presets = vec![
        json!({"id": "acme.model.x1", "type": "printer_model", "name": "ACME X1", "metadata": {"vendor": "ACME"}}),
        json!({"id": "acme.common", "type": "printer", "name": "ACME common", "instantiable": false,
               "tags": ["vendor:acme"],
               "settings": {"gcode_flavor": "klipper", "bed_size_x": 250, "bed_size_y": 210, "retraction_length": 0.7}}),
        json!({"id": "acme.x1.0.4", "type": "printer", "name": "ACME X1 0.4", "inherits": "acme.common",
               "printer_model": "acme.model.x1", "tags": ["nozzle:0.4"], "settings": {"nozzle_diameter": 0.4}}),
        json!({"id": "acme.x1.0.6", "type": "printer", "name": "ACME X1 0.6", "inherits": "acme.common",
               "printer_model": "acme.model.x1", "tags": ["nozzle:0.6"], "settings": {"nozzle_diameter": 0.6}}),
        json!({"id": "acme.idex", "type": "printer", "name": "ACME IDEX", "inherits": "acme.common",
               "settings": {"extruder_count": 2, "nozzle_diameter": [0.4, 0.6], "single_extruder_multi_material": false}}),
        json!({"id": "generic.pla", "type": "filament", "name": "Generic PLA",
               "settings": {"filament_type": "PLA", "nozzle_temperature": 215, "bed_temperature": 60}}),
        json!({"id": "acme.pla", "type": "filament", "name": "ACME PLA", "inherits": "generic.pla",
               "compatible": "has_tag('vendor:acme')",
               "settings": {"nozzle_temperature": 220, "filament_vendor": "ACME"},
               "overrides": {"retraction_length": 0.5}}),
        json!({"id": "generic.petg", "type": "filament", "name": "Generic PETG",
               "settings": {"filament_type": "PETG", "nozzle_temperature": 240, "bed_temperature": 80,
                            "nozzle_temperature_initial_layer": "=nozzle_temperature + 5"}}),
        json!({"id": "process.common", "type": "process", "name": "common", "instantiable": false,
               "settings": {"wall_loops": 2}}),
        json!({"id": "process.0.20", "type": "process", "name": "0.20mm Standard", "inherits": "process.common",
               "compatible": "nozzle_diameter[0] == 0.4", "settings": {"layer_height": 0.2}}),
        json!({"id": "process.0.30", "type": "process", "name": "0.30mm Draft", "inherits": "process.common",
               "compatible": "nozzle_diameter[0] >= 0.6", "settings": {"layer_height": 0.3}}),
    ];
    for p in presets {
        lib.add(preset(p), None).unwrap();
    }
    lib
}

fn schema() -> &'static Schema {
    Schema::builtin()
}

#[test]
fn inheritance_merges_settings_and_tags() {
    let lib = lib();
    let flat = lib.flatten("acme.x1.0.4").unwrap();
    assert_eq!(flat.chain, vec!["acme.x1.0.4", "acme.common"]);
    assert_eq!(flat.tags, vec!["vendor:acme", "nozzle:0.4"]);
    assert_eq!(flat.settings["bed_size_x"].defined_in, "acme.common");
    assert_eq!(flat.settings["nozzle_diameter"].defined_in, "acme.x1.0.4");
}

#[test]
fn stack_priority_and_sources() {
    let lib = lib();
    let cfg = resolve(&lib, schema(), &Selection::new("acme.x1.0.4", &["acme.pla"], Some("process.0.20"))).unwrap();
    assert!(cfg.diagnostics.is_empty(), "{:?}", cfg.diagnostics);

    // Filament producencki nadpisuje generyczny.
    let t = cfg.get_for("nozzle_temperature", 0).unwrap();
    assert_eq!(t.value, Value::Int(220));
    assert_eq!(t.source, Source { layer: Layer::Filament(0), preset: Some("acme.pla".into()) });

    // Wartość odziedziczona z rodzica filamentu.
    let bed = cfg.get_for("bed_temperature", 0).unwrap();
    assert_eq!(bed.source.preset.as_deref(), Some("generic.pla"));

    // overrides filamentu wygrywają z drukarką.
    let r = cfg.get_for("retraction_length", 0).unwrap();
    assert_eq!(r.value, Value::Float(0.5));
    assert_eq!(r.source.layer, Layer::FilamentOverride(0));

    // Ustawienie drukarki z bazy.
    let flavor = cfg.get_for("gcode_flavor", 0).unwrap();
    assert_eq!(flavor.value, Value::Str("klipper".into()));
    assert_eq!(flavor.source, Source { layer: Layer::Printer, preset: Some("acme.common".into()) });

    // Domyślne ze schematu.
    assert_eq!(cfg.get_for("top_shell_layers", 0).unwrap().source.layer, Layer::Default);
}

#[test]
fn formulas_follow_dependencies() {
    let lib = lib();
    let cfg = resolve(&lib, schema(), &Selection::new("acme.x1.0.6", &["generic.petg"], None)).unwrap();
    // line_width = nozzle_diameter[0] * 1.125 (domyślna formuła schematu)
    assert!((cfg.f64("line_width").unwrap() - 0.675).abs() < 1e-9);
    // outer_wall_line_width = line_width (formuła wskazująca na formułę)
    assert!((cfg.f64("outer_wall_line_width").unwrap() - 0.675).abs() < 1e-9);
    // per ekstruder: max_layer_height = nozzle_diameter * 0.75
    assert!((cfg.f64("max_layer_height").unwrap() - 0.45).abs() < 1e-9);
    // formuła w presecie filamentu
    let first = cfg.get_for("nozzle_temperature_initial_layer", 0).unwrap();
    assert_eq!(first.value, Value::Int(245));
    assert_eq!(first.formula.as_deref(), Some("nozzle_temperature + 5"));
}

#[test]
fn per_extruder_values() {
    let lib = lib();
    let cfg = resolve(&lib, schema(), &Selection::new("acme.idex", &["acme.pla", "generic.petg"], None)).unwrap();
    assert_eq!(cfg.extruders, 2);
    assert_eq!(cfg.get("nozzle_diameter").unwrap(), Value::List(vec![Value::Float(0.4), Value::Float(0.6)]));
    assert_eq!(cfg.get("nozzle_temperature").unwrap(), Value::List(vec![Value::Int(220), Value::Int(240)]));
    // override tylko dla ekstrudera z ACME PLA
    assert_eq!(cfg.get("retraction_length").unwrap(), Value::List(vec![Value::Float(0.5), Value::Float(0.7)]));
    // formuła per ekstruder używa dyszy swojego ekstrudera
    let mlh = cfg.get("max_layer_height").unwrap();
    let Value::List(items) = mlh else { panic!() };
    assert!((items[1].as_f64().unwrap() - 0.45).abs() < 1e-9);
}

#[test]
fn too_many_filaments() {
    let lib = lib();
    // Osobne dysze: filamentów nie może być więcej niż ekstruderów.
    let err = resolve(&lib, schema(), &Selection::new("acme.idex", &["acme.pla", "generic.petg", "generic.pla"], None));
    assert!(matches!(err, Err(ConfigError::TooManyFilaments { .. })));
    // Jedna dysza z podajnikiem (domyślnie): każdy filament to kolejny „ekstruder”.
    let cfg = resolve(&lib, schema(), &Selection::new("acme.x1.0.4", &["acme.pla", "generic.petg"], None)).unwrap();
    assert_eq!(cfg.extruders, 2);
    assert_eq!(cfg.get("nozzle_temperature").unwrap(), Value::List(vec![Value::Int(220), Value::Int(240)]));
    assert_eq!(cfg.get("nozzle_diameter").unwrap(), Value::List(vec![Value::Float(0.4), Value::Float(0.4)]));
}

#[test]
fn user_layers_win_and_formula_cycles_are_reported() {
    let lib = lib();
    let mut sel = Selection::new("acme.x1.0.4", &["acme.pla"], Some("process.0.20"));
    let mut values = IndexMap::new();
    values.insert("layer_height".to_string(), json!(0.12));
    values.insert("line_width".to_string(), json!("=outer_wall_line_width"));
    sel.user_layers.push(UserLayer { label: "zmiany".into(), values, extruder: None });
    let cfg = resolve(&lib, schema(), &sel).unwrap();
    assert_eq!(cfg.get_for("layer_height", 0).unwrap().source.layer, Layer::User(0));
    assert!(cfg.has_errors(), "cykl line_width ↔ outer_wall_line_width powinien dać błąd");
    assert!(cfg.diagnostics.iter().any(|d| d.message.contains("cycle")));
}

#[test]
fn invalid_value_falls_back_to_lower_layer() {
    let mut lib = lib();
    lib.add(
        preset(json!({"id": "bad.proc", "type": "process", "name": "bad", "inherits": "process.0.20",
                      "settings": {"wall_loops": "dużo"}})),
        None,
    )
    .unwrap();
    let cfg = resolve(&lib, schema(), &Selection::new("acme.x1.0.4", &[], Some("bad.proc"))).unwrap();
    assert_eq!(cfg.get("wall_loops").unwrap(), Value::Int(2), "błędna wartość pominięta");
    assert!(cfg.has_errors());
}

#[test]
fn compatibility_filters() {
    let lib = lib();
    let s = schema();
    let names =
        |kind, printer| lib.compatible_presets(s, kind, printer).iter().map(|p| p.file.id.clone()).collect::<Vec<_>>();
    assert_eq!(names(PresetType::Process, "acme.x1.0.4"), vec!["process.0.20"]);
    assert_eq!(names(PresetType::Process, "acme.x1.0.6"), vec!["process.0.30"]);
    // Filamenty bez warunku pasują wszędzie, preset bazowy (instantiable=false) jest pominięty.
    assert_eq!(names(PresetType::Filament, "acme.x1.0.4"), vec!["acme.pla", "generic.petg", "generic.pla"]);
    assert!(!names(PresetType::Process, "acme.x1.0.4").contains(&"process.common".to_string()));
}

#[test]
fn compat_checker_matches_compatible_presets() {
    let mut lib = lib();
    // Ten sam warunek w dwóch presetach (zapamiętany wynik), łańcuch z brakującym rodzicem i błędny warunek.
    lib.add(
        preset(json!({"id": "proc.a", "type": "process", "name": "a", "inherits": "process.common",
                      "compatible": "nozzle_diameter[0] == 0.4"})),
        None,
    )
    .unwrap();
    lib.add(
        preset(json!({"id": "proc.b", "type": "process", "name": "b", "inherits": "process.common",
                      "compatible": "nozzle_diameter[0] == 0.4"})),
        None,
    )
    .unwrap();
    lib.add(preset(json!({"id": "proc.orphan", "type": "process", "name": "o", "inherits": "missing"})), None).unwrap();
    lib.add(
        preset(json!({"id": "proc.bad", "type": "process", "name": "x", "compatible": "nozzle_diameter[0] =="})),
        None,
    )
    .unwrap();
    let s = schema();
    for printer in ["acme.x1.0.4", "acme.x1.0.6"] {
        let mut check = lib.compat_checker(s, printer).unwrap();
        for p in lib.of_kind(PresetType::Process) {
            let slow = lib.is_compatible(s, &p.file.id, printer).unwrap_or(false);
            assert_eq!(check.matches(&p.file.id), slow, "{} @ {printer}", p.file.id);
        }
    }
    let mut check = lib.compat_checker(s, "acme.x1.0.4").unwrap();
    assert!(check.matches("proc.a") && check.matches("proc.b"));
    assert!(!check.matches("proc.orphan") && !check.matches("proc.bad") && !check.matches("nope"));
    assert!(lib.compat_checker(s, "missing.printer").is_none());
}

#[test]
fn inheritance_errors() {
    let mut lib = PresetLibrary::new();
    lib.add(preset(json!({"id": "a", "type": "process", "name": "a", "inherits": "b"})), None).unwrap();
    lib.add(preset(json!({"id": "b", "type": "process", "name": "b", "inherits": "a"})), None).unwrap();
    lib.add(preset(json!({"id": "c", "type": "filament", "name": "c", "inherits": "missing"})), None).unwrap();
    lib.add(preset(json!({"id": "d", "type": "filament", "name": "d", "inherits": "a"})), None).unwrap();
    assert!(matches!(lib.flatten("a"), Err(ConfigError::InheritanceCycle(_))));
    assert!(matches!(lib.flatten("c"), Err(ConfigError::NotFound(id)) if id == "missing"));
    assert!(matches!(lib.flatten("d"), Err(ConfigError::ParentKindMismatch { .. })));
    assert!(matches!(
        lib.add(preset(json!({"id": "a", "type": "process", "name": "x"})), None),
        Err(ConfigError::DuplicateId(_))
    ));
}

#[test]
fn validation_reports_problems() {
    let mut lib = lib();
    lib.add(
        preset(json!({"id": "bad.fil", "type": "filament", "name": "bad",
                      "compatible": "has_tag('x') and layer_height > 0",
                      "settings": {"layer_height": 0.2, "fan_max_speed": 150, "unknown_key": 1},
                      "overrides": {"nozzle_diameter": 0.6}})),
        None,
    )
    .unwrap();
    let diags = lib.validate(schema());
    let for_bad: Vec<_> = diags.iter().filter(|d| d.preset.as_deref() == Some("bad.fil")).collect();
    let has = |needle: &str| for_bad.iter().any(|d| d.to_string().contains(needle));
    assert!(has("belongs to a preset of type process"), "{for_bad:#?}");
    assert!(has("out of range"));
    assert!(has("Unknown key"));
    assert!(has("cannot override"));
    assert!(has("is not a printer setting"));
    assert!(has("Does not match any printer"));
    // Poprawne presety nie mają błędów.
    assert!(diags.iter().all(|d| d.preset.as_deref() == Some("bad.fil")), "{diags:#?}");
}

#[test]
fn derive_user_preset_keeps_only_diff() {
    let lib = lib();
    let mut values = IndexMap::new();
    values.insert("nozzle_temperature".to_string(), json!(225)); // różne od rodzica
    values.insert("bed_temperature".to_string(), json!(60)); // takie jak u rodzica
    values.insert("fan_max_speed".to_string(), json!(100)); // takie jak domyślne
    let user = lib.derive_user_preset(schema(), "acme.pla", "user.my-pla", "Moje PLA", &values).unwrap();
    assert_eq!(user.inherits.as_deref(), Some("acme.pla"));
    assert_eq!(user.origin, Origin::User);
    assert_eq!(user.settings.len(), 1);
    assert_eq!(user.settings["nozzle_temperature"], json!(225));

    // Round-trip przez JSON.
    let back = PresetFile::from_json(&user.to_json_pretty()).unwrap();
    assert_eq!(back, user);
}

#[test]
fn detach_flattens() {
    let lib = lib();
    let file = lib.detach("acme.x1.0.4", "user.x1", "Moja X1").unwrap();
    assert!(file.inherits.is_none());
    assert_eq!(file.settings["gcode_flavor"], json!("klipper"));
    assert_eq!(file.tags, vec!["vendor:acme", "nozzle:0.4"]);
}
