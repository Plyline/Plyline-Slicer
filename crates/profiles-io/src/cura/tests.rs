// SPDX-License-Identifier: AGPL-3.0-or-later
//! Testy importu na ręcznie przygotowanych plikach w formacie Cury 5.x
//! (`tests/fixtures/cura/`): kontenery jak z `InstanceContainer.serialize()` (Uranium),
//! definicje wzorowane na `resources/definitions/creality_base.def.json`,
//! `creality_ender3.def.json` i `resources/extruders/creality_base_extruder_0.def.json`.

use super::*;
use std::io::Write;

const GLOBAL: &[u8] = include_bytes!("../../tests/fixtures/cura/fine_petg_global.inst.cfg");
const EXTRUDER: &[u8] = include_bytes!("../../tests/fixtures/cura/fine_petg_extruder.inst.cfg");
const BASE_DEF: &[u8] = include_bytes!("../../tests/fixtures/cura/creality_base.def.json");
const ENDER_DEF: &[u8] = include_bytes!("../../tests/fixtures/cura/creality_ender3.def.json");
const EXTRUDER_DEF: &[u8] = include_bytes!("../../tests/fixtures/cura/creality_base_extruder_0.def.json");
const DELTA: &[u8] = include_bytes!("../../tests/fixtures/cura/my_delta_settings.inst.cfg");

/// Eksport profilu jak `CuraProfileWriter`: ZIP (deflate), wpisy nazwane identyfikatorem.
fn curaprofile() -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("creality_base_fine+petg", opts).unwrap();
        zip.write_all(GLOBAL).unwrap();
        zip.start_file("creality_base_extruder_0_#2_fine+petg", opts).unwrap();
        zip.write_all(EXTRUDER).unwrap();
        zip.finish().unwrap();
    }
    buf.into_inner()
}

fn library() -> PresetLibrary {
    let mut lib = PresetLibrary::new();
    // Presety generyczne i stałe presety testowe drukarek (`tests/fixtures/legacy-profiles`).
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        let diags = lib.load_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System);
        assert!(diags.is_empty(), "{diags:?}");
    }
    lib
}

fn get<'a>(presets: &'a [PresetFile], id: &str) -> &'a PresetFile {
    presets
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("no {id} in {:?}", presets.iter().map(|p| &p.id).collect::<Vec<_>>()))
}

fn sel(kind: Kind, name: &str) -> PresetRef {
    PresetRef { kind, name: name.into(), app: None }
}

