// SPDX-License-Identifier: AGPL-3.0-or-later
//! Formaty drukarek: blok `M862` Prusy, postęp `M73`, paczka Bambu `.gcode.3mf`
//! (odczytana z powrotem: struktura ZIP, MD5, metadane) i binarny G-code `.bgcode`.

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use gcode::package::{self, OutputFormat, PlateMeta, bambu, bgcode};
use mesh::TriangleMesh;
use mesh::primitives::cuboid;
use serde_json::{Value, json};
use std::io::Read;
use std::sync::Arc;

fn config(printer: &str, filaments: &[&str], set: &[(&str, Value)]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    // Presety generyczne i stałe presety testowe drukarek (`tests/fixtures/legacy-profiles`:
    // dawne ręcznie pisane Bambu A1, Prusa MK4S, Creality K1/K1 Max) – testy nie zależą od
    // generowanej biblioteki producentów.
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

fn cube(at: (f64, f64), size: f64) -> TriangleMesh {
    cuboid(core_geom::Vec3::new(at.0, at.1, 0.0), core_geom::Vec3::new(size, size, size))
}

fn slice(cfg: &ResolvedConfig, mesh: TriangleMesh) -> (gcode::GcodeOutput, gcode::JobInfo) {
    let result = slicer::slice(&mesh, cfg).unwrap();
    let job = gcode::JobInfo {
        printer: "Bambu Lab A1 0.4 nozzle".into(),
        filament: "Generic PLA".into(),
        process: "0.20mm".into(),
        objects: vec![gcode::objects::ObjectInfo::from_mesh("kostka & <1>", &mesh)],
        mesh: Some(Arc::new(mesh)),
        layer_actions: Vec::new(),
    };
    (gcode::generate(&result, cfg, &job), job)
}

fn code_lines(text: &str) -> Vec<&str> {
    text.lines().filter(|l| !l.starts_with(';') && !l.is_empty()).collect()
}

#[test]
fn prusa_printer_check_block() {
    let cfg = config("prusa.mk4s.0.4", &["generic.filament.pla"], &[]);
    let (out, _) = slice(&cfg, cube((115.0, 95.0), 10.0));
    let lines = code_lines(&out.text);
    // Pierwsze polecenia pliku: sprawdzenie dyszy, modelu, poziomu G-code i input shapera.
    assert_eq!(lines[0], "M862.1 P0.4 A0 F0 ; nozzle check");
    assert_eq!(lines[1], "M862.3 P \"MK4S\" ; printer model check");
    assert_eq!(lines[2], "M862.5 P2 ; g-code level check");
    assert_eq!(lines[3], "M862.6 P\"Input shaper\" ; FW feature check");
    assert!(out.text.contains("; printer_model = MK4S\n"));
    assert!(out.warnings.iter().all(|w| !w.contains("phase 2")), "{:?}", out.warnings);

    // Dysza wysokoprzepływowa i filament ścierny – flagi F i A jak w PrusaSlicerze.
    let cfg = config(
        "prusa.mk4s.0.4",
        &["generic.filament.pla"],
        &[("nozzle_high_flow", json!(true)), ("filament_abrasive", json!(true))],
    );
    let (out, _) = slice(&cfg, cube((115.0, 95.0), 10.0));
    assert_eq!(code_lines(&out.text)[0], "M862.1 P0.4 A1 F1 ; nozzle check");

    // Inny model z ustawienia `printer_model`, większa dysza.
    let cfg = config("prusa.mk4s.0.4", &["generic.filament.pla"], &[("printer_model", json!("MK3S"))]);
    let (out, _) = slice(&cfg, cube((115.0, 95.0), 10.0));
    assert_eq!(
        code_lines(&out.text)[..2],
        ["M862.3 P \"MK3S\" ; printer model check", "M862.1 P0.4 ; nozzle diameter check"]
    );

    // G-code startowy z własnym M862 (np. zaimportowany z PrusaSlicera) – bez dubla.
    let cfg = config("prusa.mk4s.0.4", &["generic.filament.pla"], &[("start_gcode", json!("M862.3 P \"MK4S\"\nG28"))]);
    let (out, _) = slice(&cfg, cube((115.0, 95.0), 10.0));
    assert_eq!(code_lines(&out.text).iter().filter(|l| l.starts_with("M862.3")).count(), 1);

    // Inne odmiany nie dostają M862.
    let cfg = config("creality.k1.0.4", &["generic.filament.pla"], &[]);
    let (out, _) = slice(&cfg, cube((115.0, 95.0), 10.0));
    assert!(!out.text.contains("M862"));
    assert!(!out.text.contains("M73 P"));
}

#[test]
fn progress_m73_for_prusa_and_bambu() {
    let cfg = config("prusa.mk4s.0.4", &["generic.filament.pla"], &[]);
    let (out, _) = slice(&cfg, cube((115.0, 95.0), 10.0));
    let m73: Vec<&str> = out.text.lines().filter(|l| l.starts_with("M73 P")).collect();
    assert_eq!(m73.len(), out.stats.layers + 1);
    assert!(m73[0].starts_with("M73 P0 R"));
    assert_eq!(*m73.last().unwrap(), "M73 P100 R0");
    let pct: Vec<u32> = m73.iter().map(|l| l[5..].split(' ').next().unwrap().parse().unwrap()).collect();
    assert!(pct.windows(2).all(|w| w[0] <= w[1]), "{pct:?}");
    // Pozostały czas ostatniej warstwy = czas tej warstwy i końcówki wydruku (bez części
    // przed pierwszą warstwą); pierwszej – nie więcej niż cały czas wydruku.
    let rem: Vec<u64> = m73.iter().map(|l| l.rsplit('R').next().unwrap().parse().unwrap()).collect();
    let layers_s: f64 = out.stats.layer_times.iter().sum();
    assert!(rem[0] <= (out.stats.time_s / 60.0).ceil() as u64);
    let last = out.stats.layer_times.last().unwrap() + (out.stats.time_s - layers_s).max(0.0);
    assert!(rem[rem.len() - 2] <= (last / 60.0).ceil() as u64, "{rem:?} {last}");
    // Każdy M73 tuż przed znacznikiem warstwy (poza końcowym).
    let lines: Vec<&str> = out.text.lines().collect();
    for (i, l) in lines.iter().enumerate() {
        if l.starts_with("M73 P") && *l != "M73 P100 R0" {
            assert_eq!(lines[i + 1], ";BEFORE_LAYER_CHANGE");
        }
    }

    let cfg = config("bambu.a1.0.4", &["generic.filament.pla"], &[]);
    let (out, _) = slice(&cfg, cube((118.0, 118.0), 10.0));
    assert!(out.text.contains("M73 L1\n") && out.text.contains(&format!("M73 L{}\n", out.stats.layers)));
    assert!(out.text.contains("; HEADER_BLOCK_START\n"));
    assert!(out.text.contains(&format!("; total layer number: {}\n", out.stats.layers)));
}

fn entry(z: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>, name: &str) -> Vec<u8> {
    let mut v = Vec::new();
    z.by_name(name).unwrap_or_else(|e| panic!("{name}: {e}")).read_to_end(&mut v).unwrap();
    v
}

#[test]
fn bambu_gcode_3mf_package() {
    let cfg = config("bambu.a1.0.4", &["generic.filament.pla"], &[]);
    let (out, job) = slice(&cfg, cube((118.0, 118.0), 20.0));
    let meta = PlateMeta::new(&cfg, &out, &job);
    assert_eq!(OutputFormat::preferred(&meta), OutputFormat::Gcode3mf);
    let pkg = package::write(OutputFormat::Gcode3mf, out.text.as_bytes(), &meta).unwrap();

    let mut z = zip::ZipArchive::new(std::io::Cursor::new(pkg.clone())).unwrap();
    let mut names: Vec<String> = (0..z.len()).map(|i| z.by_index(i).unwrap().name().unwrap().to_string()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "3D/3dmodel.model",
            "Metadata/_rels/model_settings.config.rels",
            "Metadata/model_settings.config",
            "Metadata/plate_1.gcode",
            "Metadata/plate_1.gcode.md5",
            "Metadata/plate_1.png",
            "Metadata/plate_1_small.png",
            "Metadata/project_settings.config",
            "Metadata/slice_info.config",
            "[Content_Types].xml",
            "_rels/.rels",
        ]
    );
    // G-code bez zmian, MD5 jak w Bambu Studio (32 wielkie litery hex).
    let g = entry(&mut z, "Metadata/plate_1.gcode");
    assert_eq!(g, out.text.as_bytes());
    let md5 = String::from_utf8(entry(&mut z, "Metadata/plate_1.gcode.md5")).unwrap();
    assert_eq!(md5, bambu::md5_hex(&g));
    assert!(md5.len() == 32 && md5.chars().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase()));

    // Miniatury PNG 512×512 i 128×128.
    for (name, size) in [("Metadata/plate_1.png", 512u32), ("Metadata/plate_1_small.png", 128)] {
        let png = entry(&mut z, name);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let (w, h) =
            (u32::from_be_bytes(png[16..20].try_into().unwrap()), u32::from_be_bytes(png[20..24].try_into().unwrap()));
        assert_eq!((w, h), (size, size), "{name}");
    }

    // Relacje i ustawienia płyty wskazują G-code i miniatury.
    let rels = String::from_utf8(entry(&mut z, "_rels/.rels")).unwrap();
    assert!(rels.contains("Target=\"/3D/3dmodel.model\"") && rels.contains("Target=\"/Metadata/plate_1_small.png\""));
    let ms = String::from_utf8(entry(&mut z, "Metadata/model_settings.config")).unwrap();
    assert!(ms.contains("<metadata key=\"gcode_file\" value=\"Metadata/plate_1.gcode\"/>"));
    assert!(ms.contains("<metadata key=\"plater_id\" value=\"1\"/>"));
    let msr = String::from_utf8(entry(&mut z, "Metadata/_rels/model_settings.config.rels")).unwrap();
    assert!(msr.contains("http://schemas.bambulab.com/package/2021/gcode"));
    let model = String::from_utf8(entry(&mut z, "3D/3dmodel.model")).unwrap();
    assert!(model.contains("<build/>") && model.contains("BambuStudio:3mfVersion"));
    assert!(model.contains("<metadata name=\"Title\">kostka &amp; &lt;1&gt;</metadata>"));

    // slice_info: model drukarki, dysza, czas, masa, filament, obiekt.
    let info = String::from_utf8(entry(&mut z, "Metadata/slice_info.config")).unwrap();
    let meta_value = |key: &str| -> String {
        let tag = info.lines().find(|l| l.contains(&format!("key=\"{key}\""))).unwrap_or_else(|| panic!("{key}"));
        bambu::xml_attr(tag, "value").unwrap()
    };
    assert_eq!(meta_value("index"), "1");
    assert_eq!(meta_value("printer_model_id"), "N2S");
    assert_eq!(meta_value("nozzle_diameters"), "0.4");
    assert_eq!(meta_value("prediction"), format!("{}", out.stats.time_s.round() as u64));
    assert_eq!(meta_value("weight"), format!("{:.2}", out.stats.filament_g));
    assert!(info.contains("<object identify_id=\"1\" name=\"kostka &amp; &lt;1&gt;\" skipped=\"false\" />"));
    let read = bambu::read(&pkg).unwrap();
    assert_eq!(read.md5, md5);
    assert_eq!(read.filaments.len(), 1);
    assert_eq!((read.filaments[0].id, read.filaments[0].kind.as_str()), (1, "PLA"));
    assert!(read.filaments[0].color.starts_with('#') && read.filaments[0].color.len() == 7);
    assert!(info.contains("tray_info_idx=\"GFL99\""));
    assert!(info.contains(&format!("used_g=\"{:.2}\"", out.stats.filament_g)));

    // project_settings: poprawny JSON w kluczach Bambu Studio.
    let ps: Value = serde_json::from_slice(&entry(&mut z, "Metadata/project_settings.config")).unwrap();
    assert_eq!(ps["printer_model"], "Bambu Lab A1");
    assert_eq!(ps["nozzle_diameter"], json!(["0.4"]));
    assert_eq!(ps["filament_type"], json!(["PLA"]));
    assert_eq!(ps["filament_ids"], json!(["GFL99"]));
}

