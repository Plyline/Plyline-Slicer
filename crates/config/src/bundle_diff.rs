// SPDX-License-Identifier: AGPL-3.0-or-later
//! Różnice między zainstalowanym a nowym pakietem presetów producenta – pokazywane przed
//! instalacją, żeby zgoda dotyczyła konkretnych zmian.
//!
//! Porównywane są wartości **efektywne** (po rozwinięciu `inherits`) wszystkich presetów
//! w bibliotece przed i po podmianie katalogu producenta. Dzięki temu widać nie tylko presety
//! pakietu (dodane, usunięte, zmienione), ale też presety innych producentów i presety
//! użytkownika dziedziczące po zmienionym rodzicu ([`PackageDiff::affected`]). Klucze z G-code,
//! skrypty, temperatury i limity maszyny są oznaczane ([`KeyCategory`]), a w nowych wartościach
//! G-code wyszukiwane są polecenia zmieniające trwale ustawienia firmware ([`firmware_codes`]).

use crate::bundles::{VendorSource, load_sources, system_sources};
use crate::library::PresetLibrary;
use crate::preset::{FlatPreset, Origin, PresetType};
use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::sync::LazyLock;

/// Najwięcej raportowanych zmian kluczy (reszta – [`PackageDiff::truncated`]).
pub const MAX_KEY_CHANGES: usize = 5000;
/// Najwięcej raportowanych poleceń firmware.
pub const MAX_FIRMWARE_HITS: usize = 500;

/// Rodzaj klucza wart szczególnej uwagi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyCategory {
    /// Własny G-code (`*_gcode`) – trafia wprost do drukarki.
    Gcode,
    /// Skrypty przetwarzania końcowego (`post_process`) – uruchamiają programy.
    Script,
    /// Temperatury.
    Temperature,
    /// Limity ruchu maszyny.
    MachineLimits,
}

/// Kategoria klucza (`overrides.<klucz>` – jak sam klucz).
pub fn key_category(key: &str) -> Option<KeyCategory> {
    let key = key.strip_prefix("overrides.").unwrap_or(key);
    if key == "post_process" {
        Some(KeyCategory::Script)
    } else if key.starts_with("machine_max_")
        || key.starts_with("machine_min_")
        || key == "machine_square_corner_velocity"
        || key == "emit_machine_limits_to_gcode"
    {
        Some(KeyCategory::MachineLimits)
    } else if key.ends_with("_gcode") && key != "binary_gcode" {
        Some(KeyCategory::Gcode)
    } else if key.contains("temperature") {
        Some(KeyCategory::Temperature)
    } else {
        None
    }
}

/// Zmiana jednego klucza (wartości efektywne; `None` – brak klucza).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct KeyChange {
    pub key: String,
    pub old: Option<serde_json::Value>,
    pub new: Option<serde_json::Value>,
    pub category: Option<KeyCategory>,
}

/// Zmiany jednego presetu.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PresetDiff {
    pub id: String,
    pub name: String,
    pub kind: PresetType,
    /// Preset użytkownika (nie systemowy).
    pub user: bool,
    pub keys: Vec<KeyChange>,
    /// Presetu nie da się rozwinąć po zmianie (np. usunięty rodzic).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Polecenie trwale zmieniające ustawienia firmware w nowej wartości G-code.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FirmwareHit {
    pub preset: String,
    pub key: String,
    /// `M500`, `SAVE_CONFIG`…
    pub code: String,
    /// Wiersz G-code (przycięty).
    pub line: String,
}

/// Różnice pakietu producenta.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PackageDiff {
    pub vendor: String,
    /// Nowe presety pakietu (klucze: tylko oznaczone kategorią).
    pub added: Vec<PresetDiff>,
    /// Presety pakietu, których nie ma w nowej wersji.
    pub removed: Vec<PresetDiff>,
    /// Presety pakietu ze zmienionymi wartościami.
    pub changed: Vec<PresetDiff>,
    /// Presety spoza pakietu (inni producenci, użytkownik), których wartości zmieniają się
    /// przez dziedziczenie.
    pub affected: Vec<PresetDiff>,
    pub firmware: Vec<FirmwareHit>,
    /// Lista skrócona do [`MAX_KEY_CHANGES`] zmian.
    pub truncated: bool,
}

