// SPDX-License-Identifier: AGPL-3.0-or-later
use super::*;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Issue {
    session: String,
    code: String,
    site: String,
    line: u32,
    trail: Vec<String>,
    uptime: u32,
    model: String,
    nozzle: u16,
    layer: u16,
    // Coarse mesh size, in thousands of triangles.
    triangles: u32,
}

struct Running {
    _lock: File,
    key: String,
    start: Instant,
    sent: u8,
}

pub(crate) struct Diagnostics {
    pub queue: Analytics,
    running: Mutex<Option<Running>>,
}

impl Diagnostics {
    fn new(path: PathBuf) -> Self {
        Self { queue: Analytics { path, fresh: None, wake: Notify::new() }, running: Mutex::default() }
    }

    pub fn start(path: PathBuf) -> Arc<Self> {
        let d = Arc::new(Self::new(path));
        let _ = d.sync();
        let previous = std::panic::take_hook();
        let weak = Arc::downgrade(&d);
        std::panic::set_hook(Box::new(move |info| {
            if let Some(app) = weak.upgrade() {
                let (site, line) = info.location().map_or(("other", 0), |l| (source(l.file()), l.line()));
                app.report("panic", site, line);
            }
            previous(info);
        }));
        d
    }

    pub fn sync(&self) -> CmdResult<()> {
        let mut running = self.running.lock().map_err(|e| e.to_string())?;
        let mut q = self.queue.queue()?;
        if q.consent != Some(true) {
            *running = None;
            return Ok(());
        }
        let Some(key) = q.key.clone() else { return Ok(()) };
        if running.as_ref().is_some_and(|s| s.key == key) {
            return Ok(());
        }
        // One monitored process per installation. A second window must not claim a crash.
        *running = None;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.queue.path.with_extension("lock"))
            .map_err(|e| e.to_string())?;
        if lock.try_lock().is_err() {
            return Ok(());
        }
        let now = day();
        if let Some(event) = q.pending.take()
            && event.day <= now
            && now - event.day < 30
            && q.events.len() < MAX_QUEUE
        {
            q.events.push(event);
        }
        let id = token()?;
        let event = Event {
            id: id.clone(),
            day: now,
            version: env!("CARGO_PKG_VERSION").into(),
            os: std::env::consts::OS.into(),
            action: Action::Session,
        };
        if q.events.len() < MAX_QUEUE {
            q.events.push(event.clone())
        }
        q.pending = Some(Event {
            id: token()?,
            action: Action::Issue(Issue {
                session: id,
                code: "unclean".into(),
                site: "other".into(),
                line: 0,
                trail: vec!["start".into()],
                uptime: 0,
                model: "custom".into(),
                nozzle: 0,
                layer: 0,
                triangles: 0,
            }),
            ..event
        });
        self.queue.save(&q)?;
        *running = Some(Running { _lock: lock, key, start: Instant::now(), sent: 0 });
        self.queue.wake.notify_one();
        Ok(())
    }

    pub fn finish(&self) {
        let Ok(mut running) = self.running.lock() else { return };
        if let Some(session) = running.take()
            && let Ok(mut q) = self.queue.queue()
            && q.key.as_ref() == Some(&session.key)
        {
            q.pending = None;
            let _ = self.queue.save(&q);
        }
    }

    pub fn stage(&self, name: &'static str) {
        self.update(name, None, 0);
    }

    pub fn update(&self, name: &'static str, slice: Option<&Action>, count: usize) {
        let Ok(running) = self.running.lock() else { return };
        let Some(s) = running.as_ref() else { return };
        let Ok(mut q) = self.queue.queue() else { return };
        if q.key.as_ref() != Some(&s.key) {
            return;
        }
        let Some(Event { action: Action::Issue(i), .. }) = &mut q.pending else { return };
        if i.trail.last().is_some_and(|v| v == name) && slice.is_none() {
            return;
        }
        if i.trail.len() >= 30 {
            i.trail.remove(0);
        }
        i.trail.push(name.into());
        i.uptime = s.start.elapsed().as_secs() as u32;
        if let Some(Action::Slice { model, nozzle, layer, .. }) = slice {
            i.model = model.clone();
            i.nozzle = *nozzle;
            i.layer = *layer;
            i.triangles = (count / 1000) as u32;
        } else if matches!(name, "import" | "prepare") {
            i.model = "custom".into();
            i.nozzle = 0;
            i.layer = 0;
            i.triangles = 0;
        }
        let _ = self.queue.save(&q);
    }

    pub fn error(&self, code: &'static str) {
        self.report(code, "other", 0);
    }

    // Also called from the panic hook. Never wait for a held mutex or read a panic payload.
    fn report(&self, code: &'static str, site: &'static str, line: u32) {
        let Ok(mut running) = self.running.try_lock() else { return };
        let Some(s) = running.as_mut() else { return };
        let Ok(mut q) = self.queue.read(code == "panic") else { return };
        if (s.sent >= 30 && code != "panic") || s.sent >= 35 || q.key.as_ref() != Some(&s.key) {
            return;
        }
        let Some(Event { action: Action::Issue(mut i), .. }) = q.pending.clone() else { return };
        i.code = code.into();
        i.site = site.into();
        i.line = line;
        i.uptime = s.start.elapsed().as_secs() as u32;
        if q.push(Action::Issue(i)).is_ok() && self.queue.save(&q).is_ok() {
            s.sent += 1;
            self.queue.wake.notify_one();
        }
    }
}

