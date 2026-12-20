// SPDX-License-Identifier: AGPL-3.0-or-later
//! Migawki konfiguracji: kopia presetów użytkownika, pamięci pakietów producentów (zainstalowane
//! aktualizacje) i wybranych presetów, z datą i powodem. Tworzone ręcznie, przed instalacją
//! aktualizacji presetów i przed przywróceniem innej migawki. Trzymamy ostatnie [`KEEP`].
//!
//! Układ: `<dane>/snapshots/<id>/snapshot.json`, `profiles/…`, `vendor-cache/<vendor>/…`.
//!
//! Migawka obejmuje pliki presetów `.json`; inne pliki folderu presetów (i ukryte) są wymienione
//! w [`SnapshotMeta::not_included`]. Błąd odczytu albo preset, którego nie da się skopiować,
//! przerywa migawkę. Przywracanie niczego nie usuwa: bieżące foldery są przemianowywane na
//! `<folder>.bak-<czas>` (zostają [`KEEP_BACKUPS`] najnowsze), a na ich miejsce trafia kopia
//! z migawki. Operacje na migawkach i aktualizacjach są szeregowane blokadą
//! [`crate::AppState::update_lock`].

use crate::{AppState, CmdResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::State;

/// Ile migawek zostaje (starsze są usuwane).
pub const KEEP: usize = 20;
/// Ile kopii `<folder>.bak-<czas>` zostaje po przywróceniach.
pub const KEEP_BACKUPS: usize = 3;
/// Najwięcej nazw w [`SnapshotMeta::not_included`].
const MAX_LISTED: usize = 100;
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
    /// Pliki folderu presetów użytkownika, które nie są presetami i nie trafiły do migawki
    /// (ścieżki względne; nie zostaną przywrócone).
    #[serde(default)]
    pub not_included: Vec<String>,
}

pub struct Paths<'a> {
    pub snapshots: &'a Path,
    pub user_dir: &'a Path,
    pub vendor_cache: &'a Path,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Kopiuje drzewo plików `.json` (z `images` także obrazków modeli pakietów producentów – bez
