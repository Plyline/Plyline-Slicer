// SPDX-License-Identifier: AGPL-3.0-or-later
//! Marlin (i zgodne: Prusa MK3, Ender, Anycubic…) przez USB – port szeregowy.
//!
//! Druk to strumieniowanie G-code z komputera, linia po linii: każda linia ma numer
//! i sumę kontrolną (`N12 G1 X5*93`), następna idzie po `ok`; `Resend: N` powtarza
//! linie od N. Temperatury z automatycznych raportów (`M155 S2`) albo `M105`.
//! Pauza wstrzymuje wysyłanie (bez parkowania), anulowanie wyłącza grzanie.
//! Program musi być otwarty przez cały wydruk.
//!
//! Adres: nazwa portu z opcjonalną prędkością, np. `COM3`, `COM3:250000`,
//! `/dev/ttyUSB0:115200` (domyślnie 115200).

use crate::{Command, ConsoleLine, Error, Info, Result, State, Status, Temp};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const DEFAULT_BAUD: u32 = 115_200;
const HISTORY: usize = 200;
const LOG: usize = 500;
/// Cisza dłuższa niż to przy oczekiwaniu na `ok` = zgubione `ok` (Marlin co 2 s wysyła `busy`).
const OK_TIMEOUT: Duration = Duration::from_secs(20);

/// Port i prędkość z adresu.
pub fn split_port(host: &str) -> (String, u32) {
    let h = host.trim();
    match h.rsplit_once(':') {
        Some((p, b)) if !p.is_empty() && b.chars().all(|c| c.is_ascii_digit()) && !b.is_empty() => {
            (p.to_string(), b.parse().unwrap_or(DEFAULT_BAUD))
        }
        _ => (h.to_string(), DEFAULT_BAUD),
    }
}

/// Linia z numerem i sumą kontrolną.
pub fn numbered(n: u64, cmd: &str) -> String {
    let body = format!("N{n} {cmd}");
    let cs = body.bytes().fold(0u8, |a, b| a ^ b);
    format!("{body}*{cs}")
}

/// G-code bez komentarzy i pustych linii.
pub fn clean(line: &str) -> Option<&str> {
    let l = line.split(';').next().unwrap_or("").trim();
    (!l.is_empty()).then_some(l)
}

/// Temperatury z odpowiedzi `T:210.1 /210.0 B:60.0 /60.0 @:0 B@:0`.
fn parse_temps(line: &str) -> (Option<Temp>, Option<Temp>) {
    let mut nozzle = None;
    let mut bed = None;
    let mut it = line.split_whitespace().peekable();
    while let Some(tok) = it.next() {
        let (key, val) = match tok.split_once(':') {
            Some(kv) => kv,
            None => continue,
        };
        let Ok(actual) = val.parse::<f64>() else { continue };
        let target = it.peek().and_then(|t| t.strip_prefix('/')).and_then(|t| t.parse::<f64>().ok());
        if target.is_some() {
            it.next();
        }
        let t = Temp { actual, target: target.unwrap_or(0.0) };
        match key {
            "T" | "T0" if nozzle.is_none() => nozzle = Some(t),
            "B" => bed = Some(t),
            _ => {}
        }
    }
    (nozzle, bed)
}

enum Msg {
    Job(String, Vec<String>, u32),
    Pause,
    Resume,
    Cancel,
    Gcode(Vec<String>),
    EmergencyStop,
}

#[derive(Default)]
struct Shared {
    connected: bool,
    error: Option<String>,
    firmware: Option<String>,
    nozzle: Option<Temp>,
    bed: Option<Temp>,
    job: Option<JobState>,
    log: VecDeque<ConsoleLine>,
    clock: f64,
}

#[derive(Clone)]
struct JobState {
    file: String,
    total: usize,
    sent: usize,
    layer: u32,
    total_layers: u32,
    started: Instant,
    finished: Option<Instant>,
    paused: bool,
    cancelled: bool,
}

impl Shared {
    fn log(&mut self, command: bool, text: &str) {
        self.clock += 1.0;
        self.log.push_back(ConsoleLine { time: self.clock, command, text: text.to_string() });
        while self.log.len() > LOG {
            self.log.pop_front();
        }
    }
}

/// Port szeregowy albo atrapa w testach.
pub trait Port: Read + Write + Send {}
impl<T: Read + Write + Send> Port for T {}

