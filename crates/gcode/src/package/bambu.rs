// SPDX-License-Identifier: AGPL-3.0-or-later
//! Paczka `.gcode.3mf` drukarek Bambu Lab (X1, P1, A1, H2D…).
//!
//! Układ jak przy „Export plate sliced file” w Bambu Studio (`bbs_3mf.cpp`,
//! `_BBS_3MF_Exporter::_save_model_to_file` z `SaveStrategy::SkipModel | WithGcode`):
//!
//! ```text
//! [Content_Types].xml
//! _rels/.rels                              model + miniatury płyty
//! 3D/3dmodel.model                         model bez geometrii (`<resources/>`, `<build/>`)
//! Metadata/plate_1.gcode                   G-code płyty
//! Metadata/plate_1.gcode.md5               MD5 G-code (32 wielkie litery hex)
//! Metadata/plate_1.png, plate_1_small.png  miniatury 512×512 i 128×128
//! Metadata/model_settings.config           płyta → plik G-code i miniatura
//! Metadata/_rels/model_settings.config.rels
//! Metadata/slice_info.config               model drukarki, dysza, czas, masa, filamenty, obiekty
//! Metadata/project_settings.config         wybrane ustawienia (JSON jak w Bambu Studio)
//! ```
//!
//! Drukarka uruchamia plik poleceniem MQTT `project_file` z `param` = `Metadata/plate_1.gcode`.

use super::{FilamentUse, PlateMeta};
use crate::num;
use md5::{Digest, Md5};
use std::fmt::Write as _;
use std::io::{Read, Write};

pub const GCODE_PATH: &str = "Metadata/plate_1.gcode";
pub const SLICE_INFO_PATH: &str = "Metadata/slice_info.config";

/// Modele Bambu Lab i ich `model_id` z profili Bambu Studio
/// (`resources/profiles/BBL/machine/<model>.json`).
const MODELS: &[(&str, &str)] = &[
    ("Bambu Lab X1 Carbon", "BL-P001"),
    ("Bambu Lab X1E", "C13"),
    ("Bambu Lab X1", "BL-P002"),
    ("Bambu Lab P1P", "C11"),
    ("Bambu Lab P1S", "C12"),
    ("Bambu Lab P2S", "N7"),
    ("Bambu Lab A1 mini", "N1"),
    ("Bambu Lab A1", "N2S"),
    ("Bambu Lab H2D Pro", "O1E"),
    ("Bambu Lab H2D", "O1D"),
    ("Bambu Lab H2S", "O1S"),
    ("Bambu Lab H2C", "O1C2"),
];

/// `filament_id` ogólnych filamentów Bambu Studio („Generic PLA” itd.,
/// `resources/profiles/BBL/filament/Generic * @base.json`) – `tray_info_idx` w slice_info.
const GENERIC_FILAMENTS: &[(&str, &str)] = &[
    ("PLA", "GFL99"),
    ("PLA-CF", "GFL98"),
    ("PETG", "GFG99"),
    ("PET", "GFG99"),
    ("PETG-CF", "GFG98"),
    ("PCTG", "GFG97"),
    ("ABS", "GFB99"),
    ("ASA", "GFB98"),
    ("TPU", "GFU99"),
    ("PA", "GFN99"),
    ("PA-CF", "GFN98"),
    ("PC", "GFC99"),
    ("PP", "GFP97"),
    ("PE", "GFP99"),
    ("PVA", "GFS99"),
    ("HIPS", "GFS98"),
    ("BVOH", "GFS97"),
    ("PPS", "GFT97"),
];

