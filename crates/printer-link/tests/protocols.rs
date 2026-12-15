// SPDX-License-Identifier: AGPL-3.0-or-later
//! Protokoły na atrapie serwera HTTP: właściwe ścieżki, nagłówki i odczyt statusu.

use printer_link::{Command, Connection, Error, Kind, Printer, State};
use serde_json::json;
use wiremock::matchers::{
    body_string_contains, header, header_exists, method, path, query_param, query_param_contains,
};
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

fn rr_model(key: &str, result: serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"key": key, "flags": "d99", "result": result}))
}

/// Duet w trybie samodzielnym: sesja z kluczem, model obiektów, wysyłka z CRC, konsola.
#[tokio::test]
async fn duet_standalone_status_upload_and_console() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/rr_connect"))
        .and(query_param("password", "tajne"))
        .and(query_param("sessionKey", "yes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "err": 0, "sessionTimeout": 8000, "boardType": "duet3", "sessionKey": 4321
        })))
        .expect(2)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/rr_connect"))
        .and(query_param("password", "zle"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"err": 1})))
        .mount(&s)
        .await;
    // Pierwsze zapytanie o `state` – sesja wygasła (401): ponowne `rr_connect`.
    Mock::given(method("GET"))
        .and(path("/rr_model"))
        .and(query_param("key", "state"))
        .respond_with(ResponseTemplate::new(401))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&s)
        .await;
    for (key, result) in [
        ("state", json!({"status": "processing"})),
        (
            "heat",
            json!({"bedHeaters": [0], "chamberHeaters": [-1], "heaters": [
                {"current": 60.2, "active": 60.0, "state": "active"},
                {"current": 214.0, "active": 215.0, "state": "active"}
            ]}),
        ),
        (
            "job",
            json!({"file": {"fileName": "0:/gcodes/kostka.gcode", "size": 2000}, "filePosition": 500,
                   "duration": 300, "timesLeft": {"slicer": 900, "file": 1000}}),
        ),
        ("move", json!({"speedFactor": 1.0, "axes": []})),
    ] {
        Mock::given(method("GET"))
            .and(path("/rr_model"))
            .and(query_param("key", key))
            .and(header("X-Session-Key", "4321"))
            .respond_with(rr_model(key, result))
            .mount(&s)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/rr_upload"))
        .and(query_param("name", "0:/gcodes/kostka 20mm.gcode"))
        .and(query_param("crc32", format!("{:08x}", printer_link::duet::crc32(b"G28\n"))))
        .and(body_string_contains("G28"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"err": 0})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/rr_gcode"))
        .and(query_param("gcode", "M32 \"0:/gcodes/kostka 20mm.gcode\""))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"buff": 200})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/rr_gcode"))
        .and(query_param("gcode", "M25"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"buff": 200})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/rr_gcode"))
        .and(query_param("gcode", "M115"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"buff": 200})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/rr_reply"))
        .respond_with(ResponseTemplate::new(200).set_body_string("FIRMWARE_NAME: RepRapFirmware for Duet 3\n"))
        .up_to_n_times(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/rr_reply"))
        .respond_with(ResponseTemplate::new(200).set_body_string(""))
        .mount(&s)
        .await;

    let p = printer(Kind::Duet, &s, None, Some("tajne"));
    let st = p.status().await.unwrap();
    assert_eq!(st.state, State::Printing);
    assert_eq!(st.file.as_deref(), Some("kostka.gcode"));
    assert_eq!(st.progress, Some(0.25));
    assert_eq!(st.remaining_s, Some(900.0));
    assert_eq!(st.nozzle.unwrap().target, 215.0);
    assert_eq!(st.bed.unwrap().actual, 60.2);
    p.upload("kostka 20mm.gcode", b"G28\n".to_vec(), true).await.unwrap();
    p.command(Command::Pause).await.unwrap();
    p.gcode("M115").await.unwrap();
    let log = p.console_log(0.0).await.unwrap();
    assert!(log.iter().any(|l| l.command && l.text == "M115"));
    let reply = log.iter().find(|l| !l.command).expect("odpowiedź drukarki");
    assert!(reply.text.contains("RepRapFirmware"));
    assert!(p.console_log(reply.time).await.unwrap().is_empty());

    let wrong = printer(Kind::Duet, &s, None, Some("zle"));
    assert!(matches!(wrong.info().await, Err(Error::Unauthorized)));
}

