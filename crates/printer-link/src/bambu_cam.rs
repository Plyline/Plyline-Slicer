// SPDX-License-Identifier: AGPL-3.0-or-later
//! Kamera Bambu Lab P1/A1: kolejne klatki JPEG przez TLS na porcie 6000.
//!
//! Po połączeniu klient wysyła 80-bajtowy pakiet logowania (`0x40`, `0x3000`, dwa zera,
//! użytkownik `bblp` i kod dostępu, każde dopełnione do 32 bajtów); drukarka odpowiada
//! klatkami: 16-bajtowy nagłówek (długość JPEG – u32 LE na początku) i dane JPEG.
//!
//! Klatki trafiają do lokalnego serwera HTTP na `127.0.0.1` (losowy port), który podaje
//! ostatnie zdjęcie (`/snap/<klucz>`) i strumień MJPEG (`/stream/<klucz>`) – podgląd kamery
//! w aplikacji działa wtedy tak jak dla innych drukarek. Połączenie z kamerą jest otwarte
//! tylko wtedy, gdy ktoś ogląda obraz (drukarka obsługuje niewielu widzów naraz).
//!
//! X1 i H2D wysyłają obraz przez RTSPS (H.264, port 322) – tego program nie dekoduje.

use crate::{Error, Result, Webcam};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

pub const CAMERA_PORT: u16 = 6000;
/// Bez widzów przez tyle czasu – rozłącz kamerę.
const IDLE: Duration = Duration::from_secs(15);

type Frame = Option<Arc<Vec<u8>>>;

/// Pakiet logowania do kamery.
pub fn auth_packet(user: &str, code: &str) -> [u8; 80] {
    let mut p = [0u8; 80];
    p[0..4].copy_from_slice(&0x40u32.to_le_bytes());
    p[4..8].copy_from_slice(&0x3000u32.to_le_bytes());
    for (at, src) in [(16, user), (48, code)] {
        let b = src.as_bytes();
        let n = b.len().min(32);
        p[at..at + n].copy_from_slice(&b[..n]);
    }
    p
}

/// Wspólny stan jednej kamery: ostatnia klatka i czas ostatniego oglądania.
struct Feed {
    frames: watch::Receiver<Frame>,
    /// Milisekundy od startu serwera; 0 = nikt nie oglądał.
    last_view: Arc<AtomicU64>,
}

struct Server {
    port: u16,
    started: Instant,
    feeds: Mutex<HashMap<String, Feed>>,
}

fn server() -> &'static OnceLock<Arc<Server>> {
    static S: OnceLock<Arc<Server>> = OnceLock::new();
    &S
}

async fn ensure_server() -> Result<Arc<Server>> {
    if let Some(s) = server().get() {
        return Ok(s.clone());
    }
    let l = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| Error::Protocol(i18n::tr!("camera server: {err}", err = e)))?;
    let port = l.local_addr().map_err(|e| Error::Protocol(e.to_string()))?.port();
    let s = Arc::new(Server { port, started: Instant::now(), feeds: Mutex::new(HashMap::new()) });
    if server().set(s.clone()).is_err() {
        // Inny wątek był szybszy – jego serwer zostaje.
        return Ok(server().get().expect("serwer").clone());
    }
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = l.accept().await else { continue };
            tokio::spawn(serve(tcp));
        }
    });
    Ok(s)
}

async fn serve(mut tcp: TcpStream) {
    let Some(s) = server().get().cloned() else { return };
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match tokio::time::timeout(Duration::from_secs(5), tcp.read(&mut chunk)).await {
            Ok(Ok(n)) if n > 0 => buf.extend_from_slice(&chunk[..n]),
            _ => return,
        }
        if buf.len() > 8192 {
            return;
        }
    }
    let head = String::from_utf8_lossy(&buf);
    let path = head.split_whitespace().nth(1).unwrap_or("").split('?').next().unwrap_or("").to_string();
    let (kind, key) = path.trim_start_matches('/').split_once('/').unwrap_or(("", ""));
    let feed = {
        let feeds = s.feeds.lock().unwrap();
        feeds.get(key).map(|f| (f.frames.clone(), f.last_view.clone()))
    };
    let Some((mut rx, last)) = feed else {
        let _ = tcp.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        return;
    };
    let touch = |last: &AtomicU64| last.store(s.started.elapsed().as_millis() as u64 + 1, Ordering::Relaxed);
    touch(&last);
    // Pierwsza klatka może jeszcze nie dotrzeć (łączenie z drukarką) – chwila czekania.
    let first = async {
        loop {
            if let Some(f) = rx.borrow_and_update().clone() {
                return Some(f);
            }
            if rx.changed().await.is_err() {
                return None;
            }
        }
    };
    let Ok(Some(frame)) = tokio::time::timeout(Duration::from_secs(8), first).await else {
        let _ =
            tcp.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        return;
    };
    let cors = "Access-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nConnection: close\r\n";
    match kind {
        "snap" => {
            let h =
                format!("HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n{cors}\r\n", frame.len());
            let _ = tcp.write_all(h.as_bytes()).await;
            let _ = tcp.write_all(&frame).await;
        }
        "stream" => {
            let h =
                format!("HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=klatka\r\n{cors}\r\n");
            if tcp.write_all(h.as_bytes()).await.is_err() {
                return;
            }
            let mut frame = frame;
            loop {
                touch(&last);
                let part = format!("--klatka\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", frame.len());
                if tcp.write_all(part.as_bytes()).await.is_err()
                    || tcp.write_all(&frame).await.is_err()
                    || tcp.write_all(b"\r\n").await.is_err()
                {
                    return;
                }
                if rx.changed().await.is_err() {
                    return;
                }
                match rx.borrow_and_update().clone() {
                    Some(f) => frame = f,
                    None => return,
                }
            }
        }
        _ => {
            let _ = tcp.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        }
    }
}

