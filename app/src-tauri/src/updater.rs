// SPDX-License-Identifier: AGPL-3.0-or-later
//! Podpisane wydania aplikacji. Interfejs i języki są przypisane do dokładnej wersji backendu.
pub(crate) mod native;
mod package;

use crate::{AppState, CmdResult, project, vendor_updates};
use config::{bundles, signing};
use package::*;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};
use tauri::{AppHandle, Assets, Emitter, Manager, State, Wry};

const RELEASES: &str = "https://github.com/Plyline/Plyline-Slicer/releases";
const INDEX: &str = "https://api.github.com/repos/Plyline/Plyline-Slicer/releases?per_page=30";
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    Alpha,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
}

// Nie używamy adresów z odpowiedzi API. Do URL trafia tylko tag vX.Y.Z-alpha.N.
fn latest_alpha(releases: &[Release]) -> Option<&str> {
    releases
        .iter()
        .filter_map(|r| {
            let uploaded = |name| r.assets.iter().any(|a| a.name == name && a.state == "uploaded");
            if r.draft || !r.prerelease || !uploaded("manifest.json") || !uploaded("manifest.json.sig") {
                return None;
            }
            let (version, build) = r.tag_name.strip_prefix('v')?.split_once("-alpha.")?;
            if version.split('.').count() != 3
                || !version.bytes().all(|c| c.is_ascii_digit() || c == b'.')
                || !build.bytes().all(|c| c.is_ascii_digit())
            {
                return None;
            }
            Some(((bundles::parse_version(version)?, build.parse::<u64>().ok()?), r.tag_name.as_str()))
        })
        .max_by_key(|(key, _)| key.clone())
        .map(|(_, tag)| tag)
}

fn download_base(tag: Option<&str>) -> String {
    match tag {
        Some(tag) => format!("{RELEASES}/download/{tag}"),
        None => format!("{RELEASES}/latest/download"),
    }
}

#[derive(Default)]
struct Component {
    revision: u32,
    files: Files,
}

struct Download {
    info: UpdateInfo,
    signed: Signed,
    component: Component,
}

#[derive(Default)]
pub struct Updates {
    frontend: Component,
    languages: Component,
    download: Option<Download>,
    trial: Option<Signed>,
    session: Option<u128>,
    rollback: bool,
}

type Shared = Arc<Mutex<Updates>>;

struct LiveAssets {
    builtin: Box<dyn Assets<Wry>>,
    updates: Shared,
}

impl Assets<Wry> for LiveAssets {
    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        let state = self.updates.lock().ok()?;
        if state.frontend.revision != 0 {
            return state.frontend.files.get(key.as_ref()).cloned().map(Cow::Owned);
        }
        self.builtin.get(key)
    }

    fn iter(&self) -> Box<AssetsIter<'_>> {
        self.builtin.iter()
    }

    fn csp_hashes(&self, path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        if self.updates.lock().is_ok_and(|s| s.frontend.revision != 0) {
            return Box::new(std::iter::empty());
        }
        self.builtin.csp_hashes(path)
    }
}

pub fn configure(mut ctx: tauri::Context<Wry>) -> (tauri::Context<Wry>, Shared) {
    let updates = Shared::default();
    ctx.config_mut().app.windows[0].create = false;
    ctx.assets = Box::new(LiveAssets { builtin: ctx.assets, updates: updates.clone() });
    (ctx, updates)
}

fn cache(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("updates").join(VERSION))
}

fn read_component(dir: &Path, kind: Kind, keys: &str) -> CmdResult<Component> {
    let data = bundles::read_limited(&dir.join(format!("{}.json", kind.file())), 4 * MAX_MANIFEST)?;
    let signed: Signed = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    let manifest = signed.verify(keys)?;
    if manifest.backend != VERSION {
        return Err(invalid());
    }
    let p = manifest.package(kind).ok_or_else(invalid)?;
    let bytes = bundles::read_limited(&dir.join(&p.sha256), p.size)?;
    Ok(Component { revision: p.revision, files: unpack(kind, p, &bytes)? })
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> CmdResult<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, bytes).and_then(|_| fs::rename(&tmp, path)).map_err(|e| e.to_string())
}