#[test]
fn curaprofile_to_process_and_filament() {
    let mut b = CuraBundle::default();
    assert_eq!(b.add_file("Fine PETG.curaprofile", &curaprofile()).unwrap(), 2);
    let entries = b.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0].kind, entries[0].name.as_str()), (Kind::Process, "Fine PETG"));

    let lib = library();
    let res = import(&b, Schema::builtin(), &lib, &[sel(Kind::Process, "Fine PETG")]);
    let r = &res.report;
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!((r.processes, r.filaments, r.printers), (1, 1, 0));

    let p = get(&res.presets, "cura.process.fine_petg");
    // Najbliższy systemowy proces dla 0,16 mm.
    assert_eq!(p.inherits.as_deref(), Some("generic.process.0.16.0.4"));
    assert!(p.tags.contains(&"source:cura".to_string()));
    assert!(p.source.as_deref().unwrap().starts_with("Cura, "));
    let s = &p.settings;
    assert!(!s.contains_key("layer_height"), "same as the base preset");
    assert_eq!(s["wall_loops"], json!(3));
    assert_eq!(s["sparse_infill_density"], json!(18.0));
    assert_eq!(s["sparse_infill_pattern"], json!("gyroid"));
    // =speed_print * 1.25 i pochodne fdmprinter (speed_wall_0 = speed_print / 2).
    assert_eq!(s["sparse_infill_speed"], json!(87.5));
    assert_eq!(s["outer_wall_speed"], json!(35.0));
    // =layer_height * 6 → 0,96 mm → 6 warstw (górnych tyle samo co w bazie – nie zapisane).
    assert_eq!(s["bottom_shell_layers"], json!(6));
    assert!(!s.contains_key("top_shell_layers"));
    assert_eq!(s["enable_support"], json!(true));
    assert_eq!(s["support_type"], json!("tree"));
    assert_eq!(s["support_on_build_plate_only"], json!(true));
    assert_eq!(s["seam_position"], json!("rear"));
    assert_eq!(s["skirt_loops"], json!(2));
    // Skirt: bez brimu – jak domyślnie, więc nie zapisane.
    assert!(!s.contains_key("brim_type"));

    let f = get(&res.presets, "cura.filament.fine_petg");
    assert_eq!(f.inherits.as_deref(), Some("generic.filament.petg"));
    assert_eq!(f.settings["nozzle_temperature"], json!(235));
    assert_eq!(f.settings["nozzle_temperature_initial_layer"], json!(240));
    assert_eq!(f.settings["bed_temperature"], json!(75));
    assert_eq!((f.settings["fan_min_speed"].clone(), f.settings["fan_max_speed"].clone()), (json!(40), json!(40)));
    // Retrakcja: nadpisania filamentu (prędkość z retraction_speed przez formułę fdmprinter).
    assert_eq!(f.overrides["retraction_length"], json!(1.2));
    assert_eq!(f.overrides["retraction_speed"], json!(35.0));
    assert_eq!(f.overrides["deretraction_speed"], json!(35.0));

    // Formuła z nieznaną zmienną – pominięta z ostrzeżeniem; nieznane ustawienie w raporcie.
    assert!(
        r.warnings.iter().any(|w| w.contains("support_tree_branch_diameter") && w.contains("my_plugin_factor")),
        "{:?}",
        r.warnings
    );
    assert!(!p.settings.contains_key("tree_support_branch_diameter"));
    assert_eq!(r.unmapped.keys().collect::<Vec<_>>(), ["wall_0_wipe_dist"]);
    // Wszystko przechodzi walidację schematu.
    for preset in &res.presets {
        for (k, v) in &preset.settings {
            Schema::builtin().coerce(Schema::builtin().get(k).unwrap(), v).unwrap();
        }
    }
}

#[test]
fn definition_makes_printer_and_binds_profile() {
    let mut b = CuraBundle::default();
    b.add_file("creality_base.def.json", BASE_DEF).unwrap();
    b.add_file("creality_ender3.def.json", ENDER_DEF).unwrap();
    b.add_file("creality_base_extruder_0.def.json", EXTRUDER_DEF).unwrap();
    b.add_file("fine_petg_global.inst.cfg", GLOBAL).unwrap();
    b.add_file("fine_petg_extruder.inst.cfg", EXTRUDER).unwrap();
    let entries = b.entries();
    assert_eq!(
        entries.iter().filter(|e| e.kind == Kind::Machine).map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["Creality Ender-3 / Ender-3 v2"]
    );

    let lib = library();
    let printer = "Creality Ender-3 / Ender-3 v2";
    let res = import(&b, Schema::builtin(), &lib, &[sel(Kind::Machine, printer), sel(Kind::Process, "Fine PETG")]);
    assert!(res.report.errors.is_empty(), "{:?}", res.report.errors);
    let pr = get(&res.presets, "cura.printer.creality_ender_3_ender_3_v2");
    assert_eq!(pr.inherits.as_deref(), Some("fdm.printer.common"));
    assert_eq!(pr.settings["bed_size_x"], json!(235.0));
    assert_eq!(pr.settings["bed_size_y"], json!(235.0));
    assert_eq!(pr.settings["max_print_height"], json!(250.0));
    assert_eq!(pr.settings["nozzle_diameter"], json!(0.4));
    assert_eq!(pr.settings["gcode_flavor"], json!("marlin2"));
    assert_eq!(pr.settings["machine_max_speed_z"], json!(10.0));
    assert_eq!(pr.settings["retraction_length"], json!(5.0));
    let start = pr.settings["start_gcode"].as_str().unwrap();
    assert!(start.contains("M104 S{nozzle_temperature_initial_layer[0]}"), "{start}");
    assert!(pr.settings["end_gcode"].as_str().unwrap().contains("Y{bed_size_y}"));
    assert!(pr.tags.contains(&"cura:creality_ender_3_ender_3_v2".to_string()));

    let p = get(&res.presets, "cura.process.fine_petg");
    assert_eq!(p.compatible.as_deref(), Some("has_tag('cura:creality_ender_3_ender_3_v2')"));
    // Wartości definicji też obowiązują (speed_travel z creality_base: speed_print 70 → 175).
    assert_eq!(p.settings["travel_speed"], json!(175.0));
    // creality_base wyłącza sterowanie przyspieszeniem – przyspieszenia nie są przenoszone.
    assert!(!p.settings.contains_key("default_acceleration"));
    // retraction_hop_enabled = support_enable (True w profilu) → z-hop 0,2 mm w filamencie.
    let f = get(&res.presets, "cura.filament.fine_petg");
    assert_eq!(f.overrides["z_hop"], json!(0.2));
    assert_eq!(f.compatible, p.compatible);
    // Podpory drzewiaste bez wypełnienia (support_infill_rate 0) – odstęp zostaje z bazy.
    assert!(!p.settings.contains_key("support_base_pattern_spacing"));
    assert!(!p.settings.contains_key("infill_combination"));
    assert_eq!(res.report.warnings.len(), 2, "{:?}", res.report.warnings);
}

