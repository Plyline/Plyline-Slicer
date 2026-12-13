// SPDX-License-Identifier: AGPL-3.0-or-later
//! Moonraker (Klipper): REST API.
//! <https://moonraker.readthedocs.io/en/latest/web_api/>

use crate::{Command, Error, Info, Printer, Result, State, Status, Temp, check, map_send_err, num, text};
use reqwest::Method;
use serde_json::json;

pub async fn info(p: &Printer) -> Result<Info> {
    let server = p.get_json("/server/info").await?;
    let r = &server["result"];
    let moonraker = text(r, &["moonraker_version"]).unwrap_or_else(|| "?".into());
    let klippy = text(r, &["klippy_state"]).unwrap_or_default();
    let mut description = format!("Moonraker {moonraker}");
    if let Ok(pi) = p.get_json("/printer/info").await
        && let Some(v) = text(&pi["result"], &["software_version"])
    {
        description.push_str(&format!(", Klipper {v}"));
    }
    if !klippy.is_empty() && klippy != "ready" {
        description.push_str(&format!(" (Klipper: {klippy})"));
    }
    Ok(Info { description, console: true })
}

pub async fn status(p: &Printer) -> Result<Status> {
    let v = p
        .get_json("/printer/objects/query?print_stats&virtual_sdcard&extruder&heater_bed&display_status&webhooks")
        .await?;
    let s = &v["result"]["status"];
    let klippy = text(s, &["webhooks", "state"]).unwrap_or_else(|| "ready".into());
    let ps = text(s, &["print_stats", "state"]).unwrap_or_else(|| "standby".into());
    let state = if klippy != "ready" {
        State::Error
    } else {
        match ps.as_str() {
            "printing" => State::Printing,
            "paused" => State::Paused,
            "complete" => State::Finished,
            "cancelled" => State::Cancelled,
            "error" => State::Error,
            _ => State::Idle,
        }
    };
    let message = text(s, &["webhooks", "state_message"])
        .filter(|_| klippy != "ready")
        .or_else(|| text(s, &["print_stats", "message"]).filter(|m| !m.is_empty()));
    let file = text(s, &["print_stats", "filename"]).filter(|f| !f.is_empty());
    let progress = num(s, &["virtual_sdcard", "progress"]).or_else(|| num(s, &["display_status", "progress"]));
    let elapsed = num(s, &["print_stats", "print_duration"]);
    // Pozostały czas jak w Mainsail: czas druku / postęp pliku − czas druku.
    let remaining = match (elapsed, progress) {
        (Some(e), Some(pr)) if pr > 0.01 && state == State::Printing => Some(e / pr - e),
        _ => None,
    };
    let temp = |obj: &str| {
        Some(Temp { actual: num(s, &[obj, "temperature"])?, target: num(s, &[obj, "target"]).unwrap_or(0.0) })
    };
    Ok(Status {
        state,
        message,
        file,
        progress: if file_active(state) { progress } else { None },
        elapsed_s: elapsed.filter(|_| file_active(state)),
        remaining_s: remaining,
        nozzle: temp("extruder"),
        bed: temp("heater_bed"),
    })
}

fn file_active(s: State) -> bool {
    matches!(s, State::Printing | State::Paused | State::Finished)
}

pub async fn upload(p: &Printer, filename: &str, data: Vec<u8>, start: bool) -> Result<()> {
    let part = reqwest::multipart::Part::bytes(data)
        .file_name(filename.to_string())
        .mime_str("application/octet-stream")
        .map_err(|e| Error::Protocol(e.to_string()))?;
    let mut form = reqwest::multipart::Form::new().text("root", "gcodes").part("file", part);
    if start {
        form = form.text("print", "true");
    }
    let path = "/server/files/upload";
    let resp = p
        .req_with(&p.upload_http, Method::POST, path)
        .multipart(form)
        .send()
        .await
        .map_err(|e| map_send_err(&p.url(path), e))?;
    check(resp).await.map(|_| ())
}

pub async fn command(p: &Printer, cmd: Command) -> Result<()> {
    let path = match cmd {
        Command::Pause => "/printer/print/pause",
        Command::Resume => "/printer/print/resume",
        Command::Cancel => "/printer/print/cancel",
    };
    p.post_json(path, json!({})).await
}

pub async fn gcode(p: &Printer, script: &str) -> Result<()> {
    p.post_json("/printer/gcode/script", json!({ "script": script })).await
}
