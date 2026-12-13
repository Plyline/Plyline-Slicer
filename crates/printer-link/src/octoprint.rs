// SPDX-License-Identifier: AGPL-3.0-or-later
//! OctoPrint: REST API z kluczem w `X-Api-Key`.
//! <https://docs.octoprint.org/en/master/api/>

use crate::{Command, Error, Info, Printer, Result, State, Status, Temp, check, map_send_err, num, text};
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
    };
    p.post_json("/api/job", body).await
}

pub async fn gcode(p: &Printer, script: &str) -> Result<()> {
    let commands: Vec<&str> = script.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    p.post_json("/api/printer/command", json!({ "commands": commands })).await
}