/// Polecenia, które zapisują w EEPROM, przywracają ustawienia fabryczne, wgrywają firmware
/// albo zmieniają kalibrację (Marlin/RepRapFirmware/Prusa) oraz `SAVE_CONFIG` (Klipper).
pub const FIRMWARE_CODES: [&str; 13] =
    ["M92", "M205", "M301", "M303", "M500", "M501", "M502", "M503", "M504", "M851", "M906", "M913", "M997"];

static M_CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[^A-Za-z0-9_])(M0*([0-9]{1,4}))(?:[^0-9.]|$)").expect("regex"));
static SAVE_CONFIG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[^A-Za-z0-9_])SAVE_CONFIG(?:[^A-Za-z0-9_]|$)").expect("regex"));

/// Polecenia firmware z [`FIRMWARE_CODES`] w tekście G-code: (kod, wiersz). Komentarze (`;`)
/// są pomijane.
pub fn firmware_codes(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let code_part = line.split(';').next().unwrap_or("");
        let shown = || line.trim().chars().take(160).collect::<String>();
        for c in M_CODE.captures_iter(code_part) {
            let code = format!("M{}", c[2].trim_start_matches('0'));
            if FIRMWARE_CODES.contains(&code.as_str())
                && !out.iter().any(|(k, l): &(String, String)| *k == code && *l == shown())
            {
                out.push((code, shown()));
            }
        }
        if SAVE_CONFIG.is_match(code_part) {
            out.push(("SAVE_CONFIG".to_string(), shown()));
        }
    }
    out
}

fn effective(flat: &FlatPreset) -> BTreeMap<String, serde_json::Value> {
    let mut m: BTreeMap<String, serde_json::Value> =
        flat.settings.iter().map(|(k, d)| (k.clone(), d.raw.clone())).collect();
    m.extend(flat.overrides.iter().map(|(k, d)| (format!("overrides.{k}"), d.raw.clone())));
    m
}

fn key_changes(
    old: &BTreeMap<String, serde_json::Value>,
    new: &BTreeMap<String, serde_json::Value>,
    only_flagged: bool,
) -> Vec<KeyChange> {
    let keys: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    keys.into_iter()
        .filter(|k| old.get(*k) != new.get(*k))
        .map(|k| KeyChange {
            key: k.clone(),
            old: old.get(k).cloned(),
            new: new.get(k).cloned(),
            category: key_category(k),
        })
        .filter(|c| !only_flagged || c.category.is_some())
        .collect()
}

/// Różnice między bibliotekami `old` i `new` dla pakietu, którego presety to `old_pkg`
/// (przed) i `new_pkg` (po).
pub fn diff_libraries(
    vendor: &str,
    old: &PresetLibrary,
    new: &PresetLibrary,
    old_pkg: &HashSet<String>,
    new_pkg: &HashSet<String>,
) -> PackageDiff {
    let mut d = PackageDiff { vendor: vendor.to_string(), ..Default::default() };
    let ids: BTreeSet<String> = old.iter().chain(new.iter()).map(|p| p.file.id.clone()).collect();
    let mut budget = MAX_KEY_CHANGES;
    for id in ids {
        if budget == 0 {
            d.truncated = true;
            break;
        }
        let in_pkg = old_pkg.contains(&id) || new_pkg.contains(&id);
        let (o, n) = (old.get(&id), new.get(&id));
        let Some(p) = n.or(o) else { continue };
        let user = p.file.origin == Origin::User;
        let entry = |keys: Vec<KeyChange>, error: Option<String>| PresetDiff {
            id: id.clone(),
            name: p.file.name.clone(),
            kind: p.file.kind,
            user,
            keys,
            error,
        };
        let empty = BTreeMap::new();
        let old_vals = o.and_then(|_| old.flatten(&id).ok()).map(|f| effective(&f));
        let new_flat = n.map(|_| new.flatten(&id));
        let item = match (o, new_flat) {
            (None, Some(Ok(f))) => Some((0, entry(key_changes(&empty, &effective(&f), true), None))),
            (Some(_), None) => Some((1, entry(Vec::new(), None))),
            (Some(_), Some(Ok(f))) => {
                let keys = key_changes(old_vals.as_ref().unwrap_or(&empty), &effective(&f), false);
                (!keys.is_empty()).then(|| (2, entry(keys, None)))
            }
            (_, Some(Err(e))) => Some((if in_pkg { 2 } else { 3 }, entry(Vec::new(), Some(e.to_string())))),
            (None, None) => None,
        };
        let Some((slot, mut item)) = item else { continue };
        if item.keys.len() > budget {
            item.keys.truncate(budget);
            d.truncated = true;
        }
        budget -= item.keys.len();
        for k in &item.keys {
            let Some(serde_json::Value::String(text)) = &k.new else { continue };
            if !matches!(k.category, Some(KeyCategory::Gcode | KeyCategory::Script)) {
                continue;
            }
            for (code, line) in firmware_codes(text) {
                if d.firmware.len() < MAX_FIRMWARE_HITS {
                    d.firmware.push(FirmwareHit { preset: id.clone(), key: k.key.clone(), code, line });
                }
            }
        }
        let slot = if in_pkg { slot } else { 3 };
        match slot {
            0 => d.added.push(item),
            1 => d.removed.push(item),
            2 => d.changed.push(item),
            _ => d.affected.push(item),
        }
    }
    d
}

