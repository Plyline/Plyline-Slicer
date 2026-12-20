// SPDX-License-Identifier: AGPL-3.0-or-later
//! Pakiety producentów do pobrania (mały instalator): lista pakietów z podpisanego indeksu
//! wydania ze stanem (zainstalowany / niezainstalowany / dostępna aktualizacja), katalog drukarek
//! pakietów niezainstalowanych dla kreatora, pobranie i włączenie wybranych pakietów oraz
//! wykrywanie brakujących pakietów po przejściu z pełnego instalatora.
//!
//! Wszystko idzie ścieżką aktualizacji presetów ([`crate::vendor_updates`]): ten sam podpisany
//! indeks i zasady sieci, archiwa sprawdzane sumą SHA-256 z indeksu, pakiety instalowane do
//! pamięci producentów z manifestem. Katalog drukarek (`printer-catalog.json`) jest używany tylko,
//! gdy podpisany indeks go wskazuje i suma SHA-256 się zgadza; wydanie bez katalogu (starsze)
//! daje samą listę pakietów.
//!
//! **Zgoda**: indeks i katalog to metadane (pobierane, gdy użytkownik otworzy kreator albo sekcję
//! Producenci, albo przy starcie tylko wtedy, gdy brakuje pakietów potrzebnych presetom);
//! archiwa pakietów są pobierane wyłącznie po działaniu użytkownika i dokładnie te, które widział
//! (id, wersja, SHA-256 – instalacja odmawia, gdy ponownie pobrany indeks się różni).

use crate::printer_catalog::catalog_data;
use crate::vendor_updates::{
    MAX_NAME, NetPolicy, Source, UpdateRef, clean_text, download_and_install, fetch, fetch_index, is_file_url,
    remember, seen, source, vendors,
};
use crate::{AppState, CmdResult};
use config::bundles::{self, CatalogRef, IndexEntry, ProfilesIndex, VendorSource};
use config::catalog::{self, CatalogFile, CatalogVendor, MAX_CATALOG_SIZE};
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

/// Jak długo pobrany indeks i katalog są używane bez ponownego pobierania.
const ONLINE_TTL: Duration = Duration::from_secs(10 * 60);
/// Odrzucony / niedostępny katalog drukarek – kolejna próba najwcześniej po tym czasie.
const CATALOG_RETRY: Duration = Duration::from_secs(60);
/// Zdarzenie postępu pobierania pakietów.
pub const PROGRESS_EVENT: &str = "vendor-download";

/// Pobrany i sprawdzony indeks wydania z katalogiem drukarek.
pub(crate) struct OnlineData {
    url: String,
    /// Czy źródło dopuszczało niepodpisany indeks (zmiana ustawień unieważnia dane).
    unsigned: bool,
    fetched: Instant,
    index: ProfilesIndex,
    signed: bool,
    /// `Ok(None)` – wydanie nie publikuje katalogu; `Err` – katalog odrzucony / niedostępny.
    catalog: Result<Option<CatalogFile>, String>,
}

/// Ostatnio pobrane dane wydania.
pub(crate) type OnlineCache = Mutex<Option<Arc<OnlineData>>>;

/// Pobiera katalog drukarek wskazany w indeksie: adres jak archiwa (obok indeksu albo ten sam
/// host i schemat), rozmiar i SHA-256 z podpisanego indeksu.
pub(crate) async fn fetch_catalog(index_url: &str, r: &CatalogRef, policy: &NetPolicy) -> Result<CatalogFile, String> {
    let url = bundles::resolve_url(index_url, &r.url)?;
    if is_file_url(&url) != is_file_url(index_url) {
        return Err(i18n::tr!("Address not allowed: {url}", url = url));
    }
    let bytes = fetch(&url, r.size.min(MAX_CATALOG_SIZE), policy).await?;
    catalog::verify_catalog(&bytes, r)
}

/// Indeks (sprawdzony podpis, świeżość) i katalog z danego źródła.
pub(crate) async fn fetch_online(src: &Source, seen: Option<&bundles::IndexSeen>) -> Result<OnlineData, String> {
    let (index, signed) = fetch_index(src, seen).await?;
    let catalog = match &index.catalog {
        None => Ok(None),
        Some(r) => fetch_catalog(&src.url, r, &src.policy()).await.map(Some),
    };
    Ok(OnlineData { url: src.url.clone(), unsigned: src.unsigned(), fetched: Instant::now(), index, signed, catalog })
}