/// Kamera jednej drukarki – zadanie w tle zamykane razem z [`crate::Printer`].
pub(crate) struct Camera {
    key: String,
    task: tokio::task::JoinHandle<()>,
    port: u16,
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.task.abort();
        if let Some(s) = server().get() {
            s.feeds.lock().unwrap().remove(&self.key);
        }
    }
}

async fn read_frames(
    host: &str,
    port: u16,
    code: &str,
    tx: &watch::Sender<Frame>,
    last: &AtomicU64,
    started: Instant,
) -> Result<()> {
    let mut s = crate::bambu::connect_tls(host, port).await?;
    let io =
        |e: std::io::Error| Error::Connect(i18n::tr!("camera {addr}", addr = format!("{host}:{port}")), e.to_string());
    s.write_all(&auth_packet("bblp", code)).await.map_err(io)?;
    loop {
        let mut head = [0u8; 16];
        tokio::time::timeout(Duration::from_secs(10), s.read_exact(&mut head))
            .await
            .map_err(|_| Error::Protocol(i18n::tr!("the camera is not sending images – check the access code")))?
            .map_err(io)?;
        let len = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        if len == 0 || len > 8 << 20 {
            return Err(Error::Protocol(i18n::tr!("camera: invalid frame length {len}", len = len)));
        }
        let mut jpeg = vec![0u8; len];
        s.read_exact(&mut jpeg).await.map_err(io)?;
        if jpeg.starts_with(&[0xFF, 0xD8]) {
            tx.send_replace(Some(Arc::new(jpeg)));
        }
        let seen = last.load(Ordering::Relaxed);
        if seen == 0 || started.elapsed().as_millis() as u64 > seen + IDLE.as_millis() as u64 {
            return Ok(()); // nikt nie ogląda
        }
    }
}

fn start(host: String, port: u16, code: String, srv: &Arc<Server>) -> Camera {
    let key = format!("{:016x}", rand::random::<u64>());
    let (tx, rx) = watch::channel(None);
    let last = Arc::new(AtomicU64::new(0));
    srv.feeds.lock().unwrap().insert(key.clone(), Feed { frames: rx, last_view: last.clone() });
    let started = srv.started;
    let task = tokio::spawn(async move {
        loop {
            // Czekaj na widza.
            loop {
                let seen = last.load(Ordering::Relaxed);
                if seen != 0 && (started.elapsed().as_millis() as u64) < seen + IDLE.as_millis() as u64 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            if read_frames(&host, port, &code, &tx, &last, started).await.is_err() {
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        }
    });
    Camera { key, task, port: srv.port }
}

pub async fn webcams(p: &crate::Printer) -> Result<Vec<Webcam>> {
    let code = p.conn.secret.clone().filter(|s| !s.is_empty()).ok_or(Error::Unauthorized)?;
    let (host, _) = crate::bambu::split_host(&p.conn.host, crate::bambu::MQTT_PORT);
    let port = p.camera_port.unwrap_or(CAMERA_PORT);
    let existing = p.bambu_cam.lock().unwrap().as_ref().map(|c| (c.key.clone(), c.port));
    let (key, srv_port) = match existing {
        Some(k) => k,
        None => {
            // Czy kamera P1/A1 jest dostępna? X1/H2D nie mają portu 6000.
            let ok = tokio::time::timeout(Duration::from_secs(3), TcpStream::connect((host.as_str(), port))).await;
            if !matches!(ok, Ok(Ok(_))) {
                return Err(Error::Protocol(i18n::tr!(
                    "no camera on port {port}: X1 and H2D stream video over RTSPS, which this program cannot display – open rtsps://bblp:<access code>@{host}:322/streaming/live/1 e.g. in VLC (enable “LAN Only Liveview” on the printer)",
                    port = port,
                    host = host
                )));
            }
            let srv = ensure_server().await?;
            let cam = start(host.clone(), port, code, &srv);
            let k = (cam.key.clone(), cam.port);
            *p.bambu_cam.lock().unwrap() = Some(cam);
            k
        }
    };
    let base = format!("http://127.0.0.1:{srv_port}");
    Ok(vec![Webcam {
        name: i18n::tr!("camera"),
        stream_url: Some(format!("{base}/stream/{key}")),
        snapshot_url: Some(format!("{base}/snap/{key}")),
        flip_h: false,
        flip_v: false,
        rotation: 0,
    }])
}

#[cfg(test)]
mod tests {
    #[test]
    fn auth_layout() {
        let p = super::auth_packet("bblp", "12345678");
        assert_eq!(&p[0..8], &[0x40, 0, 0, 0, 0, 0x30, 0, 0]);
        assert_eq!(&p[8..16], &[0; 8]);
        assert_eq!(&p[16..20], b"bblp");
        assert_eq!(&p[48..56], b"12345678");
        assert!(p[56..].iter().all(|&b| b == 0));
    }
}
