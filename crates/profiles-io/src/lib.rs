// SPDX-License-Identifier: AGPL-3.0-or-later
//! Import presetów z innych slicerów do formatu presetów tej aplikacji.
//!
//! - [`orca`]: OrcaSlicer – profile systemowe (pliki `.opc` nowszych wersji i katalogi JSON
//!   starszych), presety użytkownika; pełny zestaw drukarka + filamenty + procesy.
//! - [`cura`]: Cura – eksport profilu `.curaprofile`, kontenery `.inst.cfg`, definicje
//!   drukarek `.def.json`.

pub mod cura;
pub mod orca;
