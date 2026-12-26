// SPDX-License-Identifier: AGPL-3.0-or-later
//! Cała wbudowana biblioteka `profiles/` (pakiety wygenerowane z profili producentów):
//! każda drukarka się rozwija (stół, dysza, odmiana G-code), jej G-code startowy, końcowy,
//! zmiany warstwy i zmiany narzędzia renderuje się bez błędów szablonów, a wszystkie presety
//! przechodzą walidację. Dla próbki drukarek każdego producenta – pełne cięcie kostki
//! z walidacją struktury G-code.

mod support;

use config::{Origin, PresetLibrary, PresetType, ResolvedConfig, Schema, Selection, Severity, UserLayer, resolve};
use core_geom::Vec3;
use mesh::primitives::cuboid;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;
use support::{BedVolume, validate_with_slack};

fn library() -> PresetLibrary {
    let mut lib = PresetLibrary::new();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
    let diags = lib.load_dir(&dir, Origin::System);
    assert!(diags.is_empty(), "{diags:?}");
    lib
}

/// Drukarka + PLA (na każdy ekstruder) + pierwszy zgodny proces producenta.
fn config_for(lib: &PresetLibrary, printer: &str, set: &[(&str, serde_json::Value)]) -> ResolvedConfig {
    let schema = Schema::builtin();
    let probe = resolve(lib, schema, &Selection::printer_only(printer)).unwrap();
    let n = probe.extruders.max(1);
    let fils = vec!["generic.filament.pla"; n];
    let process = lib
        .compatible_presets(schema, PresetType::Process, printer)
        .into_iter()
        .map(|p| p.file.id.clone())
        .find(|id| !id.starts_with("generic."));
    let mut sel = Selection::new(printer, &fils, process.as_deref().or(Some("generic.process.0.20.0.4")));
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: set.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        extruder: None,
    });
    resolve(lib, schema, &sel).unwrap()
}

/// Cięcie małej kostki (na wielu ekstruderach – dwie kostki, druga drugim ekstruderem, żeby
/// wyrenderować G-code zmiany narzędzia) i kontrola możliwości zapisu.
fn slice_cube(lib: &PresetLibrary, printer: &str, layers: f64, check: bool) -> Result<(), String> {
    // Pełna walidacja sprawdza G-code generatora z ustawieniami drukarki (retrakcje, wycieranie,
    // odmiana G-code); szablony producenta bywają poza jej regułami (ruchy E przed M82/M83,
    // parkowanie głowicy poza stołem, makra Klippera), więc wtedy są puste.
    let own: &[(&str, serde_json::Value)] = &[
        ("start_gcode", json!("")),
        ("end_gcode", json!("")),
        ("before_layer_change_gcode", json!("")),
        ("layer_change_gcode", json!("")),
        ("toolchange_gcode", json!("")),
    ];
    let cfg = config_for(lib, printer, if check { own } else { &[] });
    assert!(!cfg.has_errors(), "{printer}: {:?}", cfg.diagnostics);
    let bed = BedVolume::from_config(&cfg);
    let (cx, cy) = ((bed.x0 + bed.x1) / 2.0, (bed.y0 + bed.y1) / 2.0);
    let h = layers * cfg.f64("layer_height").unwrap_or(0.2);
    let a = cuboid(Vec3::new(cx - 12.0, cy - 5.0, 0.0), Vec3::new(10.0, 10.0, h));
    let b = cuboid(Vec3::new(cx + 2.0, cy - 5.0, 0.0), Vec3::new(10.0, 10.0, h));
    let multi = cfg.extruders > 1;
    let second = multi.then(|| config_for(lib, printer, &[("extruder", json!(2))]));
    let mut objs =
        vec![slicer::SliceObject { mesh: &a, config: None, ranges: vec![], paint: None, layer_profile: None }];
    if let Some(s) = &second {
        objs.push(slicer::SliceObject { mesh: &b, config: Some(s), ranges: vec![], paint: None, layer_profile: None });
    }
    let result = slicer::slice_objects(&objs, &cfg).unwrap_or_else(|e| panic!("{printer}: {e}"));
    let job = gcode::JobInfo {
        printer: printer.into(),
        filament: "PLA".into(),
        process: "test".into(),
        objects: vec![],
        mesh: None,
        layer_actions: Vec::new(),
    };
    let layers_n = result.layers.len();
    let out = gcode::generate(&result, &cfg, &job).checked()?;
    if check {
        // Najdłuższa retrakcja: zwykła i przy zmianie narzędzia (osobne dysze).
        let retract = (0..cfg.extruders.max(1))
            .flat_map(|i| ["retraction_length", "retract_length_toolchange"].map(|k| (k, i)))
            .filter_map(|(k, i)| cfg.get_for(k, i).and_then(|e| e.value.as_f64()))
            .fold(0.0, f64::max);
        if let Ok(d) = std::env::var("PLYLINE_DUMP_DIR") {
            std::fs::write(Path::new(&d).join(format!("{printer}.gcode")), &out.text).unwrap();
        }
        // Ujemny powrót po retrakcji (np. Geeetech −0.2 mm) zostawia filament celowo cofnięty.
        let slack = (0..cfg.extruders.max(1))
            .flat_map(|i| ["retract_restart_extra", "retract_restart_extra_toolchange"].map(|k| (k, i)))
            .filter_map(|(k, i)| cfg.get_for(k, i).and_then(|e| e.value.as_f64()))
            .fold(0.0, |a: f64, v| a.max(-v));
        let errors = validate_with_slack(&out.text, &bed, layers_n, retract, slack);
        assert!(errors.is_empty(), "{printer}: invalid G-code:\n  {}", errors.join("\n  "));
    }
    Ok(())
}

