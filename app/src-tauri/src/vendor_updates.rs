// SPDX-License-Identifier: AGPL-3.0-or-later
//! Aktualizacje presetów producentów przez sieć (jak pakiety producentów w PrusaSlicer).
//!
//! Indeks `profiles-index.json` (domyślnie z wydań GitHub, adres do zmiany w ustawieniach) wymienia
//! pakiety z wersją, SHA-256, rozmiarem i adresem archiwum. Sprawdzanie: przy starcie najwyżej raz
//! dziennie (do wyłączenia) i ręcznie z menedżera presetów. Instalacja tylko po zgodzie
//! użytkownika, zawsze poprzedzona migawką konfiguracji. Pobieranie: HTTPS/HTTP z limitami czasu
//! i rozmiaru albo `file://` (lokalny serwer lustrzany). Nic poza zapytaniem o pliki nie jest
//! wysyłane.

use crate::snapshots::{self, SnapshotMeta};
use crate::{AppState, CmdResult};
use config::Schema;
use config::bundles::{self, IndexEntry, VendorMeta, VendorSource};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::State;

/// Domyślny indeks: wydania repozytorium aplikacji.
pub const DEFAULT_INDEX_URL: &str =
    "https://github.com/damian5602/plyline/releases/latest/download/profiles-index.json";
/// Najczęstsze automatyczne sprawdzanie.
const CHECK_INTERVAL_S: u64 = 24 * 3600;

// ---------- pobieranie ----------

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("plyline/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())
}

/// Ścieżka z adresu `file://` (`file:///C:/x` na Windows, `file:///home/x` gdzie indziej).
fn file_url_path(url: &str) -> Option<PathBuf> {
    let rest = url.get(..7).filter(|s| s.eq_ignore_ascii_case("file://")).map(|_| &url[7..])?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let decoded = rest.replace("%20", " ");
    let b = decoded.as_bytes();
    // `/C:/…` → `C:/…`
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        return Some(PathBuf::from(&decoded[1..]));
    }
    decoded.starts_with('/').then(|| PathBuf::from(decoded))
}

/// Pobiera plik (najwyżej `max` bajtów). Komunikaty błędów są gotowe do pokazania.
pub async fn fetch(url: &str, max: u64) -> Result<Vec<u8>, String> {
    if !bundles::allowed_url(url) {
        return Err(i18n::tr!("Address not allowed: {url}", url = url));
    }
    if let Some(path) = file_url_path(url) {
        let meta = std::fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.len() > max {
            return Err(i18n::tr!("{url}: the file is too large", url = url));
        }
        return std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()));
    }
    if url.to_ascii_lowercase().starts_with("file:") {
        return Err(i18n::tr!("Address not allowed: {url}", url = url));
    }
    let mut resp =
        client()?.get(url).send().await.map_err(|e| i18n::tr!("Cannot connect to {url}: {err}", url = url, err = e))?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(i18n::tr!("No preset updates are published at {url} (HTTP 404).", url = url));
    }
    if !status.is_success() {
        return Err(i18n::tr!("{url}: HTTP {status}", url = url, status = status.as_u16()));
    }
    if resp.content_length().is_some_and(|n| n > max) {
        return Err(i18n::tr!("{url}: the file is too large", url = url));
    }
    let mut data = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| i18n::tr!("Download error: {err}", err = e))? {
        data.extend_from_slice(&chunk);
        if data.len() as u64 > max {
            return Err(i18n::tr!("{url}: the file is too large", url = url));
        }
    }
    Ok(data)
}

/// Indeks pod adresem `url` i pakiety nowsze od zainstalowanych.
pub async fn find_updates(url: &str, installed: &[VendorSource]) -> Result<Vec<IndexEntry>, String> {
    let bytes = fetch(url, bundles::MAX_INDEX_SIZE).await?;
    let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    let index = bundles::parse_index(&text)?;
    Ok(bundles::available_updates(&index, installed, env!("CARGO_PKG_VERSION")).into_iter().cloned().collect())
}

/// Pobiera archiwum pakietu i instaluje je do pamięci producentów.
pub async fn download_and_install(
    index_url: &str,
    entry: &IndexEntry,
    cache: &Path,
    bundled: &Path,
) -> Result<VendorMeta, String> {
    let url = bundles::resolve_url(index_url, &entry.url)?;
    let bytes = fetch(&url, entry.size).await?;
    let (cache, bundled, entry) = (cache.to_path_buf(), bundled.to_path_buf(), entry.clone());
    tokio::task::spawn_blocking(move || bundles::install_bundle(&cache, &bundled, &entry, &bytes, Schema::builtin()))
        .await
        .map_err(|e| e.to_string())?
}

// ---------- polecenia ----------

#[derive(Serialize)]
pub struct UpdatesInfo {
    /// Adres używany teraz.
    url: String,
    /// Adres własny (brak – domyślny).
    custom_url: Option<String>,
    default_url: &'static str,
    auto: bool,
    last_check: Option<u64>,
    vendors: Vec<VendorSource>,
}

