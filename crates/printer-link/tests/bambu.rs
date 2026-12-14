// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bambu Lab LAN na atrapach: broker MQTT i serwer FTPS przez TLS na localhost.

use printer_link::{Command, Connection, Error, Kind, Printer, State};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::{self, pki_types};

const SERIAL: &str = "01S00C123456789";
const CODE: &str = "12345678";

fn acceptor() -> TlsAcceptor {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let key = pki_types::PrivateKeyDer::Pkcs8(pki_types::PrivatePkcs8KeyDer::from(ck.key_pair.serialize_der()));
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![ck.cert.der().clone()], key)
        .unwrap();
    TlsAcceptor::from(Arc::new(cfg))
}

async fn read_packet<R: AsyncRead + Unpin>(r: &mut R) -> Option<(u8, Vec<u8>)> {
    let head = r.read_u8().await.ok()?;
    let (mut len, mut mult) = (0usize, 1usize);
    loop {
        let b = r.read_u8().await.ok()?;
        len += (b & 0x7F) as usize * mult;
        mult *= 128;
        if b & 0x80 == 0 {
            break;
        }
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).await.ok()?;
    Some((head, body))
}

fn publish(topic: &str, payload: &[u8]) -> Vec<u8> {
    let mut body = (topic.len() as u16).to_be_bytes().to_vec();
    body.extend_from_slice(topic.as_bytes());
    body.extend_from_slice(payload);
    let mut out = vec![0x30];
    let mut n = body.len();
    loop {
        let mut b = (n % 128) as u8;
        n /= 128;
        if n > 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            break;
        }
    }
    out.extend(body);
    out
}

/// Broker udający drukarkę: odpowiada na `pushall` stanem w dwóch częściach (pełny
/// raport + zmiana, jak P1), polecenia `print` przekazuje do testu.
async fn broker(listener: TcpListener, commands: mpsc::UnboundedSender<Value>) {
    let tls = acceptor();
    loop {
        let Ok((tcp, _)) = listener.accept().await else { return };
        let tls = tls.clone();
        let commands = commands.clone();
        tokio::spawn(async move {
            let Ok(mut s) = tls.accept(tcp).await else { return };
            let Some((0x10, connect)) = read_packet(&mut s).await else { return };
            let ok = connect.ends_with(CODE.as_bytes()) && connect.windows(4).any(|w| w == b"bblp");
            s.write_all(&[0x20, 2, 0, if ok { 0 } else { 5 }]).await.unwrap();
            if !ok {
                return;
            }
            let report = format!("device/{SERIAL}/report");
            while let Some((head, body)) = read_packet(&mut s).await {
                match head >> 4 {
                    8 => {
                        let topic_len = u16::from_be_bytes([body[2], body[3]]) as usize;
                        assert_eq!(&body[4..4 + topic_len], report.as_bytes());
                        s.write_all(&[0x90, 3, body[0], body[1], 0]).await.unwrap();
                    }
                    3 => {
                        let n = u16::from_be_bytes([body[0], body[1]]) as usize;
                        assert_eq!(&body[2..2 + n], format!("device/{SERIAL}/request").as_bytes());
                        let v: Value = serde_json::from_slice(&body[2 + n..]).unwrap();
                        if v["pushing"]["command"] == "pushall" {
                            let full = json!({"print": {"gcode_state": "RUNNING", "mc_percent": 49,
                                "nozzle_temper": 220.0, "nozzle_target_temper": 220, "bed_temper": 55.0,
                                "bed_target_temper": 55, "layer_num": 10, "total_layer_num": 20,
                                "mc_remaining_time": 15, "subtask_name": "kostka"}});
                            s.write_all(&publish(&report, full.to_string().as_bytes())).await.unwrap();
                            let delta = json!({"print": {"mc_percent": 50}});
                            s.write_all(&publish(&report, delta.to_string().as_bytes())).await.unwrap();
                        } else if v["info"]["command"] == "get_version" {
                            let info = json!({"info": {"command": "get_version",
                                "module": [{"name": "ota", "sw_ver": "01.08.00.00"}]}});
                            s.write_all(&publish(&report, info.to_string().as_bytes())).await.unwrap();
                        } else if v.get("print").is_some() {
                            commands.send(v).unwrap();
                        }
                    }
                    12 => s.write_all(&[0xD0, 0]).await.unwrap(),
                    _ => {}
                }
            }
        });
    }
}