pub(crate) struct Session {
    shared: Arc<Mutex<Shared>>,
    tx: mpsc::Sender<Msg>,
    port: String,
    baud: u32,
}

impl Session {
    /// Otwiera port w osobnym wątku.
    fn open(port: &str, baud: u32) -> Session {
        let name = port.to_string();
        Session::spawn(port, baud, move || {
            serialport::new(&name, baud)
                .timeout(Duration::from_millis(50))
                .open()
                .map(|p| Box::new(p) as Box<dyn Port>)
                .map_err(|e| e.to_string())
        })
    }

    /// Sesja na dowolnym porcie (testy: symulator Marlina).
    pub(crate) fn spawn(
        port: &str,
        baud: u32,
        open: impl FnOnce() -> std::result::Result<Box<dyn Port>, String> + Send + 'static,
    ) -> Session {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (tx, rx) = mpsc::channel();
        let sh = shared.clone();
        std::thread::spawn(move || match open() {
            Ok(p) => {
                let r = Engine::new(p, sh.clone(), rx).run();
                let mut s = sh.lock().unwrap();
                s.connected = false;
                if let Err(e) = r {
                    s.error = Some(e);
                }
            }
            Err(e) => sh.lock().unwrap().error = Some(e),
        });
        Session { shared, tx, port: port.to_string(), baud }
    }

    fn send(&self, m: Msg) -> Result<()> {
        self.tx.send(m).map_err(|_| Error::Protocol(i18n::tr!("USB connection closed")))
    }

