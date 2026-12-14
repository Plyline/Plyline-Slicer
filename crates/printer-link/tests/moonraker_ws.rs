// SPDX-License-Identifier: AGPL-3.0-or-later
//! Moonraker na atrapie: status przez WebSocket (`printer.objects.subscribe` i
//! `notify_status_update`), ponowne łączenie oraz zapasowe odpytywanie HTTP – na tym samym
//! porcie, jak w prawdziwym Moonrakerze.

use futures_util::{SinkExt, StreamExt};
use printer_link::{Connection, Kind, Printer, State, Status};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};

const KEY: &str = "tajny-klucz";

/// Polecenia testu dla otwartego połączenia WebSocket.
enum Ctrl {
    Notify(Value),
    Close,
}

#[derive(Default)]
struct Mock {
    /// Czy przyjmować WebSocket (inaczej 404 jak proxy bez WebSocketów).
    ws_on: AtomicBool,
    http_queries: AtomicUsize,
    ws_connections: AtomicUsize,
    subscribed: Mutex<Vec<Value>>,
    identify: Mutex<Option<Value>>,
}

fn full_status() -> Value {
    json!({
        "webhooks": {"state": "ready", "state_message": "Printer is ready"},
        "print_stats": {"state": "printing", "filename": "ws.gcode", "print_duration": 100.0, "message": "",
            "info": {"current_layer": 3, "total_layer": 50}},
        "virtual_sdcard": {"progress": 0.1},
        "display_status": {"progress": 0.1},
        "extruder": {"temperature": 200.0, "target": 210.0},
        "heater_bed": {"temperature": 60.0, "target": 60.0},
        "toolhead": {"position": [10.0, 20.0, 0.6, 0.0], "homed_axes": "xyz"},
        "gcode_move": {"speed_factor": 1.0, "extrude_factor": 1.0},
        "fan": {"speed": 0.5},
        "temperature_sensor chamber": {"temperature": 35.0}
    })
}

async fn serve(l: TcpListener, mock: Arc<Mock>, ctrl: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Ctrl>>>) {
    loop {
        let Ok((tcp, _)) = l.accept().await else { return };
        let (mock, ctrl) = (mock.clone(), ctrl.clone());
        tokio::spawn(async move {
            // Zajrzyj w nagłówki: WebSocket czy zwykłe HTTP?
            let mut buf = vec![0u8; 4096];
            let head = loop {
                let n = tcp.peek(&mut buf).await.unwrap_or(0);
                let text = String::from_utf8_lossy(&buf[..n]).to_string();
                if text.contains("\r\n\r\n") || n == 0 {
                    break text.to_ascii_lowercase();
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            };
            if head.starts_with("get /websocket") && head.contains("upgrade: websocket") {
                websocket(tcp, mock, ctrl).await;
            } else {
                http(tcp, mock, &head).await;
            }
        });
    }
}

async fn http(mut tcp: TcpStream, mock: Arc<Mock>, head: &str) {
    let mut buf = vec![0u8; 4096];
    let _ = tcp.read(&mut buf).await;
    let body = if head.starts_with("get /printer/objects/query") {
        mock.http_queries.fetch_add(1, Ordering::SeqCst);
        json!({"result": {"status": {
            "webhooks": {"state": "shutdown", "state_message": "Klipper shutdown (HTTP)"},
            "print_stats": {"state": "standby", "filename": "http.gcode"}
        }}})
    } else if head.starts_with("get /printer/objects/list") {
        json!({"result": {"objects": ["webhooks", "print_stats"]}})
    } else {
        let _ = tcp.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        return;
    };
    let text = body.to_string();
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    let _ = tcp.write_all(resp.as_bytes()).await;
}

async fn websocket(mut tcp: TcpStream, mock: Arc<Mock>, ctrl: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Ctrl>>>) {
    if !mock.ws_on.load(Ordering::SeqCst) {
        let _ = tcp.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        return;
    }
    let check = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        assert_eq!(req.headers().get("X-Api-Key").and_then(|v| v.to_str().ok()), Some(KEY));
        Ok(resp)
    };
    let Ok(ws) = tokio_tungstenite::accept_hdr_async(tcp, check).await else { return };
    mock.ws_connections.fetch_add(1, Ordering::SeqCst);
    let (mut tx, mut rx) = ws.split();
    let mut ctrl = ctrl.lock().await;
    let send = |v: Value| Message::Text(v.to_string().into());
    loop {
        tokio::select! {
            m = rx.next() => {
                let Some(Ok(Message::Text(t))) = m else {
                    if matches!(m, Some(Ok(_))) { continue }
                    return;
                };
                let v: Value = serde_json::from_str(&t).unwrap();
                let id = v["id"].clone();
                let result = match v["method"].as_str().unwrap() {
                    "server.connection.identify" => {
                        *mock.identify.lock().unwrap() = Some(v["params"].clone());
                        json!({"connection_id": 1})
                    }
                    "printer.objects.list" => json!({"objects": ["webhooks", "print_stats", "extruder",
                        "temperature_sensor chamber", "gcode_macro START_PRINT"]}),
                    "printer.objects.subscribe" => {
                        mock.subscribed.lock().unwrap().push(v["params"]["objects"].clone());
                        json!({"eventtime": 1.0, "status": full_status()})
                    }
                    _ => json!({}),
                };
                tx.send(send(json!({"jsonrpc": "2.0", "result": result, "id": id}))).await.unwrap();
            }
            c = ctrl.recv() => match c {
                Some(Ctrl::Notify(v)) => tx.send(send(v)).await.unwrap(),
                Some(Ctrl::Close) | None => {
                    let _ = tx.send(Message::Close(None)).await;
                    return;
                }
            }
        }
    }
}