/// `model_id` Bambu Lab z nazwy modelu (`Bambu Lab A1`, `A1`, `X1C`) albo z samego
/// identyfikatora (`N2S`); dla nazwy presetu („Bambu Lab A1 0.4 nozzle”) – najdłuższe dopasowanie.
pub fn model_id(model: &str) -> Option<&'static str> {
    let m = model.trim().to_ascii_lowercase();
    if m.is_empty() {
        return None;
    }
    if let Some((_, id)) = MODELS.iter().find(|(_, id)| id.eq_ignore_ascii_case(&m)) {
        return Some(id);
    }
    let short = |name: &str| name.trim_start_matches("Bambu Lab ").to_ascii_lowercase();
    if m == "x1c" {
        return Some("BL-P001");
    }
    if let Some((_, id)) = MODELS.iter().find(|(n, _)| n.to_ascii_lowercase() == m || short(n) == m) {
        return Some(id);
    }
    // Nazwa zawierająca model: najdłuższa pasująca nazwa (A1 mini przed A1), całe słowa.
    let words: Vec<&str> = m.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    MODELS
        .iter()
        .filter(|(n, _)| {
            let nw: Vec<String> = short(n).split(' ').map(str::to_string).collect();
            words.windows(nw.len()).any(|w| w.iter().zip(&nw).all(|(a, b)| *a == b.as_str()))
        })
        .max_by_key(|(n, _)| n.len())
        .map(|(_, id)| *id)
}

/// `tray_info_idx` ogólnego filamentu danego rodzaju (pusty dla nieznanych).
pub fn filament_id(kind: &str) -> &'static str {
    GENERIC_FILAMENTS.iter().find(|(k, _)| k.eq_ignore_ascii_case(kind.trim())).map(|(_, id)| *id).unwrap_or("")
}

/// MD5 jako 32 wielkie litery hex (jak `plate_N.gcode.md5` w Bambu Studio).
pub fn md5_hex(data: &[u8]) -> String {
    Md5::digest(data).iter().map(|b| format!("{b:02X}")).collect()
}

fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {}
            c => o.push(c),
        }
    }
    o
}

const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n \
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n \
<Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/>\n \
<Default Extension=\"png\" ContentType=\"image/png\"/>\n \
<Default Extension=\"gcode\" ContentType=\"text/x.gcode\"/>\n</Types>";

fn rels(thumbnails: bool) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n \
         <Relationship Target=\"/3D/3dmodel.model\" Id=\"rel-1\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/>\n",
    );
    if thumbnails {
        s.push_str(
            " <Relationship Target=\"/Metadata/plate_1.png\" Id=\"rel-2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail\"/>\n \
             <Relationship Target=\"/Metadata/plate_1.png\" Id=\"rel-4\" Type=\"http://schemas.bambulab.com/package/2021/cover-thumbnail-middle\"/>\n \
             <Relationship Target=\"/Metadata/plate_1_small.png\" Id=\"rel-5\" Type=\"http://schemas.bambulab.com/package/2021/cover-thumbnail-small\"/>\n",
        );
    }
    s.push_str("</Relationships>");
    s
}

fn model_xml(title: &str) -> String {
    let date = utc_date();
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"millimeter\" xml:lang=\"en-US\" \
         xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\" xmlns:BambuStudio=\"http://schemas.bambulab.com/package/2021\" \
         xmlns:p=\"http://schemas.microsoft.com/3dmanufacturing/production/2015/06\" requiredextensions=\"p\">\n",
    );
    let meta = [
        ("Application", format!("PlylineSlicer-{}", env!("CARGO_PKG_VERSION"))),
        ("BambuStudio:3mfVersion", "1".into()),
        ("CreationDate", date.clone()),
        ("ModificationDate", date),
        ("Title", title.to_string()),
    ];
    for (k, v) in meta {
        let _ = writeln!(s, " <metadata name=\"{k}\">{}</metadata>", xml_escape(&v));
    }
    s.push_str(" <resources>\n </resources>\n <build/>\n</model>\n");
    s
}

fn model_settings(thumbnails: bool) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>\n  <plate>\n");
    let mut meta = vec![("plater_id", "1"), ("plater_name", ""), ("locked", "false"), ("gcode_file", GCODE_PATH)];
    if thumbnails {
        meta.push(("thumbnail_file", "Metadata/plate_1.png"));
    }
    for (k, v) in meta {
        let _ = writeln!(s, "    <metadata key=\"{k}\" value=\"{v}\"/>");
    }
    s.push_str("  </plate>\n</config>\n");
    s
}