#[test]
fn bambu_package_with_two_filaments() {
    let cfg = config("bambu.a1.0.4", &["generic.filament.pla", "generic.filament.petg"], &[]);
    let (out, job) = slice(&cfg, cube((118.0, 118.0), 10.0));
    // Druk jednym filamentem (drugi nieużyty) – w slice_info tylko użyty.
    let meta = PlateMeta::new(&cfg, &out, &job);
    assert_eq!(meta.filament_count, 2);
    assert_eq!(meta.filament_types, ["PLA", "PETG"]);
    let pkg = bambu::gcode_3mf(out.text.as_bytes(), &meta).unwrap();
    let read = bambu::read(&pkg).unwrap();
    assert_eq!(read.filaments.len(), 1);
    assert_eq!((read.filaments[0].id, read.filaments[0].kind.as_str()), (1, "PLA"));
    let ps: Value = serde_json::from_slice(&{
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(pkg.clone())).unwrap();
        entry(&mut z, "Metadata/project_settings.config")
    })
    .unwrap();
    assert_eq!(ps["filament_type"], json!(["PLA", "PETG"]));
    assert_eq!(ps["filament_ids"], json!(["GFL99", "GFG99"]));

    // Metadane odtworzone z samego tekstu (np. G-code z kolejki) – ten sam filament i czas.
    let from_text = PlateMeta::from_gcode(&out.text);
    assert_eq!(from_text.flavor, "bambu");
    assert_eq!(from_text.printer_model, "Bambu Lab A1");
    assert_eq!(from_text.filaments[0].kind, "PLA");
    assert!((from_text.time_s - out.stats.time_s).abs() <= 1.0);
}