/// Czeka (do 15 s), aż status spełni warunek.
async fn until(p: &Printer, what: &str, f: impl Fn(&Status) -> bool) -> Status {
    for _ in 0..150 {
        if let Ok(s) = p.status().await
            && f(&s)
        {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what}: {:?}", p.status().await);
}

fn update(delta: Value) -> Ctrl {
    Ctrl::Notify(json!({"jsonrpc": "2.0", "method": "notify_status_update", "params": [delta, 2.0]}))
}

#[tokio::test]
async fn moonraker_status_over_websocket_with_http_fallback() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let mock = Arc::new(Mock::default());
    mock.ws_on.store(true, Ordering::SeqCst);
    let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
    tokio::spawn(serve(l, mock.clone(), Arc::new(tokio::sync::Mutex::new(ctrl_rx))));
    let p = Printer::new(Connection {
        kind: Kind::Moonraker,
        host: format!("127.0.0.1:{port}"),
        user: None,
        secret: Some(KEY.into()),
    });

    // Pełny stan z subskrypcji – bez odpytywania HTTP.
    let st = p.status().await.unwrap();
    assert_eq!(st.state, State::Printing);
    assert_eq!(st.file.as_deref(), Some("ws.gcode"));
    assert_eq!((st.layer, st.total_layers), (Some(3), Some(50)));
    assert_eq!(st.position, Some([10.0, 20.0, 0.6]));
    assert_eq!(st.sensors.len(), 1);
    assert_eq!(st.sensors[0].name, "chamber");
    assert_eq!(mock.http_queries.load(Ordering::SeqCst), 0);
    let sub = mock.subscribed.lock().unwrap()[0].clone();
    assert_eq!(sub["toolhead"], json!(["position", "homed_axes"]));
    assert_eq!(sub["gcode_move"], json!(["speed_factor", "extrude_factor"]));
    assert_eq!(sub["fan"], json!(["speed"]));
    assert!(sub["print_stats"].is_null() && sub.as_object().unwrap().contains_key("temperature_sensor chamber"));
    assert!(sub.get("gcode_macro START_PRINT").is_none());
    let id = mock.identify.lock().unwrap().clone().unwrap();
    assert_eq!(id["api_key"], KEY);

    // Zmiany scalane w stan (zagnieżdżone obiekty też).
    ctrl_tx
        .send(update(json!({"virtual_sdcard": {"progress": 0.5}, "print_stats": {"info": {"current_layer": 25}},
            "extruder": {"temperature": 209.5}})))
        .unwrap();
    let st = until(&p, "delta", |s| s.progress == Some(0.5)).await;
    assert_eq!((st.layer, st.total_layers), (Some(25), Some(50)));
    assert_eq!(st.nozzle.unwrap().actual, 209.5);
    assert_eq!(st.nozzle.unwrap().target, 210.0);
    assert_eq!(st.file.as_deref(), Some("ws.gcode"));

    // Klipper odłączony → status z HTTP; gotowy → ponowna subskrypcja.
    ctrl_tx.send(Ctrl::Notify(json!({"jsonrpc": "2.0", "method": "notify_klippy_disconnected"}))).unwrap();
    let st = until(&p, "HTTP po odłączeniu Klippera", |s| s.state == State::Error).await;
    assert_eq!(st.message.as_deref(), Some("Klipper shutdown (HTTP)"));
    ctrl_tx.send(Ctrl::Notify(json!({"jsonrpc": "2.0", "method": "notify_klippy_ready"}))).unwrap();
    until(&p, "ponowna subskrypcja", |s| s.state == State::Printing).await;
    assert_eq!(mock.subscribed.lock().unwrap().len(), 2);

    // Zerwane połączenie i WebSocket niedostępny → HTTP; potem ponowne połączenie.
    mock.ws_on.store(false, Ordering::SeqCst);
    let before = mock.http_queries.load(Ordering::SeqCst);
    ctrl_tx.send(Ctrl::Close).unwrap();
    until(&p, "HTTP po zerwaniu", |s| s.file.as_deref() == Some("http.gcode")).await;
    assert!(mock.http_queries.load(Ordering::SeqCst) > before);
    mock.ws_on.store(true, Ordering::SeqCst);
    until(&p, "ponowne połączenie", |s| s.file.as_deref() == Some("ws.gcode")).await;
    assert_eq!(mock.ws_connections.load(Ordering::SeqCst), 2);
}