#[test]
fn definition_changes_without_definition() {
    let mut b = CuraBundle::default();
    b.add_file("my_delta_settings.inst.cfg", DELTA).unwrap();
    let entries = b.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0].kind, entries[0].name.as_str()), (Kind::Machine, "My Delta"));
    let res = import(&b, Schema::builtin(), &library(), &[sel(Kind::Machine, "My Delta")]);
    let pr = get(&res.presets, "cura.printer.my_delta");
    assert_eq!(pr.settings["bed_shape"], json!("circle"));
    assert_eq!(pr.settings["bed_origin"], json!("center"));
    assert_eq!(pr.settings["gcode_flavor"], json!("reprapfirmware"));
    assert_eq!(
        pr.settings["start_gcode"],
        json!(
            "G28 ;Home\nG1 Z15.0 F6000 ;Move the platform down 15mm\n;Prime the extruder\nG92 E0\nM117 Printing {filament_type[0]}"
        )
    );
}

#[test]
fn profile_without_layer_height_uses_quality_type() {
    let text = "[general]\nversion = 4\nname = Draft fast\ndefinition = fdmprinter\n\n[metadata]\ntype = quality_changes\nquality_type = draft\nsetting_version = 22\n\n[values]\ninfill_sparse_density = 10\nlayer_height_0 = =layer_height * 1.5\nmachine_nozzle_size = 0.6\n\n";
    let mut b = CuraBundle::default();
    b.add_file("draft.inst.cfg", text.as_bytes()).unwrap();
    let res = import(&b, Schema::builtin(), &library(), &[sel(Kind::Process, "Draft fast")]);
    let p = get(&res.presets, "cura.process.draft_fast");
    assert_eq!(p.inherits.as_deref(), Some("generic.process.0.28.0.4"));
    // Wysokość warstwy z presetu bazowego (0,28) w formule.
    assert_eq!(p.settings["initial_layer_height"], json!(0.42));
    assert_eq!(p.compatible.as_deref(), Some("nozzle_diameter[0] == 0.6"));
    assert!(res.report.warnings.iter().any(|w| w.contains("nozzle_diameter")), "{:?}", res.report.warnings);
    assert_eq!(res.report.filaments, 0, "{:?}", res.presets);
}

#[test]
fn unknown_files_and_names() {
    let mut b = CuraBundle::default();
    assert!(b.add_file("x.inst.cfg", b"not a profile").is_err());
    assert!(b.add_file("x.def.json", b"{\"name\": 1}").is_err());
    let res = import(&b, Schema::builtin(), &library(), &[sel(Kind::Process, "Nope")]);
    assert_eq!(res.report.errors.len(), 1);
    assert!(is_cura_file(Path::new("a/B.CURAPROFILE")) && is_cura_file(Path::new("x.inst.cfg")));
    assert!(!is_cura_file(Path::new("x.json")));
}

/// Kontener `quality_changes` o nazwie `name` dla drukarki `definition`.
fn profile(name: &str, definition: &str, layer: f64) -> String {
    format!(
        "[general]\nversion = 4\nname = {name}\ndefinition = {definition}\n\n[metadata]\ntype = quality_changes\nquality_type = normal\nsetting_version = 22\n\n[values]\nlayer_height = {layer}\ninfill_sparse_density = 33\n\n"
    )
}