const MODEL_SETTINGS_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n \
<Relationship Target=\"/Metadata/plate_1.gcode\" Id=\"rel-1\" Type=\"http://schemas.bambulab.com/package/2021/gcode\"/>\n</Relationships>";

/// `Metadata/slice_info.config` jak w `_add_slice_info_config_file_to_archive`.
pub fn slice_info(meta: &PlateMeta) -> String {
    let id = model_id(&meta.printer_model).or_else(|| model_id(&meta.printer_preset)).unwrap_or("");
    let nozzles = if meta.nozzle_diameters.is_empty() { vec![0.4] } else { meta.nozzle_diameters.clone() };
    let nozzles: Vec<String> = nozzles.iter().map(|d| num(*d, 2)).collect();
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>\n  <header>\n");
    let _ = writeln!(s, "    <header_item key=\"X-BBL-Client-Type\" value=\"slicer\"/>");
    let _ = writeln!(s, "    <header_item key=\"X-BBL-Client-Version\" value=\"{}\"/>", client_version());
    s.push_str("  </header>\n  <plate>\n");
    let b = |v: bool| if v { "true" } else { "false" };
    let items: [(&str, String); 10] = [
        ("index", "1".into()),
        ("printer_model_id", id.into()),
        ("nozzle_diameters", nozzles.join(",")),
        ("timelapse_type", meta.timelapse_type.to_string()),
        ("prediction", format!("{}", meta.time_s.round().max(0.0) as u64)),
        ("weight", format!("{:.2}", meta.weight_g)),
        ("first_layer_time", format!("{:.2}", meta.first_layer_time_s)),
        ("outside", "false".into()),
        ("support_used", b(meta.support_used).into()),
        ("label_object_enabled", b(meta.label_objects).into()),
    ];
    for (k, v) in items {
        let _ = writeln!(s, "    <metadata key=\"{k}\" value=\"{}\"/>", xml_escape(&v));
    }
    for (i, name) in meta.objects.iter().enumerate() {
        let _ = writeln!(s, "    <object identify_id=\"{}\" name=\"{}\" skipped=\"false\" />", i + 1, xml_escape(name));
    }
    for f in &meta.filaments {
        let _ = writeln!(
            s,
            "    <filament id=\"{}\" tray_info_idx=\"{}\" type=\"{}\" color=\"{}\" used_m=\"{:.2}\" used_g=\"{:.2}\" used_for_object=\"true\" used_for_support=\"false\" />",
            f.index + 1,
            filament_id(&f.kind),
            xml_escape(&f.kind),
            xml_escape(&f.color),
            f.used_mm / 1000.0,
            f.used_g,
        );
    }
    s.push_str("  </plate>\n</config>\n");
    s
}

/// Wersja w formacie Bambu (`AA.BB.CC.DD`).
fn client_version() -> String {
    let mut parts: Vec<u32> = env!("CARGO_PKG_VERSION").split('.').filter_map(|p| p.parse().ok()).collect();
    parts.resize(4, 0);
    parts.iter().map(|p| format!("{p:02}")).collect::<Vec<_>>().join(".")
}