#[derive(Serialize, Clone)]
pub struct PresetUpdate {
    id: String,
    name: String,
    version: String,
    /// Wersja używana teraz (brak – nowy producent).
    current: Option<String>,
    changelog: String,
    size: u64,
}

#[derive(Serialize)]
pub struct CheckResult {
    /// `false`, gdy automatyczne sprawdzanie jest wyłączone albo było niedawno.
    checked: bool,
    updates: Vec<PresetUpdate>,
    error: Option<String>,
}

#[derive(Serialize)]
pub struct InstallResult {
    installed: Vec<PresetUpdate>,
    errors: Vec<String>,
    snapshot: SnapshotMeta,
}

fn index_url(state: &AppState) -> Result<String, String> {
    let s = state.settings.lock().map_err(|e| e.to_string())?;
    Ok(s.data.preset_updates_url.clone().filter(|u| !u.trim().is_empty()).unwrap_or_else(|| DEFAULT_INDEX_URL.into()))
}

fn vendors(state: &AppState) -> Result<Vec<VendorSource>, String> {
    Ok(state.vendors.read().map_err(|e| e.to_string())?.clone())
}

fn to_update(e: &IndexEntry, installed: &[VendorSource]) -> PresetUpdate {
    let cur = installed.iter().find(|s| s.vendor == e.id);
    PresetUpdate {
        id: e.id.clone(),
        name: e.name.clone().or_else(|| cur.and_then(|c| c.name.clone())).unwrap_or_else(|| e.id.clone()),
        version: e.version.clone(),
        current: cur.and_then(|c| c.version.clone()),
        changelog: e.changelog.clone(),
        size: e.size,
    }
}

fn info(state: &AppState) -> CmdResult<UpdatesInfo> {
    let s = state.settings.lock().map_err(|e| e.to_string())?.data.clone();
    Ok(UpdatesInfo {
        url: index_url(state)?,
        custom_url: s.preset_updates_url,
        default_url: DEFAULT_INDEX_URL,
        auto: s.preset_updates_auto,
        last_check: s.preset_updates_last_check,
        vendors: vendors(state)?,
    })
}

#[tauri::command]
pub fn preset_updates_info(state: State<AppState>) -> CmdResult<UpdatesInfo> {
    info(&state)
}

/// Zapisuje ustawienia aktualizacji presetów (pusty adres – domyślny).
#[tauri::command]
pub fn preset_updates_settings(state: State<AppState>, auto: bool, url: Option<String>) -> CmdResult<UpdatesInfo> {
    let url = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty() && u != DEFAULT_INDEX_URL);
    if let Some(u) = &url
        && !bundles::allowed_url(u)
    {
        return Err(i18n::tr!("Use an https://, http:// or file:// address"));
    }
    {
        let mut s = state.settings.lock().map_err(|e| e.to_string())?;
        s.data.preset_updates_auto = auto;
        s.data.preset_updates_url = url;
        s.save()?;
    }
    info(&state)
}

/// Sprawdza dostępność aktualizacji presetów. `manual = false` (przy starcie) – tylko gdy
/// włączone i nie częściej niż raz na dobę. Błędy sieci trafiają do `error`, nie przerywają.
#[tauri::command]
pub async fn check_preset_updates(state: State<'_, AppState>, manual: bool) -> CmdResult<CheckResult> {
    let now = snapshots::now();
    {
        let mut s = state.settings.lock().map_err(|e| e.to_string())?;
        let recent = s.data.preset_updates_last_check.is_some_and(|t| now.saturating_sub(t) < CHECK_INTERVAL_S);
        if !manual && (!s.data.preset_updates_auto || recent) {
            return Ok(CheckResult { checked: false, updates: Vec::new(), error: None });
        }
        s.data.preset_updates_last_check = Some(now);
        let _ = s.save();
    }
    let (url, installed) = (index_url(&state)?, vendors(&state)?);
    Ok(match find_updates(&url, &installed).await {
        Ok(list) => {
            CheckResult { checked: true, updates: list.iter().map(|e| to_update(e, &installed)).collect(), error: None }
        }
        Err(e) => CheckResult { checked: true, updates: Vec::new(), error: Some(e) },
    })
}