#[test]
fn every_printer_resolves_and_renders_gcode() {
    let lib = library();
    let schema = Schema::builtin();
    let errors: Vec<_> = lib.validate(schema).into_iter().filter(|d| d.severity == Severity::Error).collect();
    assert!(errors.is_empty(), "{} errors, first: {:?}", errors.len(), &errors[..errors.len().min(10)]);

    let printers: Vec<String> =
        lib.of_kind(PresetType::Printer).filter(|p| p.file.instantiable).map(|p| p.file.id.clone()).collect();
    assert!(printers.len() > 1000, "{} printers", printers.len());
    let mut generation_errors: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut vendors: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for id in &printers {
        let cfg = resolve(&lib, schema, &Selection::printer_only(id)).unwrap();
        assert!(!cfg.has_errors(), "{id}: {:?}", cfg.diagnostics);
        for k in ["bed_size_x", "bed_size_y", "max_print_height", "nozzle_diameter"] {
            assert!(cfg.f64(k).is_some_and(|v| v > 0.0), "{id}: {k}");
        }
        assert!(cfg.get("gcode_flavor").and_then(|v| v.as_str().map(str::to_string)).is_some(), "{id}");
        let flat = lib.flatten(id).unwrap();
        let model = flat.printer_model.clone().unwrap_or_else(|| panic!("{id}: no printer model"));
        assert!(lib.get(&model).is_some(), "{id}: {model}");
        let vendor =
            flat.tags.iter().find_map(|t| t.strip_prefix("vendor:")).unwrap_or_else(|| panic!("{id}: no vendor tag"));
        vendors.entry(vendor.to_string()).or_default().push(id.clone());
        // Każda drukarka: G-code startowy/końcowy/zmiany warstwy/narzędzia przez generator.
        if let Err(e) = slice_cube(&lib, id, 2.0, false) {
            generation_errors.entry(e).or_default().push(id.clone());
        }
    }
    let report: Vec<String> =
        generation_errors.iter().map(|(e, ids)| format!("{e} – {} printers, e.g. {}", ids.len(), ids[0])).collect();
    assert!(report.is_empty(), "G-code errors:\n{}", report.join("\n"));

    // Próbka: pierwsza i ostatnia drukarka każdego producenta – pełna walidacja G-code.
    for ids in vendors.values() {
        let mut sample = vec![&ids[0], &ids[ids.len() - 1]];
        sample.dedup();
        for id in sample {
            slice_cube(&lib, id, 5.0, true).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
    }
}

/// Dotychczasowe identyfikatory (testy, wybory użytkowników) istnieją dalej.
#[test]
fn legacy_ids_and_accessories() {
    let lib = library();
    let schema = Schema::builtin();
    for id in ["bambu.a1.0.4", "prusa.mk4s.0.4", "creality.k1.0.4", "creality.k1max.0.4"] {
        assert!(lib.get(id).is_some_and(|p| p.file.instantiable), "{id}");
    }
    let cfg = |id: &str| resolve(&lib, schema, &Selection::printer_only(id)).unwrap();
    let k1max = cfg("creality.k1max.0.4");
    assert_eq!(k1max.get("auxiliary_fan").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(k1max.get("support_air_filtration").and_then(|v| v.as_bool()), Some(true));
    // Wentylator komory K1 / K1 Max / K1C (`temperature_fan chamber_fan`) – natywne polecenie Klippera.
    let s = |c: &ResolvedConfig, k: &str| c.get(k).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    for id in ["creality.k1max.0.4", "creality.k1.0.4", "creality.k1c.0.4"] {
        let c = cfg(id);
        assert_eq!(c.get("support_chamber_temp_control").and_then(|v| v.as_bool()), Some(true), "{id}");
        assert_eq!(s(&c, "chamber_temp_command"), "set_temperature_fan_target", "{id}");
        assert_eq!(s(&c, "chamber_fan_name"), "chamber_fan", "{id}");
    }
    let k1se = cfg("creality.k1se.0.4");
    assert_eq!(k1se.get("support_chamber_temp_control").and_then(|v| v.as_bool()), Some(false));
    assert_eq!(k1max.f64("bed_size_x"), Some(300.0));
    let flavor = |id: &str| cfg(id).get("gcode_flavor").and_then(|v| v.as_str().map(str::to_string)).unwrap();
    assert_eq!(flavor("bambu.a1.0.4"), "bambu");
    assert_eq!(flavor("prusa.mk4s.0.4"), "prusa");
    assert_eq!(flavor("creality.k1.0.4"), "klipper");
    assert_eq!(
        cfg("prusa.mk4s.0.4").get("printer_model").and_then(|v| v.as_str().map(str::to_string)).as_deref(),
        Some("MK4S")
    );
    // Model z okładką i listą dysz.
    let model = lib.get("bambu.model.a1").unwrap();
    assert_eq!(model.file.metadata["vendor"], json!("Bambu Lab"));
    assert!(model.file.metadata["nozzles"].as_array().is_some_and(|n| n.len() >= 2));
    if let Some(cover) = model.file.metadata.get("cover").and_then(|c| c.as_str()) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles/bambu").join(cover);
        assert!(path.is_file(), "{}", path.display());
    }
}

/// Każda drukarka ma zgodny filament i proces, a proces – także z własnego pakietu (warunki na
/// tagach `model:` / `nozzle:` / `printer:` ją obejmują). Filamentów producenta może nie być:
/// profile Orca części producentów przypisują je tylko wybranym modelom (np. Sovol – SV06 ACE,
/// SV07, SV08, Zero; RatRig – dysze 0.4–0.6), a pozostałe drukarki korzystają z filamentów
/// ogólnych – jak w OrcaSlicerze z OrcaFilamentLibrary. Lista takich drukarek idzie na stderr.
#[test]
fn every_printer_has_compatible_filaments_and_processes() {
    let lib = library();
    let schema = Schema::builtin();
    let ids = |kind: PresetType| -> Vec<String> {
        lib.of_kind(kind).filter(|p| p.file.instantiable).map(|p| p.file.id.clone()).collect()
    };
    let (filaments, processes) = (ids(PresetType::Filament), ids(PresetType::Process));
    let mut no_own_filament: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut errors = Vec::new();
    for printer in ids(PresetType::Printer).iter().filter(|id| !id.starts_with("generic.")) {
        let vendor = printer.split('.').next().unwrap();
        let own = |id: &&String| id.starts_with(&format!("{vendor}."));
        let mut checker = lib.compat_checker(schema, printer).unwrap();
        if !filaments.iter().any(|id| checker.matches(id)) {
            errors.push(format!("{printer}: no compatible filament"));
        }
        if !processes.iter().filter(own).any(|id| checker.matches(id)) {
            errors.push(format!("{printer}: no compatible process of its vendor"));
        }
        let vendor_filaments: Vec<_> = filaments.iter().filter(own).collect();
        if !vendor_filaments.is_empty() && !vendor_filaments.iter().any(|id| checker.matches(id)) {
            no_own_filament.entry(vendor.to_string()).or_default().push(printer.clone());
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
    let n: usize = no_own_filament.values().map(Vec::len).sum();
    eprintln!("{n} printers use only generic filaments (their vendor's filaments name other models):");
    for (vendor, printers) in &no_own_filament {
        eprintln!("  {vendor}: {}", printers.join(", "));
    }
}