/// Duet z SBC (DSF): `rr_connect` nie istnieje → REST `/machine/*`.
#[tokio::test]
async fn duet_sbc_status_upload_and_files() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/machine/connect"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"sessionKey": "abc"})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/machine/status"))
        .and(header("X-Session-Key", "abc"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "boards": [{"firmwareName": "RepRapFirmware", "firmwareVersion": "3.5.2", "name": "Duet 3 MB6HC"}],
            "state": {"status": "paused"},
            "heat": {"bedHeaters": [0], "heaters": [{"current": 25.0, "active": 0.0, "state": "off"},
                                                    {"current": 180.0, "active": 200.0, "state": "active"}]},
            "job": {"file": {"fileName": "0:/gcodes/a.gcode", "size": 100}, "filePosition": 50},
            "move": {"axes": [{"letter": "X", "userPosition": 1.0, "homed": true}]}
        })))
        .mount(&s)
        .await;
    Mock::given(method("PUT"))
        .and(path("/machine/file/0%3A%2Fgcodes%2Fa.gcode"))
        .and(body_string_contains("G28"))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/machine/code"))
        .and(body_string_contains("M0"))
        .respond_with(ResponseTemplate::new(200).set_body_string(""))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/machine/directory/0%3A%2Fgcodes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"type": "f", "name": "stary.gcode", "size": 10, "lastModified": "2024-01-01T10:00:00"},
            {"type": "f", "name": "nowy.gcode", "size": 20, "lastModified": "2024-06-01T10:00:00"},
            {"type": "f", "name": "notatka.txt", "size": 5, "lastModified": "2024-06-02T10:00:00"}
        ])))
        .mount(&s)
        .await;

    let p = printer(Kind::Duet, &s, None, None);
    let st = p.status().await.unwrap();
    assert_eq!(st.state, State::Paused);
    assert_eq!(st.progress, Some(0.5));
    assert_eq!(st.bed.unwrap().target, 0.0);
    p.upload("a.gcode", b"G28\n".to_vec(), false).await.unwrap();
    // Wstrzymany wydruk: anulowanie samym M0.
    p.command(Command::Cancel).await.unwrap();
    let files = p.files().await.unwrap();
    assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["nowy.gcode", "stary.gcode"]);
}

#[tokio::test]
async fn repetier_status_upload_and_control() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/printer/list"))
        .and(header("x-api-key", "KLUCZ"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [
            {"slug": "Prusa_i3", "name": "Prusa i3", "online": 1}
        ]})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/printer/api/Prusa_i3"))
        .and(query_param("a", "listPrinter"))
        .and(header("x-api-key", "KLUCZ"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"slug": "Prusa_i3", "name": "Prusa i3", "online": 1, "job": "kostka.gcode", "done": 25.0,
             "paused": false, "printTime": 2400.0, "printedTimeComp": 600.0}
        ])))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/printer/api/Prusa_i3"))
        .and(query_param("a", "stateList"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"Prusa_i3": {
            "activeExtruder": 0, "extruder": [{"tempRead": 209.5, "tempSet": 210.0, "output": 80}],
            "heatedBeds": [{"tempRead": 59.0, "tempSet": 60.0, "output": 30}],
            "x": 10.0, "y": 20.0, "z": 1.2, "speedMultiply": 100, "flowMultiply": 95, "layer": 6,
            "fanOn": true, "fanVoltage": 255, "hasXHome": true, "hasYHome": true, "hasZHome": false
        }})))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/printer/job/Prusa_i3"))
        .and(query_param("a", "upload"))
        .and(header("x-api-key", "KLUCZ"))
        .and(body_string_contains("name=\"filename\""))
        .and(body_string_contains("G28"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/printer/api/Prusa_i3"))
        .and(query_param("a", "send"))
        .and(query_param("data", r#"{"cmd":"@pause"}"#))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/printer/api/Prusa_i3"))
        .and(query_param("a", "send"))
        .and(query_param("data", r#"{"cmd":"G28"}"#))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/printer/api/Prusa_i3"))
        .and(query_param("a", "stopJob"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&s)
        .await;

    let p = printer(Kind::Repetier, &s, None, Some("KLUCZ"));
    let st = p.status().await.unwrap();
    assert_eq!(st.state, State::Printing);
    assert_eq!(st.file.as_deref(), Some("kostka.gcode"));
    assert_eq!(st.progress, Some(0.25));
    assert_eq!(st.remaining_s, Some(1800.0));
    assert_eq!(st.nozzle.unwrap().target, 210.0);
    assert_eq!(st.bed.unwrap().actual, 59.0);
    assert_eq!(st.flow_factor, Some(0.95));
    assert_eq!(st.homed.as_deref(), Some("xy"));
    p.upload("kostka.gcode", b"G28\n".to_vec(), true).await.unwrap();
    p.command(Command::Pause).await.unwrap();
    p.gcode("G28\n").await.unwrap();
    p.command(Command::Cancel).await.unwrap();
}

#[tokio::test]
async fn repetier_explicit_slug_and_bad_key() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/printer/api/drugi"))
        .and(query_param("a", "listModels"))
        .and(header("x-api-key", "KLUCZ"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [
            {"id": 3, "name": "stary", "created": 1_600_000_000_000.0_f64, "length": 100, "printTime": 60.0},
            {"id": 9, "name": "nowy", "created": 1_700_000_000_000.0_f64, "length": 200}
        ]})))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/printer/api/drugi"))
        .and(query_param("a", "copyModel"))
        .and(query_param_contains("data", r#""id":9"#))
        .and(query_param_contains("data", r#""autostart":true"#))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/printer/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"name": "Repetier-Server", "version": "1.4.0"})))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/printer/api/drugi"))
        .and(query_param("a", "listPrinter"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"error": "Authorization required"})))
        .mount(&s)
        .await;

    let p = printer(Kind::Repetier, &s, Some("drugi"), Some("KLUCZ"));
    let files = p.files().await.unwrap();
    assert_eq!(files[0].path, "nowy");
    assert_eq!(files[0].modified, 1_700_000_000.0);
    assert_eq!(files[1].estimated_s, Some(60.0));
    p.start_file("nowy").await.unwrap();
    assert!(matches!(p.info().await, Err(Error::Unauthorized)));
}
