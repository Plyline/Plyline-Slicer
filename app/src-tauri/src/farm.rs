// SPDX-License-Identifier: AGPL-3.0-or-later
//! Pulpit wielu drukarek: monitor w tle (status wszystkich drukarek co kilka sekund),
//! kolejka zadań, lokalna historia wydruków i powiadomienia systemowe.
//!
//! Bezpieczeństwo kolejki: zadanie trafia tylko na drukarkę bezczynną, z potwierdzoną
//! pustą płytą (po zakończeniu albo anulowaniu wydruku trzeba kliknąć „Płyta pusta”),
//! wskazaną w zadaniu albo – dla „dowolnej zgodnej” – z tym samym presetem drukarki,
//! którym pocięto G-code.

use printer_link::{Kind, State as PState, Status};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

use crate::{AppState, CmdResult};

const POLL: Duration = Duration::from_secs(3);
const HISTORY_MAX: usize = 1000;

/// Czas jak „1 h 05 min” / „12 min”.
fn format_duration(s: f64) -> String {
    let m = (s / 60.0).round() as u64;
    if m >= 60 { format!("{} h {:02} min", m / 60, m % 60) } else { format!("{m} min") }
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Waiting,
    Sending,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: u64,
    pub name: String,
    /// Plik G-code w katalogu kolejki.
    pub file: PathBuf,
    /// Preset drukarki użyty do cięcia.
    pub preset: Option<String>,
    /// Konkretna drukarka; brak = dowolna z tym samym presetem.
    pub target: Option<String>,
    pub status: JobStatus,
    pub printer: Option<String>,
    pub error: Option<String>,
    pub added: f64,
    pub estimated_s: Option<f64>,
    pub filament_mm: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HistoryEntry {
    pub printer: String,
    pub printer_name: String,
    pub file: String,
    pub started: f64,
    pub ended: Option<f64>,
    /// `printing`, `completed`, `cancelled`, `error`, `ended` (koniec bez znanego wyniku).
    pub result: String,
    pub message: Option<String>,
    pub estimated_s: Option<f64>,
    pub filament_mm: Option<f64>,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    queue: Vec<Job>,
    auto: bool,
    #[serde(default = "yes")]
    notify: bool,
    next_id: u64,
}

fn yes() -> bool {
    true
}

/// Dane wydruku wysłanego z programu – dołączane do wpisu historii przy starcie.
#[derive(Clone)]
pub struct Pending {
    pub name: String,
    pub estimated_s: Option<f64>,
    pub filament_mm: Option<f64>,
}

pub struct Farm {
    dir: PathBuf,
    saved: Saved,
    history: Vec<HistoryEntry>,
    statuses: HashMap<String, Result<Status, String>>,
    last: HashMap<String, PState>,
    needs_clear: HashSet<String>,
    pending: HashMap<String, Pending>,
}

#[derive(Serialize, Clone)]
pub struct FarmView {
    statuses: HashMap<String, Polled>,
    needs_clear: Vec<String>,
    queue: Vec<Job>,
    auto: bool,
    notify: bool,
}

#[derive(Serialize, Clone)]
#[serde(untagged)]
enum Polled {
    Ok { status: Box<Status> },
    Err { error: String },
}

/// Zdarzenie z porównania kolejnych stanów drukarki.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Started,
    Paused,
    Finished,
    Cancelled,
    Failed,
    /// Druk się skończył, ale drukarka nie podała wyniku (np. od razu „gotowa”).
    Ended,
}

/// Co się stało między dwoma odczytami stanu.
pub fn transition(prev: Option<PState>, new: PState) -> Option<Event> {
    use PState::*;
    let running = matches!(prev, Some(Printing | Paused));
    match new {
        Printing if !running => Some(Event::Started),
        Paused if prev == Some(Printing) => Some(Event::Paused),
        Finished if running => Some(Event::Finished),
        Cancelled if running || prev == Some(Busy) => Some(Event::Cancelled),
        Error if prev.is_some() && prev != Some(Error) => Some(Event::Failed),
        Idle if running => Some(Event::Ended),
        _ => None,
    }
}

/// Drukarka gotowa na zadanie z kolejki.
pub fn ready(state: PState, needs_clear: bool) -> bool {
    matches!(state, PState::Idle | PState::Finished | PState::Cancelled) && !needs_clear
}

