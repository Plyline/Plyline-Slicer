// SPDX-License-Identifier: AGPL-3.0-or-later
//! Creality OS na atrapach: WebSocket 9999 (stan, polecenia) i HTTP `/upload/`.

use futures_util::{SinkExt, StreamExt};
use printer_link::{Command, Connection, Kind, Printer, State};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Drukarka: po połączeniu pełny stan, potem zmiana; polecenia `set` trafiają do testu.
async fn printer_ws(listener: TcpListener, commands: mpsc::UnboundedSender<Value>) {
    let (tcp, _) = listener.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
    let full = json!({"model": "K1 Max", "modelVersion": "printer hw ver:;printer sw ver:1.3.3.5;DWIN hw ver:;",
        "state": 1, "printProgress": 20, "nozzleTemp": "210.0", "targetNozzleTemp": 210, "bedTemp0": "60.0",
        "targetBedTemp0": 60, "printFileName": "/usr/data/printer_data/gcodes/stary.gcode", "layer": 5,
        "TotalLayer": 50, "printJobTime": 100, "printLeftTime": 400});
    ws.send(Message::Text(full.to_string().into())).await.unwrap();
    ws.send(Message::Text(json!({"printProgress": 21}).to_string().into())).await.unwrap();
    while let Some(Ok(m)) = ws.next().await {
        if let Message::Text(t) = m {
            let v: Value = serde_json::from_str(&t).unwrap();
            if v["ModeCode"] == "heart_beat" {
                ws.send(Message::Text("ok".into())).await.unwrap();
            } else if v["method"] == "set" {
                commands.send(v["params"].clone()).unwrap();
            }
        }
    }
}

#[tokio::test]
async fn creality_status_commands_and_upload() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_port = l.local_addr().unwrap().port();
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(printer_ws(l, tx));
    let http = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/upload/wie%C5%BCa%201.gcode"))
        .and(body_string_contains("name=\"file\""))
        .and(body_string_contains("G28"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"code": 200})))
        .expect(1)
        .mount(&http)
        .await;

    let p = Printer::new(Connection {
        kind: Kind::Creality,
        host: format!("127.0.0.1:{ws_port}"),
        user: None,
        secret: None,
    })
    .with_file_port(http.address().port());

    let info = p.info().await.unwrap();
    assert_eq!(info.description, "K1 Max (Creality OS), firmware 1.3.3.5");
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let st = p.status().await.unwrap();
    assert_eq!(st.state, State::Printing);
    assert_eq!(st.progress, Some(0.21));
    assert_eq!(st.remaining_s, Some(400.0));
    assert_eq!(st.file.as_deref(), Some("stary.gcode"));

    p.command(Command::Pause).await.unwrap();
    assert_eq!(rx.recv().await.unwrap(), json!({"pause": 1}));
    p.command(Command::Cancel).await.unwrap();
    assert_eq!(rx.recv().await.unwrap(), json!({"stop": 1}));
    p.gcode("G28\nM104 S200").await.unwrap();
    assert_eq!(rx.recv().await.unwrap(), json!({"gcodeCmd": "G28"}));
    assert_eq!(rx.recv().await.unwrap(), json!({"gcodeCmd": "M104 S200"}));

    p.upload("wieża 1.gcode", b"G28\n".to_vec(), true).await.unwrap();
    assert_eq!(
        rx.recv().await.unwrap(),
        json!({"opGcodeFile": "printprt:/usr/data/printer_data/gcodes/wieża 1.gcode"})
    );
    let cams = p.webcams().await.unwrap();
    assert_eq!(cams[0].stream_url.as_deref(), Some("http://127.0.0.1:8080/?action=stream"));
}
