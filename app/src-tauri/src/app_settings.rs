// SPDX-License-Identifier: AGPL-3.0-or-later
//! Ustawienia aplikacji poza presetami (`settings.json` w danych aplikacji): zatwierdzone
//! skrypty przetwarzania końcowego i folder kopii presetów w Git.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq)]
pub struct AppSettings {
    /// Skróty SHA-256 tekstów skryptów `post_process`, które użytkownik zatwierdził.
    #[serde(default)]
    pub approved_post_process: Vec<String>,
    /// Folder repozytorium kopii presetów.
    #[serde(default)]
    pub git_backup_dir: Option<String>,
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
        s.save().unwrap();
        assert_eq!(SettingsStore::load(path).data, s.data);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
