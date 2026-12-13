// SPDX-License-Identifier: AGPL-3.0-or-later
//! Marlin USB na symulatorze w pamięci: numeracja, sumy kontrolne, Resend, pauza, anulowanie.

use printer_link::{Command, Connection, Kind, Printer, State};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Symulowany Marlin: sprawdza numer i sumę każdej linii, raz żąda powtórzenia linii 5,
/// zapisuje przyjęte polecenia.
#[derive(Clone, Default)]
struct Sim(Arc<Mutex<SimState>>);

#[derive(Default)]
struct SimState {
    input: Vec<u8>,
    output: Vec<u8>,
    expected: u64,
    accepted: Vec<String>,
    resent_once: bool,
    started: bool,
}

impl SimState {
    fn say(&mut self, l: &str) {
        self.output.extend_from_slice(format!("{l}\n").as_bytes());
    }

    fn line(&mut self, raw: &str) {
        if raw == "M112" {
            self.accepted.push("M112".into());
            return;
        }
        let (body, cs) = raw.rsplit_once('*').expect("suma kontrolna");
        let sum = body.bytes().fold(0u8, |a, b| a ^ b);
        assert_eq!(cs.parse::<u8>().unwrap(), sum, "zła suma: {raw}");
        let (n, cmd) = body[1..].split_once(' ').unwrap();
        let n: u64 = n.parse().unwrap();
        if cmd.starts_with("M110") {
            self.expected = 1;
            self.say("ok");
            return;
        }
        if n == 5 && !self.resent_once {
            self.resent_once = true;
            self.say("Error:checksum mismatch, Last Line: 4");
            self.say("Resend: 5");
            self.say("ok");
            return;
        }
        if n != self.expected {
            // Linie po żądaniu powtórzenia są ignorowane, aż przyjdzie oczekiwana.
            self.say(&format!("Error:Line Number is not Last Line Number+1, Last Line: {}", self.expected - 1));
            self.say(&format!("Resend: {}", self.expected));
            self.say("ok");
            return;
        }
        self.expected += 1;
        self.accepted.push(cmd.to_string());
        match cmd {
            "M115" => {
                self.say("FIRMWARE_NAME:Marlin 2.1.2.4 (Sim) SOURCE_CODE_URL:github.com/MarlinFirmware/Marlin PROTOCOL_VERSION:1.0");
                self.say("ok");
            }
            "M105" => self.say("ok T:200.0 /200.0 B:60.0 /60.0 @:0 B@:0"),
            _ => self.say("ok"),
        }
    }
}

impl Read for Sim {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut s = self.0.lock().unwrap();
        if !s.started {
            s.started = true;
            s.say("start");
            s.say("echo:Marlin 2.1.2.4");
        }
        if s.output.is_empty() {
            drop(s);
            std::thread::sleep(Duration::from_millis(1));
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        let n = buf.len().min(s.output.len());
        buf[..n].copy_from_slice(&s.output[..n]);
        s.output.drain(..n);
        Ok(n)
    }
}

impl Write for Sim {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut s = self.0.lock().unwrap();
        s.input.extend_from_slice(buf);
        while let Some(i) = s.input.iter().position(|&b| b == b'\n') {
            let l = String::from_utf8_lossy(&s.input[..i]).to_string();
            s.input.drain(..=i);
            s.line(l.trim());
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

async fn wait_for(p: &Printer, what: impl Fn(&printer_link::Status) -> bool) -> printer_link::Status {
    for _ in 0..400 {
        let s = p.status().await.unwrap();
        if what(&s) {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("nie doczekano się stanu: {:?}", p.status().await);
}

#[tokio::test]
async fn marlin_usb_streaming() {
    let sim = Sim::default();
    let p = Printer::new(Connection { kind: Kind::Marlin, host: "COM99".into(), user: None, secret: None });
    printer_link::marlin::attach_fake(&p, Box::new(sim.clone()));

    let info = p.info().await.unwrap();
    assert!(info.description.starts_with("Marlin 2.1.2.4 (Sim)"), "{}", info.description);

    let gcode = "; nagłówek\nM104 S200\n;LAYER_CHANGE\nG1 Z0.2\nG1 X1 Y1 E1 ; linia\n\n;LAYER_CHANGE\nG1 Z0.4\nG1 X2 Y2 E2\nG1 X3 Y3 E3\n";
    p.upload("kostka.gcode", gcode.as_bytes().to_vec(), true).await.unwrap();
    let st = wait_for(&p, |s| s.state == State::Finished).await;
    assert_eq!((st.layer, st.total_layers, st.progress), (Some(2), Some(2), Some(1.0)));
    assert_eq!(st.file.as_deref(), Some("kostka.gcode"));
    {
        let s = sim.0.lock().unwrap();
        assert!(s.resent_once);
        let job: Vec<&str> =
            s.accepted.iter().map(String::as_str).filter(|c| c.starts_with("G1") || c.starts_with("M104")).collect();
        // Każda linia dokładnie raz i w kolejności, mimo żądania powtórzenia.
        assert_eq!(job, ["M104 S200", "G1 Z0.2", "G1 X1 Y1 E1", "G1 Z0.4", "G1 X2 Y2 E2", "G1 X3 Y3 E3"]);
    }

    // Konsola: polecenie i odpowiedź w dzienniku.
    p.gcode("M105").await.unwrap();
    let st = wait_for(&p, |s| s.nozzle.is_some_and(|t| t.actual == 200.0)).await;
    assert_eq!(st.bed.map(|b| b.target), Some(60.0));
    let log = p.console_log(0.0).await.unwrap();
    assert!(log.iter().any(|l| l.command && l.text == "M105"));
    assert!(log.iter().any(|l| !l.command && l.text.starts_with("FIRMWARE_NAME")));

    // Pauza wstrzymuje wysyłanie, anulowanie wyłącza grzanie.
    let long: String = (0..5000).map(|i| format!("G1 X{} Y1\n", i % 100)).collect();
    p.upload("dlugi.gcode", long.into_bytes(), true).await.unwrap();
    p.command(Command::Pause).await.unwrap();
    let st = wait_for(&p, |s| s.state == State::Paused).await;
    let sent = st.progress.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(p.status().await.unwrap().progress.unwrap(), sent);
    assert!(sent < 1.0);
    p.command(Command::Cancel).await.unwrap();
    wait_for(&p, |s| s.state == State::Cancelled).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let s = sim.0.lock().unwrap();
    assert!(
        s.accepted.ends_with(&["M104 S0".into(), "M140 S0".into(), "M107".into()]),
        "{:?}",
        &s.accepted[s.accepted.len() - 4..]
    );
}
