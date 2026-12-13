// SPDX-License-Identifier: AGPL-3.0-or-later
//! Protokoły na atrapie serwera HTTP: właściwe ścieżki, nagłówki i odczyt statusu.

use printer_link::{Command, Connection, Error, Kind, Printer, State};
use serde_json::json;
use wiremock::matchers::{body_string_contains, header, header_exists, method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn printer(kind: Kind, server: &MockServer, user: Option<&str>, secret: Option<&str>) -> Printer {
    Printer::new(Connection {
        kind,
        host: server.uri(),
        user: user.map(str::to_string),
        secret: secret.map(str::to_string),
    })
}

#[tokio::test]
async fn moonraker_status_upload_and_control() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/printer/objects/query"))
        .and(query_param("print_stats", ""))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result": {"status": {
            "webhooks": {"state": "ready", "state_message": "Printer is ready"},
            "print_stats": {"state": "printing", "filename": "kostka.gcode", "print_duration": 600.0, "message": ""},
            "virtual_sdcard": {"progress": 0.25},
            "extruder": {"temperature": 214.6, "target": 215.0},
            "heater_bed": {"temperature": 60.1, "target": 60.0}
        }}})))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/server/files/upload"))
        .and(header("X-Api-Key", "klucz"))
        .and(body_string_contains("name=\"print\""))
        .and(body_string_contains("G28"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"result": {}})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/printer/print/pause"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/printer/gcode/script"))
        .and(body_string_contains("M104 S200"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&s)
        .await;

    let p = printer(Kind::Moonraker, &s, None, Some("klucz"));
    let st = p.status().await.unwrap();
    assert_eq!(st.state, State::Printing);
    assert_eq!(st.file.as_deref(), Some("kostka.gcode"));
    assert_eq!(st.progress, Some(0.25));
    assert_eq!(st.remaining_s, Some(1800.0));
    assert_eq!(st.nozzle.unwrap().target, 215.0);
    p.upload("kostka.gcode", b"G28\nG1 X10\n".to_vec(), true).await.unwrap();
    p.command(Command::Pause).await.unwrap();
    p.gcode("M104 S200").await.unwrap();
}

#[tokio::test]
async fn moonraker_klippy_error_and_unauthorized() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/printer/objects/query"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result": {"status": {
            "webhooks": {"state": "shutdown", "state_message": "MCU 'mcu' shutdown: Timer too close"},
            "print_stats": {"state": "standby"}
        }}})))
        .mount(&s)
        .await;
    Mock::given(method("GET")).and(path("/server/info")).respond_with(ResponseTemplate::new(401)).mount(&s).await;
    let p = printer(Kind::Moonraker, &s, None, None);
    let st = p.status().await.unwrap();
    assert_eq!(st.state, State::Error);
    assert!(st.message.unwrap().contains("Timer too close"));
    assert!(matches!(p.info().await, Err(Error::Unauthorized)));
}

#[tokio::test]
async fn octoprint_status_upload_and_control() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/job"))
        .and(header("X-Api-Key", "ABC"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "state": "Paused",
            "job": {"file": {"name": "kostka.gcode", "display": "Kostka.gcode"}},
            "progress": {"completion": 42.0, "printTime": 100, "printTimeLeft": 140}
        })))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/printer"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "temperature": {"tool0": {"actual": 200.0, "target": 210.0}, "bed": {"actual": 55.0, "target": 60.0}}
        })))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/files/local"))
        .and(body_string_contains("name=\"select\""))
        .and(body_string_contains("name=\"print\""))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/job"))
        .and(body_string_contains("\"resume\""))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&s)
        .await;
    let p = printer(Kind::Octoprint, &s, None, Some("ABC"));
    let st = p.status().await.unwrap();
    assert_eq!(st.state, State::Paused);
    assert_eq!(st.file.as_deref(), Some("Kostka.gcode"));
    assert_eq!(st.progress, Some(0.42));
    assert_eq!(st.bed.unwrap().actual, 55.0);
    p.upload("kostka.gcode", b"G28\n".to_vec(), true).await.unwrap();
    p.command(Command::Resume).await.unwrap();
}