/// Pierwsze zadanie z kolejki pasujące do którejś gotowej drukarki: (indeks, drukarka).
/// `printers`: (id, preset) gotowych drukarek.
pub fn pick(queue: &[Job], printers: &[(String, Option<String>)]) -> Option<(usize, String)> {
    for (i, job) in queue.iter().enumerate() {
        if job.status != JobStatus::Waiting {
            continue;
        }
        for (id, preset) in printers {
            let fits = match &job.target {
                Some(t) => t == id,
                None => job.preset.is_some() && job.preset == *preset,
            };
            if fits {
                return Some((i, id.clone()));
            }
        }
    }
    None
}

impl Farm {
    pub fn can_restart(&self, printers: &crate::printers::PrinterStore) -> bool {
        let streaming = printers.entries().iter().any(|entry| {
            if entry.kind != Kind::Marlin || !printers.has_link(&entry.id) {
                return false;
            }
            let status = self.statuses.get(&entry.id).and_then(|s| s.as_ref().ok());
            self.pending.contains_key(&entry.id)
                || !matches!(status.map(|s| s.state), Some(PState::Idle | PState::Finished | PState::Cancelled))
        });
        !streaming
            && !self
                .saved
                .queue
                .iter()
                .any(|j| j.status == JobStatus::Sending || (self.saved.auto && j.status == JobStatus::Waiting))
    }

    pub fn load(dir: PathBuf) -> Farm {
        let saved = std::fs::read_to_string(dir.join("farm.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Saved>(&t).ok())
            .map(|mut s| {
                // Przerwane wysyłanie wraca do kolejki.
                for j in &mut s.queue {
                    if j.status == JobStatus::Sending {
                        j.status = JobStatus::Waiting;
                    }
                }
                s
            })
            .unwrap_or(Saved { notify: true, ..Default::default() });
        let history = std::fs::read_to_string(dir.join("history.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Farm {
            dir,
            saved,
            history,
            statuses: HashMap::new(),
            last: HashMap::new(),
            needs_clear: HashSet::new(),
            pending: HashMap::new(),
        }
    }

    fn save(&self) {
        if let Ok(t) = serde_json::to_string_pretty(&self.saved) {
            let _ = std::fs::write(self.dir.join("farm.json"), t);
        }
    }

    fn save_history(&self) {
        if let Ok(t) = serde_json::to_string(&self.history) {
            let _ = std::fs::write(self.dir.join("history.json"), t);
        }
    }

    fn view(&self) -> FarmView {
        FarmView {
            statuses: self
                .statuses
                .iter()
                .map(|(k, v)| {
                    let p = match v {
                        Ok(s) => Polled::Ok { status: Box::new(s.clone()) },
                        Err(e) => Polled::Err { error: e.clone() },
                    };
                    (k.clone(), p)
                })
                .collect(),
            needs_clear: self.needs_clear.iter().cloned().collect(),
            queue: self.saved.queue.clone(),
            auto: self.saved.auto,
            notify: self.saved.notify,
        }
    }

    /// Nowy stan drukarki → wpisy historii i treść powiadomienia (tytuł, opis).
    pub fn observe(&mut self, id: &str, name: &str, st: &Status) -> Option<(String, String)> {
        let prev = self.last.insert(id.to_string(), st.state);
        if prev.is_none() && matches!(st.state, PState::Finished | PState::Cancelled) {
            // Przy pierwszym odczycie nie wiadomo, czy płytę opróżniono.
            self.needs_clear.insert(id.to_string());
        }
        let ev = transition(prev, st.state)?;
        let open = self.history.iter().rposition(|h| h.printer == id && h.ended.is_none());
        let file = st.file.clone().unwrap_or_else(|| i18n::tr!("print"));
        let mut note = None;
        match ev {
            Event::Started => {
                self.needs_clear.remove(id);
                if let Some(i) = open {
                    // Poprzedni wpis bez końca (np. program był zamknięty) – zamknij.
                    self.history[i].ended = Some(now());
                    self.history[i].result = "ended".into();
                }
                let pend = self.pending.remove(id);
                let file = st.file.clone().or_else(|| pend.as_ref().map(|p| p.name.clone())).unwrap_or(file);
                let started = now() - st.elapsed_s.unwrap_or(0.0);
                self.history.push(HistoryEntry {
                    printer: id.to_string(),
                    printer_name: name.to_string(),
                    file,
                    started,
                    ended: None,
                    result: "printing".into(),
                    message: None,
                    estimated_s: pend.as_ref().and_then(|p| p.estimated_s),
                    filament_mm: pend.as_ref().and_then(|p| p.filament_mm),
                });
                if self.history.len() > HISTORY_MAX {
                    self.history.drain(..self.history.len() - HISTORY_MAX);
                }
            }
            Event::Paused => {
                note = Some((
                    i18n::tr!("{name}: print paused", name = name),
                    i18n::tr!("{file} – may be waiting for a filament change.", file = file),
                ))
            }
            Event::Finished | Event::Cancelled | Event::Failed | Event::Ended => {
                self.needs_clear.insert(id.to_string());
                let result = match ev {
                    Event::Finished => "completed",
                    Event::Cancelled => "cancelled",
                    Event::Failed => "error",
                    _ => "ended",
                };
                let idx = open.unwrap_or_else(|| {
                    self.history.push(HistoryEntry {
                        printer: id.to_string(),
                        printer_name: name.to_string(),
                        file: file.clone(),
                        started: now() - st.elapsed_s.unwrap_or(0.0),
                        ended: None,
                        result: String::new(),
                        message: None,
                        estimated_s: None,
                        filament_mm: None,
                    });
                    self.history.len() - 1
                });
                let h = &mut self.history[idx];
                h.ended = Some(now());
                h.result = result.into();
                h.message = st.message.clone();
                let took = format_duration(h.ended.unwrap_or(h.started) - h.started);
                note = match ev {
                    Event::Finished => {
                        Some((i18n::tr!("{name}: print finished", name = name), format!("{} – {took}", h.file)))
                    }
                    Event::Failed => Some((
                        i18n::tr!("{name}: print failed", name = name),
                        st.message.clone().unwrap_or_else(|| h.file.clone()),
                    )),
                    _ => None,
                };
            }
        }
        self.save_history();
        note
    }
}

pub type Store = Mutex<Farm>;

fn notify(app: &AppHandle, title: &str, body: &str) {
    use tauri_plugin_notification::NotificationExt;
    let _ = app.notification().builder().title(title).body(body).show();
}

fn emit(app: &AppHandle) {
    let st = app.state::<AppState>();
    let view = st.farm.lock().map(|f| f.view());
    if let Ok(v) = view {
        let _ = app.emit("farm", v);
    }
}

/// Monitor w tle: odpytuje drukarki, prowadzi historię, wysyła powiadomienia i zadania.
pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            cycle(&app).await;
            tokio::time::sleep(POLL).await;
        }
    });
}

