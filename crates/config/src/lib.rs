// SPDX-License-Identifier: AGPL-3.0-or-later
//! System presetów slicera: schemat ustawień, presety (drukarka, filament,
//! proces), dziedziczenie, kompatybilność, stos nadpisań i formuły.

pub mod bundle_diff;
pub mod bundles;
pub mod catalog;
pub mod diag;
pub mod expr;
pub mod library;
pub mod preset;
pub mod resolve;
pub mod schema;
pub mod signing;
pub mod value;

pub use diag::{ConfigError, Diagnostic, Severity};
pub use library::{CompatChecker, Preset, PresetLibrary, preset_file_stem, write_preset};
pub use preset::{FlatPreset, Origin, PresetFile, PresetType};
pub use resolve::{Entry, Layer, Resolved, ResolvedConfig, Selection, Source, UserLayer, resolve};
pub use schema::{Kind, Level, Schema, SettingDef};
pub use value::Value;