#[test]
fn same_named_profiles_of_different_printers_get_distinct_ids() {
    let mut b = CuraBundle::default();
    b.add_file("a.inst.cfg", profile("Fine", "creality_ender3", 0.12).as_bytes()).unwrap();
    b.add_file("b.inst.cfg", profile("Fine", "ultimaker_s5", 0.28).as_bytes()).unwrap();
    // Dawniej jedna pozycja „Fine” łącząca kontenery obu drukarek i jeden identyfikator.
    let names: Vec<String> = b.entries().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["Fine (creality_ender3)", "Fine (ultimaker_s5)"]);
    let refs: Vec<PresetRef> = names.iter().map(|n| sel(Kind::Process, n)).collect();
    let res = import(&b, Schema::builtin(), &library(), &refs);
    assert!(res.report.errors.is_empty(), "{:?}", res.report.errors);
    let ids: Vec<&str> = res.presets.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["cura.process.fine_creality_ender3", "cura.process.fine_ultimaker_s5"]);
    assert_eq!(get(&res.presets, ids[0]).inherits.as_deref(), Some("generic.process.0.12.0.4"));
    assert_eq!(get(&res.presets, ids[1]).inherits.as_deref(), Some("generic.process.0.28.0.4"));

    // Nazwy dające ten sam slug („Fine!” i „Fine?”) – też różne identyfikatory.
    let mut b = CuraBundle::default();
    b.add_file("a.inst.cfg", profile("Fine!", "x", 0.2).as_bytes()).unwrap();
    b.add_file("b.inst.cfg", profile("Fine?", "x", 0.2).as_bytes()).unwrap();
    let res = import(&b, Schema::builtin(), &library(), &[sel(Kind::Process, "Fine!"), sel(Kind::Process, "Fine?")]);
    let mut ids: Vec<&str> = res.presets.iter().map(|p| p.id.as_str()).collect();
    ids.dedup();
    assert_eq!(ids.len(), 2, "{ids:?}");
}

#[test]
fn existing_user_preset_from_another_source_is_not_overwritten() {
    let mut lib = library();
    let mut mine = PresetFile::new("cura.process.fine", PresetType::Process, "Fine");
    mine.origin = Origin::User;
    mine.inherits = Some("generic.process.0.20.0.4".into());
    mine.source = Some("my own".into());
    lib.upsert(mine, None);
    let mut b = CuraBundle::default();
    b.add_file("a.inst.cfg", profile("Fine", "x", 0.2).as_bytes()).unwrap();
    let res = import(&b, Schema::builtin(), &lib, &[sel(Kind::Process, "Fine")]);
    assert_eq!(res.presets[0].id, "cura.process.fine_2");
    // Ponowny import tego samego profilu (to samo źródło) aktualizuje ten sam preset.
    let again = res.presets[0].clone();
    lib.upsert(again, None);
    let res2 = import(&b, Schema::builtin(), &lib, &[sel(Kind::Process, "Fine")]);
    assert_eq!(res2.presets[0].id, "cura.process.fine_2");
}

#[test]
fn raft_adhesion_is_imported() {
    let text = "[general]\nversion = 4\nname = Raft\ndefinition = fdmprinter\n\n[metadata]\ntype = quality_changes\nquality_type = normal\nsetting_version = 22\n\n[values]\nlayer_height = 0.2\nadhesion_type = raft\nraft_airgap = 0.25\nraft_margin = 5\nbrim_gap = 0.1\n\n";
    let mut b = CuraBundle::default();
    b.add_file("raft.inst.cfg", text.as_bytes()).unwrap();
    let res = import(&b, Schema::builtin(), &library(), &[sel(Kind::Process, "Raft")]);
    let p = get(&res.presets, "cura.process.raft");
    // Podstawa + 1 środkowa + 2 wierzchnie (domyślne Cura).
    assert_eq!(p.settings["raft_layers"], json!(4));
    assert_eq!(p.settings["raft_contact_distance"], json!(0.25));
    assert_eq!(p.settings["raft_expansion"], json!(5.0));
    assert_eq!(p.settings["brim_object_gap"], json!(0.1));
    assert!(!res.report.warnings.iter().any(|w| w.contains("raft")), "{:?}", res.report.warnings);
}