fn package_ids(dir: &Path) -> HashSet<String> {
    let mut lib = PresetLibrary::new();
    lib.load_dir(dir, Origin::System);
    lib.iter().map(|p| p.file.id.clone()).collect()
}

/// Różnice po zastąpieniu pakietu `vendor` katalogiem `staged` (rozpakowany, sprawdzony
/// pakiet), względem presetów wbudowanych `bundled`, pamięci `cache` i presetów użytkownika `user`.
pub fn diff_bundle(staged: &Path, vendor: &str, bundled: &Path, cache: &Path, user: Option<&Path>) -> PackageDiff {
    let sources = system_sources(bundled, Some(cache));
    let old_pkg = sources.iter().find(|s| s.vendor == vendor).map(|s| package_ids(&s.dir)).unwrap_or_default();
    let new_pkg = package_ids(staged);
    let mut new_sources: Vec<VendorSource> = sources.iter().filter(|s| s.vendor != vendor).cloned().collect();
    new_sources.push(VendorSource {
        vendor: vendor.to_string(),
        name: None,
        dir: staged.to_path_buf(),
        version: None,
        bundled_version: None,
        cached_version: None,
        from_cache: true,
        cache_error: None,
        enabled: true,
        loaded: true,
        needed_by: Vec::new(),
    });
    let load = |srcs: &[VendorSource]| {
        let mut lib = PresetLibrary::new();
        load_sources(&mut lib, bundled, srcs);
        if let Some(u) = user {
            lib.load_dir(u, Origin::User);
        }
        lib
    };
    diff_libraries(vendor, &load(&sources), &load(&new_sources), &old_pkg, &new_pkg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories() {
        assert_eq!(key_category("start_gcode"), Some(KeyCategory::Gcode));
        assert_eq!(key_category("filament_start_gcode"), Some(KeyCategory::Gcode));
        assert_eq!(key_category("binary_gcode"), None);
        assert_eq!(key_category("post_process"), Some(KeyCategory::Script));
        assert_eq!(key_category("nozzle_temperature"), Some(KeyCategory::Temperature));
        assert_eq!(key_category("overrides.bed_temperature"), Some(KeyCategory::Temperature));
        assert_eq!(key_category("machine_max_speed_x"), Some(KeyCategory::MachineLimits));
        assert_eq!(key_category("emit_machine_limits_to_gcode"), Some(KeyCategory::MachineLimits));
        assert_eq!(key_category("layer_height"), None);
    }

    #[test]
    fn firmware_code_detection() {
        let g = "G28\nM500 ; save\nM5000\nM104 S200\n; M502 in a comment\nm997\nG1 X1 M92 E400\nM0303 S5\n{if x}M851 Z-1{endif}\nSAVE_CONFIG\nM500.1\nM205 X8";
        let codes: Vec<String> = firmware_codes(g).into_iter().map(|(c, _)| c).collect();
        assert_eq!(codes, ["M500", "M997", "M92", "M303", "M851", "SAVE_CONFIG", "M205"]);
        assert!(firmware_codes("M104 S215\nG1 X5\nM106 S255").is_empty());
    }
}
