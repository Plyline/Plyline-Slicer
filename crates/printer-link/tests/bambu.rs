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
                                "mc_remaining_time": 15, "subtask_name": "kostka",
                                "ams": {"ams": [{"id": "0", "tray": [
                                    {"id": "0", "tray_type": "PETG", "tray_color": "FFFFFFFF"},
                                    {"id": "1", "tray_type": "PLA", "tray_color": "FF0000FF"}]}]}}});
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

/// Serwer FTPS z niejawnym TLS: kolejne połączenia, po jednym pliku.
async fn ftps(listener: TcpListener, files: mpsc::UnboundedSender<(String, Vec<u8>)>) {
    loop {
        let Ok((tcp, _)) = listener.accept().await else { return };
        ftps_session(tcp, files.clone()).await;
    }
}

async fn ftps_session(tcp: tokio::net::TcpStream, files: mpsc::UnboundedSender<(String, Vec<u8>)>) {
    let tls = acceptor();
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
    // Wersja przychodzi osobną wiadomością, a `info` czeka na nią tylko chwilę – pod
    // obciążeniem (testy równoległe) pytamy ponownie zamiast zakładać stały czas.
    let info = eventually(|| async { p.info().await.ok().filter(|i| i.description.contains("01.08.00.00")) }).await;
    assert!(info.description.contains(SERIAL), "{}", info.description);

    // Raport pełny + zmiana: postęp z drugiego, reszta z pierwszego.
    let st = eventually(|| async { p.status().await.ok().filter(|s| s.progress == Some(0.5)) }).await;
    assert_eq!(st.state, State::Printing);
    assert_eq!(st.progress, Some(0.5));
    assert_eq!((st.layer, st.total_layers), (Some(10), Some(20)));
    assert_eq!(st.file.as_deref(), Some("kostka"));

    p.command(Command::Pause).await.unwrap();
    let c = recv(&mut cmd_rx).await;
    assert_eq!(c["print"]["command"], "pause");
    assert!(c["print"]["sequence_id"].is_string());
    p.gcode("G28").await.unwrap();
    assert_eq!(recv(&mut cmd_rx).await["print"]["param"], "G28\n");
    assert!(matches!(p.command(Command::EmergencyStop).await, Err(Error::Unsupported(_))));

    p.upload("folder/wieża.gcode", b"G28\nG1 X5\n".to_vec(), true).await.unwrap();
    let (name, data) = recv(&mut file_rx).await;
    assert_eq!(name, "wieża.gcode.3mf");
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(data.clone())).unwrap();
    let mut g = String::new();
    std::io::Read::read_to_string(&mut z.by_name("Metadata/plate_1.gcode").unwrap(), &mut g).unwrap();
    assert_eq!(g, "G28\nG1 X5\n");
    let start = recv(&mut cmd_rx).await;
    assert_eq!(start["print"]["command"], "project_file");
    assert_eq!(start["print"]["url"], "file:///sdcard/wieża.gcode.3mf");
    assert_eq!(start["print"]["param"], "Metadata/plate_1.gcode");
    // Sam G-code bez rodzaju filamentu: szpula zewnętrzna.
    assert_eq!(start["print"]["use_ams"], false);
    assert_eq!(start["print"]["md5"], md5_upper(&data));

    // Gotowa paczka z metadanymi: wysłana bez zmian, filament PLA czerwony → slot AMS 2 (indeks 1).
    let pkg = package(
        "G28\n",
        r##"<filament id="1" tray_info_idx="GFL99" type="PLA" color="#FF0000" used_m="1.00" used_g="3.00" />"##,
    );
    p.upload("kostka.gcode.3mf", pkg.clone(), true).await.unwrap();
    let (name, data) = recv(&mut file_rx).await;
    assert_eq!((name.as_str(), &data), ("kostka.gcode.3mf", &pkg));
    let start = recv(&mut cmd_rx).await;
    assert_eq!(start["print"]["url"], "file:///sdcard/kostka.gcode.3mf");
    assert_eq!(start["print"]["use_ams"], true);
    assert_eq!(start["print"]["ams_mapping"], json!([1]));
    assert_eq!(start["print"]["md5"], md5_upper(&pkg));

    // Dwa filamenty, a w AMS tylko PETG i PLA: PETG → slot 0, PLA → slot 1.
    let two = package(
        "T0\nT1\n",
        r##"<filament id="1" type="PLA" color="#FF0000" /><filament id="2" type="PETG" color="#FFFFFF" />"##,
    );
    p.upload("dwa.gcode.3mf", two, true).await.unwrap();
    recv(&mut file_rx).await;
    assert_eq!(recv(&mut cmd_rx).await["print"]["ams_mapping"], json!([1, 0]));
    // Trzy filamenty przy dwóch szpulach: błąd przed wysłaniem pliku, bez polecenia druku.
    let three = package("T0\nT1\nT2\n", "");
    let e = p.upload("trzy.gcode.3mf", three, true).await.unwrap_err().to_string();
    assert!(e.contains("3 filaments") && e.contains("only 2 loaded spools"), "{e}");
    // Nazwa ze znakami sterującymi (wstrzyknięcie polecenia FTP) – odrzucona.
    let e = p.upload("x\r\nDELE y.gcode", b"G28\n".to_vec(), false).await.unwrap_err();
    assert!(e.to_string().contains("invalid file name"), "{e}");
    assert!(file_rx.try_recv().is_err() && cmd_rx.try_recv().is_err());
}