fn commit(dir: &Path, kind: Kind, signed: &Signed) -> CmdResult<()> {
    let path = dir.join(format!("{}.json", kind.file()));
    write_atomic(&path, &serde_json::to_vec(signed).map_err(|e| e.to_string())?)
}

pub fn setup(app: &tauri::App) -> tauri::Result<()> {
    if !cfg!(debug_assertions)
        && let Ok(dir) = cache(app.handle())
    {
        let shared = app.state::<Shared>();
        let mut state = shared.lock().unwrap();
        state.frontend = read_component(&dir, Kind::Frontend, KEYS).unwrap_or_default();
        state.languages = read_component(&dir, Kind::Languages, KEYS).unwrap_or_default();
        state.session = native::resume();
        state.rollback = std::env::var_os("PLYLINE_ROLLBACK").is_some();
    }
    tauri::WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])?.build()?;
    Ok(())
}

pub fn dictionaries(app: &AppHandle) -> Vec<crate::LangFile> {
    let state = app.state::<Shared>();
    let state = state.lock().unwrap();
    state
        .languages
        .files
        .iter()
        .filter_map(|(name, bytes)| {
            Some(crate::LangFile { path: format!("languages.zip{name}"), content: serde_json::from_slice(bytes).ok()? })
        })
        .collect()
}

#[derive(Clone, Serialize, PartialEq, Debug)]
pub struct UpdateInfo {
    id: String,
    release_tag: Option<String>,
    kind: Kind,
    version: String,
    notes: String,
    size: u64,
    supported: bool,
}

fn offer(m: &Manifest, state: &Updates) -> Option<UpdateInfo> {
    let kind = if bundles::is_newer(&m.backend, Some(VERSION)) {
        Kind::WindowsX64
    } else if m.backend != VERSION {
        return None;
    } else if m.frontend.as_ref().is_some_and(|p| p.revision > state.frontend.revision) {
        Kind::Frontend
    } else if m.languages.as_ref().is_some_and(|p| p.revision > state.languages.revision) {
        Kind::Languages
    } else {
        return None;
    };
    let p = m.package(kind);
    let supported = kind != Kind::WindowsX64 || (cfg!(all(windows, target_arch = "x86_64")) && p.is_some());
    let version = match kind {
        Kind::WindowsX64 => m.backend.clone(),
        _ => format!("{} · r{}", m.backend, p?.revision),
    };
    Some(UpdateInfo {
        release_tag: None,
        id: format!("{}-{}-{}", kind.file(), version, p.map_or("", |p| &p.sha256)),
        kind,
        version,
        notes: m.notes.clone(),
        size: p.map_or(0, |p| p.size),
        supported,
    })
}

async fn published(channel: Channel) -> CmdResult<Option<(Option<String>, Signed, Manifest)>> {
    let policy = vendor_updates::NetPolicy::default();
    let tag = match channel {
        Channel::Stable => None,
        Channel::Alpha => {
            let bytes = vendor_updates::fetch(INDEX, 2 << 20, &policy).await?;
            let releases: Vec<Release> = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            let Some(tag) = latest_alpha(&releases) else { return Ok(None) };
            Some(tag.to_owned())
        }
    };
    let base = download_base(tag.as_deref());
    let Some(json) =
        vendor_updates::fetch_optional(&format!("{base}/manifest.json"), MAX_MANIFEST, &policy, |_| {}).await?
    else {
        return if tag.is_none() { Ok(None) } else { Err(invalid()) };
    };
    let sig =
        vendor_updates::fetch_optional(&format!("{base}/manifest.json.sig"), signing::MAX_SIG_SIZE, &policy, |_| {})
            .await?;
    let signed = Signed {
        json: String::from_utf8(json).map_err(|_| invalid())?,
        signature: String::from_utf8(sig.ok_or_else(invalid)?).map_err(|_| invalid())?,
    };
    let m = signed.verify(KEYS)?;
    if tag.as_ref().is_some_and(|t| !t.starts_with(&format!("v{}-alpha.", m.backend))) {
        return Err(invalid());
    }
    Ok(Some((tag, signed, m)))
}