/// nich pakiet z pamięci producentów nie zgadzałby się ze swoim manifestem); zwraca liczbę plików
/// `.json`. Ukryte wpisy, dowiązania i inne pliki są pomijane i dopisywane do `skipped` (ścieżki
/// względne). Brak folderu `from` to pusta kopia; każdy inny błąd odczytu i zbyt duży plik
/// przerywają kopię.
fn copy_json_tree(from: &Path, to: &Path, rel: &str, skipped: &mut Vec<String>, images: bool) -> Result<usize, String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let rd = match std::fs::read_dir(from) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && rel.is_empty() => return Ok(0),
        Err(e) => return Err(format!("{}: {e}", from.display())),
    };
    let mut n = 0;
    for e in rd {
        let e = e.map_err(|e| format!("{}: {e}", from.display()))?;
        let name = e.file_name();
        let shown = name.to_string_lossy();
        let rel_name = if rel.is_empty() { shown.to_string() } else { format!("{rel}/{shown}") };
        let ty = e.file_type().map_err(|err| format!("{}: {err}", e.path().display()))?;
        let (src, dst) = (e.path(), to.join(&name));
        if shown.starts_with('.') || ty.is_symlink() {
            skipped.push(rel_name);
        } else if ty.is_dir() {
            n += copy_json_tree(&src, &dst, &rel_name, skipped, images)?;
        } else if ty.is_file() && src.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")) {
            let len = e.metadata().map_err(|err| format!("{}: {err}", src.display()))?.len();
            if len > MAX_FILE {
                return Err(i18n::tr!(
                    "{path}: the preset file is too large to be included in a snapshot",
                    path = src.display()
                ));
            }
            std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
            n += 1;
        } else if images && ty.is_file() && config::bundles::is_image_path(&src) {
            let len = e.metadata().map_err(|err| format!("{}: {err}", src.display()))?.len();
            if len > config::bundles::MAX_IMAGE_SIZE {
                return Err(i18n::tr!(
                    "{path}: the preset file is too large to be included in a snapshot",
                    path = src.display()
                ));
            }
            std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
        } else {
            skipped.push(rel_name);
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
        let mut not_included = Vec::new();
        let presets = copy_json_tree(p.user_dir, &tmp.join("profiles"), "", &mut not_included, false)?;
        // W pamięci producentów ukryte wpisy to pozostałości operacji – pomijane bez wzmianki.
        copy_json_tree(p.vendor_cache, &tmp.join("vendor-cache"), "", &mut Vec::new(), true)?;
        not_included.sort();
        not_included.truncate(MAX_LISTED);
        let meta = SnapshotMeta {
            id: id.clone(),
            created: now,
            reason: reason.into(),
            detail: detail.into(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            selection,
            vendors,
            presets,
            not_included,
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
    // Tylko stare pozostałości – młodsze mogą należeć do migawki tworzonej w innym oknie.
    for e in std::fs::read_dir(snapshots).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(".new-") && config::bundles::is_stale(&e) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Kopie `<base>.bak-<czas>[-n]` w `parent`, od najnowszej: ((czas, n), ścieżka).
fn backups(parent: &Path, base: &str) -> Vec<((u64, u32), PathBuf)> {
    let prefix = format!("{base}.bak-");
    let mut out: Vec<((u64, u32), PathBuf)> = std::fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let rest = name.strip_prefix(&prefix)?;
            let (t, n) = rest.split_once('-').unwrap_or((rest, "1"));
            Some(((t.parse().ok()?, n.parse().ok()?), e.path()))
        })
        .collect();
    out.sort_by_key(|b| std::cmp::Reverse(b.0));
    out
}

/// Zastępuje katalog `target` kopią `source` (kopia obok, potem zamiana nazw). Bieżący katalog
/// nie jest usuwany, tylko przemianowany na `<target>.bak-<stamp>`; zostają [`KEEP_BACKUPS`]
/// najnowsze kopie. Zwraca ścieżkę kopii (brak – nie było czego zachować).
fn replace_dir(source: &Path, target: &Path, stamp: u64, images: bool) -> Result<Option<PathBuf>, String> {
    let parent = target.parent().ok_or_else(|| target.display().to_string())?;
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let base = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let staging = temp_name(parent, &format!("{base}-restore"));
    if let Err(e) = copy_json_tree(source, &staging, "", &mut Vec::new(), images) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    let mut backup = parent.join(format!("{base}.bak-{stamp}"));
    for n in 2.. {
        if !backup.exists() {
            break;
        }
        backup = parent.join(format!("{base}.bak-{stamp}-{n}"));
    }
    let had_old = target.exists();
    if had_old && let Err(e) = std::fs::rename(target, &backup) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!("{}: {e}", target.display()));
    }
    if let Err(e) = std::fs::rename(&staging, target) {
        if had_old {
            let _ = std::fs::rename(&backup, target);
        }
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!("{}: {e}", target.display()));
    }
    for (_, old) in backups(parent, &base).into_iter().skip(KEEP_BACKUPS) {
        let _ = std::fs::remove_dir_all(old);
    }
    Ok(had_old.then_some(backup))
}