async fn cycle(app: &AppHandle) {
    let st = app.state::<AppState>();
    // Drukarki do odpytania; Marlin USB tylko z otwartym połączeniem (otwarcie portu
    // restartuje płytę drukarki).
    let targets = {
        let Ok(store) = st.printers.lock() else { return };
        store
            .entries()
            .iter()
            .filter(|e| e.kind != Kind::Marlin || store.has_link(&e.id))
            .map(|e| (e.id.clone(), e.name.clone(), e.preset.clone()))
            .collect::<Vec<_>>()
    };
    let mut set = tokio::task::JoinSet::new();
    for (id, name, preset) in targets.clone() {
        let Ok(p) = crate::printers::link(&st, &id) else { continue };
        set.spawn(async move {
            let r = tokio::time::timeout(Duration::from_secs(12), p.status()).await;
            let r = match r {
                Ok(Ok(s)) => Ok(s),
                Ok(Err(e)) => Err(e.to_string()),
                Err(_) => Err(i18n::tr!("timed out")),
            };
            (id, name, preset, r)
        });
    }
    let mut results = Vec::new();
    while let Some(Ok(r)) = set.join_next().await {
        results.push(r);
    }
    let mut notes = Vec::new();
    let dispatch = {
        let Ok(mut farm) = st.farm.lock() else { return };
        let ids: HashSet<&String> = targets.iter().map(|t| &t.0).collect();
        farm.statuses.retain(|k, _| ids.contains(k));
        let mut ready_printers = Vec::new();
        for (id, name, preset, r) in results {
            if let Ok(s) = &r {
                if let Some(n) = farm.observe(&id, &name, s) {
                    notes.push(n);
                }
                let busy =
                    farm.saved.queue.iter().any(|j| j.status == JobStatus::Sending && j.printer.as_ref() == Some(&id));
                if !busy && ready(s.state, farm.needs_clear.contains(&id)) {
                    ready_printers.push((id.clone(), preset.clone()));
                }
            }
            farm.statuses.insert(id, r);
        }
        let mut d = None;
        if farm.saved.auto
            && let Some((i, printer)) = pick(&farm.saved.queue, &ready_printers)
        {
            let job = &mut farm.saved.queue[i];
            job.status = JobStatus::Sending;
            job.printer = Some(printer.clone());
            job.error = None;
            d = Some((job.clone(), printer));
            farm.save();
        }
        if !farm.saved.notify {
            notes.clear();
        }
        d
    };
    for (t, b) in notes {
        notify(app, &t, &b);
    }
    if let Some((job, printer)) = dispatch {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { send_job(&app, job, printer).await });
    }
    emit(app);
}