/// Powtarza `f`, aż zwróci wartość (do 20 s) – zamiast stałych opóźnień, które pod
/// obciążeniem bywają za krótkie.
async fn eventually<T, F, Fut>(f: F) -> T
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(tokio::time::Instant::now() < deadline, "condition not met within 20 s");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// Odbiór z kanału z limitem czasu (zamiast wiszącego testu).
async fn recv<T>(rx: &mut mpsc::UnboundedReceiver<T>) -> T {
    tokio::time::timeout(std::time::Duration::from_secs(20), rx.recv()).await.expect("timed out").expect("closed")
}

fn md5_upper(data: &[u8]) -> String {
    use md5::{Digest, Md5};
    Md5::digest(data).iter().map(|b| format!("{b:02X}")).collect()
}

/// Minimalna paczka `.gcode.3mf` z `slice_info.config`.
fn package(gcode: &str, filaments: &str) -> Vec<u8> {
    use std::io::Write;
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("Metadata/plate_1.gcode", o).unwrap();
        z.write_all(gcode.as_bytes()).unwrap();
        z.start_file("Metadata/slice_info.config", o).unwrap();
        z.write_all(format!("<config><plate>{filaments}</plate></config>").as_bytes()).unwrap();
        z.finish().unwrap();
    }
    buf.into_inner()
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
    assert!(p.status().await.unwrap_err().to_string().contains("serial number"));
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
async fn bambu_camera_missing_is_explained() {
    // Zamknięte porty 6000 i RTSPS → komunikat o „LAN Only Liveview”, bez kodu dostępu w treści.
    // Port 1 (poza zakresem portów efemerycznych): zwolniony port efemeryczny mógł zostać
    // od razu zajęty przez atrapę z innego, równolegle działającego testu.
    let port = 1;
    let e = printer(1, CODE).with_camera_port(port).with_rtsp_port(port).webcams().await.unwrap_err().to_string();
    assert!(e.contains("RTSPS") && e.contains("LAN Only Liveview") && !e.contains(CODE), "{e}");
}

/// Klatki H.264 (Annex B) z kodera OpenH264: obraz kluczowy i klatki P.
fn h264_frames(w: usize, h: usize, n: usize) -> Vec<Vec<Vec<u8>>> {
    let mut enc = openh264::encoder::Encoder::new().unwrap();
    let mut out = Vec::new();
    for i in 0..n {
        let rgb: Vec<u8> = (0..w * h).flat_map(|p| [((p + i * 7) % 256) as u8, (p / w * 4) as u8, 128]).collect();
        let yuv = openh264::formats::YUVBuffer::from_rgb8_source(openh264::formats::RgbSliceU8::new(&rgb, (w, h)));
        let bits = enc.encode(&yuv).unwrap().to_vec();
        let nals: Vec<Vec<u8>> = openh264::nal_units(&bits)
            .map(|n| {
                let start = n.iter().position(|&b| b != 0).unwrap() + 1; // za 00 00 (00) 01
                n[start..].to_vec()
            })
            .collect();
        out.push(nals);
    }
    out
}