fn source(path: &str) -> &'static str {
    const SITES: &[&str] = &[
        "slicer/src/lib.rs",
        "slicer/src/walls.rs",
        "slicer/src/infill.rs",
        "slicer/src/support.rs",
        "slicer/src/arachne.rs",
        "slicer/src/brick.rs",
        "gcode/src/lib.rs",
        "gcode/src/writer.rs",
        "mesh/src/lib.rs",
        "mesh/src/stl.rs",
        "mesh/src/step.rs",
        "mesh/src/threemf.rs",
        "config/src/lib.rs",
        "core-geom/src/lib.rs",
        "src-tauri/src/lib.rs",
        "src-tauri/src/printers.rs",
        "src-tauri/src/updater.rs",
    ];
    let path = path.replace('\\', "/");
    SITES.iter().copied().find(|s| path.ends_with(s)).unwrap_or("other")
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiError {
    Script,
    Rejection,
    Webgl,
    Stall,
}

#[tauri::command]
pub fn ui_diagnostic(state: State<AppState>, kind: UiError) {
    state.diagnostics.error(match kind {
        UiError::Script => "script",
        UiError::Rejection => "rejection",
        UiError::Webgl => "webgl",
        UiError::Stall => "stall",
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_consent_interruption_recovery_and_exit() {
        let path = std::env::temp_dir().join(format!("diag-{}.json", token().unwrap()));
        let app = Diagnostics::new(path.clone());
        app.sync().unwrap();
        app.error("script");
        assert!(!path.exists());
        consent(&app.queue, Some(true)).unwrap();
        app.sync().unwrap();
        let second = Diagnostics::new(path.clone());
        second.sync().unwrap();
        assert_eq!(second.queue.queue().unwrap().events.len(), 1);
        for _ in 0..18 {
            app.stage("slice");
            app.stage("walls");
        }
        app.report("panic", source(r"C:\Users\private\crates\slicer\src\lib.rs"), 42);
        drop(app);
        second.sync().unwrap();
        {
            let q = second.queue.queue().unwrap();
            assert!(second.queue.read(true).is_err());
            assert_eq!(q.events.len(), 4);
            let e = serde_json::to_value(&q.events).unwrap();
            assert_eq!(e[1]["site"], "slicer/src/lib.rs");
            assert_eq!(e[1]["session"], e[0]["id"]);
            assert!(!e.to_string().contains("private"));
            assert_eq!(e[2]["code"], "unclean");
            assert_eq!(e[2]["trail"].as_array().unwrap().len(), 30);
        }
        second.finish();
        assert!(second.queue.queue().unwrap().pending.is_none());
        second.sync().unwrap();
        consent(&second.queue, Some(false)).unwrap();
        second.error("script");
        second.sync().unwrap();
        let q = second.queue.queue().unwrap();
        assert!(q.pending.is_none() && q.events.is_empty());
        drop(q);
        std::fs::remove_file(path.with_extension("guard")).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(path.with_extension("lock")).unwrap();
    }
}