async fn send_job(app: &AppHandle, job: Job, printer: String) {
    let st = app.state::<AppState>();
    let result = async {
        let data = std::fs::read(&job.file).map_err(|e| format!("{}: {e}", job.file.display()))?;
        let p = crate::printers::link(&st, &printer)?;
        if let Ok(mut f) = st.farm.lock() {
            f.pending.insert(
                printer.clone(),
                Pending { name: job.name.clone(), estimated_s: job.estimated_s, filament_mm: job.filament_mm },
            );
        }
        // Bambu Lab: paczka `.gcode.3mf` z metadanymi odczytanymi z G-code (filamenty do AMS).
        let (name, data) = crate::output::for_printer(p.kind(), &job.name, data, None)?;
        p.upload(&name, data, true).await.map_err(|e| e.to_string())
    }
    .await;
    if result.is_ok() {
        st.analytics.record(crate::analytics::Action::Send);
    }
    let printer_name = st
        .printers
        .lock()
        .ok()
        .and_then(|s| s.entries().iter().find(|e| e.id == printer).map(|e| e.name.clone()))
        .unwrap_or_else(|| printer.clone());
    let notify_on = {
        let Ok(mut f) = st.farm.lock() else { return };
        match &result {
            Ok(()) => {
                f.saved.queue.retain(|j| j.id != job.id);
                let _ = std::fs::remove_file(&job.file);
            }
            Err(e) => {
                if let Some(j) = f.saved.queue.iter_mut().find(|j| j.id == job.id) {
                    j.status = JobStatus::Failed;
                    j.error = Some(e.clone());
                }
                f.pending.remove(&printer);
            }
        }
        f.save();
        f.saved.notify
    };
    if notify_on {
        match &result {
            Ok(()) => notify(app, &i18n::tr!("{printer}: started from queue", printer = printer_name), &job.name),
            Err(e) => notify(
                app,
                &i18n::tr!("{printer}: job not sent", printer = printer_name),
                &format!("{} – {e}", job.name),
            ),
        }
    }
    emit(app);
}

// ---------- komendy ----------

#[tauri::command]
pub fn farm_state(state: tauri::State<AppState>) -> CmdResult<FarmView> {
    Ok(state.farm.lock().map_err(|e| e.to_string())?.view())
}

/// Dodaje G-code płyty `plate` (stan `key`) do kolejki (`copies` razy).
#[tauri::command]
#[allow(clippy::too_many_arguments)] // argumenty komendy Tauri
pub async fn farm_enqueue(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    plate: u32,
    key: String,
    name: String,
    preset: Option<String>,
    target: Option<String>,
    copies: u32,
    estimated_s: Option<f64>,
    filament_mm: Option<f64>,
) -> CmdResult<()> {
    let r = crate::plates::result(&state, plate, &key)?;
    let text = r.gcode;
    let name = crate::printers::gcode_name(&name);
    if target.is_none() && preset.is_none() {
        return Err(i18n::tr!("a job without a chosen printer needs a printer preset"));
    }
    // Do kolejki trafia G-code po skryptach przetwarzania końcowego.
    let pp = crate::post_process::approved(&state, r.post)?;
    let data = if pp.is_empty() {
        text.into_bytes()
    } else {
        let out_name = name.clone();
        tauri::async_runtime::spawn_blocking(move || {
            pp.process_bytes(text.as_bytes(), &out_name, gcode::post_process::HOST_FILE)
        })
        .await
        .map_err(|e| e.to_string())??
    };
    let mut farm = state.farm.lock().map_err(|e| e.to_string())?;
    let dir = farm.dir.join("queue");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let id0 = farm.saved.next_id.max(1);
    let file = dir.join(format!("{id0}.gcode"));
    std::fs::write(&file, data).map_err(|e| format!("{}: {e}", file.display()))?;
    for k in 0..copies.clamp(1, 50) as u64 {
        // Kopie współdzielą plik do wysłania – każda dostaje własną kopię na dysku,
        // bo plik jest usuwany po wysłaniu.
        let path = if k == 0 {
            file.clone()
        } else {
            let p = dir.join(format!("{}.gcode", id0 + k));
            std::fs::copy(&file, &p).map_err(|e| e.to_string())?;
            p
        };
        farm.saved.queue.push(Job {
            id: id0 + k,
            name: name.clone(),
            file: path,
            preset: preset.clone(),
            target: target.clone(),
            status: JobStatus::Waiting,
            printer: None,
            error: None,
            added: now(),
            estimated_s,
            filament_mm,
        });
    }
    farm.saved.next_id = id0 + copies.clamp(1, 50) as u64;
    farm.save();
    drop(farm);
    emit(&app);
    Ok(())
}