/// Dane wydania z pamięci (świeże, to samo źródło i zaufanie; odrzucony katalog – nie dłużej niż
/// minutę) albo pobrane od nowa (`refresh` – zawsze).
async fn online(state: &AppState, refresh: bool) -> Result<Arc<OnlineData>, String> {
    let src = source(state)?;
    if !refresh {
        let cached = state.online.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let fresh = |c: &OnlineData| {
            let ttl = if c.catalog.is_err() { CATALOG_RETRY } else { ONLINE_TTL };
            c.url == src.url && c.unsigned == src.unsigned() && c.fetched.elapsed() < ttl
        };
        if let Some(c) = cached.filter(|c| fresh(c)) {
            return Ok(c);
        }
    }
    let data = Arc::new(fetch_online(&src, seen(state, &src.url)?.as_ref()).await?);
    remember(state, &src.url, &data.index)?;
    *state.online.lock().unwrap_or_else(PoisonError::into_inner) = Some(data.clone());
    Ok(data)
}

/// Czy wpis indeksu pasuje do tej wersji aplikacji (`min_app_version`).
fn compatible(e: &IndexEntry) -> bool {
    e.min_app_version
        .as_deref()
        .is_none_or(|min| bundles::compare_versions(env!("CARGO_PKG_VERSION"), min) != Some(std::cmp::Ordering::Less))
}

/// Pakiet z indeksu wydania ze stanem względem zainstalowanych.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct OnlinePackage {
    pub id: String,
    pub name: String,
    pub version: String,
    /// Rozmiar archiwum (bajty).
    pub size: u64,
    pub sha256: String,
    /// Zainstalowana wersja (wbudowana albo z pamięci producentów); `None` – niezainstalowany.
    pub installed: Option<String>,
    /// Zainstalowany, a indeks ma nowszą wersję.
    pub update: bool,
    /// Pasuje do tej wersji aplikacji.
    pub compatible: bool,
    /// Drukarki i modele z katalogu wydania (brak katalogu – `None`).
    pub printers: Option<usize>,
    pub models: Option<usize>,
    /// Indeks był podpisany zaufanym kluczem.
    pub signed: bool,
}

/// Lista pakietów wydania ze stanem (posortowana po nazwie).
pub(crate) fn online_packages(data: &OnlineData, installed: &[VendorSource]) -> Vec<OnlinePackage> {
    let cat = data.catalog.as_ref().ok().and_then(|c| c.as_ref());
    let mut out: Vec<OnlinePackage> = data
        .index
        .vendors
        .iter()
        .map(|e| {
            let cur = installed.iter().find(|s| s.vendor == e.id);
            let version = cur.and_then(|c| c.version.clone());
            let counts = cat.and_then(|c| c.packages.iter().find(|p| p.id == e.id)).map(|p| p.counts());
            let name = e.name.clone().or_else(|| cur.and_then(|c| c.name.clone())).unwrap_or_else(|| e.id.clone());
            OnlinePackage {
                id: e.id.clone(),
                name: clean_text(&name, MAX_NAME, false),
                version: e.version.clone(),
                size: e.size,
                sha256: e.sha256.to_ascii_lowercase(),
                update: cur.is_some() && compatible(e) && bundles::is_newer(&e.version, version.as_deref()),
                installed: cur.map(|c| c.version.clone().unwrap_or_default()),
                compatible: compatible(e),
                printers: counts.map(|c| c.0),
                models: counts.map(|c| c.1),
                signed: data.signed,
            }
        })
        .collect();
    out.sort_by_key(|p| (p.name.to_lowercase(), p.id.clone()));
    out
}

