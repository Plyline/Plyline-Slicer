// SPDX-License-Identifier: AGPL-3.0-or-later
//! Błędy twarde i diagnostyka (ostrzeżenia/błędy miękkie, nie przerywające pracy).

use serde::Serialize;
use std::fmt;
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("{}", i18n::tr!("Cannot read {path}: {err}", path = .path.display(), err = .source))]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{}", i18n::tr!("Invalid JSON in {path}: {err}", path = .path.display(), err = .source))]
    Json { path: PathBuf, source: serde_json::Error },
    #[error("{}", i18n::tr!("Preset `{id}` already exists", id = .0))]
    DuplicateId(String),
    #[error("{}", i18n::tr!("Preset `{id}` not found", id = .0))]
    NotFound(String),
    #[error("{}", i18n::tr!("Inheritance cycle: {chain}", chain = .0.join(" → ")))]
    InheritanceCycle(Vec<String>),
    #[error("{}", i18n::tr!("Preset `{child}` ({child_kind}) inherits from `{parent}` of a different type ({parent_kind})", child = .child, child_kind = .child_kind, parent = .parent, parent_kind = .parent_kind))]
    ParentKindMismatch { child: String, child_kind: String, parent: String, parent_kind: String },
    #[error("{}", i18n::tr!("Preset `{id}` is of type {found}, expected {expected}", id = .id, found = .found, expected = .expected))]
    WrongKind { id: String, expected: String, found: String },
    #[error("{}", i18n::tr!("{filaments} filaments selected, but the printer has {extruders} extruders", filaments = .filaments, extruders = .extruders))]
    TooManyFilaments { filaments: usize, extruders: usize },
    #[error("{}", i18n::tr!("Unsupported preset format version {found} in `{id}` (supported: {supported})", found = .found, id = .id, supported = .supported))]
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
            Severity::Warning => i18n::tr!("warning"),
            Severity::Error => i18n::tr!("error"),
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