#[tauri::command]
pub fn farm_job(app: AppHandle, state: tauri::State<AppState>, id: u64, action: String) -> CmdResult<()> {
    let mut farm = state.farm.lock().map_err(|e| e.to_string())?;
    let i = farm.saved.queue.iter().position(|j| j.id == id).ok_or_else(|| i18n::tr!("no such job"))?;
    match action.as_str() {
        "remove" => {
            if farm.saved.queue[i].status == JobStatus::Sending {
                return Err(i18n::tr!("the job is being sent right now"));
            }
            let j = farm.saved.queue.remove(i);
            let _ = std::fs::remove_file(j.file);
        }
        "up" if i > 0 => farm.saved.queue.swap(i, i - 1),
        "down" if i + 1 < farm.saved.queue.len() => farm.saved.queue.swap(i, i + 1),
        "retry" => {
            let j = &mut farm.saved.queue[i];
            j.status = JobStatus::Waiting;
            j.error = None;
            j.printer = None;
        }
        _ => {}
    }
    farm.save();
    drop(farm);
    emit(&app);
    Ok(())
}

#[tauri::command]
pub fn farm_settings(
    app: AppHandle,
    state: tauri::State<AppState>,
    auto: Option<bool>,
    notify: Option<bool>,
) -> CmdResult<()> {
    let mut farm = state.farm.lock().map_err(|e| e.to_string())?;
    if let Some(a) = auto {
        farm.saved.auto = a;
    }
    if let Some(n) = notify {
        farm.saved.notify = n;
    }
    farm.save();
    drop(farm);
    emit(&app);
    Ok(())
}

/// Użytkownik potwierdza, że płyta drukarki jest pusta (kolejka może na nią wysyłać).
#[tauri::command]
pub fn farm_bed_cleared(app: AppHandle, state: tauri::State<AppState>, printer: String) -> CmdResult<()> {
    state.farm.lock().map_err(|e| e.to_string())?.needs_clear.remove(&printer);
    emit(&app);
    Ok(())
}

#[tauri::command]
pub fn farm_history(state: tauri::State<AppState>) -> CmdResult<Vec<HistoryEntry>> {
    let farm = state.farm.lock().map_err(|e| e.to_string())?;
    Ok(farm.history.iter().rev().cloned().collect())
}

#[tauri::command]
pub fn farm_clear_history(state: tauri::State<AppState>) -> CmdResult<()> {
    let mut farm = state.farm.lock().map_err(|e| e.to_string())?;
    farm.history.retain(|h| h.ended.is_none());
    farm.save_history();
    Ok(())
}