/// Pakiety RTP jednej klatki: SPS+PPS w STAP-A, duże NAL we fragmentach FU-A.
fn packetize(nals: &[Vec<u8>], seq: &mut u16, ts: u32) -> Vec<Vec<u8>> {
    let mut payloads: Vec<Vec<u8>> = Vec::new();
    let (params, rest): (Vec<_>, Vec<_>) = nals.iter().partition(|n| matches!(n[0] & 0x1F, 7 | 8));
    if !params.is_empty() {
        let mut stap = vec![24];
        for p in params {
            stap.extend_from_slice(&(p.len() as u16).to_be_bytes());
            stap.extend_from_slice(p);
        }
        payloads.push(stap);
    }
    for n in rest {
        if n.len() <= 120 {
            payloads.push(n.clone());
            continue;
        }
        let chunks: Vec<&[u8]> = n[1..].chunks(100).collect();
        for (i, c) in chunks.iter().enumerate() {
            let mut fu = vec![(n[0] & 0xE0) | 28, n[0] & 0x1F];
            if i == 0 {
                fu[1] |= 0x80;
            }
            if i == chunks.len() - 1 {
                fu[1] |= 0x40;
            }
            fu.extend_from_slice(c);
            payloads.push(fu);
        }
    }
    let count = payloads.len();
    payloads
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            *seq = seq.wrapping_add(1);
            let mut rtp = vec![0x80, 96 | if i == count - 1 { 0x80 } else { 0 }];
            rtp.extend_from_slice(&seq.to_be_bytes());
            rtp.extend_from_slice(&ts.to_be_bytes());
            rtp.extend_from_slice(&[0x12, 0x34, 0x56, 0x78]);
            rtp.extend_from_slice(&p);
            let mut framed = vec![b'$', 0];
            framed.extend_from_slice(&(rtp.len() as u16).to_be_bytes());
            framed.extend_from_slice(&rtp);
            framed
        })
        .collect()
}

