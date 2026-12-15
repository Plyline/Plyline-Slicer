// SPDX-License-Identifier: AGPL-3.0-or-later
//! Formaty plików Cury:
//! - `.inst.cfg` – kontener instancji Uranium (`UM/Settings/InstanceContainer.py`): INI z sekcjami
//!   `[general]` (`version`, `name`, `definition`), `[metadata]` (`type`, `quality_type`,
//!   `position`, `setting_version`…) i `[values]` (`klucz = wartość`, formuły zaczynają się od `=`).
//!   Cura czyta je własnym `UM/FastConfigParser.py`: wartości wielowierszowe mają kolejne wiersze
//!   zaczynające się tabulatorem (zapis `configparser`), komentarze nie są rozpoznawane;
//! - `.curaprofile` – archiwum ZIP z kontenerami `quality_changes` (globalny + po jednym na
//!   ekstruder), wpisy nazwane identyfikatorem profilu, bez rozszerzenia
//!   (`plugins/CuraProfileWriter/CuraProfileWriter.py`); Cura 2.1 zapisywała zwykły tekst;
//! - `.def.json` – definicja drukarki/ekstrudera: `name`, `inherits`, `metadata`, `overrides`
//!   (`default_value` albo formuła `value` bez `=`), w `fdmprinter`/`fdmextruder` drzewo `settings`.

use super::expr::{Val, literal};
use indexmap::IndexMap;
use serde_json::Value;

/// Wartość ustawienia: stała albo formuła (kod Pythona bez `=`).
#[derive(Debug, Clone, PartialEq)]
pub enum RawVal {
    Lit(Val),
    Expr(String),
}

impl RawVal {
    /// Wartość z `.inst.cfg`.
    pub fn from_cfg(text: &str) -> RawVal {
        match text.trim_start().strip_prefix('=') {
            Some(e) => RawVal::Expr(e.trim().to_string()),
            None => RawVal::Lit(literal(text)),
        }
    }

    /// Wartość z `.def.json`.
    fn from_json(v: &Value, formula: bool) -> RawVal {
        match v {
            Value::String(s) if formula => RawVal::Expr(s.clone()),
            other => RawVal::Lit(json_val(other)),
        }
    }
}

fn json_val(v: &Value) -> Val {
    match v {
        Value::Bool(b) => Val::Bool(*b),
        Value::Number(n) => Val::Num(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => Val::Str(s.clone()),
        Value::Array(a) => Val::List(a.iter().map(json_val).collect()),
        _ => Val::None,
    }
}

/// Kontener instancji (`.inst.cfg` albo wpis `.curaprofile`).
#[derive(Debug, Clone)]
pub struct Container {
    pub name: String,
    /// Definicja drukarki, do której należy (`[general] definition`).
    pub definition: String,
    pub version: Option<u32>,
    /// `[metadata] type`: `quality_changes`, `quality`, `user`, `definition_changes`, `variant`…
    pub kind: String,
    /// Ekstruder (`[metadata] position`); brak = kontener globalny.
    pub position: Option<u32>,
    pub metadata: IndexMap<String, String>,
    pub values: IndexMap<String, RawVal>,
    /// Plik, z którego pochodzi (do opisu źródła).
    pub file: String,
}

/// Sekcje INI zapisu `configparser` / odczytu `FastConfigParser`.
fn sections(text: &str) -> IndexMap<String, IndexMap<String, String>> {
    let mut out: IndexMap<String, IndexMap<String, String>> = IndexMap::new();
    let mut section: Option<String> = None;
    let mut key: Option<String> = None;
    for raw in text.replace("\r\n", "\n").split('\n') {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if !line.starts_with([' ', '\t']) && trimmed.starts_with('[') && trimmed.ends_with(']') {
            let name = trimmed[1..trimmed.len() - 1].trim().to_string();
            out.entry(name.clone()).or_default();
            section = Some(name);
            key = None;
            continue;
        }
        let Some(sec) = section.as_ref() else { continue };
        let map = out.entry(sec.clone()).or_default();
        let continuation = line.starts_with([' ', '\t']) || !line.contains('=');
        match (&key, continuation) {
            (Some(k), true) => {
                let v = map.entry(k.clone()).or_default();
                v.push('\n');
                // Zapis configparser wcina kolejne wiersze jednym tabulatorem.
                v.push_str(line.strip_prefix('\t').unwrap_or(line));
            }
            (None, true) => {}
            (_, false) => {
                let (k, v) = line.split_once('=').unwrap_or((line, ""));
                let k = k.trim().to_lowercase();
                map.insert(k.clone(), v.trim().to_string());
                key = Some(k);
            }
        }
    }
    for map in out.values_mut() {
        for v in map.values_mut() {
            let t = v.trim_end().len();
            v.truncate(t);
        }
    }
    out
}

/// Parsuje kontener `.inst.cfg`.
pub fn parse_inst_cfg(text: &str, file: &str) -> Result<Container, String> {
    let text = text.trim_start_matches('\u{feff}');
    let mut secs = sections(text);
    let general = secs.shift_remove("general").ok_or_else(|| i18n::tr!("not a Cura profile (no [general] section)"))?;
    let metadata = secs.shift_remove("metadata").unwrap_or_default();
    let values = secs.shift_remove("values").unwrap_or_default();
    Ok(Container {
        name: general.get("name").cloned().unwrap_or_default(),
        definition: general.get("definition").cloned().unwrap_or_default(),
        version: general.get("version").and_then(|v| v.trim().parse().ok()),
        kind: metadata.get("type").cloned().unwrap_or_default(),
        position: metadata.get("position").and_then(|p| p.trim().parse().ok()),
        values: values.iter().map(|(k, v)| (k.clone(), RawVal::from_cfg(v))).collect(),
        metadata,
        file: file.to_string(),
    })
}

/// Kontenery z `.curaprofile` (ZIP; Cura 2.1 – jeden kontener jako tekst).
pub fn parse_curaprofile(bytes: &[u8], file: &str) -> Result<Vec<Container>, String> {
    if !bytes.starts_with(b"PK") {
        return Ok(vec![parse_inst_cfg(&String::from_utf8_lossy(bytes), file)?]);
    }
    let mut zip =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| i18n::tr!("archive: {err}", err = e))?;
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() || f.size() > 4 << 20 {
            continue;
        }
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut buf).map_err(|e| e.to_string())?;
        out.push(parse_inst_cfg(&String::from_utf8_lossy(&buf), file)?);
    }
    Ok(out)
}

