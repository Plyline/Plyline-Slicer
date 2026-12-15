// SPDX-License-Identifier: AGPL-3.0-or-later
//! Migawki konfiguracji: kopia presetów użytkownika, pamięci pakietów producentów (zainstalowane
//! aktualizacje) i wybranych presetów, z datą i powodem. Tworzone ręcznie, przed instalacją
//! aktualizacji presetów i przed przywróceniem innej migawki. Trzymamy ostatnie [`KEEP`].
//!
//! Układ: `<dane>/snapshots/<id>/snapshot.json`, `profiles/…`, `vendor-cache/<vendor>/…`.

use crate::{AppState, CmdResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::State;

/// Ile migawek zostaje (starsze są usuwane).
pub const KEEP: usize = 20;
const META: &str = "snapshot.json";
/// Największy kopiowany plik (presety są małe).
const MAX_FILE: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotMeta {
    pub id: String,
    /// Sekundy od epoki Unix.
    pub created: u64,
    /// `manual`, `before_update` albo `before_restore`.
    pub reason: String,
    /// Szczegóły powodu (np. instalowane pakiety, przywracana migawka).
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub app_version: String,
    /// Wybrane presety (jak w interfejsie: drukarka, filamenty, proces).
    #[serde(default)]
    pub selection: serde_json::Value,
    /// Wersje pakietów producentów w chwili migawki.
    #[serde(default)]
    pub vendors: BTreeMap<String, String>,
    /// Liczba plików presetów użytkownika.
    #[serde(default)]
    pub presets: usize,
}

pub struct Paths<'a> {
    pub snapshots: &'a Path,
    pub user_dir: &'a Path,
    pub vendor_cache: &'a Path,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Kopiuje drzewo plików `.json` (bez dowiązań i ukrytych wpisów); zwraca liczbę plików.
fn copy_json_tree(from: &Path, to: &Path) -> Result<usize, String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let Ok(rd) = std::fs::read_dir(from) else { return Ok(0) };
    let mut n = 0;
    for e in rd.flatten() {
        let name = e.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(ty) = e.file_type() else { continue };
        let (src, dst) = (e.path(), to.join(&name));
        if ty.is_dir() {
            n += copy_json_tree(&src, &dst)?;
        } else if ty.is_file()
            && src.extension().is_some_and(|x| x.eq_ignore_ascii_case("json"))
            && e.metadata().is_ok_and(|m| m.len() <= MAX_FILE)
        {
            std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
            n += 1;
        }
    }
    Ok(n)
}

fn temp_name(parent: &Path, tag: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    parent.join(format!(".{tag}-{}-{nanos}", std::process::id()))
}