/// Wydruk wysłany ręcznie – dane do historii i zdjęcie blokady „płyta pełna” (użytkownik
/// sam zdecydował o starcie).
pub fn sent_manually(state: &AppState, printer: &str, p: Pending, started: bool) {
    if let Ok(mut f) = state.farm.lock() {
        f.pending.insert(printer.to_string(), p);
        if started {
            f.needs_clear.remove(printer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(state: PState) -> Status {
        Status {
            state,
            message: None,
            file: Some("kostka.gcode".into()),
            progress: None,
            elapsed_s: None,
            remaining_s: None,
            nozzle: None,
            bed: None,
            layer: None,
            total_layers: None,
            fan: None,
            speed_factor: None,
            flow_factor: None,
            position: None,
            homed: None,
            sensors: Vec::new(),
        }
    }

    fn job(id: u64, preset: Option<&str>, target: Option<&str>) -> Job {
        Job {
            id,
            name: format!("z{id}.gcode"),
            file: PathBuf::new(),
            preset: preset.map(str::to_string),
            target: target.map(str::to_string),
            status: JobStatus::Waiting,
            printer: None,
            error: None,
            added: 0.0,
            estimated_s: None,
            filament_mm: None,
        }
    }

    #[test]
    fn transitions() {
        use PState::*;
        assert_eq!(transition(None, Printing), Some(Event::Started));
        assert_eq!(transition(Some(Printing), Printing), None);
        assert_eq!(transition(Some(Printing), Paused), Some(Event::Paused));
        assert_eq!(transition(Some(Paused), Printing), None);
        assert_eq!(transition(Some(Paused), Finished), Some(Event::Finished));
        assert_eq!(transition(Some(Printing), Cancelled), Some(Event::Cancelled));
        assert_eq!(transition(Some(Printing), Error), Some(Event::Failed));
        assert_eq!(transition(Some(Error), Error), None);
        assert_eq!(transition(None, Error), None);
        assert_eq!(transition(None, Finished), None);
        assert_eq!(transition(Some(Printing), Idle), Some(Event::Ended));
    }

    #[test]
    fn restart_requires_a_paused_queue_and_no_uploads() {
        let dir = std::env::temp_dir().join(format!("farm-restart-{}", std::process::id()));
        let printers = crate::printers::PrinterStore::load(dir.join("printers.json"));
        let mut farm = Farm::load(dir);
        farm.saved.queue.push(job(1, None, None));
        farm.saved.auto = true;
        assert!(!farm.can_restart(&printers));
        farm.saved.auto = false;
        assert!(farm.can_restart(&printers));
        farm.saved.queue[0].status = JobStatus::Sending;
        assert!(!farm.can_restart(&printers));
    }

    #[test]
    fn queue_picks_matching_ready_printer() {
        let q = vec![job(1, Some("k1"), Some("p2")), job(2, Some("mk4"), None), job(3, Some("k1"), None)];
        let ready = vec![("p1".to_string(), Some("k1".to_string()))];
        // Zadanie 1 czeka na p2, zadanie 2 na drukarkę z presetem mk4 → zadanie 3 na p1.
        assert_eq!(pick(&q, &ready), Some((2, "p1".into())));
        assert_eq!(pick(&q, &[("p3".into(), None)]), None);
        assert_eq!(pick(&q, &[("p2".into(), None)]), Some((0, "p2".into())));
        let mut failed = q.clone();
        failed[2].status = JobStatus::Failed;
        assert_eq!(pick(&failed, &ready), None);
        assert!(ready_state());
    }

    fn ready_state() -> bool {
        ready(PState::Idle, false) && !ready(PState::Finished, true) && !ready(PState::Printing, false)
    }

    #[test]
    fn history_and_bed_lock() {
        let dir = std::env::temp_dir().join(format!("farm-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut f = Farm::load(dir.clone());
        f.pending.insert(
            "p1".into(),
            Pending { name: "kostka.gcode".into(), estimated_s: Some(600.0), filament_mm: Some(1234.0) },
        );
        assert!(f.observe("p1", "K1", &status(PState::Idle)).is_none());
        assert!(f.observe("p1", "K1", &status(PState::Printing)).is_none());
        assert_eq!(f.history.len(), 1);
        assert_eq!(f.history[0].filament_mm, Some(1234.0));
        let (title, _) = f.observe("p1", "K1", &status(PState::Paused)).unwrap();
        assert!(title.contains("paused"));
        let (title, body) = f.observe("p1", "K1", &status(PState::Finished)).unwrap();
        assert!(title.contains("finished") && body.contains("kostka"));
        assert_eq!(f.history[0].result, "completed");
        assert!(f.needs_clear.contains("p1"));
        // Po zapisie historia wczytuje się ponownie.
        // (czas przez JSON może stracić ostatnią cyfrę – porównanie z tolerancją).
        let g = Farm::load(dir.clone());
        assert_eq!(g.history.len(), f.history.len());
        assert_eq!((g.history[0].file.as_str(), g.history[0].result.as_str()), ("kostka.gcode", "completed"));
        assert!((g.history[0].started - f.history[0].started).abs() < 1e-3);
        // Druk znaleziony w trakcie i anulowany → wpis bez startu z programu.
        assert!(f.observe("p2", "MK4", &status(PState::Printing)).is_none());
        assert!(f.observe("p2", "MK4", &status(PState::Cancelled)).is_none());
        assert_eq!(f.history[1].result, "cancelled");
        let _ = std::fs::remove_dir_all(dir);
    }
}