/// Definicja drukarki albo ekstrudera (`.def.json`).
#[derive(Debug, Clone)]
pub struct Definition {
    /// Identyfikator = nazwa pliku bez `.def.json` (tak Cura odwołuje się do definicji).
    pub id: String,
    pub name: String,
    pub inherits: Option<String>,
    /// Definicja ekstrudera (`metadata.machine` / dziedziczy po `fdmextruder`).
    pub extruder: bool,
    /// Ekstruder: drukarka, do której należy (`metadata.machine`).
    pub machine: Option<String>,
    pub position: Option<u32>,
    pub values: IndexMap<String, RawVal>,
    pub file: String,
}

fn collect_settings(tree: &serde_json::Map<String, Value>, out: &mut IndexMap<String, RawVal>) {
    for (key, def) in tree {
        let Some(obj) = def.as_object() else { continue };
        if let Some(v) = obj.get("value") {
            out.insert(key.clone(), RawVal::from_json(v, true));
        } else if let Some(v) = obj.get("default_value") {
            out.insert(key.clone(), RawVal::from_json(v, false));
        }
        if let Some(Value::Object(children)) = obj.get("children") {
            collect_settings(children, out);
        }
    }
}

pub fn parse_def_json(bytes: &[u8], id: &str, file: &str) -> Result<Definition, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("JSON: {e}"))?;
    let obj = v.as_object().ok_or_else(|| i18n::tr!("not a Cura printer definition"))?;
    if !obj.contains_key("overrides") && !obj.contains_key("settings") && !obj.contains_key("inherits") {
        return Err(i18n::tr!("not a Cura printer definition"));
    }
    let mut values = IndexMap::new();
    if let Some(Value::Object(settings)) = obj.get("settings") {
        for cat in settings.values() {
            if let Some(Value::Object(children)) = cat.get("children") {
                collect_settings(children, &mut values);
            }
        }
    }
    if let Some(Value::Object(over)) = obj.get("overrides") {
        collect_settings(over, &mut values);
    }
    let inherits = obj.get("inherits").and_then(Value::as_str).map(str::to_string);
    let meta = obj.get("metadata").and_then(Value::as_object);
    let machine = meta.and_then(|m| m.get("machine")).and_then(Value::as_str).map(str::to_string);
    let extruder = machine.is_some() || inherits.as_deref() == Some("fdmextruder");
    let position = meta.and_then(|m| m.get("position")).and_then(|p| match p {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_u64().map(|n| n as u32),
        _ => None,
    });
    Ok(Definition {
        id: id.to_string(),
        name: obj.get("name").and_then(Value::as_str).unwrap_or(id).to_string(),
        inherits,
        extruder,
        machine,
        position,
        values,
        file: file.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kontener globalny w formacie zapisu `InstanceContainer.serialize()` (Cura 5.x).
    const GLOBAL: &str = "[general]\nversion = 4\nname = Fine PETG\ndefinition = creality_base\n\n[metadata]\ntype = quality_changes\nquality_type = standard\nsetting_version = 22\n\n[values]\nadhesion_type = brim\nlayer_height = 0.16\nsupport_enable = True\n\n";

    #[test]
    fn instance_container() {
        let c = parse_inst_cfg(GLOBAL, "a.inst.cfg").unwrap();
        assert_eq!(
            (c.name.as_str(), c.definition.as_str(), c.kind.as_str()),
            ("Fine PETG", "creality_base", "quality_changes")
        );
        assert_eq!((c.version, c.position), (Some(4), None));
        assert_eq!(c.metadata["quality_type"], "standard");
        assert_eq!(c.values["layer_height"], RawVal::Lit(Val::Num(0.16)));
        assert_eq!(c.values["support_enable"], RawVal::Lit(Val::Bool(true)));
        assert_eq!(c.values["adhesion_type"], RawVal::Lit(Val::Str("brim".into())));
        assert!(parse_inst_cfg("layer_height = 0.2", "x").is_err());
    }

    #[test]
    fn multiline_values_and_formulas() {
        let text = "[general]\r\nversion = 4\r\nname = m\r\ndefinition = fdmprinter\r\n\r\n[metadata]\r\ntype = definition_changes\r\n\r\n[values]\r\nmachine_start_gcode = G28 ;Home\r\n\tG1 Z15.0 F6000\r\n\t\r\n\tM117 Printing...\r\nwall_thickness = =line_width * 3\r\nmachine_width = 220\r\n";
        let c = parse_inst_cfg(text, "x").unwrap();
        assert_eq!(
            c.values["machine_start_gcode"],
            RawVal::Lit(Val::Str("G28 ;Home\nG1 Z15.0 F6000\n\nM117 Printing...".into()))
        );
        assert_eq!(c.values["wall_thickness"], RawVal::Expr("line_width * 3".into()));
        assert_eq!(c.values["machine_width"], RawVal::Lit(Val::Num(220.0)));
    }

    #[test]
    fn definition_json() {
        // Fragment `resources/definitions/creality_ender3.def.json` (Cura 5.x).
        let json = br#"{"version": 2, "name": "Creality Ender-3 / Ender-3 v2", "inherits": "creality_base",
            "metadata": {"visible": true, "quality_definition": "creality_base"},
            "overrides": {"gantry_height": {"value": 25}, "machine_depth": {"default_value": 235},
              "machine_name": {"default_value": "Creality Ender-3"},
              "speed_travel": {"value": "150.0 if speed_print < 60 else 250.0"}}}"#;
        let d = parse_def_json(json, "creality_ender3", "creality_ender3.def.json").unwrap();
        assert_eq!(d.inherits.as_deref(), Some("creality_base"));
        assert!(!d.extruder);
        assert_eq!(d.values["machine_depth"], RawVal::Lit(Val::Num(235.0)));
        assert_eq!(d.values["gantry_height"], RawVal::Lit(Val::Num(25.0)));
        assert_eq!(d.values["speed_travel"], RawVal::Expr("150.0 if speed_print < 60 else 250.0".into()));
        let ext = br#"{"version": 2, "name": "Extruder 1", "inherits": "fdmextruder",
            "metadata": {"machine": "creality_base", "position": "0"},
            "overrides": {"extruder_nr": {"default_value": 0}, "machine_nozzle_size": {"default_value": 0.4}}}"#;
        let e = parse_def_json(ext, "creality_base_extruder_0", "e.def.json").unwrap();
        assert!(e.extruder);
        assert_eq!(e.machine.as_deref(), Some("creality_base"));
        assert_eq!(e.position, Some(0));
        assert!(parse_def_json(b"{\"a\": 1}", "x", "x").is_err());
    }
}
