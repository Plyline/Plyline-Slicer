// SPDX-License-Identifier: AGPL-3.0-or-later
//! Błędy twarde i diagnostyka (ostrzeżenia/błędy miękkie, nie przerywające pracy).

use serde::Serialize;
use std::fmt;
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("nie można odczytać {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("niepoprawny JSON w {path}: {source}")]
    Json { path: PathBuf, source: serde_json::Error },
    #[error("preset `{0}` już istnieje")]
    DuplicateId(String),
    #[error("nie znaleziono presetu `{0}`")]
    NotFound(String),
    #[error("cykl dziedziczenia: {}", .0.join(" → "))]
    InheritanceCycle(Vec<String>),
    #[error("preset `{child}` ({child_kind}) dziedziczy po `{parent}` innego typu ({parent_kind})")]
    ParentKindMismatch { child: String, child_kind: String, parent: String, parent_kind: String },
    #[error("preset `{id}` jest typu {found}, oczekiwano {expected}")]
    WrongKind { id: String, expected: String, found: String },
    #[error("wybrano {filaments} filamentów, a drukarka ma {extruders} ekstruderów")]
    TooManyFilaments { filaments: usize, extruders: usize },
    #[error("nieobsługiwana wersja formatu presetu {found} w `{id}` (obsługiwana: {supported})")]
    UnsupportedSchema { id: String, found: u32, supported: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Diagnostic {
    pub severity: Severity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub message: String,
}

impl Diagnostic {
    pub fn error(preset: Option<&str>, key: Option<&str>, message: impl Into<String>) -> Self {
        Self::new(Severity::Error, preset, key, message)
    }
    pub fn warning(preset: Option<&str>, key: Option<&str>, message: impl Into<String>) -> Self {
        Self::new(Severity::Warning, preset, key, message)
    }
    fn new(severity: Severity, preset: Option<&str>, key: Option<&str>, message: impl Into<String>) -> Self {
        Diagnostic {
            severity,
            preset: preset.map(str::to_string),
            key: key.map(str::to_string),
            message: message.into(),
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sev = match self.severity {
            Severity::Warning => "ostrzeżenie",
            Severity::Error => "błąd",
        };
        write!(f, "{sev}")?;
        if let Some(p) = &self.preset {
            write!(f, " [{p}]")?;
        }
        if let Some(k) = &self.key {
            write!(f, " `{k}`")?;
        }
        write!(f, ": {}", self.message)
    }
}