async fn latest(shared: &Shared, channel: Channel) -> CmdResult<Option<(UpdateInfo, Signed, Manifest)>> {
    if cfg!(debug_assertions) {
        return Ok(None);
    }
    let Some((tag, signed, m)) = published(channel).await? else { return Ok(None) };
    let state = shared.lock().map_err(|e| e.to_string())?;
    Ok(offer(&m, &state).map(|mut info| {
        info.release_tag = tag;
        (info, signed, m)
    }))
}

#[tauri::command]
pub async fn check_update(shared: State<'_, Shared>, channel: Option<Channel>) -> CmdResult<Option<UpdateInfo>> {
    Ok(latest(&shared, channel.unwrap_or_default()).await?.map(|(info, _, _)| info))
}

#[tauri::command]
pub async fn download_update(
    app: AppHandle,
    shared: State<'_, Shared>,
    id: String,
    channel: Option<Channel>,
) -> CmdResult<()> {
    let (info, signed, m) = latest(&shared, channel.unwrap_or_default())
        .await?
        .filter(|(i, _, _)| i.supported && i.id == id)
        .ok_or_else(invalid)?;
    let p = m.package(info.kind).ok_or_else(invalid)?;
    let url = format!("{}/{}", download_base(info.release_tag.as_deref()), info.kind.file());
    let bytes = vendor_updates::fetch_optional(&url, p.size, &Default::default(), |received| {
        let _ = app.emit("update-progress", serde_json::json!({"received": received, "total": p.size}));
    })
    .await?
    .ok_or_else(invalid)?;
    let component = Component { revision: p.revision, files: unpack(info.kind, p, &bytes)? };
    if info.kind != Kind::WindowsX64 {
        let dir = cache(&app)?;
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        write_atomic(&dir.join(&p.sha256), &bytes)?;
    }
    shared.lock().map_err(|e| e.to_string())?.download = Some(Download { info, signed, component });
    Ok(())
}

#[derive(Deserialize)]
pub struct Snapshot {
    settings: project::ProjectSettings,
    objects: Vec<project::SaveObject>,
    meta: serde_json::Value,
}

fn session_base(app: &AppHandle, id: u128) -> CmdResult<PathBuf> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("updates").join(format!("session-{id}")))
}