/// `Metadata/project_settings.config`: ustawienia w kluczach i formacie Bambu Studio
/// (wszystkie wartości tekstowe, listy dla ustawień filamentów i ekstruderów). Tylko klucze
/// o tej samej nazwie i znaczeniu co w Bambu Studio, żeby wczytanie paczki nie zgłaszało błędów.
pub fn project_settings(meta: &PlateMeta) -> String {
    use serde_json::{Map, Value, json};
    let n = meta.filament_count.max(1);
    let fl = |v: &[f64], d: usize| -> Value {
        Value::Array((0..n).map(|i| json!(num(v.get(i).or(v.first()).copied().unwrap_or(0.0), d))).collect())
    };
    let st = |v: &[String]| -> Value {
        Value::Array((0..n).map(|i| json!(v.get(i).or(v.first()).cloned().unwrap_or_default())).collect())
    };
    let mut m = Map::new();
    m.insert("from".into(), json!("project"));
    m.insert("name".into(), json!("project_settings"));
    m.insert("printer_model".into(), json!(meta.printer_model));
    m.insert("printer_settings_id".into(), json!(meta.printer_preset));
    m.insert("print_settings_id".into(), json!(meta.process_preset));
    m.insert("filament_settings_id".into(), st(&meta.filament_presets));
    let nozzles = if meta.nozzle_diameters.is_empty() { vec![0.4] } else { meta.nozzle_diameters.clone() };
    m.insert("nozzle_diameter".into(), Value::Array(nozzles.iter().map(|d| json!(num(*d, 2))).collect()));
    m.insert("layer_height".into(), json!(num(meta.layer_height, 3)));
    m.insert("initial_layer_print_height".into(), json!(num(meta.first_layer_height, 3)));
    m.insert("filament_type".into(), st(&meta.filament_types));
    m.insert("filament_colour".into(), st(&meta.filament_colors));
    m.insert("filament_density".into(), fl(&meta.filament_densities, 3));
    m.insert("filament_diameter".into(), fl(&meta.filament_diameters, 2));
    m.insert("nozzle_temperature".into(), fl(&meta.nozzle_temperatures, 0));
    m.insert("nozzle_temperature_initial_layer".into(), fl(&meta.nozzle_temperatures_initial, 0));
    if !meta.bed_type.is_empty() {
        m.insert("curr_bed_type".into(), json!(meta.bed_type));
    }
    m.insert(
        "filament_ids".into(),
        Value::Array((0..n).map(|i| json!(filament_id(meta.filament_types.get(i).map_or("", |s| s)))).collect()),
    );
    serde_json::to_string_pretty(&Value::Object(m)).unwrap_or_default()
}

/// Paczka `.gcode.3mf` z G-code `gcode` (po przetwarzaniu końcowym) i metadanymi płyty.
pub fn gcode_3mf(gcode: &[u8], meta: &PlateMeta) -> Result<Vec<u8>, String> {
    let md5 = md5_hex(gcode);
    let thumbs = !meta.thumbnail_png.is_empty();
    let title = meta.objects.first().cloned().unwrap_or_default();
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let deflate = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(gcode.len() as u64 >= u32::MAX as u64);
        let store = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let mut add = |name: &str, data: &[u8], opt: zip::write::SimpleFileOptions| -> Result<(), String> {
            z.start_file(name, opt).map_err(|e| format!("{name}: {e}"))?;
            z.write_all(data).map_err(|e| format!("{name}: {e}"))
        };
        add("[Content_Types].xml", CONTENT_TYPES.as_bytes(), deflate)?;
        if thumbs {
            // PNG bez kompresji (jak Bambu Studio).
            add("Metadata/plate_1.png", &meta.thumbnail_png, store)?;
            add("Metadata/plate_1_small.png", &meta.thumbnail_small_png, store)?;
        }
        add("3D/3dmodel.model", model_xml(&title).as_bytes(), deflate)?;
        add("Metadata/project_settings.config", project_settings(meta).as_bytes(), deflate)?;
        add("Metadata/plate_1.gcode.md5", md5.as_bytes(), deflate)?;
        add(GCODE_PATH, gcode, deflate)?;
        add("Metadata/model_settings.config", model_settings(thumbs).as_bytes(), deflate)?;
        add("Metadata/_rels/model_settings.config.rels", MODEL_SETTINGS_RELS.as_bytes(), deflate)?;
        add(SLICE_INFO_PATH, slice_info(meta).as_bytes(), deflate)?;
        add("_rels/.rels", rels(thumbs).as_bytes(), deflate)?;
        z.finish().map_err(|e| e.to_string())?;
    }
    Ok(buf.into_inner())
}