#[tokio::test]
async fn octoprint_busy_is_reported() {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/job"))
        .respond_with(ResponseTemplate::new(409).set_body_string("Printer is not operational"))
        .mount(&s)
        .await;
    let p = printer(Kind::Octoprint, &s, None, Some("ABC"));
    assert!(matches!(p.command(Command::Cancel).await, Err(Error::Busy(_))));
}

/// Atrapa PrusaLink z Digest: bez poprawnego `Authorization` zwraca 401 z wyzwaniem.
struct DigestGate {
    ok: ResponseTemplate,
}

impl Respond for DigestGate {
    fn respond(&self, req: &Request) -> ResponseTemplate {
        let auth = req.headers.get("authorization").and_then(|h| h.to_str().ok()).unwrap_or("");
        let uri = req.url.path();
        let mut ch = printer_link::digest::parse(r#"Digest realm="Printer API", nonce="n0nce""#).unwrap();
        // Odtwarzamy odpowiedź klienta (bez qop: cnonce nie wpływa na wynik).
        let expected = printer_link::digest::authorization(&mut ch, "maker", "tajne", req.method.as_str(), uri, "-");
        let resp_of = |h: &str| h.split("response=\"").nth(1).map(|r| r[..32].to_string());
        if !auth.is_empty() && resp_of(auth) == resp_of(&expected) && auth.contains(&format!("uri=\"{uri}\"")) {
            self.ok.clone()
        } else {
            ResponseTemplate::new(401).insert_header("WWW-Authenticate", r#"Digest realm="Printer API", nonce="n0nce""#)
        }
    }
}

#[tokio::test]
async fn prusalink_digest_status_upload_and_stop() {
    let s = MockServer::start().await;
    let status = json!({
        "printer": {"state": "PRINTING", "temp_nozzle": 214.0, "target_nozzle": 215.0, "temp_bed": 60.0, "target_bed": 60.0},
        "job": {"id": 7, "progress": 10.0, "time_printing": 60, "time_remaining": 540}
    });
    Mock::given(method("GET"))
        .and(path("/api/v1/status"))
        .respond_with(DigestGate { ok: ResponseTemplate::new(200).set_body_json(status) })
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/job"))
        .respond_with(DigestGate {
            ok: ResponseTemplate::new(200).set_body_json(json!({"id": 7, "file": {"display_name": "kostka.gcode"}})),
        })
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/storage"))
        .respond_with(DigestGate {
            ok: ResponseTemplate::new(200).set_body_json(json!({"storage_list": [
                {"path": "/usb", "available": true, "read_only": false}
            ]})),
        })
        .mount(&s)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/files/usb/kostka%2020mm.gcode"))
        .and(header("Print-After-Upload", "?1"))
        .and(header_exists("authorization"))
        .respond_with(DigestGate { ok: ResponseTemplate::new(201) })
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/v1/job/7"))
        .respond_with(DigestGate { ok: ResponseTemplate::new(204) })
        .expect(1)
        .mount(&s)
        .await;

    let p = printer(Kind::Prusalink, &s, Some("maker"), Some("tajne"));
    let st = p.status().await.unwrap();
    assert_eq!(st.state, State::Printing);
    assert_eq!(st.file.as_deref(), Some("kostka.gcode"));
    assert_eq!(st.remaining_s, Some(540.0));
    p.upload("kostka 20mm.gcode", b"G28\n".to_vec(), true).await.unwrap();
    p.command(Command::Cancel).await.unwrap();

    let wrong = printer(Kind::Prusalink, &s, Some("maker"), Some("zle"));
    assert!(matches!(wrong.status().await, Err(Error::Unauthorized)));
    assert!(matches!(wrong.gcode("G28").await, Err(Error::Unsupported(_))));
}

#[tokio::test]
async fn offline_printer_gives_connect_error() {
    // Port, na którym nic nie nasłuchuje.
    let p = Printer::new(Connection { kind: Kind::Moonraker, host: "127.0.0.1:9".into(), user: None, secret: None });
    assert!(matches!(p.status().await, Err(Error::Connect(..))));
}

/// Ręczny test w prawdziwej sieci: `cargo test -p printer-link discover_lan -- --ignored --nocapture`.
#[tokio::test]
#[ignore]
async fn discover_lan() {
    let t = std::time::Instant::now();
    for f in printer_link::discovery::discover().await {
        println!("{:?} {} {}", f.kind, f.host, f.name);
    }
    println!("czas: {:?}", t.elapsed());
}

/// Ręczny test odczytów z prawdziwego Klippera (tylko GET): `PRINTER=ip:7125 cargo test -p printer-link real_moonraker -- --ignored --nocapture`.
#[tokio::test]
#[ignore]
async fn real_moonraker() {
    let host = std::env::var("PRINTER").expect("PRINTER=ip:port");
    let p = Printer::new(Connection { kind: Kind::Moonraker, host, user: None, secret: None });
    println!("info: {:?}", p.info().await.map(|i| i.description));
    println!("status: {:#?}", p.status().await);
    println!("kamery: {:#?}", p.webcams().await);
    let log = p.console_log(0.0).await.unwrap_or_default();
    println!("konsola: {} linii, ostatnie: {:#?}", log.len(), log.iter().rev().take(3).collect::<Vec<_>>());
    let files = p.files().await.unwrap_or_default();
    println!("pliki: {} – {:#?}", files.len(), files.iter().take(2).collect::<Vec<_>>());
    println!("makra: {:?}", p.macros().await);
    println!("historia: {:#?}", p.history(2).await);
}

#[tokio::test]
async fn moonraker_files_with_thumbnails() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/server/files/list"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result": [
            {"path": "dir/kostka A.gcode", "size": 1000, "modified": 2.0},
            {"path": "stary.gcode", "size": 10, "modified": 1.0}
        ]})))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/server/files/metadata"))
        .and(query_param("filename", "dir/kostka A.gcode"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result": {
            "estimated_time": 600.0, "filament_total": 1234.5,
            "thumbnails": [
                {"width": 300, "height": 300, "size": 9, "relative_path": ".thumbs/kostka A-300x300.png"},
                {"width": 32, "height": 32, "size": 1, "relative_path": ".thumbs/kostka A-32x32.png"},
                {"width": 96, "height": 96, "size": 3, "relative_path": ".thumbs/kostka A-96x96.png"}
            ]
        }})))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/server/files/metadata"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result": {}})))
        .mount(&s)
        .await;
    let files = printer(Kind::Moonraker, &s, None, None).files().await.unwrap();
    assert_eq!(files[0].path, "dir/kostka A.gcode");
    assert_eq!(files[0].estimated_s, Some(600.0));
    let base = s.uri();
    assert_eq!(
        files[0].thumbnail.as_deref(),
        Some(format!("{base}/server/files/gcodes/dir/.thumbs/kostka%20A-96x96.png").as_str())
    );
    assert_eq!(
        files[0].thumbnail_large.as_deref(),
        Some(format!("{base}/server/files/gcodes/dir/.thumbs/kostka%20A-300x300.png").as_str())
    );
    assert_eq!(files[1].thumbnail, None);
}

#[tokio::test]
async fn moonraker_spoolman_active_spool() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/server/spoolman/spool_id"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result": {"spool_id": 7}})))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/server/spoolman/proxy"))
        .and(body_string_contains("/v1/spool/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result": {"id": 7, "remaining_weight": 250.0,
            "initial_weight": 1000.0, "filament": {"name": "PLA Matte", "material": "PLA", "color_hex": "1a1a1a",
            "vendor": {"name": "Prusament"}}}})))
        .mount(&s)
        .await;
    let f = printer(Kind::Moonraker, &s, None, None).filaments().await.unwrap();
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].name.as_deref(), Some("Prusament PLA Matte"));
    assert_eq!((f[0].material.as_deref(), f[0].color.as_deref()), (Some("PLA"), Some("#1A1A1A")));
    assert_eq!((f[0].remaining, f[0].remaining_g), (Some(0.25), Some(250.0)));

    // Bez komponentu Spoolman – pusta lista, nie błąd.
    let s2 = MockServer::start().await;
    let none = printer(Kind::Moonraker, &s2, None, None).filaments().await.unwrap();
    assert!(none.is_empty());
}