/// Serwer FTPS z niejawnym TLS: przyjmuje jeden plik.
async fn ftps(listener: TcpListener, files: mpsc::UnboundedSender<(String, Vec<u8>)>) {
    let tls = acceptor();
    let (tcp, _) = listener.accept().await.unwrap();
    let s = tls.accept(tcp).await.unwrap();
    let (rd, mut wr) = tokio::io::split(s);
    let mut rd = BufReader::new(rd);
    async fn say<W: AsyncWrite + Unpin>(w: &mut W, l: &str) {
        w.write_all(format!("{l}\r\n").as_bytes()).await.unwrap();
    }
    say(&mut wr, "220-Witaj\r\n220 Bambu FTP").await;
    let mut data_listener = None;
    let mut line = String::new();
    while {
        line.clear();
        rd.read_line(&mut line).await.unwrap() > 0
    } {
        let cmd = line.trim_end();
        let (verb, arg) = cmd.split_once(' ').unwrap_or((cmd, ""));
        match verb {
            "USER" => say(&mut wr, if arg == "bblp" { "331 Hasło" } else { "530 Nie" }).await,
            "PASS" => say(&mut wr, if arg == CODE { "230 OK" } else { "530 Login incorrect." }).await,
            "PBSZ" | "PROT" | "TYPE" => say(&mut wr, "200 OK").await,
            "PASV" => {
                let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let p = l.local_addr().unwrap().port();
                data_listener = Some(l);
                say(&mut wr, &format!("227 Entering Passive Mode (10,0,0,9,{},{})", p / 256, p % 256)).await;
            }
            "STOR" => {
                say(&mut wr, "150 Ok to send data.").await;
                let (tcp, _) = data_listener.take().unwrap().accept().await.unwrap();
                let mut d = tls.accept(tcp).await.unwrap();
                let mut buf = Vec::new();
                d.read_to_end(&mut buf).await.unwrap();
                files.send((arg.to_string(), buf)).unwrap();
                say(&mut wr, "226 Transfer complete.").await;
            }
            "QUIT" => {
                say(&mut wr, "221 Do widzenia").await;
                break;
            }
            _ => say(&mut wr, "502 ?").await,
        }
    }
}

fn printer(port: u16, code: &str) -> Printer {
    Printer::new(Connection {
        kind: Kind::Bambu,
        host: format!("127.0.0.1:{port}"),
        user: Some(SERIAL.into()),
        secret: Some(code.into()),
    })
}

#[tokio::test]
async fn bambu_status_commands_and_print() {
    let mqtt = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mqtt_port = mqtt.local_addr().unwrap().port();
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
    tokio::spawn(broker(mqtt, cmd_tx));
    let ftp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ftp_port = ftp.local_addr().unwrap().port();
    let (file_tx, mut file_rx) = mpsc::unbounded_channel();
    tokio::spawn(ftps(ftp, file_tx));

    let p = printer(mqtt_port, CODE).with_file_port(ftp_port);
    let info = p.info().await.unwrap();
    assert!(info.description.contains(SERIAL) && info.description.contains("01.08.00.00"), "{}", info.description);

    // Raport pełny + zmiana: postęp z drugiego, reszta z pierwszego.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let st = p.status().await.unwrap();
    assert_eq!(st.state, State::Printing);
    assert_eq!(st.progress, Some(0.5));
    assert_eq!((st.layer, st.total_layers), (Some(10), Some(20)));
    assert_eq!(st.file.as_deref(), Some("kostka"));

    p.command(Command::Pause).await.unwrap();
    let c = cmd_rx.recv().await.unwrap();
    assert_eq!(c["print"]["command"], "pause");
    assert!(c["print"]["sequence_id"].is_string());
    p.gcode("G28").await.unwrap();
    assert_eq!(cmd_rx.recv().await.unwrap()["print"]["param"], "G28\n");
    assert!(matches!(p.command(Command::EmergencyStop).await, Err(Error::Unsupported(_))));

    p.upload("folder/wieża.gcode", b"G28\nG1 X5\n".to_vec(), true).await.unwrap();
    let (name, data) = file_rx.recv().await.unwrap();
    assert_eq!(name, "wieża.gcode.3mf");
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(data)).unwrap();
    let mut g = String::new();
    std::io::Read::read_to_string(&mut z.by_name("Metadata/plate_1.gcode").unwrap(), &mut g).unwrap();
    assert_eq!(g, "G28\nG1 X5\n");
    let start = cmd_rx.recv().await.unwrap();
    assert_eq!(start["print"]["command"], "project_file");
    assert_eq!(start["print"]["url"], "file:///sdcard/wieża.gcode.3mf");
    assert_eq!(start["print"]["param"], "Metadata/plate_1.gcode");
}

