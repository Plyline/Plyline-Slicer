// SPDX-License-Identifier: AGPL-3.0-or-later
//! Moonraker (Klipper): REST API, status przez WebSocket ([`crate::moonraker_ws`])
//! z odpytywaniem HTTP jako zapasem.
//! <https://moonraker.readthedocs.io/en/latest/web_api/>

use crate::{
    Command, ConsoleLine, Error, FileEntry, HistoryJob, Info, Printer, Result, Sensor, State, Status, Temp, Webcam,
    check, encode, map_send_err, num, text,
};
use reqwest::Method;
use serde_json::{Value, json};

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

/// Obiekty Klippera z dodatkowymi temperaturami (komora, MCU, host…).
fn is_sensor(name: &str) -> bool {
    ["temperature_sensor ", "temperature_fan ", "heater_generic "].iter().any(|p| name.starts_with(p))
}

/// Lista obiektów Klippera (zapamiętywana – zmienia się tylko po zmianie konfiguracji).
async fn objects(p: &Printer) -> Vec<String> {
    if let Ok(g) = p.objects.lock()
        && let Some(list) = g.as_ref()
    {
        return list.clone();
    }
    let list: Vec<String> = match p.get_json("/printer/objects/list").await {
        Ok(v) => v["result"]["objects"]
            .as_array()
            .map(|a| a.iter().filter_map(|o| o.as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
        Err(_) => return Vec::new(),
    };
    if let Ok(mut g) = p.objects.lock() {
        *g = Some(list.clone());
    }
    list
}

/// Limity ruchu Klippera: bieżące z `toolhead` (uwzględniają SET_VELOCITY_LIMIT)
/// i z `configfile.settings` (Z, ekstruder).
pub async fn machine_limits(p: &Printer) -> Result<crate::MachineLimits> {
    let v = p.get_json("/printer/objects/query?toolhead&configfile=settings").await?;
    Ok(limits_from(&v["result"]["status"]))
}

pub(crate) fn limits_from(s: &Value) -> crate::MachineLimits {
    let th = &s["toolhead"];
    let cfg = &s["configfile"]["settings"];
    let f = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|x| x.trim().parse().ok()));
    let mut out: Vec<(String, Value)> = vec![("gcode_flavor".into(), json!("klipper"))];
    let mut put = |k: &str, v: Option<f64>| {
        if let Some(v) = v.filter(|v| v.is_finite() && *v > 0.0) {
            out.push((k.to_string(), json!((v * 1000.0).round() / 1000.0)));
        }
    };
    let vel = f(&th["max_velocity"]).or_else(|| f(&cfg["printer"]["max_velocity"]));
    let acc = f(&th["max_accel"]).or_else(|| f(&cfg["printer"]["max_accel"]));
    let mut notes = Vec::new();
    for (key, cur) in [("max_accel", acc), ("max_velocity", vel)] {
        if let (Some(c), Some(file)) = (cur, f(&cfg["printer"][key]))
            && (c - file).abs() > 0.5
        {
            notes.push(i18n::tr!(
                "{key}: the current value {current} differs from printer.cfg ({file}) – it was changed by SET_VELOCITY_LIMIT or a macro; the current value was used.",
                key = key,
                current = c,
                file = file
            ));
        }
    }
    put("machine_max_speed_x", vel);
    put("machine_max_speed_y", vel);
    put("machine_max_acceleration_x", acc);
    put("machine_max_acceleration_y", acc);
    put("machine_max_acceleration_extruding", acc);
    put("machine_max_acceleration_travel", acc);
    put("machine_max_speed_z", f(&cfg["printer"]["max_z_velocity"]));
    put("machine_max_acceleration_z", f(&cfg["printer"]["max_z_accel"]));
    put("machine_max_speed_e", f(&cfg["extruder"]["max_extrude_only_velocity"]));
    put("machine_max_acceleration_e", f(&cfg["extruder"]["max_extrude_only_accel"]));
    put(
        "machine_square_corner_velocity",
        f(&th["square_corner_velocity"]).or_else(|| f(&cfg["printer"]["square_corner_velocity"])),
    );
    // minimum_cruise_ratio (nowy Klipper) albo max_accel_to_decel (stary): ratio = 1 − decel/accel.
    let ratio = f(&th["minimum_cruise_ratio"]).or_else(|| {
        let d = f(&th["max_accel_to_decel"])?;
        acc.map(|a| (1.0 - d / a).clamp(0.0, 0.99))
    });
    if let Some(r) = ratio.filter(|r| (0.0..1.0).contains(r)) {
        out.push(("machine_min_cruise_ratio".into(), json!((r * 1000.0).round() / 10.0)));
    }
    crate::MachineLimits { values: out, notes }
}