    /// Czeka, aż drukarka się zgłosi (po otwarciu portu płyta zwykle się restartuje).
    async fn ready(&self, wait: Duration) -> Result<()> {
        let deadline = Instant::now() + wait;
        loop {
            {
                let s = self.shared.lock().unwrap();
                if s.connected {
                    return Ok(());
                }
                if let Some(e) = &s.error {
                    return Err(Error::Connect(
                        i18n::tr!("{port} ({baud} baud)", port = self.port, baud = self.baud),
                        e.clone(),
                    ));
                }
            }
            if Instant::now() > deadline {
                return Err(Error::Connect(
                    self.port.clone(),
                    i18n::tr!("the printer is not responding – check the port speed"),
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

struct Engine {
    port: Box<dyn Port>,
    shared: Arc<Mutex<Shared>>,
    rx: mpsc::Receiver<Msg>,
    buf: Vec<u8>,
    next: u64,
    history: VecDeque<(u64, String)>,
    resend: VecDeque<String>,
    manual: VecDeque<String>,
    job: VecDeque<String>,
    awaiting: bool,
    last_rx: Instant,
    last_temp: Instant,
    autoreport: bool,
}

impl Engine {
    fn new(port: Box<dyn Port>, shared: Arc<Mutex<Shared>>, rx: mpsc::Receiver<Msg>) -> Engine {
        Engine {
            port,
            shared,
            rx,
            buf: Vec::new(),
            next: 0,
            history: VecDeque::new(),
            resend: VecDeque::new(),
            manual: VecDeque::new(),
            job: VecDeque::new(),
            awaiting: false,
            last_rx: Instant::now(),
            last_temp: Instant::now(),
            autoreport: false,
        }
    }

    fn write_raw(&mut self, line: &str) -> std::result::Result<(), String> {
        self.port.write_all(format!("{line}\n").as_bytes()).map_err(|e| e.to_string())?;
        self.port.flush().map_err(|e| e.to_string())
    }

    fn send_numbered(&mut self, cmd: &str) -> std::result::Result<(), String> {
        let n = self.next;
        self.next += 1;
        let line = numbered(n, cmd);
        self.history.push_back((n, line.clone()));
        while self.history.len() > HISTORY {
            self.history.pop_front();
        }
        self.write_raw(&line)?;
        self.awaiting = true;
        Ok(())
    }

    /// Linie odebrane z portu (bez blokowania dłużej niż timeout portu).
    fn read_lines(&mut self) -> std::result::Result<Vec<String>, String> {
        let mut chunk = [0u8; 512];
        match self.port.read(&mut chunk) {
            Ok(0) => {}
            Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => {}
            Err(e) => return Err(format!("port: {e}")),
        }
        let mut out = Vec::new();
        while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
            let l = String::from_utf8_lossy(&self.buf[..i]).trim().to_string();
            self.buf.drain(..=i);
            if !l.is_empty() {
                out.push(l);
            }
        }
        Ok(out)
    }

    fn run(mut self) -> std::result::Result<(), String> {
        // Płyta restartuje się po otwarciu portu: czekamy na „start” albo 2 s ciszy.
        let t0 = Instant::now();
        let mut quiet = Instant::now();
        while t0.elapsed() < Duration::from_secs(6) && quiet.elapsed() < Duration::from_secs(2) {
            let lines = self.read_lines()?;
            if !lines.is_empty() {
                quiet = Instant::now();
            }
            if lines.iter().any(|l| l == "start") {
                break;
            }
        }
        self.write_raw(&numbered(0, "M110 N0"))?;
        self.next = 1;
        self.awaiting = true;
        self.manual.extend(["M115".to_string(), "M155 S2".to_string()]);
        self.last_rx = Instant::now();
        loop {
            // Polecenia z aplikacji.
            loop {
                match self.rx.try_recv() {
                    Ok(m) => self.handle_msg(m)?,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                }
            }
            if !self.awaiting {
                self.send_next()?;
            }
            for line in self.read_lines()? {
                self.last_rx = Instant::now();
                self.handle_line(&line)?;
            }
            if self.awaiting && self.last_rx.elapsed() > OK_TIMEOUT {
                self.shared.lock().unwrap().log(false, &i18n::tr!("(no “ok” – continuing)"));
                self.awaiting = false;
                self.last_rx = Instant::now();
            }
            if !self.autoreport && self.last_temp.elapsed() > Duration::from_secs(3) && self.manual.is_empty() {
                self.manual.push_back("M105".into());
                self.last_temp = Instant::now();
            }
        }
    }

    fn handle_msg(&mut self, m: Msg) -> std::result::Result<(), String> {
        let mut s = self.shared.lock().unwrap();
        match m {
            Msg::Job(file, lines, layers) => {
                self.job = lines.into();
                s.job = Some(JobState {
                    file,
                    total: self.job.len(),
                    sent: 0,
                    layer: 0,
                    total_layers: layers,
                    started: Instant::now(),
                    finished: None,
                    paused: false,
                    cancelled: false,
                });
            }
            Msg::Pause => {
                if let Some(j) = s.job.as_mut() {
                    j.paused = true;
                }
            }
            Msg::Resume => {
                if let Some(j) = s.job.as_mut() {
                    j.paused = false;
                }
            }
            Msg::Cancel => {
                self.job.clear();
                if let Some(j) = s.job.as_mut().filter(|j| j.finished.is_none()) {
                    j.cancelled = true;
                    j.finished = Some(Instant::now());
                }
                self.manual.extend(["M104 S0", "M140 S0", "M107"].map(String::from));
            }
            Msg::Gcode(lines) => {
                for l in &lines {
                    s.log(true, l);
                }
                self.manual.extend(lines);
            }
            Msg::EmergencyStop => {
                drop(s);
                // Bez numeru i bez czekania na kolejkę.
                self.write_raw("M112")?;
                self.job.clear();
                let mut s = self.shared.lock().unwrap();
                s.log(true, "M112");
                if let Some(j) = s.job.as_mut().filter(|j| j.finished.is_none()) {
                    j.cancelled = true;
                    j.finished = Some(Instant::now());
                }
            }
        }
        Ok(())
    }

    fn send_next(&mut self) -> std::result::Result<(), String> {
        if let Some(l) = self.resend.pop_front() {
            self.write_raw(&l)?;
            self.awaiting = true;
            return Ok(());
        }
        if let Some(cmd) = self.manual.pop_front() {
            return self.send_numbered(&cmd);
        }
        let paused = self.shared.lock().unwrap().job.as_ref().is_none_or(|j| j.paused || j.finished.is_some());
        if paused {
            return Ok(());
        }
        // Komentarze warstw liczą postęp, nie są wysyłane.
        while let Some(raw) = self.job.pop_front() {
            let mut s = self.shared.lock().unwrap();
            let j = s.job.as_mut().expect("zadanie");
            j.sent += 1;
            let t = raw.trim_start();
            if t.starts_with(";LAYER_CHANGE") || t.starts_with(";LAYER:") {
                j.layer += 1;
            }
            if let Some(cmd) = clean(&raw) {
                let cmd = cmd.to_string();
                drop(s);
                return self.send_numbered(&cmd);
            }
        }
        let mut s = self.shared.lock().unwrap();
        if let Some(j) = s.job.as_mut().filter(|j| j.finished.is_none()) {
            j.finished = Some(Instant::now());
        }
        Ok(())
    }

    fn handle_line(&mut self, line: &str) -> std::result::Result<(), String> {
        let mut s = self.shared.lock().unwrap();
        let lower = line.to_ascii_lowercase();
        if line.contains("T:") || line.contains("B:") {
            let (n, b) = parse_temps(line);
            if n.is_some() || b.is_some() {
                s.nozzle = n.or(s.nozzle);
                s.bed = b.or(s.bed);
                if !lower.starts_with("ok") {
                    self.autoreport = true;
                }
                self.last_temp = Instant::now();
            }
        }
        let is_temp_report = (line.starts_with("T:") || line.starts_with(" T:")) && !lower.starts_with("ok");
        if !is_temp_report && !lower.starts_with("echo:busy") && line != "ok" {
            s.log(false, line);
        }
        if let Some(i) = line.find("FIRMWARE_NAME:") {
            let rest = &line[i + 14..];
            let name = rest.split(" SOURCE_CODE_URL").next().unwrap_or(rest);
            let name = name.split(" PROTOCOL_VERSION").next().unwrap_or(name).trim();
            s.firmware = Some(name.to_string());
        }
        if lower.starts_with("ok") {
            self.awaiting = false;
            if !s.connected {
                s.connected = true;
                s.error = None;
            }
        } else if let Some(n) =
            lower.strip_prefix("resend:").or(lower.strip_prefix("rs ")).or(lower.strip_prefix("rs:"))
        {
            if let Ok(n) = n.trim().trim_start_matches('n').parse::<u64>() {
                self.resend = self.history.iter().filter(|(k, _)| *k >= n).map(|(_, l)| l.clone()).collect();
            }
        } else if lower.starts_with("error:") {
            let halted = lower.contains("halted") || lower.contains("kill") || lower.contains("stopped");
            if halted {
                s.error = Some(line.to_string());
                self.job.clear();
                if let Some(j) = s.job.as_mut().filter(|j| j.finished.is_none()) {
                    j.cancelled = true;
                    j.finished = Some(Instant::now());
                }
            }
        } else if line == "start" && s.connected {
            // Restart płyty w trakcie – numeracja od nowa, druk przerwany.
            s.error = Some(i18n::tr!("the printer restarted"));
            self.job.clear();
            if let Some(j) = s.job.as_mut().filter(|j| j.finished.is_none()) {
                j.cancelled = true;
                j.finished = Some(Instant::now());
            }
            drop(s);
            self.history.clear();
            self.resend.clear();
            self.write_raw(&numbered(0, "M110 N0"))?;
            self.next = 1;
            self.awaiting = true;
        }
        Ok(())
    }
}

fn session(p: &crate::Printer) -> Arc<Session> {
    let mut slot = p.marlin.lock().unwrap();
    if let Some(s) = slot.as_ref() {
        return s.clone();
    }
    let (port, baud) = split_port(&p.conn.host);
    let s = Arc::new(Session::open(&port, baud));
    *slot = Some(s.clone());
    s
}

/// Sesja z atrapą portu (testy).
#[doc(hidden)]
pub fn attach_fake(p: &crate::Printer, port: Box<dyn Port>) {
    let s = Session::spawn("atrapa", DEFAULT_BAUD, move || Ok(port));
    *p.marlin.lock().unwrap() = Some(Arc::new(s));
}

pub async fn info(p: &crate::Printer) -> Result<Info> {
    let s = session(p);
    s.ready(Duration::from_secs(10)).await?;
    // Odpowiedź na M115 przychodzi chwilę po pierwszym `ok`.
    for _ in 0..40 {
        if s.shared.lock().unwrap().firmware.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let fw = s.shared.lock().unwrap().firmware.clone().unwrap_or_else(|| "Marlin".into());
    Ok(Info {
        description: i18n::tr!("{fw} (USB {port}, {baud} baud)", fw = fw, port = s.port, baud = s.baud),
        console: true,
    })
}

pub async fn status(p: &crate::Printer) -> Result<Status> {
    let s = session(p);
    s.ready(Duration::from_secs(10)).await?;
    let sh = s.shared.lock().unwrap();
    let job = sh.job.clone();
    let (state, file, progress, elapsed, remaining, layer, total_layers) = match &job {
        None => (State::Idle, None, None, None, None, None, None),
        Some(j) => {
            let p = if j.total > 0 { j.sent as f64 / j.total as f64 } else { 1.0 };
            let state = match (j.finished, j.cancelled, j.paused) {
                (Some(_), true, _) => State::Cancelled,
                (Some(_), false, _) => State::Finished,
                (None, _, true) => State::Paused,
                _ => State::Printing,
            };
            let el = j.finished.unwrap_or_else(Instant::now).duration_since(j.started).as_secs_f64();
            let rem = (state == State::Printing && p > 0.02).then(|| el * (1.0 - p) / p);
            let layers = (j.total_layers > 0).then_some(j.total_layers);
            (state, Some(j.file.clone()), Some(p), Some(el), rem, Some(j.layer), layers)
        }
    };
    let state =
        if sh.error.is_some() && !matches!(state, State::Printing | State::Paused) { State::Error } else { state };
    Ok(Status {
        state,
        message: sh.error.clone(),
        file,
        progress,
        elapsed_s: elapsed,
        remaining_s: remaining,
        nozzle: sh.nozzle,
        bed: sh.bed,
        layer,
        total_layers,
        fan: None,
        speed_factor: None,
        flow_factor: None,
        position: None,
        homed: None,
        sensors: Vec::new(),
    })
}

pub async fn upload(p: &crate::Printer, filename: &str, data: Vec<u8>, start: bool) -> Result<()> {
    if !start {
        return Err(Error::Protocol(i18n::tr!(
            "over USB, G-code is printed right away (streamed) – check “Start printing after sending”"
        )));
    }
    let s = session(p);
    s.ready(Duration::from_secs(10)).await?;
    {
        let sh = s.shared.lock().unwrap();
        if sh.job.as_ref().is_some_and(|j| j.finished.is_none()) {
            return Err(Error::Busy(i18n::tr!("a print is in progress")));
        }
    }
    let text = String::from_utf8_lossy(&data);
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let layers = lines.iter().filter(|l| l.starts_with(";LAYER_CHANGE") || l.starts_with(";LAYER:")).count() as u32;
    let name = filename.rsplit(['/', '\\']).next().unwrap_or(filename).to_string();
    s.send(Msg::Job(name, lines, layers))
}

pub async fn command(p: &crate::Printer, cmd: Command) -> Result<()> {
    let s = session(p);
    s.ready(Duration::from_secs(10)).await?;
    s.send(match cmd {
        Command::Pause => Msg::Pause,
        Command::Resume => Msg::Resume,
        Command::Cancel => Msg::Cancel,
        Command::EmergencyStop => Msg::EmergencyStop,
        Command::FirmwareRestart => return Err(Error::Unsupported("Marlin USB")),
    })
}

pub async fn gcode(p: &crate::Printer, script: &str) -> Result<()> {
    let s = session(p);
    s.ready(Duration::from_secs(10)).await?;
    let lines: Vec<String> = script.lines().filter_map(clean).map(str::to_string).collect();
    s.send(Msg::Gcode(lines))
}

pub async fn console_log(p: &crate::Printer, since: f64) -> Result<Vec<ConsoleLine>> {
    let s = session(p);
    s.ready(Duration::from_secs(10)).await?;
    Ok(s.shared.lock().unwrap().log.iter().filter(|l| l.time > since).cloned().collect())
}

/// Porty szeregowe USB (do wyszukiwania drukarek).
pub fn usb_ports() -> Vec<(String, String)> {
    serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| match p.port_type {
            serialport::SerialPortType::UsbPort(u) => {
                let label = u.product.or(u.manufacturer).unwrap_or_else(|| "USB".into());
                Some((p.port_name, label))
            }
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(numbered(1, "M105"), "N1 M105*38");
        assert_eq!(split_port("COM3"), ("COM3".into(), 115200));
        assert_eq!(split_port("COM3:250000"), ("COM3".into(), 250000));
        assert_eq!(split_port("/dev/ttyUSB0:115200"), ("/dev/ttyUSB0".into(), 115200));
        assert_eq!(clean("G1 X5 ; ruch"), Some("G1 X5"));
        assert_eq!(clean(";LAYER_CHANGE"), None);
        let (n, b) = parse_temps("ok T:210.5 /215.0 B:60.1 /60.0 @:127 B@:0");
        assert_eq!(n, Some(Temp { actual: 210.5, target: 215.0 }));
        assert_eq!(b, Some(Temp { actual: 60.1, target: 60.0 }));
    }
}