/// Instaluje wybrane aktualizacje (po zgodzie użytkownika): migawka, pobranie, sprawdzenie,
/// podmiana katalogów producentów, przeładowanie biblioteki.
#[tauri::command]
pub async fn install_preset_updates(
    state: State<'_, AppState>,
    ids: Vec<String>,
    selection: serde_json::Value,
) -> CmdResult<InstallResult> {
    let (url, installed) = (index_url(&state)?, vendors(&state)?);
    let todo: Vec<IndexEntry> =
        find_updates(&url, &installed).await?.into_iter().filter(|e| ids.contains(&e.id)).collect();
    if todo.is_empty() {
        return Err(i18n::tr!("No preset updates to install"));
    }
    let detail = todo.iter().map(|e| format!("{} {}", e.id, e.version)).collect::<Vec<_>>().join(", ");
    let snapshot = snapshots::take(&state, "before_update", &detail, selection)?;
    let (mut done, mut errors) = (Vec::new(), Vec::new());
    for e in &todo {
        match download_and_install(&url, e, &state.vendor_cache, &state.system_dir).await {
            Ok(_) => done.push(to_update(e, &installed)),
            Err(err) => errors.push(format!("{}: {err}", e.name.as_deref().unwrap_or(&e.id))),
        }
    }
    if !done.is_empty() {
        crate::reload_library(&state)?;
    }
    Ok(InstallResult { installed: done, errors, snapshot })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let d = std::env::temp_dir().join(format!("plyline-vu-{tag}-{}", std::process::id()));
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

    fn repo_profiles() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles")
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

    /// Wydanie z pakietem `prusa` w wersji 1.0.1, reszta bez zmian.
    fn release(tmp: &Tmp) -> PathBuf {
        let src = tmp.0.join("src");
        copy_dir(&repo_profiles(), &src);
        std::fs::write(
            src.join("prusa").join(bundles::VENDOR_META),
            r#"{"vendor":"prusa","version":"1.0.1","name":"Prusa Research","changelog":"Better MK4S values"}"#,
        )
        .unwrap();
        let out = tmp.0.join("release");
        bundles::build_bundles(&src, &out, None, None).unwrap();
        out
    }

    /// Prosty serwer HTTP: odpowiada na kolejne żądania plikami z `dir` (404, gdy brak).
    fn serve(dir: PathBuf, requests: usize) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(requests) {
                let mut s = stream.unwrap();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").trim_start_matches('/').to_string();
                let resp = match std::fs::read(dir.join(&path)) {
                    Ok(body) => {
                        let mut r =
                            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())
                                .into_bytes();
                        r.extend(body);
                        r
                    }
                    Err(_) => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                };
                let _ = s.write_all(&resp);
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn file_urls() {
        assert_eq!(file_url_path("file:///C:/m/i.json"), Some(PathBuf::from("C:/m/i.json")));
        assert_eq!(file_url_path("file:///home/u/i.json"), Some(PathBuf::from("/home/u/i.json")));
        assert_eq!(file_url_path("file://localhost/srv/a%20b.json"), Some(PathBuf::from("/srv/a b.json")));
        assert_eq!(file_url_path("file://server/share"), None);
        assert_eq!(file_url_path("https://x"), None);
    }

    #[tokio::test]
    async fn check_and_install_from_file_url() {
        let tmp = Tmp::new("file");
        let out = release(&tmp);
        let url = file_url(&out.join(bundles::INDEX_FILE));
        let installed = bundles::system_sources(&repo_profiles(), None);
        let ups = find_updates(&url, &installed).await.unwrap();
        assert_eq!(ups.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["prusa"]);
        assert_eq!(to_update(&ups[0], &installed).current.as_deref(), Some("1.0.0"));

        let cache = tmp.0.join("cache");
        let meta = download_and_install(&url, &ups[0], &cache, &repo_profiles()).await.unwrap();
        assert_eq!(meta.changelog.as_deref(), Some("Better MK4S values"));
        let now = bundles::system_sources(&repo_profiles(), Some(&cache));
        assert!(now.iter().any(|s| s.vendor == "prusa" && s.from_cache && s.version.as_deref() == Some("1.0.1")));
        // Po instalacji nic nowego.
        assert!(find_updates(&url, &now).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn http_server_download_and_errors() {
        let tmp = Tmp::new("http");
        let out = release(&tmp);
        // Indeks, archiwum, brakujący plik, zmieniona suma.
        let base = serve(out.clone(), 4);
        let url = format!("{base}/{}", bundles::INDEX_FILE);
        let installed = bundles::system_sources(&repo_profiles(), None);
        let ups = find_updates(&url, &installed).await.unwrap();
        let cache = tmp.0.join("cache");
        download_and_install(&url, &ups[0], &cache, &repo_profiles()).await.unwrap();

        let err = fetch(&format!("{base}/missing-index.json"), 1000).await.unwrap_err();
        assert!(err.contains("404"), "{err}");

        // Archiwum podmienione na serwerze: suma się nie zgadza, pamięć bez zmian.
        let mut tampered = ups[0].clone();
        tampered.version = "1.0.1".into();
        let zip = out.join(&tampered.url);
        let mut bytes = std::fs::read(&zip).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        std::fs::write(&zip, bytes).unwrap();
        let err = download_and_install(&url, &tampered, &tmp.0.join("cache2"), &repo_profiles()).await.unwrap_err();
        assert!(err.contains("SHA-256"), "{err}");
        assert!(!tmp.0.join("cache2/prusa").exists());
    }

    #[tokio::test]
    async fn unreachable_or_unsupported_addresses() {
        assert!(fetch("ftp://example.com/a", 10).await.is_err());
        assert!(fetch("file://server/share/a.json", 10).await.is_err());
        // Zamknięty port – błąd połączenia, nie panika.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert!(fetch(&format!("http://127.0.0.1:{port}/i.json"), 10).await.is_err());
        let tmp = Tmp::new("big");
        std::fs::write(tmp.0.join("big.json"), vec![b'x'; 100]).unwrap();
        assert!(fetch(&file_url(&tmp.0.join("big.json")), 10).await.is_err());
    }
}