/// Sesja WebSocket drukarki (tworzona przy pierwszym odczycie statusu).
fn ws_session(p: &Printer) -> std::sync::Arc<crate::moonraker_ws::Session> {
    let mut slot = p.moonraker_ws.lock().unwrap();
    if let Some(s) = slot.as_ref() {
        return s.clone();
    }
    let key = if p.conn.user.is_none() { p.conn.secret.clone().filter(|k| !k.is_empty()) } else { None };
    let s = std::sync::Arc::new(crate::moonraker_ws::Session::start(crate::moonraker_ws::ws_url(&p.base), key));
    *slot = Some(s.clone());
    s
}

/// Status: z subskrypcji WebSocket, a gdy ta nie działa – zapytaniem HTTP.
pub async fn status(p: &Printer) -> Result<Status> {
    if let Some((s, sensors)) = ws_session(p).snapshot(std::time::Duration::from_secs(2)).await {
        return Ok(parse_status(&s, &sensors));
    }
    status_http(p).await
}

/// Status odpytaniem `/printer/objects/query` (zapas, gdy WebSocket nie działa).
pub(crate) async fn status_http(p: &Printer) -> Result<Status> {
    let sensors: Vec<String> = objects(p).await.into_iter().filter(|o| is_sensor(o)).collect();
    let mut query = String::from(
        "/printer/objects/query?print_stats&virtual_sdcard&extruder&heater_bed&display_status&webhooks\
         &toolhead=position,homed_axes&gcode_move=speed_factor,extrude_factor&fan=speed",
    );
    for s in &sensors {
        query.push('&');
        query.push_str(&encode(s, false));
    }
    let v = p.get_json(&query).await?;
    Ok(parse_status(&v["result"]["status"], &sensors))
}

/// Status ze stanu obiektów Klippera (`result.status` zapytania albo scalona subskrypcja).
pub(crate) fn parse_status(s: &Value, sensors: &[String]) -> Status {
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
    let active = matches!(state, State::Printing | State::Paused | State::Finished);
    // Pozostały czas jak w Mainsail: czas druku / postęp pliku − czas druku.
    let remaining = match (elapsed, progress) {
        (Some(e), Some(pr)) if pr > 0.01 && state == State::Printing => Some(e / pr - e),
        _ => None,
    };
    let temp = |obj: &str| {
        Some(Temp { actual: num(s, &[obj, "temperature"])?, target: num(s, &[obj, "target"]).unwrap_or(0.0) })
    };
    let position = s["toolhead"]["position"]
        .as_array()
        .and_then(|a| Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?]));
    let sensors = sensors
        .iter()
        .filter_map(|name| {
            let o = &s[name.as_str()];
            Some(Sensor {
                name: name.split_once(' ').map(|(_, n)| n).unwrap_or(name).replace('_', " "),
                actual: o["temperature"].as_f64()?,
                target: o["target"].as_f64(),
            })
        })
        .collect();
    let layer = |k: &str| num(s, &["print_stats", "info", k]).map(|x| x as u32);
    Status {
        state,
        message,
        file,
        progress: if active { progress } else { None },
        elapsed_s: elapsed.filter(|_| active),
        remaining_s: remaining,
        nozzle: temp("extruder"),
        bed: temp("heater_bed"),
        layer: layer("current_layer").filter(|_| active),
        total_layers: layer("total_layer").filter(|_| active),
        fan: num(s, &["fan", "speed"]),
        speed_factor: num(s, &["gcode_move", "speed_factor"]),
        flow_factor: num(s, &["gcode_move", "extrude_factor"]),
        position,
        homed: text(s, &["toolhead", "homed_axes"]),
        sensors,
    }
}

pub async fn upload(
    p: &Printer,
    filename: &str,
    data: Vec<u8>,
    start: bool,
    progress: Option<crate::Progress>,
) -> Result<()> {
    let part = crate::file_part(data, filename, "application/octet-stream", progress);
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
        Command::EmergencyStop => "/printer/emergency_stop",
        Command::FirmwareRestart => "/printer/firmware_restart",
    };
    p.post_json(path, json!({})).await
}

pub async fn gcode(p: &Printer, script: &str) -> Result<()> {
    // Błąd Klippera (np. „Extrude below minimum temp”) wraca jako 400 z komunikatem.
    let url = p.url("/printer/gcode/script");
    let resp = p
        .req_with(&p.upload_http, Method::POST, "/printer/gcode/script")
        .json(&json!({ "script": script }))
        .send()
        .await
        .map_err(|e| map_send_err(&url, e))?;
    match check(resp).await {
        Ok(_) => Ok(()),
        Err(Error::Http(_, body)) => Err(Error::Protocol(klipper_error(&body))),
        Err(e) => Err(e),
    }
}

/// Komunikat z odpowiedzi błędu Moonrakera `{"error": {"message": "…"}}`.
fn klipper_error(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| text(&v, &["error", "message"]))
        .unwrap_or_else(|| body.to_string())
}

