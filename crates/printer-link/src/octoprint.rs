// SPDX-License-Identifier: AGPL-3.0-or-later
//! OctoPrint: REST API z kluczem w `X-Api-Key`.
//! <https://docs.octoprint.org/en/master/api/>

use crate::{
    Command, Error, FileEntry, Info, Printer, Result, State, Status, Temp, Webcam, check, encode, map_send_err, num,
    text,
};
use reqwest::Method;
use serde_json::json;

pub async fn info(p: &Printer) -> Result<Info> {
    let v = p.get_json("/api/version").await?;
    let server = text(&v, &["server"]).unwrap_or_else(|| "?".into());
    // /api/version działa też bez klucza (zależnie od ustawień) – sprawdzamy uprawnienia osobno.
    p.get_json("/api/job").await?;
    Ok(Info { description: format!("OctoPrint {server}"), console: true })
}

pub async fn status(p: &Printer) -> Result<Status> {
    let job = p.get_json("/api/job").await?;
    let st = text(&job, &["state"]).unwrap_or_default();
    let lower = st.to_lowercase();
    let state = if lower.starts_with("printing") || lower.starts_with("starting") {
        State::Printing
    } else if lower.starts_with("paus") {
        State::Paused
    } else if lower.starts_with("cancel") {
        State::Cancelled
    } else if lower.starts_with("error") || lower.starts_with("offline") || lower.contains("closed") {
        State::Error
    } else if lower.starts_with("operational") || lower.is_empty() {
        State::Idle
    } else {
        State::Busy
    };
    let message = text(&job, &["error"]).filter(|e| !e.is_empty()).or(if state == State::Error {
        Some(st.clone())
    } else {
        None
    });
    let active = matches!(state, State::Printing | State::Paused);
    let file = text(&job, &["job", "file", "display"]).or_else(|| text(&job, &["job", "file", "name"]));
    // Temperatury: /api/printer zwraca 409, gdy drukarka nie jest podłączona.
    let (nozzle, bed) = match p.get_json("/api/printer?exclude=sd,state").await {
        Ok(pr) => {
            let t = |k: &str| {
                Some(Temp {
                    actual: num(&pr, &["temperature", k, "actual"])?,
                    target: num(&pr, &["temperature", k, "target"]).unwrap_or(0.0),
                })
            };
            (t("tool0"), t("bed"))
        }
        Err(_) => (None, None),
    };
    Ok(Status {
        state,
        message,
        file: file.filter(|_| active),
        progress: num(&job, &["progress", "completion"]).map(|c| c / 100.0).filter(|_| active),
        elapsed_s: num(&job, &["progress", "printTime"]).filter(|_| active),
        remaining_s: num(&job, &["progress", "printTimeLeft"]).filter(|_| active),
        nozzle,
        bed,
        layer: None,
        total_layers: None,
        fan: None,
        speed_factor: None,
        flow_factor: None,
        position: None,
        homed: None,
        sensors: Vec::new(),
    })
}

pub async fn upload(p: &Printer, filename: &str, data: Vec<u8>, start: bool) -> Result<()> {
    let part = reqwest::multipart::Part::bytes(data)
        .file_name(filename.to_string())
        .mime_str("application/octet-stream")
        .map_err(|e| Error::Protocol(e.to_string()))?;
    let mut form = reqwest::multipart::Form::new().part("file", part);
    if start {
        form = form.text("select", "true").text("print", "true");
    }
    let path = "/api/files/local";
    let resp = p
        .req_with(&p.upload_http, Method::POST, path)
        .multipart(form)
        .send()
        .await
        .map_err(|e| map_send_err(&p.url(path), e))?;
    check(resp).await.map(|_| ())
}

pub async fn command(p: &Printer, cmd: Command) -> Result<()> {
    let body = match cmd {
        Command::Pause => json!({ "command": "pause", "action": "pause" }),
        Command::Resume => json!({ "command": "pause", "action": "resume" }),
        Command::Cancel => json!({ "command": "cancel" }),
        Command::EmergencyStop | Command::FirmwareRestart => return Err(Error::Unsupported("OctoPrint")),
    };
    p.post_json("/api/job", body).await
}

pub async fn gcode(p: &Printer, script: &str) -> Result<()> {
    let commands: Vec<&str> = script.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    p.post_json("/api/printer/command", json!({ "commands": commands })).await
}

pub async fn files(p: &Printer) -> Result<Vec<FileEntry>> {
    let v = p.get_json("/api/files/local?recursive=true").await?;
    let mut out = Vec::new();
    fn walk(p: &Printer, items: &serde_json::Value, out: &mut Vec<FileEntry>) {
        for f in items.as_array().into_iter().flatten() {
            if f["type"].as_str() == Some("folder") {
                walk(p, &f["children"], out);
            } else if f["type"].as_str() == Some("machinecode") {
                out.push(FileEntry {
                    path: f["path"].as_str().unwrap_or_default().to_string(),
                    size: f["size"].as_u64().unwrap_or(0),
                    modified: f["date"].as_f64().unwrap_or(0.0),
                    estimated_s: f["gcodeAnalysis"]["estimatedPrintTime"].as_f64(),
                    filament_mm: f["gcodeAnalysis"]["filament"]["tool0"]["length"].as_f64(),
                    // Wtyczka „Slicer Thumbnails” dodaje względny adres miniatury.
                    thumbnail: f["thumbnail"].as_str().map(|t| p.url(&format!("/{}", t.trim_start_matches('/')))),
                    thumbnail_large: None,
                });
            }
        }
    }
    walk(p, &v["files"], &mut out);
    out.sort_by(|a, b| b.modified.total_cmp(&a.modified));
    Ok(out)
}

pub async fn start_file(p: &Printer, path: &str) -> Result<()> {
    p.post_json(&format!("/api/files/local/{}", encode(path, true)), json!({ "command": "select", "print": true }))
        .await
}

pub async fn delete_file(p: &Printer, path: &str) -> Result<()> {
    p.send_empty(Method::DELETE, &format!("/api/files/local/{}", encode(path, true))).await
}

pub async fn webcams(p: &Printer) -> Result<Vec<Webcam>> {
    let v = p.get_json("/api/settings").await?;
    let w = &v["webcam"];
    let url = |k: &str| w[k].as_str().filter(|s| !s.is_empty()).map(|s| p.absolute(s));
    if w["webcamEnabled"].as_bool() == Some(false) {
        return Ok(Vec::new());
    }
    let cam = Webcam {
        name: "kamera".into(),
        stream_url: url("streamUrl"),
        snapshot_url: url("snapshotUrl"),
        flip_h: w["flipH"].as_bool().unwrap_or(false),
        flip_v: w["flipV"].as_bool().unwrap_or(false),
        rotation: if w["rotate90"].as_bool().unwrap_or(false) { 270 } else { 0 },
    };
    Ok(if cam.stream_url.is_some() || cam.snapshot_url.is_some() { vec![cam] } else { Vec::new() })
}