/// Modele z katalogu wydania dla pakietów z indeksu, których nie ma wśród zainstalowanych
/// (i które pasują do tej wersji aplikacji); nazwy oczyszczone z niewidocznych znaków.
pub(crate) fn remote_vendors(data: &OnlineData, installed: &[VendorSource]) -> Vec<CatalogVendor> {
    let Ok(Some(cat)) = &data.catalog else { return Vec::new() };
    let wanted = |id: &str| {
        !installed.iter().any(|s| s.vendor == id) && data.index.vendors.iter().any(|e| e.id == id && compatible(e))
    };
    let mut out = Vec::new();
    for p in cat.packages.iter().filter(|p| wanted(&p.id)) {
        for v in &p.vendors {
            let mut v = v.clone();
            v.name = v.name.map(|n| clean_text(&n, MAX_NAME, false));
            for m in &mut v.models {
                m.model = clean_text(&m.model, MAX_NAME, false);
                for n in &mut m.nozzles {
                    n.name = clean_text(&n.name, MAX_NAME, false);
                }
            }
            out.push(v);
        }
    }
    out
}

#[derive(Serialize)]
pub struct OnlineVendors {
    pub packages: Vec<OnlinePackage>,
    /// Indeks niedostępny (brak sieci, serwer, podpis…) – komunikat do pokazania.
    pub error: Option<String>,
    /// Wydanie publikuje katalog drukarek.
    pub has_catalog: bool,
    /// Katalog wskazany w indeksie, ale odrzucony albo niedostępny.
    pub catalog_error: Option<String>,
    /// Z `catalog = true`: katalog drukarek zainstalowanych uzupełniony o modele pakietów do
    /// pobrania ([`config::catalog::CatalogModel::download`]); `rev` – wersja biblioteki
    /// systemowej (klucz obrazków modeli).
    pub vendors: Option<Arc<Vec<CatalogVendor>>>,
    pub rev: u64,
}

/// Pakiety wydania ze stanem; z `catalog` także katalog drukarek dla kreatora (zainstalowane +
/// do pobrania). Błąd sieci nie przerywa – trafia do `error`, a katalog ma same zainstalowane.
#[tauri::command]
pub async fn online_vendors(state: State<'_, AppState>, refresh: bool, catalog: bool) -> CmdResult<OnlineVendors> {
    let result = online(&state, refresh).await;
    let installed = vendors(&state)?;
    // Katalog zainstalowanych tylko uzupełnia odpowiedź – jego błąd nie przekreśla listy pakietów.
    let local = if catalog { catalog_data(&state).ok() } else { None };
    let rev = local.as_ref().map(|c| c.rev).unwrap_or_default();
    Ok(match result {
        Ok(data) => {
            let vendors = local.map(|c| Arc::new(catalog::merge(&c.vendors, remote_vendors(&data, &installed))));
            OnlineVendors {
                packages: online_packages(&data, &installed),
                error: None,
                has_catalog: matches!(data.catalog, Ok(Some(_))),
                catalog_error: data.catalog.as_ref().err().cloned(),
                vendors,
                rev,
            }
        }
        Err(e) => OnlineVendors {
            packages: Vec::new(),
            error: Some(e),
            has_catalog: false,
            catalog_error: None,
            vendors: local.map(|c| c.vendors.clone()),
            rev,
        },
    })
}

/// Wpisy indeksu dokładnie odpowiadające zgodzie `refs` (id, wersja, SHA-256) – tylko pakiety
/// niezainstalowane i pasujące do wersji aplikacji (aktualizacje zainstalowanych idą przeglądem
/// zmian w [`crate::vendor_updates`]).
pub(crate) fn bind_new(
    index: &ProfilesIndex,
    installed: &[VendorSource],
    refs: &[UpdateRef],
) -> Result<Vec<IndexEntry>, String> {
    refs.iter()
        .map(|r| {
            if installed.iter().any(|s| s.vendor == r.id) {
                return Err(i18n::tr!(
                    "Presets of `{id}` are already installed – updates are installed after a review in Updates & snapshots",
                    id = clean_text(&r.id, 64, false)
                ));
            }
            index
                .vendors
                .iter()
                .find(|e| e.id == r.id && e.version == r.version && e.sha256.eq_ignore_ascii_case(&r.sha256))
                .filter(|e| compatible(e))
                .cloned()
                .ok_or_else(|| {
                    i18n::tr!(
                        "The package `{id}` {version} is no longer offered as shown (the index changed) – refresh the list and try again",
                        id = clean_text(&r.id, 64, false),
                        version = clean_text(&r.version, 32, false)
                    )
                })
        })
        .collect()
}

