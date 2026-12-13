// SPDX-License-Identifier: AGPL-3.0-or-later
//! Format pliku presetu (JSON) i typy pomocnicze.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Aktualna wersja formatu pliku presetu.
pub const PRESET_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresetType {
    PrinterModel,
    Printer,
    Filament,
    Process,
}

impl fmt::Display for PresetType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PresetType::PrinterModel => "printer_model",
            PresetType::Printer => "printer",
            PresetType::Filament => "filament",
            PresetType::Process => "process",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    System,
    #[default]
    User,
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Preset dokładnie tak, jak jest zapisany w pliku.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetFile {
    pub schema: u32,
    /// Stabilny identyfikator, niezależny od nazwy wyświetlanej.
    pub id: String,
    #[serde(rename = "type")]
    pub kind: PresetType,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherits: Option<String>,
    /// `false` = preset bazowy, niewidoczny na listach wyboru.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub instantiable: bool,
    #[serde(default)]
    pub origin: Origin,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Warunek kompatybilności z drukarką (filament, process).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compatible: Option<String>,
    /// Dla drukarki: ID modelu (`printer_model`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub printer_model: Option<String>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub settings: IndexMap<String, serde_json::Value>,
    /// Dla filamentu: nadpisania kluczy drukarki/procesu oznaczonych `filament_overridable`.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub overrides: IndexMap<String, serde_json::Value>,
    /// Dla modelu drukarki: metadane (producent, model, obraz, dostępne dysze…).
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub metadata: IndexMap<String, serde_json::Value>,
    /// Skąd pochodzą wartości (link/plik/wersja).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintainer: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub verified: bool,
}

impl PresetFile {
    pub fn new(id: impl Into<String>, kind: PresetType, name: impl Into<String>) -> Self {
        PresetFile {
            schema: PRESET_SCHEMA,
            id: id.into(),
            kind,
            name: name.into(),
            inherits: None,
            instantiable: true,
            origin: Origin::User,
            tags: Vec::new(),
            compatible: None,
            printer_model: None,
            settings: IndexMap::new(),
            overrides: IndexMap::new(),
            metadata: IndexMap::new(),
            source: None,
            maintainer: None,
            verified: false,
        }
    }

    pub fn from_json(src: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(src)
    }

    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("serializacja presetu")
    }
}

/// Wartość w spłaszczonym presecie razem z ID presetu z łańcucha, który ją zdefiniował.
#[derive(Debug, Clone, PartialEq)]
pub struct Defined {
    pub raw: serde_json::Value,
    pub defined_in: String,
}

/// Preset po rozwinięciu łańcucha `inherits` (od korzenia do liścia).
#[derive(Debug, Clone)]
pub struct FlatPreset {
    pub id: String,
    pub name: String,
    pub kind: PresetType,
    pub origin: Origin,
    pub instantiable: bool,
    /// Łańcuch ID od liścia (ten preset) do korzenia.
    pub chain: Vec<String>,
    pub tags: Vec<String>,
    pub compatible: Option<String>,
    pub printer_model: Option<String>,
    pub settings: IndexMap<String, Defined>,
    pub overrides: IndexMap<String, Defined>,
}