/// Tworzy migawkę i usuwa najstarsze ponad [`KEEP`].
pub fn create(
    p: &Paths,
    reason: &str,
    detail: &str,
    selection: serde_json::Value,
    vendors: BTreeMap<String, String>,
    now: u64,
) -> Result<SnapshotMeta, String> {
    std::fs::create_dir_all(p.snapshots).map_err(|e| format!("{}: {e}", p.snapshots.display()))?;
    let mut id = format!("snap-{now}");
    for n in 2.. {
        if !p.snapshots.join(&id).exists() {
            break;
        }
        id = format!("snap-{now}-{n}");
    }
    let tmp = temp_name(p.snapshots, "new");
    let result = (|| {
        let presets = copy_json_tree(p.user_dir, &tmp.join("profiles"))?;
        copy_json_tree(p.vendor_cache, &tmp.join("vendor-cache"))?;
        let meta = SnapshotMeta {
            id: id.clone(),
            created: now,
            reason: reason.into(),
            detail: detail.into(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            selection,
            vendors,
            presets,
        };
        let text = serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?;
        std::fs::write(tmp.join(META), text + "\n").map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, p.snapshots.join(&id)).map_err(|e| e.to_string())?;
        Ok(meta)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    prune(p.snapshots, KEEP);
    result
}

fn read_meta(dir: &Path) -> Option<SnapshotMeta> {
    let text = std::fs::read_to_string(dir.join(META)).ok()?;
    let meta: SnapshotMeta = serde_json::from_str(&text).ok()?;
    (dir.file_name().is_some_and(|n| n == meta.id.as_str()) && valid_id(&meta.id)).then_some(meta)
}

/// Migawki od najnowszej.
pub fn list(snapshots: &Path) -> Vec<SnapshotMeta> {
    let mut out: Vec<SnapshotMeta> =
        std::fs::read_dir(snapshots).into_iter().flatten().flatten().filter_map(|e| read_meta(&e.path())).collect();
    out.sort_by(|a, b| (b.created, &b.id).cmp(&(a.created, &a.id)));
    out
}

/// Usuwa najstarsze migawki ponad `keep` oraz pozostałości przerwanych operacji.
pub fn prune(snapshots: &Path, keep: usize) {
    for old in list(snapshots).into_iter().skip(keep) {
        let _ = std::fs::remove_dir_all(snapshots.join(old.id));
    }
    for e in std::fs::read_dir(snapshots).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(".new-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Zastępuje zawartość katalogu `target` kopią `source` (kopia obok, potem zamiana nazw).
fn replace_dir(source: &Path, target: &Path) -> Result<(), String> {
    let parent = target.parent().ok_or_else(|| target.display().to_string())?;
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let base = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let staging = temp_name(parent, &format!("{base}-restore"));
    if let Err(e) = copy_json_tree(source, &staging) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    let old = temp_name(parent, &format!("{base}-old"));
    let had_old = target.exists();
    if had_old && let Err(e) = std::fs::rename(target, &old) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!("{}: {e}", target.display()));
    }
    if let Err(e) = std::fs::rename(&staging, target) {
        if had_old {
            let _ = std::fs::rename(&old, target);
        }
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!("{}: {e}", target.display()));
    }
    if had_old {
        let _ = std::fs::remove_dir_all(&old);
    }
    Ok(())
}

/// Przywraca presety użytkownika i pamięć pakietów z migawki `id`.
pub fn restore(p: &Paths, id: &str) -> Result<SnapshotMeta, String> {
    if !valid_id(id) {
        return Err(i18n::tr!("Snapshot `{id}` not found", id = id));
    }
    let dir = p.snapshots.join(id);
    let meta = read_meta(&dir).ok_or_else(|| i18n::tr!("Snapshot `{id}` not found", id = id))?;
    replace_dir(&dir.join("profiles"), p.user_dir)?;
    replace_dir(&dir.join("vendor-cache"), p.vendor_cache)?;
    Ok(meta)
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Migawka bieżącego stanu (wersje pakietów z załadowanej biblioteki).
pub(crate) fn take(
    state: &AppState,
    reason: &str,
    detail: &str,
    selection: serde_json::Value,
) -> Result<SnapshotMeta, String> {
    let vendors = state
        .vendors
        .read()
        .map_err(|e| e.to_string())?
        .iter()
        .filter_map(|s| Some((s.vendor.clone(), s.version.clone()?)))
        .collect();
    create(&state.snapshot_paths(), reason, detail, selection, vendors, now())
}

#[tauri::command]
pub fn list_snapshots(state: State<AppState>) -> Vec<SnapshotMeta> {
    list(&state.snapshots_dir)
}

#[tauri::command]
pub fn take_snapshot(state: State<AppState>, selection: serde_json::Value) -> CmdResult<SnapshotMeta> {
    take(&state, "manual", "", selection)
}

#[derive(Serialize)]
pub struct RestoreResult {
    /// Przywrócona migawka (z zapisanym wyborem presetów).
    restored: SnapshotMeta,
    /// Migawka stanu sprzed przywrócenia.
    backup: SnapshotMeta,
}

/// Przywraca migawkę; najpierw zapisuje migawkę bieżącego stanu. Potem przeładowuje bibliotekę.
#[tauri::command]
pub fn restore_snapshot(state: State<AppState>, id: String, selection: serde_json::Value) -> CmdResult<RestoreResult> {
    if !list(&state.snapshots_dir).iter().any(|s| s.id == id) {
        return Err(i18n::tr!("Snapshot `{id}` not found", id = id));
    }
    let backup = take(&state, "before_restore", &id, selection)?;
    let restored = restore(&state.snapshot_paths(), &id)?;
    crate::reload_library(&state)?;
    Ok(RestoreResult { restored, backup })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let d = std::env::temp_dir().join(format!("plyline-snap-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Tmp(d)
        }
        fn paths(&self) -> (PathBuf, PathBuf, PathBuf) {
            (self.0.join("snapshots"), self.0.join("profiles"), self.0.join("vendor-cache"))
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn create_and_restore_round_trip() {
        let tmp = Tmp::new("roundtrip");
        let (snaps, user, cache) = tmp.paths();
        let p = Paths { snapshots: &snaps, user_dir: &user, vendor_cache: &cache };
        write(&user.join("filament/user.filament.a.json"), "{\"a\":1}");
        write(&user.join("process/user.process.b.json"), "{\"b\":1}");
        write(&user.join("notes.txt"), "not copied");
        write(&cache.join("prusa/_vendor.json"), "{\"vendor\":\"prusa\",\"version\":\"1.0.1\"}");
        let sel = serde_json::json!({"printer": "prusa.mk4s.0.4", "filaments": ["user.filament.a"], "process": "p"});
        let vendors = BTreeMap::from([("prusa".to_string(), "1.0.1".to_string())]);
        let meta = create(&p, "before_update", "prusa 1.0.2", sel.clone(), vendors.clone(), 1000).unwrap();
        assert_eq!(meta.presets, 2);
        assert_eq!(meta.id, "snap-1000");

        // Zmiany po migawce: nowy preset, zmieniony, usunięta pamięć producenta.
        write(&user.join("filament/user.filament.a.json"), "{\"a\":2}");
        write(&user.join("printer/user.printer.c.json"), "{}");
        std::fs::remove_dir_all(&cache).unwrap();

        let second = create(&p, "manual", "", serde_json::Value::Null, BTreeMap::new(), 1000).unwrap();
        assert_eq!(second.id, "snap-1000-2");
        let listed = list(&snaps);
        assert_eq!(listed.len(), 2);

        let restored = restore(&p, "snap-1000").unwrap();
        assert_eq!(restored.selection, sel);
        assert_eq!(restored.vendors, vendors);
        assert_eq!(std::fs::read_to_string(user.join("filament/user.filament.a.json")).unwrap(), "{\"a\":1}");
        assert!(!user.join("printer/user.printer.c.json").exists());
        assert!(user.join("process/user.process.b.json").exists());
        assert!(cache.join("prusa/_vendor.json").exists());
        // Bez pozostałości w katalogu nadrzędnym.
        let names: Vec<String> = std::fs::read_dir(&tmp.0)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| !n.starts_with('.')), "{names:?}");

        // Przywrócenie drugiej migawki przywraca stan sprzed pierwszego przywrócenia.
        restore(&p, "snap-1000-2").unwrap();
        assert_eq!(std::fs::read_to_string(user.join("filament/user.filament.a.json")).unwrap(), "{\"a\":2}");
        assert!(user.join("printer/user.printer.c.json").exists());
        assert!(!cache.join("prusa").exists());

        assert!(restore(&p, "../profiles").is_err());
        assert!(restore(&p, "snap-9").is_err());
    }

    #[test]
    fn keeps_only_the_newest() {
        let tmp = Tmp::new("prune");
        let (snaps, user, cache) = tmp.paths();
        let p = Paths { snapshots: &snaps, user_dir: &user, vendor_cache: &cache };
        for t in 0..(KEEP as u64 + 3) {
            create(&p, "manual", "", serde_json::Value::Null, BTreeMap::new(), 100 + t).unwrap();
        }
        let all = list(&snaps);
        assert_eq!(all.len(), KEEP);
        assert_eq!(all[0].created, 100 + KEEP as u64 + 2);
        assert_eq!(all.last().unwrap().created, 103);
    }
}
