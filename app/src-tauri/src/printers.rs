// SPDX-License-Identifier: AGPL-3.0-or-later
//! Fizyczne drukarki: lista w `printers.json` (bez sekretów), klucze API i hasła
//! w systemowym magazynie poświadczeń (keyring), połączenia przez `printer-link`.

use printer_link::discovery::Found;
use printer_link::{
    Capabilities, Command, Connection, ConsoleLine, FilamentSlot, FileEntry, HistoryJob, Info, Kind, Printer, Status,
    Webcam,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::State;

use crate::AppState;

const KEYRING_SERVICE: &str = "dev.plyline.app/printer";
/// Usługa sprzed zmiany nazwy (hasła przenoszone przy pierwszym odczycie).
const OLD_KEYRING_SERVICE: &str = "dev.slicer.app/printer";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrinterEntry {
    /// Puste przy dodawaniu – nadaje backend.
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub host: String,
    /// Użytkownik Digest (PrusaLink: `maker`); brak = klucz API.
    #[serde(default)]
    pub user: Option<String>,
    /// Preset drukarki, z którym ta drukarka jest zgodna (ostrzeżenie przy wysyłce).
    #[serde(default)]
    pub preset: Option<String>,
    /// Własny adres strumienia kamery (gdy drukarka go nie zgłasza).
    #[serde(default)]
    pub camera_url: Option<String>,
}

#[derive(Serialize)]
pub struct PrinterView {
    #[serde(flatten)]
    entry: PrinterEntry,
    has_secret: bool,
    capabilities: Capabilities,
}

pub struct PrinterStore {
    path: PathBuf,
    entries: Vec<PrinterEntry>,
    /// Otwarte połączenia (klient HTTP, nonce Digest) – unieważniane przy zmianie wpisu.
    links: HashMap<String, Arc<Printer>>,
}

type CmdResult<T> = Result<T, String>;

impl PrinterStore {
    pub fn load(path: PathBuf) -> PrinterStore {
        let entries =
            std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        PrinterStore { path, entries, links: HashMap::new() }
    }

    pub fn entries(&self) -> &[PrinterEntry] {
        &self.entries
    }

    /// Czy połączenie z drukarką jest już otwarte.
    pub fn has_link(&self, id: &str) -> bool {
        self.links.contains_key(id)
    }

    fn save(&self) -> CmdResult<()> {
        let text = serde_json::to_string_pretty(&self.entries).map_err(|e| e.to_string())?;
        std::fs::write(&self.path, text).map_err(|e| format!("{}: {e}", self.path.display()))
    }
}

fn keyring_entry(id: &str) -> CmdResult<keyring::Entry> {
    keyring::Entry::new(KEYRING_SERVICE, id).map_err(|e| i18n::tr!("credential store: {err}", err = e))
}

fn stored_secret(id: &str) -> Option<String> {
    if let Some(s) = keyring_entry(id).ok().and_then(|e| e.get_password().ok()) {
        return Some(s);
    }
    // Hasło zapisane przed zmianą nazwy aplikacji: przenieś pod nową usługę.
    let old = keyring::Entry::new(OLD_KEYRING_SERVICE, id).ok()?;
    let secret = old.get_password().ok()?;
    if keyring_entry(id).ok().and_then(|e| e.set_password(&secret).ok()).is_some() {
        let _ = old.delete_credential();
    }
    Some(secret)
}

fn connection(e: &PrinterEntry, secret: Option<String>) -> Connection {
    Connection {
        kind: e.kind,
        host: e.host.clone(),
        user: e.user.clone().filter(|u| !u.trim().is_empty()),
        secret: secret.filter(|s| !s.is_empty()),
    }
}

pub(crate) fn link(state: &AppState, id: &str) -> CmdResult<Arc<Printer>> {
    let mut store = state.printers.lock().map_err(|e| e.to_string())?;
    if let Some(p) = store.links.get(id) {
        return Ok(p.clone());
    }
    let entry = store.entries.iter().find(|e| e.id == id).ok_or_else(|| i18n::tr!("no such printer"))?.clone();
    let p = Arc::new(Printer::new(connection(&entry, stored_secret(id))));
    store.links.insert(id.to_string(), p.clone());
    Ok(p)
}

#[tauri::command]
pub fn list_printers(state: State<AppState>) -> CmdResult<Vec<PrinterView>> {
    let store = state.printers.lock().map_err(|e| e.to_string())?;
    Ok(store
        .entries
        .iter()
        .map(|e| PrinterView {
            entry: e.clone(),
            has_secret: stored_secret(&e.id).is_some(),
            capabilities: e.kind.capabilities(),
        })
        .collect())
}

/// Zapisuje wpis. `secret`: `None` – bez zmian, `""` – usuń, inaczej – zapisz w keyringu.
#[tauri::command]
pub fn save_printer(
    state: State<AppState>,
    mut entry: PrinterEntry,
    secret: Option<String>,
) -> CmdResult<PrinterEntry> {
    if entry.name.trim().is_empty() || entry.host.trim().is_empty() {
        return Err(i18n::tr!("enter the printer name and address"));
    }
    let mut store = state.printers.lock().map_err(|e| e.to_string())?;
    if entry.id.is_empty() {
        let n = (1..).find(|n| !store.entries.iter().any(|e| e.id == format!("printer-{n}"))).unwrap_or(1);
        entry.id = format!("printer-{n}");
    }
    match secret.as_deref() {
        None => {}
        Some("") => {
            let _ = keyring_entry(&entry.id)?.delete_credential();
        }
        Some(s) => {
            keyring_entry(&entry.id)?.set_password(s).map_err(|e| i18n::tr!("credential store: {err}", err = e))?
        }
    }
    match store.entries.iter_mut().find(|e| e.id == entry.id) {
        Some(e) => *e = entry.clone(),
        None => store.entries.push(entry.clone()),
    }
    store.links.remove(&entry.id);
    store.save()?;
    Ok(entry)
}

#[tauri::command]
pub fn remove_printer(state: State<AppState>, id: String) -> CmdResult<()> {
    let mut store = state.printers.lock().map_err(|e| e.to_string())?;
    store.entries.retain(|e| e.id != id);
    store.links.remove(&id);
    if let Ok(k) = keyring_entry(&id) {
        let _ = k.delete_credential();
    }
    store.save()
}

/// Test połączenia przed zapisem. `secret = None` – użyj zapisanego dla `entry.id`.
#[tauri::command]
pub async fn test_printer(entry: PrinterEntry, secret: Option<String>) -> CmdResult<Info> {
    let secret = secret.or_else(|| (!entry.id.is_empty()).then(|| stored_secret(&entry.id)).flatten());
    Printer::new(connection(&entry, secret)).info().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn printer_status(state: State<'_, AppState>, id: String) -> CmdResult<Status> {
    let p = link(&state, &id)?;
    p.status().await.map_err(|e| e.to_string())
}

/// Nazwa pliku G-code z wpisu użytkownika (bez katalogów, z rozszerzeniem).
pub(crate) fn gcode_name(filename: &str) -> String {
    let mut name = filename.trim().replace(['/', '\\'], "_");
    if name.is_empty() {
        name = "wydruk".into();
    }
    if !name.to_lowercase().ends_with(".gcode") {
        name.push_str(".gcode");
    }
    name
}

/// Limity ruchu odczytane z drukarki (tylko odczyt; Klipper).
#[tauri::command]
pub async fn printer_limits(state: State<'_, AppState>, id: String) -> CmdResult<printer_link::MachineLimits> {
    let p = link(&state, &id)?;
    p.machine_limits().await.map_err(|e| e.to_string())
}

/// Wysyła G-code płyty `plate` (stan `key`, zwykle płyta aktywna).
#[tauri::command]
#[allow(clippy::too_many_arguments)] // argumenty komendy Tauri
pub async fn send_to_printer(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    plate: u32,
    key: String,
    id: String,
    filename: String,
    start: bool,
    estimated_s: Option<f64>,
    filament_mm: Option<f64>,
) -> CmdResult<()> {
    state.diagnostics.stage("send");
    let _transfer = state.uploads.read().await;
    let r = crate::plates::result(&state, plate, &key)?;
    let (data, meta) = (r.gcode.into_bytes(), r.meta);
    let name = gcode_name(&filename);
    // Wysyłany jest G-code po skryptach przetwarzania końcowego (host = rodzaj drukarki).
    let pp = crate::post_process::approved(&state, r.post)?;
    let data = if pp.is_empty() {
        data
    } else {
        let host = {
            let store = state.printers.lock().map_err(|e| e.to_string())?;
            store.entries().iter().find(|e| e.id == id).map(|e| format!("{:?}", e.kind)).unwrap_or_default()
        };
        let out_name = name.clone();
        tauri::async_runtime::spawn_blocking(move || pp.process_bytes(&data, &out_name, &host))
            .await
            .map_err(|e| e.to_string())??
    };
    // Format pliku dla drukarki: Bambu Lab – paczka `.gcode.3mf`, PrusaLink – `.bgcode`, gdy włączony.
    let (name, data) = {
        let kind = {
            let store = state.printers.lock().map_err(|e| e.to_string())?;
            store.entries().iter().find(|e| e.id == id).map(|e| e.kind)
        };
        match kind {
            Some(kind) => {
                let name = name.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    crate::output::for_printer(kind, &name, data, meta.as_ref())
                })
                .await
                .map_err(|e| e.to_string())??
            }
            None => (name, data),
        }
    };
    let p = link(&state, &id)?;
    // Postęp do okna wysyłki (najwyżej co 1% albo co 200 ms, żeby nie zalać interfejsu zdarzeniami).
    let last = Arc::new(Mutex::new((0u64, std::time::Instant::now())));
    let pid = id.clone();
    let progress: printer_link::Progress = Arc::new(move |sent, total| {
        use tauri::Emitter;
        let mut l = last.lock().unwrap();
        let step = (total / 100).max(1);
        if sent == total || sent >= l.0 + step || l.1.elapsed().as_millis() >= 200 {
            *l = (sent, std::time::Instant::now());
            let _ = app.emit("upload-progress", serde_json::json!({"id": pid, "sent": sent, "total": total}));
        }
    });
    p.upload_with_progress(&name, data, start, Some(progress)).await.map_err(|e| e.to_string())?;
    state.diagnostics.stage("ready");
    state.analytics.record(crate::analytics::Action::Send);
    crate::farm::sent_manually(&state, &id, crate::farm::Pending { name, estimated_s, filament_mm }, start);
    Ok(())
}

