// SPDX-License-Identifier: AGPL-3.0-or-later
//! Voluntary desktop statistics. Only the typed events below may leave the app.
use crate::{AppState, CmdResult, Origin, PresetLibrary, PresetType, ResolvedConfig};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{Manager, State};
use tokio::sync::Notify;

pub(crate) mod diagnostics;
pub(crate) use diagnostics::Diagnostics;
const MAX_QUEUE: usize = 500;

fn day() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / 86400
}

fn token() -> CmdResult<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum Action {
    Session,
    Issue(diagnostics::Issue),
    First,
    Join,
    Launch,
    Export,
    Send,
    Failed,
    Slice {
        model: String,
        material: String,
        nozzle: u16,
        layer: u16,
        ms: u32,
        grams: u32,
        brick: bool,
        arachne: bool,
        one: bool,
    },
}

impl Action {
    pub fn slice(lib: &PresetLibrary, printer: &str, cfg: &ResolvedConfig, one: bool) -> Self {
        // Never send a user-defined printer name, path or imported preset identifier.
        let model = lib
            .flatten(printer)
            .ok()
            .and_then(|p| p.printer_model)
            .and_then(|id| lib.get(&id))
            .filter(|m| m.file.kind == PresetType::PrinterModel && m.file.origin == Origin::System)
            .map(|m| m.file.id.clone())
            .unwrap_or_else(|| "custom".into());
        let material = cfg.get_for("filament_type", 0).and_then(|v| v.value.as_str()).unwrap_or("OTHER");
        let material = match material {
            "PLA" | "PETG" | "PET" | "ABS" | "ASA" | "TPU" | "PA" | "PC" | "PP" | "PVA" | "HIPS" | "PLA-CF"
            | "PETG-CF" | "PA-CF" => material,
            _ => "OTHER",
        };
        let microns = |key| (cfg.f64(key).unwrap_or_default() * 1000.).round() as u16;
        Self::Slice {
            model,
            material: material.into(),
            nozzle: microns("nozzle_diameter"),
            layer: microns("layer_height"),
            ms: 0,
            grams: 0,
            brick: cfg.get("brick_layers").and_then(|v| v.as_bool()).unwrap_or(false),
            arachne: cfg.get("wall_generator").and_then(|v| v.as_str().map(|s| s == "arachne")).unwrap_or(false),
            one,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Event {
    id: String,
    day: u64,
    version: String,
    os: String,
    #[serde(flatten)]
    action: Action,
}

#[derive(Default, Serialize, Deserialize)]
struct Queue {
    #[serde(skip)]
    _guard: Option<File>,
    consent: Option<bool>,
    // After opt-out, only the deletion request survives until acknowledged.
    key: Option<String>,
    events: Vec<Event>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<Event>,
}

impl Queue {
    fn push(&mut self, action: Action) -> CmdResult<()> {
        if self.consent != Some(true) || self.key.is_none() {
            return Ok(());
        }
        let now = day();
        self.events.retain(|e| e.day <= now && now - e.day < 30);
        if self.events.len() < MAX_QUEUE {
            self.events.push(Event {
                id: token()?,
                day: now,
                version: env!("CARGO_PKG_VERSION").into(),
                os: std::env::consts::OS.into(),
                action,
            });
        }
        Ok(())
    }

    fn set(&mut self, enabled: bool, fresh: Option<bool>) -> CmdResult<()> {
        if self.consent == Some(enabled) {
            return Ok(());
        }
        if enabled {
            if self.key.is_some() {
                return Err(i18n::tr!("Waiting for deletion. Connect to the internet and try again."));
            }
            self.key = Some(token()?);
            self.consent = Some(true);
            if let Some(fresh) = fresh {
                self.push(if fresh { Action::First } else { Action::Join })?;
            }
        } else {
            self.consent = Some(false);
            self.events.clear();
            self.pending = None;
        }
        Ok(())
    }
}

pub(crate) struct Analytics {
    path: PathBuf,
    fresh: Option<bool>,
    wake: Notify,
}

impl Analytics {
    pub fn load(path: PathBuf, fresh: bool) -> Self {
        let a = Self { path, fresh: Some(fresh), wake: Notify::new() };
        a.record(Action::Launch);
        a
    }

    // Another running copy may have withdrawn consent or acknowledged this batch.
    fn queue(&self) -> CmdResult<Queue> {
        self.read(false)
    }

    fn read(&self, nonblocking: bool) -> CmdResult<Queue> {
        // Hold the file lock through the atomic write, never during an HTTP request.
        let guard = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.path.with_extension("guard"))
            .map_err(|e| e.to_string())?;
        if nonblocking {
            guard.try_lock().map_err(|e| e.to_string())?
        } else {
            guard.lock().map_err(|e| e.to_string())?
        }
        let mut q = match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Queue::default(),
            Err(e) => return Err(e.to_string()),
        };
        q._guard = Some(guard);
        Ok(q)
    }

    fn save(&self, q: &Queue) -> CmdResult<()> {
        crate::updater::write_atomic(&self.path, &serde_json::to_vec(q).map_err(|e| e.to_string())?)
    }

    pub fn enabled(&self) -> bool {
        self.queue().is_ok_and(|q| q.consent == Some(true))
    }

    pub fn record(&self, action: Action) {
        if let Ok(mut q) = self.queue()
            && q.consent == Some(true)
            && q.push(action).is_ok()
        {
            let _ = self.save(&q);
            self.wake.notify_one();
        }
    }

    async fn flush(&self, client: &reqwest::Client) -> bool {
        let (key, deleting, batch) = {
            let Ok(mut q) = self.queue() else { return false };
            let Some(key) = q.key.clone() else { return false };
            let deleting = q.consent == Some(false);
            if !deleting && q.consent != Some(true) {
                return false;
            }
            let now = day();
            let count = q.events.len();
            q.events.retain(|e| e.day <= now && now - e.day < 30);
            if q.events.len() != count {
                let _ = self.save(&q);
            }
            if !deleting && q.events.is_empty() {
                return false;
            }
            (
                key,
                deleting,
                q.events.iter().take(if self.fresh.is_none() { 8 } else { 20 }).cloned().collect::<Vec<_>>(),
            )
        };
        let url = if self.fresh.is_none() {
            "https://api.plyline.dev/v1/diagnostics"
        } else {
            "https://api.plyline.dev/v1/events"
        };
        let req = if deleting {
            client.delete(url).json(&serde_json::json!({"key":key}))
        } else {
            client.post(url).json(&serde_json::json!({"key":key,"events":batch}))
        };
        if !req.send().await.is_ok_and(|r| r.status() == reqwest::StatusCode::NO_CONTENT) {
            return false;
        }
        let Ok(mut q) = self.queue() else { return false };
        if q.key.as_ref() != Some(&key) {
            return false;
        }
        if deleting {
            q.key = None;
        } else {
            q.events.retain(|e| !batch.iter().any(|sent| sent.id == e.id));
        }
        let _ = self.save(&q);
        !q.events.is_empty()
    }
}

pub(crate) fn start(app: tauri::AppHandle) {
    for diagnostics in [false, true] {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let Ok(client) = reqwest::Client::builder()
                .timeout(Duration::from_secs(8))
                .redirect(reqwest::redirect::Policy::none())
                .build()
            else {
                return;
            };
            let state = app.state::<AppState>();
            let a = if diagnostics { &state.diagnostics.queue } else { &state.analytics };
            a.wake.notify_one();
            loop {
                let _ = tokio::time::timeout(Duration::from_secs(300), a.wake.notified()).await;
                tokio::time::sleep(Duration::from_secs(2)).await;
                while a.flush(&client).await {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        });
    }
}

#[tauri::command]
pub fn analytics_consent(
    state: State<AppState>,
    enabled: Option<bool>,
    diagnostics: Option<bool>,
) -> CmdResult<[Option<bool>; 2]> {
    // A pending deletion on one channel must never prevent revoking the other.
    let usage = consent(&state.analytics, enabled);
    let reports = consent(&state.diagnostics.queue, diagnostics);
    if diagnostics.is_some() && reports.is_ok() {
        state.diagnostics.sync()?;
    }
    Ok([usage?, reports?])
}

fn consent(a: &Analytics, enabled: Option<bool>) -> CmdResult<Option<bool>> {
    let mut q = a.queue()?;
    if let Some(value) = enabled {
        let fresh = a.fresh.map(|fresh| fresh && q.consent.is_none());
        q.set(value, fresh)?;
        a.save(&q)?;
        a.wake.notify_one();
    }
    Ok(q.consent)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opt_in_reload_and_withdraw() {
        let mut q = Queue::default();
        q.push(Action::Launch).unwrap();
        assert!(q.key.is_none() && q.events.is_empty());
        q.set(true, Some(true)).unwrap();
        q.set(true, Some(true)).unwrap();
        let mut q: Queue = serde_json::from_slice(&serde_json::to_vec(&q).unwrap()).unwrap();
        assert!(matches!(q.events[0].action, Action::First));
        assert_eq!(q.events.len(), 1);
        q.set(false, Some(false)).unwrap();
        q.push(Action::Export).unwrap();
        assert!(q.events.is_empty() && q.key.is_some());
        assert!(q.set(true, Some(false)).is_err());
        q.key = None;
        q.set(true, Some(false)).unwrap();
        assert!(matches!(q.events[0].action, Action::Join));
    }

    #[test]
    fn offline_relaunch_and_revocation_from_another_window() {
        let path = std::env::temp_dir().join(format!("plyline-{}.json", token().unwrap()));
        let app = Analytics::load(path.clone(), true);
        app.record(Action::Failed);
        assert!(!path.exists());
        let mut q = Queue::default();
        q.set(true, Some(true)).unwrap();
        app.save(&q).unwrap();
        let second = Analytics::load(path.clone(), false);
        assert_eq!(second.queue().unwrap().events.len(), 2);
        q.set(false, Some(false)).unwrap();
        app.save(&q).unwrap();
        second.record(Action::Send);
        assert!(!second.enabled());
        assert!(second.queue().unwrap().events.is_empty());
        std::fs::remove_file(path.with_extension("guard")).unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn only_system_printer_models_are_reported() {
        let mut lib = PresetLibrary::new();
        let mut printer = config::PresetFile::new("office", PresetType::Printer, "private name");
        let mut model = config::PresetFile::new("custom-model", PresetType::PrinterModel, "private model");
        printer.printer_model = Some(model.id.clone());
        lib.upsert(printer, None);
        let cfg = ResolvedConfig { extruders: 1, entries: Default::default(), diagnostics: vec![] };
        for (origin, expected) in [(Origin::User, "custom"), (Origin::System, "custom-model")] {
            model.origin = origin;
            lib.upsert(model.clone(), None);
            let e = serde_json::to_value(Action::slice(&lib, "office", &cfg, false)).unwrap();
            assert_eq!(e["model"], expected);
            assert!(!e.to_string().contains("private"));
        }
    }
}
