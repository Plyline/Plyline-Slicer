// SPDX-License-Identifier: AGPL-3.0-or-later
//! Ustawienia aplikacji poza presetami (`settings.json` w danych aplikacji): zatwierdzone
//! skrypty przetwarzania końcowego, folder kopii presetów w Git, aktualizacje presetów producentów
//! i wybór producentów, których presety są wczytywane.

use config::bundles::IndexSeen;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct AppSettings {
    /// Skróty SHA-256 tekstów skryptów `post_process`, które użytkownik zatwierdził.
    #[serde(default)]
    pub approved_post_process: Vec<String>,
    /// Folder repozytorium kopii presetów.
    #[serde(default)]
    pub git_backup_dir: Option<String>,
    /// Sprawdzanie aktualizacji presetów producentów przy starcie (najwyżej raz dziennie).
    #[serde(default = "enabled")]
    pub preset_updates_auto: bool,
    /// Własny adres indeksu aktualizacji presetów (brak – domyślny z wydań GitHub).
    #[serde(default)]
    pub preset_updates_url: Option<String>,
    /// Ostatnie sprawdzenie aktualizacji presetów (sekundy od epoki Unix).
    #[serde(default)]
    pub preset_updates_last_check: Option<u64>,
    /// Zgoda na niepodpisany indeks z własnego źródła (domyślnie wymagany podpis).
    #[serde(default)]
    pub preset_updates_allow_unsigned: bool,
    /// Ostatnio przyjęty indeks każdego źródła (adres → czas i wersje) – ochrona przed
    /// podsunięciem starszego indeksu.
    #[serde(default)]
    pub preset_index_seen: BTreeMap<String, IndexSeen>,
    /// Producenci (identyfikatory pakietów), których presety są wczytywane; `None` – wszyscy
    /// (domyślnie, także po aktualizacji ze starszej wersji). `generic` zawsze.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_vendors: Option<BTreeSet<String>>,
}

fn enabled() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            approved_post_process: Vec::new(),
            git_backup_dir: None,
            preset_updates_auto: true,
            preset_updates_url: None,
            preset_updates_last_check: None,
            preset_updates_allow_unsigned: false,
            preset_index_seen: BTreeMap::new(),
            enabled_vendors: None,
        }
    }
}

pub struct SettingsStore {
    path: PathBuf,
    pub data: AppSettings,
}

impl SettingsStore {
    pub fn load(path: PathBuf) -> Self {
        let data = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        SettingsStore { path, data }
    }

    pub fn save(&self) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&self.data).map_err(|e| e.to_string())?;
        std::fs::write(&self.path, text + "\n").map_err(|e| format!("{}: {e}", self.path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_missing_file() {
        let dir = std::env::temp_dir().join(format!("plyline-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let _ = std::fs::remove_file(&path);
        let mut s = SettingsStore::load(path.clone());
        assert_eq!(s.data, AppSettings::default());
        s.data.approved_post_process.push("abc".into());
        s.data.git_backup_dir = Some("/tmp/x".into());
        s.data.preset_updates_auto = false;
        s.data.preset_updates_url = Some("file:///mirror/profiles-index.json".into());
        s.data.preset_updates_allow_unsigned = true;
        s.data.preset_index_seen.insert(
            "https://x/i.json".into(),
            IndexSeen { generated: 5, versions: BTreeMap::from([("prusa".into(), "1.0.1".into())]) },
        );
        s.data.enabled_vendors = Some(BTreeSet::from(["prusa".to_string()]));
        s.save().unwrap();
        assert_eq!(SettingsStore::load(path).data, s.data);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preset_updates_default_on_for_old_files() {
        let old: AppSettings = serde_json::from_str(r#"{"approved_post_process":[]}"#).unwrap();
        assert!(old.preset_updates_auto);
        assert!(!old.preset_updates_allow_unsigned);
        assert!(AppSettings::default().preset_updates_auto);
        // Starszy plik bez wyboru producentów – wszyscy włączeni.
        assert_eq!(old.enabled_vendors, None);
    }
}