/// Wybór producentów po pobraniu `ids`: dopisuje je (bez wyboru – wszyscy – bez zmian).
pub(crate) fn with_enabled(set: Option<BTreeSet<String>>, ids: &[String]) -> Option<BTreeSet<String>> {
    set.map(|mut s| {
        s.extend(ids.iter().filter(|id| *id != bundles::ALWAYS_ENABLED).cloned());
        s
    })
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Progress {
    pub id: String,
    pub name: String,
    /// Pakiety już przetworzone.
    pub done: usize,
    pub total: usize,
    /// `download` – pobieranie i sprawdzanie pakietu `id`; `finished` – koniec.
    pub phase: &'static str,
}

/// Pobiera, sprawdza i instaluje pakiety `todo` do pamięci producentów; `progress` dostaje stan
/// przed każdym pakietem i na końcu. Zwraca zainstalowane identyfikatory i błędy (z nazwą).
pub(crate) async fn install_entries(
    index_url: &str,
    policy: &NetPolicy,
    todo: &[IndexEntry],
    cache: &Path,
    bundled: &Path,
    progress: impl Fn(Progress),
) -> (Vec<String>, Vec<String>) {
    let (mut done, mut errors) = (Vec::new(), Vec::new());
    let name = |e: &IndexEntry| clean_text(e.name.as_deref().unwrap_or(&e.id), MAX_NAME, false);
    for (i, e) in todo.iter().enumerate() {
        progress(Progress { id: e.id.clone(), name: name(e), done: i, total: todo.len(), phase: "download" });
        match download_and_install(index_url, e, policy, cache, bundled).await {
            Ok(_) => done.push(e.id.clone()),
            Err(err) => errors.push(format!("{}: {err}", name(e))),
        }
    }
    progress(Progress {
        id: String::new(),
        name: String::new(),
        done: todo.len(),
        total: todo.len(),
        phase: "finished",
    });
    (done, errors)
}

#[derive(Serialize, Debug)]
pub struct InstallNewResult {
    pub installed: Vec<String>,
    pub errors: Vec<String>,
}

/// Pobiera i instaluje niezainstalowane pakiety, na które użytkownik się zgodził (id, wersja,
/// SHA-256 z listy, którą widział), z postępem w zdarzeniu [`PROGRESS_EVENT`]. `enable` – dopisuje
/// je do wyboru producentów. Na końcu biblioteka jest wczytywana od nowa. Nic nie jest
/// zastępowane (pakiety są nowe), więc bez migawki konfiguracji.
#[tauri::command]
pub async fn install_vendor_packages(
    app: AppHandle,
    state: State<'_, AppState>,
    packages: Vec<UpdateRef>,
    enable: bool,
) -> CmdResult<InstallNewResult> {
    let _busy = state.update_lock.lock().await;
    if packages.is_empty() {
        return Err(i18n::tr!("No manufacturer packages to download"));
    }
    // Każdy pakiet raz (zduplikowane wpisy pobierałyby to samo archiwum kilka razy).
    let mut ids = std::collections::BTreeSet::new();
    let packages: Vec<UpdateRef> = packages.into_iter().filter(|p| ids.insert(p.id.clone())).collect();
    let src = source(&state)?;
    let installed = vendors(&state)?;
    let (index, _) = fetch_index(&src, seen(&state, &src.url)?.as_ref()).await?;
    remember(&state, &src.url, &index)?;
    let todo = bind_new(&index, &installed, &packages)?;
    let (done, errors) = install_entries(&src.url, &src.policy(), &todo, &state.vendor_cache, &state.system_dir, |p| {
        let _ = app.emit(PROGRESS_EVENT, p);
    })
    .await;
    let mut errors = errors;
    if !done.is_empty() {
        if enable {
            let mut s = state.settings.lock().map_err(|e| e.to_string())?;
            let next = with_enabled(s.data.enabled_vendors.clone(), &done);
            if next != s.data.enabled_vendors {
                s.data.enabled_vendors = next;
                // Pakiety już są zainstalowane – błąd zapisu wyboru nie może ich „zgubić”.
                if let Err(e) = s.save() {
                    errors.push(e);
                }
            }
        }
        crate::reload_library(&state)?;
    }
    Ok(InstallNewResult { installed: done, errors })
}

/// Brakujący pakiet do pokazania w pasku „brakuje presetów”.
#[derive(Serialize, Debug, PartialEq)]
pub struct MissingView {
    pub id: String,
    pub chosen: bool,
    /// Nazwy presetów, które go potrzebują.
    pub needed_by: Vec<String>,
}

/// Pakiety producentów, których brakuje (np. po przejściu z pełnego instalatora na mały): z wyboru
/// producentów oraz potrzebne presetom użytkownika, „Moim drukarkom” i bieżącemu wyborowi
/// `in_use`. Pakiety z pamięci producentów (pobrane wcześniej) są zainstalowane i ich tu nie ma.
#[tauri::command]
pub fn missing_vendor_packages(state: State<AppState>, in_use: Vec<String>) -> CmdResult<Vec<MissingView>> {
    let enabled = state.settings.lock().map_err(|e| e.to_string())?.data.enabled_vendors.clone();
    let mut required = crate::preset_manager::my_printers(&state.user_dir);
    required.extend(in_use.into_iter().filter(|id| !id.is_empty()));
    let lib = state.library.read().map_err(|e| e.to_string())?;
    let sources = state.vendors.read().map_err(|e| e.to_string())?;
    let name = |id: &String| lib.get(id).map(|p| p.file.name.clone()).unwrap_or_else(|| id.clone());
    Ok(bundles::missing_packages(&lib, &sources, enabled.as_ref(), &required)
        .into_iter()
        .map(|m| MissingView { id: m.id, chosen: m.chosen, needed_by: m.needed_by.iter().map(name).collect() })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use config::signing;
    use std::path::PathBuf;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let d = std::env::temp_dir().join(format!("plyline-vd-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Tmp(d)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            if e.path().is_dir() {
                copy_dir(&e.path(), &to.join(e.file_name()));
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }

    fn file_url(p: &Path) -> String {
        let s = p.to_string_lossy().replace('\\', "/");
        if s.starts_with('/') { format!("file://{s}") } else { format!("file:///{s}") }
    }

    fn test_key() -> signing::SecretKey {
        signing::SecretKey::from_seed(&[7; 32])
    }

    /// Wydanie (generic + 3 syntetycznych producentów, podpisane kluczem testowym) i mały
    /// instalator: katalog wbudowany z samym `generic`.
    fn release(tmp: &Tmp) -> (PathBuf, PathBuf) {
        let full = tmp.0.join("full");
        crate::printer_catalog::tests::synthetic_profiles(&full, 3, 2);
        let out = tmp.0.join("release");
        bundles::build_bundles(&full, &out, None, 1_700_000_000).unwrap();
        bundles::sign_index_file(&out, &test_key()).unwrap();
        let slim = tmp.0.join("slim");
        copy_dir(&full.join("generic"), &slim.join("generic"));
        (out, slim)
    }

    fn signed_source(url: String) -> Source {
        Source { url, custom: true, allow_unsigned: false, keys: vec![test_key().public()] }
    }

    fn uref(p: &OnlinePackage) -> UpdateRef {
        serde_json::from_value(serde_json::json!({"id": p.id, "version": p.version, "sha256": p.sha256})).unwrap()
    }

    #[tokio::test]
    async fn slim_install_lists_downloads_and_enables_vendor_packages() {
        let tmp = Tmp::new("flow");
        let (out, slim) = release(&tmp);
        let src = signed_source(file_url(&out.join(bundles::INDEX_FILE)));
        let cache = tmp.0.join("cache");
        let installed = bundles::system_sources(&slim, Some(&cache));
        assert_eq!(installed.iter().map(|s| s.vendor.as_str()).collect::<Vec<_>>(), ["generic"]);

        let data = fetch_online(&src, None).await.unwrap();
        assert!(data.signed);
        let cat = data.catalog.as_ref().unwrap().as_ref().expect("release publishes a catalog");
        assert_eq!(
            cat.packages.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["vendor00", "vendor01", "vendor02"]
        );

        // Stan: generic zainstalowany, producenci do pobrania z liczbą drukarek i rozmiarem.
        let list = online_packages(&data, &installed);
        let v = |id: &str| list.iter().find(|p| p.id == id).unwrap().clone();
        assert_eq!(v("generic").installed.as_deref(), Some("1.0.0"));
        assert!(!v("generic").update);
        let v1 = v("vendor01");
        assert_eq!((v1.installed.clone(), v1.printers, v1.models), (None, Some(8), Some(2)));
        assert!(v1.size > 0 && v1.compatible && v1.signed);

        // Kreator: modele producentów do pobrania z oznaczonym pakietem, bez obrazków.
        let remote = remote_vendors(&data, &installed);
        let merged = catalog::merge(&[], remote);
        assert_eq!(merged.len(), 3);
        let m = &merged[1].models[0];
        assert_eq!((m.download.as_deref(), m.cover), (Some("vendor01"), false));
        assert_eq!(m.nozzles.iter().map(|n| n.printer.as_str()).collect::<Vec<_>>()[1], "vendor01.m00.0.4");

        // Zgoda dokładnie na widziane wpisy; zainstalowany pakiet albo inna suma – odmowa.
        let todo = bind_new(&data.index, &installed, &[uref(&v1)]).unwrap();
        assert!(bind_new(&data.index, &installed, &[uref(&v("generic"))]).is_err());
        let mut wrong = uref(&v1);
        wrong.sha256 = "0".repeat(64);
        assert!(bind_new(&data.index, &installed, &[wrong]).is_err());

        // Pobranie z postępem, potem włączenie i wczytanie.
        let events = Mutex::new(Vec::new());
        let (done, errors) = install_entries(&src.url, &src.policy(), &todo, &cache, &slim, |p| {
            events.lock().unwrap().push((p.phase, p.done, p.total));
        })
        .await;
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(done, ["vendor01"]);
        assert_eq!(*events.lock().unwrap(), [("download", 0, 1), ("finished", 1, 1)]);
        let enabled = with_enabled(Some(BTreeSet::new()), &done);
        assert_eq!(enabled, Some(BTreeSet::from(["vendor01".to_string()])));
        assert_eq!(with_enabled(None, &done), None);
        let (lib, sources, diags) = bundles::load_library_selected(&slim, Some(&cache), None, enabled.as_ref(), &[]);
        assert!(diags.iter().all(|d| d.severity != config::Severity::Error), "{diags:?}");
        let s = sources.iter().find(|s| s.vendor == "vendor01").unwrap();
        assert!(s.from_cache && s.enabled && s.loaded && s.bundled_version.is_none());
        assert!(lib.flatten("vendor01.m00.0.4").is_ok());
        // Po instalacji: zainstalowany, nie ma go już wśród modeli do pobrania.
        let list = online_packages(&data, &sources);
        assert_eq!(list.iter().find(|p| p.id == "vendor01").unwrap().installed.as_deref(), Some("1.0.0"));
        assert!(
            remote_vendors(&data, &sources)
                .iter()
                .all(|v| v.models.iter().all(|m| m.download.as_deref() != Some("vendor01")))
        );
    }

    #[tokio::test]
    async fn release_without_catalog_and_tampered_catalog() {
        let tmp = Tmp::new("nocat");
        let (out, slim) = release(&tmp);
        let index_path = out.join(bundles::INDEX_FILE);
        let text = std::fs::read_to_string(&index_path).unwrap();
        let mut index: serde_json::Value = serde_json::from_str(&text).unwrap();

        // Katalog podmieniony po podpisaniu indeksu – suma się nie zgadza, katalog odrzucony,
        // lista pakietów działa dalej.
        let cat_path = out.join(catalog::CATALOG_FILE);
        let good = std::fs::read(&cat_path).unwrap();
        let mut bad = good.clone();
        bad[10] ^= 1;
        std::fs::write(&cat_path, &bad).unwrap();
        let src = signed_source(file_url(&index_path));
        let data = fetch_online(&src, None).await.unwrap();
        let err = data.catalog.as_ref().unwrap_err();
        assert!(err.contains("SHA-256"), "{err}");
        assert!(remote_vendors(&data, &[]).is_empty());
        assert!(online_packages(&data, &[]).iter().all(|p| p.printers.is_none()));

        // Wydanie bez katalogu (jak obecne wydanie `profiles-2026.12.20`): lista pakietów bez
        // liczby drukarek.
        index.as_object_mut().unwrap().remove("catalog");
        std::fs::write(&index_path, serde_json::to_string_pretty(&index).unwrap()).unwrap();
        bundles::sign_index_file(&out, &test_key()).unwrap();
        let data = fetch_online(&src, None).await.unwrap();
        assert!(matches!(data.catalog, Ok(None)));
        let installed = bundles::system_sources(&slim, None);
        let list = online_packages(&data, &installed);
        assert_eq!(list.len(), 4);
        assert!(
            list.iter().find(|p| p.id == "vendor00").is_some_and(|p| p.installed.is_none() && p.printers.is_none())
        );

        // Katalog wskazany na innym hoście niż indeks – odmowa.
        let r = CatalogRef { url: "https://evil.example/c.json".into(), sha256: "0".repeat(64), size: 10 };
        assert!(fetch_catalog(&src.url, &r, &src.policy()).await.is_err());
    }

    #[test]
    fn upgrade_from_full_install_detects_missing_packages() {
        let tmp = Tmp::new("upgrade");
        let full = tmp.0.join("full");
        crate::printer_catalog::tests::synthetic_profiles(&full, 3, 2);
        let slim = tmp.0.join("slim");
        copy_dir(&full.join("generic"), &slim.join("generic"));
        // Preset użytkownika z pełnej instalacji dziedziczy z vendor02; „Moje drukarki” – vendor01.
        let user = tmp.0.join("user");
        let mut mine = config::PresetFile::new("user.fil", config::PresetType::Filament, "My PLA");
        mine.inherits = Some("vendor02.filament.f01".into());
        config::write_preset(&user, &mine).unwrap();
        let before = std::fs::read(user.join("filament").read_dir().unwrap().next().unwrap().unwrap().path()).unwrap();
        let required = vec!["vendor01.m00.0.4".to_string()];
        let enabled = BTreeSet::from(["vendor00".to_string(), "vendor01".to_string()]);

        // Pamięć producentów z wcześniej zainstalowaną aktualizacją vendor00 – używana wprost.
        let cache = tmp.0.join("cache");
        let out = tmp.0.join("rel");
        bundles::build_bundles(&full, &out, None, 1_700_000_000).unwrap();
        let index: ProfilesIndex =
            bundles::parse_index(&std::fs::read_to_string(out.join(bundles::INDEX_FILE)).unwrap()).unwrap();
        let e = index.vendors.iter().find(|e| e.id == "vendor00").unwrap();
        bundles::install_bundle(&cache, &full, e, &std::fs::read(out.join(&e.url)).unwrap(), config::Schema::builtin())
            .unwrap();

        let (lib, sources, diags) =
            bundles::load_library_selected(&slim, Some(&cache), Some(&user), Some(&enabled), &required);
        assert!(sources.iter().any(|s| s.vendor == "vendor00" && s.loaded && s.from_cache));
        let missing = bundles::missing_packages(&lib, &sources, Some(&enabled), &required);
        assert_eq!(
            missing,
            [
                bundles::MissingPackage {
                    id: "vendor01".into(),
                    chosen: true,
                    needed_by: vec!["vendor01.m00.0.4".into()]
                },
                bundles::MissingPackage { id: "vendor02".into(), chosen: false, needed_by: vec!["user.fil".into()] },
            ]
        );
        // Preset użytkownika zostaje w bibliotece, z ostrzeżeniem (nie błędem); plik nietknięty.
        assert!(lib.get("user.fil").is_some());
        assert!(diags.iter().any(|d| d.severity == config::Severity::Warning && d.message.contains("My PLA")));
        assert!(diags.iter().all(|d| d.severity != config::Severity::Error), "{diags:?}");
        let after = std::fs::read(user.join("filament").read_dir().unwrap().next().unwrap().unwrap().path()).unwrap();
        assert_eq!(before, after);

        // Bez wyboru producentów: tylko potrzebne presetom.
        let (lib, sources, _) = bundles::load_library_selected(&slim, Some(&cache), Some(&user), None, &[]);
        let ids: Vec<String> = bundles::missing_packages(&lib, &sources, None, &[]).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["vendor02"]);
        // Pełna instalacja: nic nie brakuje.
        let (lib, sources, _) = bundles::load_library_selected(&full, None, Some(&user), Some(&enabled), &required);
        assert!(bundles::missing_packages(&lib, &sources, Some(&enabled), &required).is_empty());
    }
}