/// Atrapa kamery X1: RTSPS z Digest, SDP z H.264, RTP przeplatany po PLAY.
async fn rtsp_camera(listener: TcpListener, port: u16, requests: mpsc::UnboundedSender<String>) {
    let tls = acceptor();
    let frames = Arc::new(h264_frames(64, 48, 30));
    loop {
        let Ok((tcp, _)) = listener.accept().await else { return };
        let (tls, frames, requests) = (tls.clone(), frames.clone(), requests.clone());
        tokio::spawn(async move {
            let Ok(s) = tls.accept(tcp).await else { return };
            let (rd, mut wr) = tokio::io::split(s);
            let mut rd = BufReader::new(rd);
            let base = format!("rtsps://127.0.0.1:{port}/streaming/live/1");
            loop {
                let mut head = Vec::new();
                loop {
                    let mut line = String::new();
                    if rd.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                    head.push(line.trim().to_string());
                }
                let (method, uri) = {
                    let mut p = head[0].split_whitespace();
                    (p.next().unwrap().to_string(), p.next().unwrap().to_string())
                };
                let hdr = |name: &str| {
                    head.iter()
                        .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case(name)))
                        .map(|(_, v)| v.trim().to_string())
                };
                let cseq = hdr("CSeq").unwrap();
                requests.send(format!("{method} {uri}")).unwrap();
                // Digest bez qop: odpowiedź zależy tylko od kodu, metody i adresu.
                let authorized = hdr("Authorization").is_some_and(|a| {
                    let mut ch =
                        printer_link::digest::parse(r#"Digest realm="LIVE555 Streaming Media", nonce="n0nce""#)
                            .unwrap();
                    let want = printer_link::digest::authorization(&mut ch, "bblp", CODE, &method, &uri, "x");
                    let resp =
                        |h: &str| h.split("response=\"").nth(1).map(|r| r.split('"').next().unwrap().to_string());
                    a.contains("username=\"bblp\"") && resp(&a) == resp(&want)
                });
                let reply = |code: &str, extra: String, body: String| {
                    format!("RTSP/1.0 {code}\r\nCSeq: {cseq}\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len())
                };
                let out = match method.as_str() {
                    "OPTIONS" => {
                        reply("200 OK", "Public: OPTIONS, DESCRIBE, SETUP, PLAY, TEARDOWN\r\n".into(), String::new())
                    }
                    _ if !authorized => reply(
                        "401 Unauthorized",
                        "WWW-Authenticate: Digest realm=\"LIVE555 Streaming Media\", nonce=\"n0nce\"\r\n".into(),
                        String::new(),
                    ),
                    "DESCRIBE" => {
                        let sdp = "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=live\r\nt=0 0\r\n\
                                   m=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\n\
                                   a=fmtp:96 packetization-mode=1\r\na=control:track1\r\n";
                        reply(
                            "200 OK",
                            format!("Content-Type: application/sdp\r\nContent-Base: {base}/\r\n"),
                            sdp.into(),
                        )
                    }
                    "SETUP" => {
                        assert_eq!(uri, format!("{base}/track1"));
                        assert!(hdr("Transport").unwrap().contains("interleaved=0-1"));
                        reply(
                            "200 OK",
                            "Transport: RTP/AVP/TCP;unicast;interleaved=0-1\r\nSession: 5150;timeout=60\r\n".into(),
                            String::new(),
                        )
                    }
                    "PLAY" => {
                        assert_eq!(hdr("Session").as_deref(), Some("5150"));
                        wr.write_all(reply("200 OK", "Session: 5150\r\n".into(), String::new()).as_bytes())
                            .await
                            .unwrap();
                        let mut seq = 0u16;
                        for (i, f) in frames.iter().cycle().enumerate() {
                            for pkt in packetize(f, &mut seq, i as u32 * 3600) {
                                if wr.write_all(&pkt).await.is_err() {
                                    return;
                                }
                            }
                            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                        }
                        return;
                    }
                    _ => reply("200 OK", String::new(), String::new()),
                };
                wr.write_all(out.as_bytes()).await.unwrap();
            }
        });
    }
}

#[tokio::test]
async fn bambu_x1_camera_over_rtsps() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, mut requests) = mpsc::unbounded_channel();
    tokio::spawn(rtsp_camera(l, port, tx));
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_port = closed.local_addr().unwrap().port();
    drop(closed);
    // Numer seryjny X1C – najpierw RTSPS.
    let p = Printer::new(Connection {
        kind: Kind::Bambu,
        host: "127.0.0.1".into(),
        user: Some("00M09A000000001".into()),
        secret: Some(CODE.into()),
    })
    .with_camera_port(closed_port)
    .with_rtsp_port(port);
    let cams = p.webcams().await.unwrap();
    let snap = cams[0].snapshot_url.clone().unwrap();
    let img = reqwest::get(&snap).await.unwrap();
    assert_eq!(img.status(), 200);
    assert_eq!(img.headers()["content-type"], "image/jpeg");
    let jpeg = img.bytes().await.unwrap();
    assert_eq!((jpeg[0], jpeg[1]), (0xFF, 0xD8));
    // Wymiary z nagłówka SOF0 = wymiary strumienia H.264.
    let sof = jpeg.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
    let dim = |i: usize| u16::from_be_bytes([jpeg[sof + i], jpeg[sof + i + 1]]);
    assert_eq!((dim(7), dim(5)), (64, 48));
    let mut seen = Vec::new();
    while let Ok(r) = requests.try_recv() {
        seen.push(r.split_whitespace().next().unwrap().to_string());
    }
    for m in ["OPTIONS", "DESCRIBE", "SETUP", "PLAY"] {
        assert!(seen.contains(&m.to_string()), "{seen:?}");
    }
}