#[tauri::command]
pub async fn printer_command(state: State<'_, AppState>, id: String, command: Command) -> CmdResult<()> {
    let p = link(&state, &id)?;
    p.command(command).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn printer_gcode(state: State<'_, AppState>, id: String, script: String) -> CmdResult<()> {
    let p = link(&state, &id)?;
    p.gcode(&script).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn printer_console(state: State<'_, AppState>, id: String, since: f64) -> CmdResult<Vec<ConsoleLine>> {
    let p = link(&state, &id)?;
    p.console_log(since).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn printer_files(state: State<'_, AppState>, id: String) -> CmdResult<Vec<FileEntry>> {
    let p = link(&state, &id)?;
    p.files().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn printer_start_file(state: State<'_, AppState>, id: String, path: String) -> CmdResult<()> {
    let p = link(&state, &id)?;
    p.start_file(&path).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn printer_delete_file(state: State<'_, AppState>, id: String, path: String) -> CmdResult<()> {
    let p = link(&state, &id)?;
    p.delete_file(&path).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn printer_macros(state: State<'_, AppState>, id: String) -> CmdResult<Vec<String>> {
    let p = link(&state, &id)?;
    p.macros().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn printer_history(state: State<'_, AppState>, id: String) -> CmdResult<Vec<HistoryJob>> {
    let p = link(&state, &id)?;
    p.history(50).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn printer_webcams(state: State<'_, AppState>, id: String) -> CmdResult<Vec<Webcam>> {
    let p = link(&state, &id)?;
    p.webcams().await.map_err(|e| e.to_string())
}

/// Szpule w drukarce (AMS, CFS, Spoolman).
#[tauri::command]
pub async fn printer_filaments(state: State<'_, AppState>, id: String) -> CmdResult<Vec<FilamentSlot>> {
    let p = link(&state, &id)?;
    p.filaments().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn discover_printers() -> Vec<Found> {
    printer_link::discovery::discover().await
}

pub type Store = Mutex<PrinterStore>;