/// Filament z `slice_info.config` paczki (do mapowania na sloty AMS przy wysyłce).
#[derive(Debug, Clone, PartialEq)]
pub struct SliceFilament {
    /// Numer filamentu od 1.
    pub id: usize,
    pub kind: String,
    pub color: String,
}

/// Odczyt paczki: G-code płyty 1, zawartość `slice_info.config` i jej filamenty.
pub struct Package {
    pub gcode: Vec<u8>,
    pub md5: String,
    pub slice_info: String,
    pub filaments: Vec<SliceFilament>,
}

/// Czyta paczkę `.gcode.3mf` (np. do testów albo sprawdzenia przed wysłaniem).
pub fn read(data: &[u8]) -> Result<Package, String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| e.to_string())?;
    let mut get = |name: &str| -> Result<Vec<u8>, String> {
        let mut f = z.by_name(name).map_err(|e| format!("{name}: {e}"))?;
        let mut v = Vec::new();
        f.read_to_end(&mut v).map_err(|e| format!("{name}: {e}"))?;
        Ok(v)
    };
    let gcode = get(GCODE_PATH)?;
    let md5 = String::from_utf8_lossy(&get("Metadata/plate_1.gcode.md5")?).trim().to_string();
    let slice_info = String::from_utf8_lossy(&get(SLICE_INFO_PATH)?).into_owned();
    let filaments = parse_filaments(&slice_info);
    Ok(Package { gcode, md5, slice_info, filaments })
}

/// Atrybut `name="…"` znacznika XML (bez rozwijania encji poza podstawowymi).
pub fn xml_attr(tag: &str, name: &str) -> Option<String> {
    let pat = format!(" {name}=\"");
    let start = tag.find(&pat)? + pat.len();
    let end = tag[start..].find('"')? + start;
    Some(
        tag[start..end]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

/// Znaczniki `<filament …/>` z `slice_info.config`.
pub fn parse_filaments(slice_info: &str) -> Vec<SliceFilament> {
    slice_info
        .split("<filament ")
        .skip(1)
        .filter_map(|rest| {
            let tag = format!(" {}", rest.split('>').next()?);
            Some(SliceFilament {
                id: xml_attr(&tag, "id")?.parse().ok()?,
                kind: xml_attr(&tag, "type").unwrap_or_default(),
                color: xml_attr(&tag, "color").unwrap_or_default(),
            })
        })
        .collect()
}

/// Data UTC `RRRR-MM-DD`.
fn utc_date() -> String {
    crate::utc_now().split(" at ").next().unwrap_or_default().to_string()
}

impl FilamentUse {
    /// Filament w zapisie `slice_info` (do testów i porównań).
    pub fn slice_filament(&self) -> SliceFilament {
        SliceFilament { id: self.index + 1, kind: self.kind.clone(), color: self.color.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_ids() {
        assert_eq!(model_id("Bambu Lab A1"), Some("N2S"));
        assert_eq!(model_id("Bambu Lab A1 mini"), Some("N1"));
        assert_eq!(model_id("Bambu Lab A1 mini 0.4 nozzle"), Some("N1"));
        assert_eq!(model_id("Bambu Lab A1 0.4 nozzle"), Some("N2S"));
        assert_eq!(model_id("Bambu Lab X1 Carbon 0.4 nozzle"), Some("BL-P001"));
        assert_eq!(model_id("X1C"), Some("BL-P001"));
        assert_eq!(model_id("P1S"), Some("C12"));
        assert_eq!(model_id("Bambu Lab H2D"), Some("O1D"));
        assert_eq!(model_id("c11"), Some("C11"));
        assert_eq!(model_id("MK4S"), None);
        assert_eq!(model_id(""), None);
    }

    #[test]
    fn filament_ids() {
        assert_eq!(filament_id("PLA"), "GFL99");
        assert_eq!(filament_id("petg"), "GFG99");
        assert_eq!(filament_id("OTHER"), "");
    }

    #[test]
    fn version_format() {
        assert_eq!(client_version().split('.').count(), 4);
    }
}