#[test]
fn prusa_bgcode_export() {
    let cfg = config("prusa.mk4s.0.4", &["generic.filament.pla"], &[("binary_gcode", json!(true))]);
    let (out, job) = slice(&cfg, cube((115.0, 95.0), 10.0));
    let meta = PlateMeta::new(&cfg, &out, &job);
    assert_eq!(OutputFormat::preferred(&meta), OutputFormat::Bgcode);
    let bin = package::write(OutputFormat::Bgcode, out.text.as_bytes(), &meta).unwrap();
    let blocks = bgcode::read(&bin).unwrap();
    assert_eq!(blocks[0].kind, bgcode::block::FILE_METADATA);
    assert_eq!(blocks[1].kind, bgcode::block::PRINTER_METADATA);
    let printer = String::from_utf8_lossy(&blocks[1].data).into_owned();
    assert!(printer.contains("printer_model=MK4S\n"), "{printer}");
    assert!(printer.contains("nozzle_diameter=0.4\n"));
    assert!(printer.contains("estimated printing time (normal mode)="));
    // Miniatury Prusy (QOI i PNG) jako bloki.
    let thumbs: Vec<&bgcode::Block> = blocks.iter().filter(|b| b.kind == bgcode::block::THUMBNAIL).collect();
    assert_eq!(thumbs.len(), 5);
    assert!(thumbs.iter().any(|t| t.params[..2] == bgcode::image::QOI.to_le_bytes() && t.data.starts_with(b"qoif")));
    // G-code: polecenia w tej samej kolejności co w tekście, bez miniatur.
    let gcode: Vec<u8> =
        blocks.iter().filter(|b| b.kind == bgcode::block::GCODE).flat_map(|b| b.data.clone()).collect();
    let gcode = String::from_utf8(gcode).unwrap();
    assert!(!gcode.contains("thumbnail begin") && !gcode.contains("thumbnail_QOI begin"));
    assert_eq!(code_lines(&gcode), code_lines(&out.text));
}
