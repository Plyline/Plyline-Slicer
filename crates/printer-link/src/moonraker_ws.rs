// SPDX-License-Identifier: AGPL-3.0-or-later
//! Moonraker: status przez WebSocket (JSON-RPC 2.0 na `ws://<host>:<port>/websocket`).
//!
//! Po połączeniu klient przedstawia się (`server.connection.identify`, z kluczem API, jeśli
//! jest), pobiera listę obiektów Klippera (`printer.objects.list` – czujniki temperatury)
//! i subskrybuje te same obiekty, które odpytuje wersja HTTP (`printer.objects.subscribe`).
//! Odpowiedź to pełny stan, potem `notify_status_update` przysyła tylko zmiany – są
//! scalane w jeden stan. Po restarcie Klippera (`notify_klippy_ready`) subskrypcja jest
//! ponawiana; po zerwaniu połączenia – ponowne łączenie z rosnącą przerwą.
//!
//! Gdy WebSocket nie działa (stary Moonraker, proxy bez WebSocketów, `https://`, Klipper
//! niegotowy), [`Session::snapshot`] zwraca `None` i status czytany jest przez HTTP.

use crate::bambu::merge;
use crate::{Error, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

/// Subskrybowane obiekty Klippera: te same co w zapytaniu HTTP, plus czujniki temperatury.
pub(crate) fn subscription(sensors: &[String]) -> Value {
    let mut o = json!({
        "print_stats": null, "virtual_sdcard": null, "extruder": null, "heater_bed": null,
        "display_status": null, "webhooks": null,
        "toolhead": ["position", "homed_axes"],
        "gcode_move": ["speed_factor", "extrude_factor"],
        "fan": ["speed"],
    });
    for s in sensors {
        o[s.as_str()] = Value::Null;
    }
    o
}

/// Adres WebSocketu z adresu bazowego HTTP (`http://host:7125` → `ws://host:7125/websocket`).
pub(crate) fn ws_url(base: &str) -> String {
    let rest = base
        .strip_prefix("https://")
        .map(|r| ("wss://", r))
        .or_else(|| base.strip_prefix("http://").map(|r| ("ws://", r)));
    match rest {
        Some((scheme, r)) => format!("{scheme}{}/websocket", r.trim_end_matches('/')),
        None => format!("ws://{}/websocket", base.trim_end_matches('/')),
    }
}

#[derive(Default)]
struct Shared {
    /// Scalony stan obiektów Klippera (jak `result.status` zapytania HTTP).
    status: Value,
    sensors: Vec<String>,
    /// Subskrypcja działa: połączenie otwarte, Klipper gotowy, pełny stan odebrany.
    live: bool,
    /// Pierwsza próba połączenia już się rozstrzygnęła (wtedy nie ma na co czekać).
    settled: bool,
    error: Option<String>,
}

/// Stałe połączenie WebSocket z Moonrakerem, zamykane razem z [`crate::Printer`].
pub(crate) struct Session {
    shared: Arc<Mutex<Shared>>,
    changed: Arc<Notify>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Session {
    pub(crate) fn start(url: String, api_key: Option<String>) -> Session {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let changed = Arc::new(Notify::new());
        let task = tokio::spawn(run(url, api_key, shared.clone(), changed.clone()));
        Session { shared, changed, task }
    }

    /// Bieżący stan i lista czujników, jeśli subskrypcja działa. Przy pierwszym łączeniu
    /// czeka na wynik najwyżej `wait`; potem odpowiada od razu.
    pub(crate) async fn snapshot(&self, wait: Duration) -> Option<(Value, Vec<String>)> {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let notified = self.changed.notified();
            {
                let s = self.shared.lock().unwrap();
                if s.live {
                    return Some((s.status.clone(), s.sensors.clone()));
                }
                if s.settled {
                    return None;
                }
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return None;
            }
        }
    }
}

async fn run(url: String, api_key: Option<String>, shared: Arc<Mutex<Shared>>, changed: Arc<Notify>) {
    let mut backoff = 1u64;
    loop {
        let started = Instant::now();
        let r = connection(&url, api_key.as_deref(), &shared, &changed).await;
        {
            let mut s = shared.lock().unwrap();
            s.live = false;
            s.settled = true;
            s.error = Some(match r {
                Ok(()) => i18n::tr!("connection closed"),
                Err(e) => e.to_string(),
            });
        }
        changed.notify_waiters();
        // Połączenie działało dłuższą chwilę – zacznij od krótkiej przerwy.
        if started.elapsed() > Duration::from_secs(60) {
            backoff = 1;
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(60);
    }
}

/// Do czego służyło zapytanie o danym `id`.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Call {
    Identify,
    List,
    Subscribe,
}

/// Zapytania JSON-RPC czekające na odpowiedź.
#[derive(Default)]
struct Rpc {
    next: u64,
    calls: HashMap<u64, Call>,
}

impl Rpc {
    fn call(&mut self, call: Call, method: &str, params: Value) -> Message {
        self.next += 1;
        self.calls.insert(self.next, call);
        Message::Text(json!({"jsonrpc": "2.0", "method": method, "params": params, "id": self.next}).to_string().into())
    }
}

fn is_sensor(name: &str) -> bool {
    ["temperature_sensor ", "temperature_fan ", "heater_generic "].iter().any(|p| name.starts_with(p))
}

async fn connection(
    url: &str,
    api_key: Option<&str>,
    shared: &Arc<Mutex<Shared>>,
    changed: &Arc<Notify>,
) -> Result<()> {
    let err = |e: String| Error::Connect(crate::short_host(url), e);
    let mut req = url.into_client_request().map_err(|e| err(e.to_string()))?;
    if let Some(k) = api_key.filter(|k| !k.is_empty()) {
        req.headers_mut().insert("X-Api-Key", HeaderValue::from_str(k).map_err(|e| err(e.to_string()))?);
    }
    let (ws, _) = tokio::time::timeout(Duration::from_secs(5), tokio_tungstenite::connect_async(req))
        .await
        .map_err(|_| err(i18n::tr!("timed out")))?
        .map_err(|e| err(e.to_string()))?;
    let (mut tx, mut rd) = ws.split();
    let mut rpc = Rpc::default();
    let mut identify = json!({
        "client_name": "Plyline Slicer",
        "version": env!("CARGO_PKG_VERSION"),
        "type": "other",
        "url": "https://github.com/Plyline/Plyline-Slicer",
    });
    if let Some(k) = api_key.filter(|k| !k.is_empty()) {
        identify["api_key"] = json!(k);
    }
    tx.send(rpc.call(Call::Identify, "server.connection.identify", identify)).await.map_err(|e| err(e.to_string()))?;
    tx.send(rpc.call(Call::List, "printer.objects.list", json!({}))).await.map_err(|e| err(e.to_string()))?;
    shared.lock().unwrap().error = None;

    let mut ping = tokio::time::interval(Duration::from_secs(20));
    let mut last_rx = Instant::now();
    loop {
        tokio::select! {
            m = rd.next() => {
                let m = m.ok_or_else(|| err(i18n::tr!("connection closed")))?.map_err(|e| err(e.to_string()))?;
                last_rx = Instant::now();
                let text = match m {
                    Message::Text(t) => t.to_string(),
                    Message::Close(_) => return Err(err(i18n::tr!("the printer closed the connection"))),
                    _ => continue,
                };
                let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                if let Some(id) = v["id"].as_u64() {
                    let Some(call) = rpc.calls.remove(&id) else { continue };
                    match (call, v.get("error")) {
                        (Call::Identify, _) => {}
                        (Call::List, Some(_)) | (Call::Subscribe, Some(_)) => {
                            // Klipper niegotowy – status przez HTTP do `notify_klippy_ready`.
                            shared.lock().unwrap().live = false;
                            settle(shared, changed);
                        }
                        (Call::List, None) => {
                            let sensors: Vec<String> = v["result"]["objects"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|o| o.as_str())
                                .filter(|o| is_sensor(o))
                                .map(str::to_string)
                                .collect();
                            let objects = subscription(&sensors);
                            shared.lock().unwrap().sensors = sensors;
                            tx.send(rpc.call(Call::Subscribe, "printer.objects.subscribe", json!({"objects": objects})))
                                .await
                                .map_err(|e| err(e.to_string()))?;
                        }
                        (Call::Subscribe, None) => {
                            let mut s = shared.lock().unwrap();
                            s.status = v["result"]["status"].clone();
                            s.live = s.status.is_object();
                            drop(s);
                            settle(shared, changed);
                        }
                    }
                    continue;
                }
                match v["method"].as_str() {
                    Some("notify_status_update") => {
                        let Some(delta) = v["params"].get(0).cloned() else { continue };
                        let mut s = shared.lock().unwrap();
                        if s.live {
                            merge(&mut s.status, delta);
                            drop(s);
                            changed.notify_waiters();
                        }
                    }
                    Some("notify_klippy_ready") => {
                        tx.send(rpc.call(Call::List, "printer.objects.list", json!({})))
                            .await
                            .map_err(|e| err(e.to_string()))?;
                    }
                    Some("notify_klippy_shutdown") | Some("notify_klippy_disconnected") => {
                        shared.lock().unwrap().live = false;
                        changed.notify_waiters();
                    }
                    _ => {}
                }
            }
            _ = ping.tick() => {
                if last_rx.elapsed() > Duration::from_secs(60) {
                    return Err(err(i18n::tr!("the printer stopped responding")));
                }
                tx.send(Message::Ping(Vec::new().into())).await.map_err(|e| err(e.to_string()))?;
            }
        }
    }
}

fn settle(shared: &Arc<Mutex<Shared>>, changed: &Arc<Notify>) {
    shared.lock().unwrap().settled = true;
    changed.notify_waiters();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_and_objects() {
        assert_eq!(ws_url("http://192.168.1.5:7125"), "ws://192.168.1.5:7125/websocket");
        assert_eq!(ws_url("https://k1.example/"), "wss://k1.example/websocket");
        let o = subscription(&["temperature_sensor chamber".into()]);
        assert_eq!(o["toolhead"], json!(["position", "homed_axes"]));
        assert_eq!(o["fan"], json!(["speed"]));
        assert!(o["print_stats"].is_null() && o.as_object().unwrap().contains_key("temperature_sensor chamber"));
    }
}