fn snapshot(app: &AppHandle, state: State<AppState>, snapshot: Snapshot) -> CmdResult<u128> {
    let id = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
    let base = session_base(app, id)?;
    fs::create_dir_all(base.parent().unwrap()).map_err(|e| e.to_string())?;
    let mut meta = snapshot.meta;
    if !meta.is_object() {
        return Err(invalid());
    }
    if !snapshot.objects.is_empty() {
        let path = base.with_extension("3mf");
        let count = snapshot.objects.len();
        project::save_project(state, path.to_string_lossy().to_string(), snapshot.settings.clone(), snapshot.objects)?;
        let (meshes, settings, ..) = crate::read_model_file(&path)?;
        if meshes.len() != count || settings.is_none() {
            return Err(invalid());
        }
        meta["file"] = serde_json::json!(path);
    }
    meta["settings"] = serde_json::to_value(snapshot.settings).map_err(|e| e.to_string())?;
    write_atomic(&base.with_extension("json"), &serde_json::to_vec(&meta).map_err(|e| e.to_string())?)?;
    Ok(id)
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    shared: State<'_, Shared>,
    state: State<'_, AppState>,
    id: String,
    project: Option<Snapshot>,
) -> CmdResult<()> {
    let _busy = state.update_lock.try_lock().map_err(|_| i18n::tr!("Another operation is in progress."))?;
    let mut updates = shared.lock().map_err(|e| e.to_string())?;
    let download = updates.download.as_ref().filter(|d| d.info.id == id).ok_or_else(invalid)?;
    let kind = download.info.kind;
    if kind == Kind::Languages {
        commit(&cache(&app)?, kind, &download.signed)?;
        updates.languages = updates.download.take().unwrap().component;
        return Ok(());
    }
    let project = project.ok_or_else(invalid)?;
    if kind == Kind::WindowsX64 {
        let _uploads = state.uploads.try_write().map_err(|_| i18n::tr!("Another operation is in progress."))?;
        let printers = state.printers.lock().map_err(|e| e.to_string())?;
        let farm = state.farm.lock().map_err(|e| e.to_string())?;
        if !farm.can_restart(&printers) {
            return Err(i18n::tr!(
                "Wait for USB printing and transfers to finish and pause the print queue before restarting."
            ));
        }
        let session = snapshot(&app, state.clone(), project)?;
        if let Err(e) = native::launch(&download.component.files["/plyline.exe"], session, &download.info.version) {
            remove_session(&app, session)?;
            return Err(e.to_string());
        }
        app.exit(0);
        return Ok(());
    }
    let window = app.get_webview_window("main").ok_or_else(invalid)?;
    let session = snapshot(&app, state.clone(), project)?;
    let download = updates.download.take().unwrap();
    updates.session = Some(session);
    updates.trial = Some(download.signed);
    let previous = std::mem::replace(&mut updates.frontend, download.component);
    drop(updates);
    if let Err(e) = window.reload() {
        let mut updates = shared.lock().unwrap();
        updates.frontend = previous;
        updates.session = None;
        updates.trial = None;
        remove_session(&app, session)?;
        return Err(e.to_string());
    }
    let shared = shared.inner().clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(60)).await;
        let mut state = shared.lock().unwrap();
        if state.session == Some(session) && state.trial.take().is_some() {
            state.frontend = previous;
            state.rollback = true;
            drop(state);
            let _ = window.reload();
        }
    });
    Ok(())
}

// Pierwsze wywołanie z działającej strony, przed odtwarzaniem (potencjalnie dużego) modelu.
#[tauri::command]
pub fn update_session(
    app: AppHandle,
    shared: State<Shared>,
    state: State<AppState>,
) -> CmdResult<Option<serde_json::Value>> {
    let mut updates = shared.lock().map_err(|e| e.to_string())?;
    let Some(id) = updates.session else { return Ok(None) };
    let path = session_base(&app, id)?.with_extension("json");
    let mut meta: serde_json::Value =
        serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    if let Some(signed) = updates.trial.take()
        && let Err(e) = commit(&cache(&app)?, Kind::Frontend, &signed)
    {
        meta["error"] = e.into();
    }
    if native::resume() == Some(id) {
        native::acknowledge(id).map_err(|e| e.to_string())?;
    }
    meta["rollback"] = updates.rollback.into();
    state.objects.lock().map_err(|e| e.to_string())?.meshes.clear();
    state.plate_gcode.lock().map_err(|e| e.to_string())?.clear();
    Ok(Some(meta))
}

#[tauri::command]
pub fn finish_update(app: AppHandle, shared: State<Shared>) -> CmdResult<()> {
    let mut updates = shared.lock().map_err(|e| e.to_string())?;
    if let Some(id) = updates.session.take() {
        remove_session(&app, id)?;
        updates.rollback = false;
    }
    Ok(())
}

fn remove_session(app: &AppHandle, id: u128) -> CmdResult<()> {
    let base = session_base(app, id)?;
    let _ = fs::remove_file(base.with_extension("json"));
    let _ = fs::remove_file(base.with_extension("3mf"));
    Ok(())
}

#[cfg(test)]
mod tests;
