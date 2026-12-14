// SPDX-License-Identifier: AGPL-3.0-or-later
//! Schemat ustawień: jedno źródło prawdy o typach, zakresach, domyślnych
//! wartościach i właścicielu (drukarka / filament / proces) każdego klucza.

use crate::expr;
use crate::preset::PresetType;
use crate::value::Value;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Bool,
    Int,
    Float,
    String,
    Gcode,
    Enum,
}

impl Kind {
    pub fn allows_formula(self) -> bool {
        matches!(self, Kind::Bool | Kind::Int | Kind::Float)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Simple,
    Advanced,
    Expert,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Label {
    pub en: String,
    pub pl: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingDef {
    pub key: String,
    pub owner: PresetType,
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    pub default: serde_json::Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    pub category: String,
    pub level: Level,
    /// Wartość osobna dla każdego ekstrudera (wynik rozwiązania to lista).
    #[serde(default)]
    pub per_extruder: bool,
    /// Filament może nadpisać ten klucz w sekcji `overrides`.
    #[serde(default)]
    pub filament_overridable: bool,
    pub label: Label,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Surowa wartość z pliku presetu: literał albo formuła `=...`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum SettingValue {
    Literal(Value),
    Formula(String),
}

impl SettingValue {
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            SettingValue::Literal(v) => v.to_json(),
            SettingValue::Formula(f) => serde_json::Value::String(format!("={f}")),
        }
    }
}

#[derive(Debug, Deserialize)]
struct SchemaFile {
    schema_version: u32,
    settings: Vec<SettingDef>,
}

#[derive(Debug)]
pub struct Schema {
    pub version: u32,
    defs: IndexMap<String, SettingDef>,
}

static BUILTIN: OnceLock<Schema> = OnceLock::new();

impl Schema {
    /// Wbudowany schemat (`schema/settings.json`).
    pub fn builtin() -> &'static Schema {
        BUILTIN.get_or_init(|| {
            Schema::from_json(include_str!("../schema/settings.json"))
                .expect("wbudowany schemat ustawień musi być poprawny")
        })
    }

    pub fn from_json(src: &str) -> Result<Schema, String> {
        let file: SchemaFile = serde_json::from_str(src).map_err(|e| e.to_string())?;
        let mut defs = IndexMap::new();
        for def in file.settings {
            if def.kind == Kind::Enum && def.values.is_empty() {
                return Err(i18n::tr!("`{key}`: enum without values", key = def.key));
            }
            if def.filament_overridable && def.owner == PresetType::Filament {
                return Err(i18n::tr!("`{key}`: a filament key cannot be filament_overridable", key = def.key));
            }
            let key = def.key.clone();
            if defs.insert(key.clone(), def).is_some() {
                return Err(i18n::tr!("Duplicate key `{key}`", key = key));
            }
        }
        let schema = Schema { version: file.schema_version, defs };
        for def in schema.defs.values() {
            schema
                .coerce(def, &def.default)
                .map_err(|e| i18n::tr!("`{key}`: invalid default value: {err}", key = def.key, err = e))?;
        }
        Ok(schema)
    }

    pub fn get(&self, key: &str) -> Option<&SettingDef> {
        self.defs.get(key)
    }

    pub fn iter(&self) -> impl Iterator<Item = &SettingDef> {
        self.defs.values()
    }

    pub fn len(&self) -> usize {
        self.defs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    /// Sprawdza i konwertuje wartość JSON do typu z definicji.
    /// Dla kluczy `per_extruder` przyjmuje skalar albo tablicę.
    pub fn coerce(&self, def: &SettingDef, raw: &serde_json::Value) -> Result<SettingValue, String> {
        // Dla napisów i G-code `=` na początku to zwykły tekst, nie formuła.
        if let serde_json::Value::String(s) = raw
            && let Some(formula) = s.strip_prefix('=')
            && def.kind.allows_formula()
        {
            expr::parse(formula).map_err(|e| i18n::tr!("formula `{formula}`: {err}", formula = formula, err = e))?;
            return Ok(SettingValue::Formula(formula.trim().to_string()));
        }
        match raw {
            serde_json::Value::Array(items) if def.per_extruder => {
                if items.is_empty() {
                    return Err(i18n::tr!("empty list"));
                }
                let vals = items.iter().map(|v| coerce_scalar(def, v)).collect::<Result<Vec<_>, _>>()?;
                Ok(SettingValue::Literal(Value::List(vals)))
            }
            other => coerce_scalar(def, other).map(SettingValue::Literal),
        }
    }

    /// Ostrzeżenie, jeśli wartość wychodzi poza zakres `min`/`max`.
    pub fn range_warning(&self, def: &SettingDef, value: &Value) -> Option<String> {
        let check = |v: &Value| -> Option<String> {
            let x = v.as_f64()?;
            if let Some(min) = def.min
                && x < min - 1e-9
            {
                return Some(format!("{v} < min {min}"));
            }
            if let Some(max) = def.max
                && x > max + 1e-9
            {
                return Some(format!("{v} > max {max}"));
            }
            None
        };
        match value {
            Value::List(items) => items.iter().find_map(check),
            v => check(v),
        }
    }
}

fn coerce_scalar(def: &SettingDef, raw: &serde_json::Value) -> Result<Value, String> {
    use serde_json::Value as J;
    let found = || i18n::tr!("expected {kind}, got `{raw}`", kind = format!("{:?}", def.kind), raw = raw);
    Ok(match (def.kind, raw) {
        (Kind::Bool, J::Bool(b)) => Value::Bool(*b),
        (Kind::Int, J::Number(n)) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => {
                let f = n.as_f64().ok_or_else(found)?;
                if f.fract() != 0.0 {
                    return Err(found());
                }
                Value::Int(f as i64)
            }
        },
        (Kind::Float, J::Number(n)) => Value::Float(n.as_f64().ok_or_else(found)?),
        (Kind::String | Kind::Gcode, J::String(s)) => Value::Str(s.clone()),
        (Kind::Enum, J::String(s)) => {
            if !def.values.iter().any(|v| v == s) {
                return Err(i18n::tr!(
                    "`{value}` is not one of {values}",
                    value = s,
                    values = format!("{:?}", def.values)
                ));
            }
            Value::Str(s.clone())
        }
        _ => return Err(found()),
    })
}

/// Doprowadza wynik formuły do typu z definicji.
pub(crate) fn conform(def: &SettingDef, v: Value) -> Result<Value, String> {
    let err = |v: &Value| {
        i18n::tr!(
            "result `{value}` ({ty}) does not match type {kind}",
            value = v,
            ty = v.type_name(),
            kind = format!("{:?}", def.kind)
        )
    };
    match (def.kind, v) {
        (Kind::Float, v @ (Value::Int(_) | Value::Float(_))) => Ok(Value::Float(v.as_f64().unwrap())),
        (Kind::Int, Value::Int(i)) => Ok(Value::Int(i)),
        (Kind::Int, Value::Float(f)) => Ok(Value::Int(f.round() as i64)),
        (Kind::Bool, Value::Bool(b)) => Ok(Value::Bool(b)),
        (_, v) => Err(err(&v)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_schema_loads() {
        let s = Schema::builtin();
        assert!(s.len() >= 80, "schemat ma {} kluczy", s.len());
        assert!(s.get("layer_height").is_some());
        assert!(s.get("nozzle_diameter").unwrap().per_extruder);
    }

    #[test]
    fn coerce_types() {
        let s = Schema::builtin();
        let lh = s.get("layer_height").unwrap();
        assert_eq!(s.coerce(lh, &serde_json::json!(0.2)).unwrap(), SettingValue::Literal(Value::Float(0.2)));
        assert_eq!(s.coerce(lh, &serde_json::json!(1)).unwrap(), SettingValue::Literal(Value::Float(1.0)));
        assert!(s.coerce(lh, &serde_json::json!("0.2")).is_err());
        assert!(s.coerce(lh, &serde_json::json!([0.2])).is_err(), "nie per_extruder");
        assert_eq!(
            s.coerce(lh, &serde_json::json!("= nozzle_diameter[0] / 2")).unwrap(),
            SettingValue::Formula("nozzle_diameter[0] / 2".into())
        );
        assert!(s.coerce(lh, &serde_json::json!("=1 +")).is_err());

        let nd = s.get("nozzle_diameter").unwrap();
        assert!(s.coerce(nd, &serde_json::json!([0.4, 0.6])).is_ok());

        let walls = s.get("wall_loops").unwrap();
        assert!(s.coerce(walls, &serde_json::json!(2.5)).is_err());

        let pattern = s.get("sparse_infill_pattern").unwrap();
        assert!(s.coerce(pattern, &serde_json::json!("gyroid")).is_ok());
        assert!(s.coerce(pattern, &serde_json::json!("spaghetti")).is_err());

        let gcode = s.get("start_gcode").unwrap();
        assert_eq!(
            s.coerce(gcode, &serde_json::json!("=G28")).unwrap(),
            SettingValue::Literal(Value::Str("=G28".into())),
            "w G-code `=` to zwykły tekst"
        );
    }

    #[test]
    fn range_warning() {
        let s = Schema::builtin();
        let fan = s.get("fan_max_speed").unwrap();
        assert!(s.range_warning(fan, &Value::Int(150)).is_some());
        assert!(s.range_warning(fan, &Value::Int(50)).is_none());
    }
}