pub async fn console_log(p: &Printer, since: f64) -> Result<Vec<ConsoleLine>> {
    let v = p.get_json("/server/gcode_store?count=200").await?;
    Ok(v["result"]["gcode_store"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|l| {
                    let time = l["time"].as_f64()?;
                    (time > since).then(|| ConsoleLine {
                        time,
                        command: l["type"].as_str() == Some("command"),
                        text: l["message"].as_str().unwrap_or_default().to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

pub async fn files(p: &Printer) -> Result<Vec<FileEntry>> {
    let v = p.get_json("/server/files/list?root=gcodes").await?;
    let mut out: Vec<FileEntry> = v["result"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    Some(FileEntry {
                        path: f["path"].as_str()?.to_string(),
                        size: f["size"].as_u64().unwrap_or(0),
                        modified: f["modified"].as_f64().unwrap_or(0.0),
                        estimated_s: None,
                        filament_mm: None,
                        thumbnail: None,
                        thumbnail_large: None,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| b.modified.total_cmp(&a.modified));
    // Metadane (czas, filament, miniatury) dla najnowszych plików – każdy to osobne zapytanie.
    for f in out.iter_mut().take(60) {
        if let Ok(m) = p.get_json(&format!("/server/files/metadata?filename={}", encode(&f.path, true))).await {
            let r = &m["result"];
            f.estimated_s = num(r, &["estimated_time"]);
            f.filament_mm = num(r, &["filament_total"]);
            (f.thumbnail, f.thumbnail_large) = thumbnails(p, &f.path, &r["thumbnails"]);
        }
    }
    Ok(out)
}

/// Miniatury z metadanych Moonrakera (ścieżki względem katalogu pliku G-code):
/// najmniejsza o szerokości ≥ 96 px do listy i największa do podglądu.
fn thumbnails(p: &Printer, file: &str, list: &Value) -> (Option<String>, Option<String>) {
    let mut thumbs: Vec<(u64, &str)> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| Some((t["width"].as_u64()?, t["relative_path"].as_str()?)))
        .collect();
    thumbs.sort_by_key(|t| t.0);
    let dir = file.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
    let url = |rel: &str| p.url(&format!("/server/files/gcodes/{}", encode(&format!("{dir}{rel}"), true)));
    let small = thumbs.iter().find(|t| t.0 >= 96).or(thumbs.last()).map(|t| url(t.1));
    let large = thumbs.last().map(|t| url(t.1));
    (small, large)
}

pub async fn start_file(p: &Printer, path: &str) -> Result<()> {
    p.send_empty(Method::POST, &format!("/printer/print/start?filename={}", encode(path, true))).await
}

pub async fn delete_file(p: &Printer, path: &str) -> Result<()> {
    p.send_empty(Method::DELETE, &format!("/server/files/gcodes/{}", encode(path, true))).await
}

pub async fn macros(p: &Printer) -> Result<Vec<String>> {
    // Lista obiektów zawsze świeża – makra zmieniają się po edycji printer.cfg.
    if let Ok(mut g) = p.objects.lock() {
        *g = None;
    }
    let mut out: Vec<String> = objects(p)
        .await
        .into_iter()
        .filter_map(|o| o.strip_prefix("gcode_macro ").map(str::to_string))
        .filter(|m| !hidden_macro(m))
        .collect();
    out.sort();
    Ok(out)
}

/// Makra wewnętrzne, nadpisania kodów G/M i przebieg wydruku (mają własne przyciski).
fn hidden_macro(name: &str) -> bool {
    let gm = name.len() > 1
        && matches!(name.as_bytes()[0], b'G' | b'M' | b'T')
        && name[1..].chars().all(|c| c.is_ascii_digit() || c == '.');
    name.starts_with('_')
        || gm
        || ["START_PRINT", "END_PRINT", "PRINT_START", "PRINT_END", "PAUSE", "RESUME", "CANCEL_PRINT"].contains(&name)
}

pub async fn history(p: &Printer, limit: u32) -> Result<Vec<HistoryJob>> {
    let v = p.get_json(&format!("/server/history/list?limit={limit}&order=desc")).await?;
    Ok(v["result"]["jobs"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|j| HistoryJob {
                    file: j["filename"].as_str().unwrap_or_default().to_string(),
                    status: j["status"].as_str().unwrap_or_default().to_string(),
                    start: j["start_time"].as_f64().unwrap_or(0.0),
                    duration_s: j["print_duration"].as_f64().unwrap_or(0.0),
                    filament_mm: j["filament_used"].as_f64().unwrap_or(0.0),
                })
                .collect()
        })
        .unwrap_or_default())
}

pub async fn webcams(p: &Printer) -> Result<Vec<Webcam>> {
    let v = p.get_json("/server/webcams/list").await?;
    let url = |w: &Value, k: &str| w[k].as_str().filter(|s| !s.is_empty()).map(|s| p.absolute(s));
    Ok(v["result"]["webcams"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|w| w["enabled"].as_bool().unwrap_or(true))
                .map(|w| Webcam {
                    name: w["name"].as_str().map(str::to_string).unwrap_or_else(|| i18n::tr!("camera")),
                    stream_url: url(w, "stream_url"),
                    snapshot_url: url(w, "snapshot_url"),
                    flip_h: w["flip_horizontal"].as_bool().unwrap_or(false),
                    flip_v: w["flip_vertical"].as_bool().unwrap_or(false),
                    rotation: w["rotation"].as_u64().unwrap_or(0) as u32,
                })
                .collect()
        })
        .unwrap_or_default())
}

/// Aktywna szpula ze Spoolmana (komponent `spoolman` Moonrakera); bez Spoolmana – pusta lista.
pub async fn filaments(p: &Printer) -> Result<Vec<crate::FilamentSlot>> {
    let id = match p.get_json("/server/spoolman/spool_id").await {
        Ok(v) => v["result"]["spool_id"].as_u64(),
        Err(Error::Http(404, _)) => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let Some(id) = id else { return Ok(Vec::new()) };
    let url = p.url("/server/spoolman/proxy");
    let body = json!({"request_method": "GET", "path": format!("/v1/spool/{id}")});
    let resp =
        p.req(Method::POST, "/server/spoolman/proxy").json(&body).send().await.map_err(|e| map_send_err(&url, e))?;
    let v: Value = check(resp).await?.json().await.map_err(|e| Error::Protocol(e.to_string()))?;
    // Odpowiedź v1 (sama szpula) albo v2 (`response`).
    let r = &v["result"];
    let spool = if r["response"].is_object() { &r["response"] } else { r };
    let fil = &spool["filament"];
    let name = match (fil["vendor"]["name"].as_str(), fil["name"].as_str()) {
        (Some(v), Some(n)) => Some(format!("{v} {n}")),
        (None, Some(n)) => Some(n.to_string()),
        (v, None) => v.map(str::to_string),
    };
    let remaining_g = spool["remaining_weight"].as_f64();
    let total = spool["initial_weight"].as_f64().or(fil["weight"].as_f64()).filter(|&w| w > 0.0);
    Ok(vec![crate::FilamentSlot {
        unit: "Spoolman".into(),
        slot: id as u32,
        material: fil["material"].as_str().map(str::to_string),
        color: fil["color_hex"].as_str().and_then(crate::bambu::hex_color),
        name,
        remaining: remaining_g.zip(total).map(|(r, t)| (r / t).clamp(0.0, 1.0)),
        remaining_g,
        active: true,
    }])
}

#[cfg(test)]
mod tests {

    #[test]
    fn klipper_limits() {
        use serde_json::json;
        let s = json!({
            "toolhead": {"max_velocity": 500.0, "max_accel": 20000.0, "minimum_cruise_ratio": 0.5, "square_corner_velocity": 5.0},
            "configfile": {"settings": {
                "printer": {"max_z_velocity": 20.0, "max_z_accel": 500.0},
                "extruder": {"max_extrude_only_velocity": 80.0, "max_extrude_only_accel": 5000.0}
            }}
        });
        let l: std::collections::HashMap<_, _> = super::limits_from(&s).values.into_iter().collect();
        assert_eq!(l["gcode_flavor"], json!("klipper"));
        assert_eq!(l["machine_max_acceleration_x"], json!(20000.0));
        assert_eq!(l["machine_max_speed_z"], json!(20.0));
        assert_eq!(l["machine_max_speed_e"], json!(80.0));
        assert_eq!(l["machine_square_corner_velocity"], json!(5.0));
        assert_eq!(l["machine_min_cruise_ratio"], json!(50.0));
        // Stary Klipper: max_accel_to_decel = połowa przyspieszenia → 50%.
        let old = json!({"toolhead": {"max_accel": 10000.0, "max_accel_to_decel": 5000.0}});
        let l: std::collections::HashMap<_, _> = super::limits_from(&old).values.into_iter().collect();
        assert_eq!(l["machine_min_cruise_ratio"], json!(50.0));
        assert!(!l.contains_key("machine_max_speed_z"));
    }
    #[test]
    fn hides_internal_macros() {
        for m in ["_HOME", "M109", "G28", "T0", "PAUSE", "START_PRINT"] {
            assert!(super::hidden_macro(m), "{m}");
        }
        for m in ["LOAD_FILAMENT", "BED_MESH_CALIBRATE", "M600_CUSTOM", "TURN_OFF_FANS"] {
            assert!(!super::hidden_macro(m), "{m}");
        }
    }
}
