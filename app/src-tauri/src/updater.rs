// SPDX-License-Identifier: AGPL-3.0-or-later
//! Automatyczne aktualizacje z wydań GitHub: przy starcie interfejs pyta o najnowsze wydanie,
//! a po zgodzie użytkownika pobiera instalator (z postępem) i go uruchamia.
//!
//! Na razie wyłączone (`ENABLED`): repozytorium jest prywatne i nie ma wydań. Do włączenia
//! wystarczy `ENABLED = true` i wydanie z instalatorem (`*-setup.exe`/`*.msi`, `*.AppImage`/`*.deb`)
//! oznaczone tagiem `vX.Y.Z` większym niż wersja aplikacji.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

/// Repozytorium z wydaniami.
pub const REPO: &str = "damian5602/slicer";
/// Sprawdzanie aktualizacji przy starcie.
pub const ENABLED: bool = false;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UpdateInfo {
    /// Wersja wydania (bez „v”).
    pub version: String,
    /// Wersja zainstalowana.
    pub current: String,
    pub name: String,
    /// Opis wydania (Markdown).
    pub notes: String,
    /// Strona wydania.
    pub page: String,
    /// Instalator dla tego systemu (brak – tylko odnośnik do strony).
    pub asset_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: u64,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize, Clone)]
struct Asset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// „v1.2.3”, „1.2”, „v1.2.3-beta.1” → (1, 2, 3); część przedpremierowa pomijana.
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u64>());
    let major = it.next()?.ok()?;
    let minor = it.next().unwrap_or(Ok(0)).ok()?;
    let patch = it.next().unwrap_or(Ok(0)).ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Instalator pasujący do systemu, w kolejności preferencji.
fn pick_asset(assets: &[Asset], os: &str) -> Option<Asset> {
    let prefs: &[&str] = match os {
        "windows" => &["-setup.exe", ".msi"],
        "linux" => &[".appimage", ".deb"],
        "macos" => &[".dmg"],
        _ => &[],
    };
    prefs.iter().find_map(|suffix| assets.iter().find(|a| a.name.to_lowercase().ends_with(suffix)).cloned())
}

fn info_from(release: Release, current: &str, os: &str) -> Option<UpdateInfo> {
    if release.draft || release.prerelease || !is_newer(&release.tag_name, current) {
        return None;
    }
    let asset = pick_asset(&release.assets, os);
    let version = release.tag_name.trim_start_matches(['v', 'V']).to_string();
    Some(UpdateInfo {
        name: release.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| version.clone()),
        version,
        current: current.to_string(),
        notes: release.body.unwrap_or_default(),
        page: release.html_url,
        asset_url: asset.as_ref().map(|a| a.browser_download_url.clone()),
        asset_name: asset.as_ref().map(|a| a.name.clone()),
        asset_size: asset.map(|a| a.size).unwrap_or(0),
    })
}

/// Pobieranie wolno tylko z wydań tego repozytorium.
fn allowed_download(url: &str) -> bool {
    url.starts_with(&format!("https://github.com/{REPO}/releases/download/"))
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("slicer-app/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())
}

/// Najnowsze wydanie, jeśli nowsze od zainstalowanej wersji. Błędy sieci i brak wydań → `None`
/// (sprawdzanie w tle nie może przeszkadzać w pracy).
#[tauri::command]
pub async fn check_update() -> Result<Option<UpdateInfo>, String> {
    if !ENABLED {
        return Ok(None);
    }
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let Ok(resp) = client()?
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
    else {
        return Ok(None);
    };
    if !resp.status().is_success() {
        return Ok(None);
    }
    let Ok(release) = resp.json::<Release>().await else {
        return Ok(None);
    };
    Ok(info_from(release, env!("CARGO_PKG_VERSION"), std::env::consts::OS))
}

#[derive(Clone, Serialize)]
struct Progress {
    received: u64,
    total: u64,
}

/// Pobiera instalator (zdarzenia `update-progress`), uruchamia go i zamyka aplikację.
/// Zwraca ścieżkę pobranego pliku, gdy nie da się go uruchomić automatycznie.
#[tauri::command]
pub async fn install_update(app: AppHandle, url: String, name: String) -> Result<String, String> {
    if !allowed_download(&url) {
        return Err(i18n::tr!("Update download address is not allowed: {url}", url = url));
    }
    let safe: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
    let dir = std::env::temp_dir().join("slicer-update");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(if safe.is_empty() { "update.bin".to_string() } else { safe });

    let mut resp = client()?
        .get(&url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| i18n::tr!("Cannot download the update: {err}", err = e))?;
    let total = resp.content_length().unwrap_or(0);
    let mut data = Vec::with_capacity(total as usize);
    let mut last = std::time::Instant::now();
    while let Some(chunk) = resp.chunk().await.map_err(|e| i18n::tr!("Cannot download the update: {err}", err = e))? {
        data.extend_from_slice(&chunk);
        if last.elapsed().as_millis() >= 200 {
            last = std::time::Instant::now();
            let _ = app.emit("update-progress", Progress { received: data.len() as u64, total });
        }
    }
    let _ = app.emit("update-progress", Progress { received: data.len() as u64, total });
    std::fs::write(&path, &data).map_err(|e| e.to_string())?;

    let lower = path.to_string_lossy().to_lowercase();
    let started = if cfg!(windows) && lower.ends_with(".msi") {
        std::process::Command::new("msiexec").arg("/i").arg(&path).spawn().is_ok()
    } else if cfg!(windows) && lower.ends_with(".exe") {
        std::process::Command::new(&path).spawn().is_ok()
    } else {
        false
    };
    if started {
        app.exit(0);
    }
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str) -> Asset {
        Asset {
            name: name.into(),
            browser_download_url: format!("https://github.com/{REPO}/releases/download/v0.2.0/{name}"),
            size: 10,
        }
    }

    fn release(tag: &str) -> Release {
        Release {
            tag_name: tag.into(),
            name: None,
            body: Some("notes".into()),
            html_url: "https://github.com/x".into(),
            draft: false,
            prerelease: false,
            assets: vec![
                asset("Slicer_0.2.0_x64_en-US.msi"),
                asset("Slicer_0.2.0_x64-setup.exe"),
                asset("slicer_0.2.0_amd64.AppImage"),
            ],
        }
    }

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("0.2"), Some((0, 2, 0)));
        assert_eq!(parse_version("v1.0.0-beta.2"), Some((1, 0, 0)));
        assert_eq!(parse_version("latest"), None);
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("nightly", "0.1.0"));
    }

    #[test]
    fn picks_installer_for_system() {
        let w = info_from(release("v0.2.0"), "0.1.0", "windows").unwrap();
        assert_eq!(w.version, "0.2.0");
        assert_eq!(w.asset_name.as_deref(), Some("Slicer_0.2.0_x64-setup.exe"));
        let l = info_from(release("v0.2.0"), "0.1.0", "linux").unwrap();
        assert_eq!(l.asset_name.as_deref(), Some("slicer_0.2.0_amd64.AppImage"));
        assert!(info_from(release("v0.1.0"), "0.1.0", "windows").is_none());
        let pre = Release { prerelease: true, ..release("v9.0.0") };
        assert!(info_from(pre, "0.1.0", "windows").is_none());
    }

    #[test]
    fn downloads_only_from_own_releases() {
        assert!(allowed_download(&format!("https://github.com/{REPO}/releases/download/v1/a.exe")));
        assert!(!allowed_download("https://example.com/a.exe"));
        assert!(!allowed_download("https://github.com/other/repo/releases/download/v1/a.exe"));
    }
}