#[tokio::test]
async fn bambu_wrong_access_code() {
    let mqtt = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = mqtt.local_addr().unwrap().port();
    let (tx, _rx) = mpsc::unbounded_channel();
    tokio::spawn(broker(mqtt, tx));
    let r = printer(port, "00000000").status().await;
    assert!(matches!(r, Err(Error::Unauthorized)), "{r:?}");
    // Bez numeru seryjnego – czytelny błąd, bez łączenia.
    let p = Printer::new(Connection {
        kind: Kind::Bambu,
        host: "127.0.0.1:1".into(),
        user: None,
        secret: Some(CODE.into()),
    });
    assert!(p.status().await.unwrap_err().to_string().contains("numer seryjny"));
}

/// Kamera P1/A1: sprawdza pakiet logowania i wysyła klatki JPEG co 30 ms.
async fn camera(listener: TcpListener) {
    let tls = acceptor();
    loop {
        let Ok((tcp, _)) = listener.accept().await else { return };
        let tls = tls.clone();
        tokio::spawn(async move {
            let Ok(mut s) = tls.accept(tcp).await else { return };
            let mut auth = [0u8; 80];
            s.read_exact(&mut auth).await.unwrap();
            assert_eq!(&auth[16..20], b"bblp");
            assert_eq!(&auth[48..56], CODE.as_bytes());
            for i in 0u8.. {
                let jpeg = [0xFF, 0xD8, i, 0xFF, 0xD9];
                let mut head = [0u8; 16];
                head[..4].copy_from_slice(&(jpeg.len() as u32).to_le_bytes());
                if s.write_all(&head).await.is_err() || s.write_all(&jpeg).await.is_err() {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            }
        });
    }
}

#[tokio::test]
async fn bambu_camera_as_local_mjpeg() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cam_port = l.local_addr().unwrap().port();
    tokio::spawn(camera(l));
    let p = printer(1, CODE).with_camera_port(cam_port);
    let cams = p.webcams().await.unwrap();
    let snap = cams[0].snapshot_url.clone().unwrap();
    assert!(snap.starts_with("http://127.0.0.1:"), "{snap}");
    let img = reqwest::get(&snap).await.unwrap();
    assert_eq!(img.headers()["content-type"], "image/jpeg");
    let body = img.bytes().await.unwrap();
    assert_eq!((body[0], body[1], body.len()), (0xFF, 0xD8, 5));
    // Kolejne zdjęcie to nowsza klatka.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let body2 = reqwest::get(&snap).await.unwrap().bytes().await.unwrap();
    assert_ne!(body[2], body2[2]);
    // Strumień MJPEG.
    let mut stream = reqwest::get(cams[0].stream_url.clone().unwrap()).await.unwrap();
    assert!(stream.headers()["content-type"].to_str().unwrap().starts_with("multipart/x-mixed-replace"));
    let chunk = stream.chunk().await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&chunk).contains("--klatka"));
    // Ten sam adres przy kolejnym pytaniu (jedno połączenie z kamerą).
    assert_eq!(p.webcams().await.unwrap()[0].snapshot_url.as_deref(), Some(snap.as_str()));
}

#[tokio::test]
async fn bambu_x1_camera_is_explained() {
    // Zamknięty port 6000 → komunikat o RTSPS, bez kodu dostępu w treści.
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let e = printer(1, CODE).with_camera_port(port).webcams().await.unwrap_err().to_string();
    assert!(e.contains("RTSPS") && e.contains("VLC") && !e.contains(CODE), "{e}");
}