/// Przywraca presety użytkownika i pamięć pakietów z migawki `id`. Zwraca migawkę i ścieżki
/// kopii poprzednich folderów.
pub fn restore(p: &Paths, id: &str, stamp: u64) -> Result<(SnapshotMeta, Vec<PathBuf>), String> {
    if !valid_id(id) {
        return Err(i18n::tr!("Snapshot `{id}` not found", id = id));
    }
    let dir = p.snapshots.join(id);
    let meta = read_meta(&dir).ok_or_else(|| i18n::tr!("Snapshot `{id}` not found", id = id))?;
    let (profiles, cache) = (dir.join("profiles"), dir.join("vendor-cache"));
    for d in [&profiles, &cache] {
        if !std::fs::symlink_metadata(d).is_ok_and(|m| m.is_dir()) {
            return Err(i18n::tr!(
                "Snapshot `{id}` is incomplete ({dir} is missing) – nothing was changed",
                id = id,
                dir = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            ));
        }
    }
    let mut kept = Vec::new();
    kept.extend(replace_dir(&profiles, p.user_dir, stamp, false)?);
    kept.extend(replace_dir(&cache, p.vendor_cache, stamp, true)?);
    Ok((meta, kept))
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
pub async fn take_snapshot(state: State<'_, AppState>, selection: serde_json::Value) -> CmdResult<SnapshotMeta> {
    let _busy = state.update_lock.lock().await;
    take(&state, "manual", "", selection)
}

#[derive(Serialize)]
pub struct RestoreResult {
    /// Przywrócona migawka (z zapisanym wyborem presetów).
    restored: SnapshotMeta,
    /// Migawka stanu sprzed przywrócenia.
    backup: SnapshotMeta,
    /// Poprzednie foldery zachowane jako `<folder>.bak-<czas>`.
    kept: Vec<String>,
}

/// Przywraca migawkę; najpierw zapisuje migawkę bieżącego stanu. Potem przeładowuje bibliotekę.
#[tauri::command]
pub async fn restore_snapshot(
    state: State<'_, AppState>,
    id: String,
    selection: serde_json::Value,
) -> CmdResult<RestoreResult> {
    let _busy = state.update_lock.lock().await;
    if !list(&state.snapshots_dir).iter().any(|s| s.id == id) {
        return Err(i18n::tr!("Snapshot `{id}` not found", id = id));
    }
    let backup = take(&state, "before_restore", &id, selection)?;
    let (restored, kept) = restore(&state.snapshot_paths(), &id, now())?;
    crate::reload_library(&state)?;
    Ok(RestoreResult { restored, backup, kept: kept.iter().map(|p| p.display().to_string()).collect() })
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
        // Obrazek modelu w pakiecie producenta – bez niego pakiet nie zgadzałby się z manifestem.
        write(&cache.join("prusa/cover/mk4s.png"), "png");
        write(&cache.join("prusa/notes.txt"), "not copied");
        let sel = serde_json::json!({"printer": "prusa.mk4s.0.4", "filaments": ["user.filament.a"], "process": "p"});
        let vendors = BTreeMap::from([("prusa".to_string(), "1.0.1".to_string())]);
        let meta = create(&p, "before_update", "prusa 1.0.2", sel.clone(), vendors.clone(), 1000).unwrap();
        assert_eq!(meta.presets, 2);
        assert_eq!(meta.id, "snap-1000");
        assert_eq!(meta.not_included, ["notes.txt"]);

        // Zmiany po migawce: nowy preset, zmieniony, usunięta pamięć producenta.
        write(&user.join("filament/user.filament.a.json"), "{\"a\":2}");
        write(&user.join("printer/user.printer.c.json"), "{}");
        std::fs::remove_dir_all(&cache).unwrap();

        let second = create(&p, "manual", "", serde_json::Value::Null, BTreeMap::new(), 1000).unwrap();
        assert_eq!(second.id, "snap-1000-2");
        let listed = list(&snaps);
        assert_eq!(listed.len(), 2);

        let (restored, kept) = restore(&p, "snap-1000", 5000).unwrap();
        // Poprzednie foldery nie są usuwane, tylko zachowane obok.
        assert_eq!(kept, [tmp.0.join("profiles.bak-5000")]);
        assert_eq!(std::fs::read_to_string(tmp.0.join("profiles.bak-5000/printer/user.printer.c.json")).unwrap(), "{}");
        // Plik spoza migawki zostaje w kopii.
        assert!(tmp.0.join("profiles.bak-5000/notes.txt").exists());
        assert!(!user.join("notes.txt").exists());
        assert_eq!(restored.selection, sel);
        assert_eq!(restored.vendors, vendors);
        assert_eq!(std::fs::read_to_string(user.join("filament/user.filament.a.json")).unwrap(), "{\"a\":1}");
        assert!(!user.join("printer/user.printer.c.json").exists());
        assert!(user.join("process/user.process.b.json").exists());
        assert!(cache.join("prusa/_vendor.json").exists());
        assert_eq!(std::fs::read_to_string(cache.join("prusa/cover/mk4s.png")).unwrap(), "png");
        assert!(!cache.join("prusa/notes.txt").exists());
        // Bez pozostałości w katalogu nadrzędnym.
        let names: Vec<String> = std::fs::read_dir(&tmp.0)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().all(|n| !n.starts_with('.')), "{names:?}");

        // Przywrócenie drugiej migawki przywraca stan sprzed pierwszego przywrócenia.
        let (_, kept) = restore(&p, "snap-1000-2", 5000).unwrap();
        assert_eq!(kept, [tmp.0.join("profiles.bak-5000-2"), tmp.0.join("vendor-cache.bak-5000")]);
        assert_eq!(std::fs::read_to_string(user.join("filament/user.filament.a.json")).unwrap(), "{\"a\":2}");
        assert!(user.join("printer/user.printer.c.json").exists());
        assert!(!cache.join("prusa").exists());

        assert!(restore(&p, "../profiles", 1).is_err());
        assert!(restore(&p, "snap-9", 1).is_err());

        // Kilka przywróceń – zostają 3 najnowsze kopie.
        for t in 6000..6004 {
            restore(&p, "snap-1000", t).unwrap();
        }
        let mut baks: Vec<String> = std::fs::read_dir(&tmp.0)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("profiles.bak-"))
            .collect();
        baks.sort();
        assert_eq!(baks, ["profiles.bak-6001", "profiles.bak-6002", "profiles.bak-6003"]);
    }

    #[test]
    fn incomplete_snapshot_is_not_restored() {
        let tmp = Tmp::new("incomplete");
        let (snaps, user, cache) = tmp.paths();
        let p = Paths { snapshots: &snaps, user_dir: &user, vendor_cache: &cache };
        write(&user.join("filament/user.filament.a.json"), "{}");
        create(&p, "manual", "", serde_json::Value::Null, BTreeMap::new(), 7).unwrap();
        std::fs::remove_dir_all(snaps.join("snap-7/profiles")).unwrap();
        write(&user.join("filament/user.filament.b.json"), "{}");
        assert!(restore(&p, "snap-7", 8).is_err());
        assert!(user.join("filament/user.filament.b.json").exists());
        assert!(!tmp.0.join("profiles.bak-8").exists());
    }

    #[test]
    fn snapshot_fails_on_presets_it_cannot_copy() {
        let tmp = Tmp::new("toolarge");
        let (snaps, user, cache) = tmp.paths();
        let p = Paths { snapshots: &snaps, user_dir: &user, vendor_cache: &cache };
        write(&user.join("filament/huge.json"), &" ".repeat(MAX_FILE as usize + 1));
        let err = create(&p, "manual", "", serde_json::Value::Null, BTreeMap::new(), 9).unwrap_err();
        assert!(err.contains("huge.json"), "{err}");
        assert!(list(&snaps).is_empty());
        // Brak folderów źródłowych – pusta migawka, nie błąd.
        std::fs::remove_dir_all(&user).unwrap();
        assert_eq!(create(&p, "manual", "", serde_json::Value::Null, BTreeMap::new(), 10).unwrap().presets, 0);
    }

    #[test]
    fn prune_keeps_fresh_temporary_dirs() {
        let tmp = Tmp::new("inflight");
        let snaps = tmp.0.join("snapshots");
        std::fs::create_dir_all(snaps.join(".new-123-456")).unwrap();
        prune(&snaps, KEEP);
        assert!(snaps.join(".new-123-456").exists());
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
