// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wyszukiwanie drukarek w sieci lokalnej:
//! - mDNS/Zeroconf (`_moonraker._tcp`, `_octoprint._tcp`, `_prusa-link._tcp`),
//! - skan podsieci /24 komputera: Moonraker na porcie 7125, OctoPrint i PrusaLink
//!   przez `/api/version` na porcie 80 (wiele instalacji Klippera nie ogłasza się w mDNS),
//! - Creality OS: otwarty port WebSocket 9999 (bez Moonrakera pod tym samym adresem),
//! - Duet / RepRapFirmware: `/rr_model?key=boards` (RRF 3 samodzielnie) albo `/machine/status`
//!   (DSF na SBC) na porcie 80; w mDNS RRF ogłasza `_http._tcp` z rekordem TXT
//!   `product=RepRapFirmware…` (`src/Networking/LwipEthernet/LwipEthernetInterface.cpp`),
//! - Repetier-Server: `/printer/info` na porcie 3344 (działa bez klucza API) – każda drukarka
//!   serwera jako osobny wpis (slug w polu „użytkownik”); usługi `_http._tcp` na porcie 3344
//!   albo z „repetier” w nazwie są sprawdzane tak samo,
//! - porty szeregowe USB (Marlin; tylko lista, porty nie są otwierane),
//! - SSDP Bambu Lab (ogłoszenia `urn:bambulab-com:device:3dprinter:1` na portach 2021 i 1990).

use crate::Kind;
use serde::Serialize;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub kind: Kind,
    /// Adres do wpisania w połączeniu (z portem, jeśli inny niż 80).
    pub host: String,
    pub name: String,
    /// Bambu Lab: numer seryjny, Repetier-Server: slug drukarki (pole „użytkownik” połączenia).
    pub user: Option<String>,
}

const SERVICES: [(&str, Kind); 3] = [
    ("_moonraker._tcp.local.", Kind::Moonraker),
    ("_octoprint._tcp.local.", Kind::Octoprint),
    ("_prusa-link._tcp.local.", Kind::Prusalink),
];

/// Adres IPv4 komputera w sieci lokalnej (interfejs z trasą domyślną; nic nie jest wysyłane).
fn local_ipv4() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if ip.is_private() => Some(ip),
        _ => None,
    }
}

fn host_port(ip: Ipv4Addr, port: u16) -> String {
    if port == 80 { ip.to_string() } else { format!("{ip}:{port}") }
}

/// Usługa `_http._tcp` do sprawdzenia przez HTTP (Duet bez rekordu TXT, Repetier-Server).
struct HttpService {
    ip: Ipv4Addr,
    port: u16,
    name: String,
}

const HTTP_SERVICE: &str = "_http._tcp.local.";

async fn mdns(timeout: Duration) -> (Vec<Found>, Vec<HttpService>) {
    let Ok(daemon) = mdns_sd::ServiceDaemon::new() else { return (Vec::new(), Vec::new()) };
    let mut receivers = Vec::new();
    for (service, kind) in SERVICES.iter().map(|(s, k)| (*s, Some(*k))).chain([(HTTP_SERVICE, None)]) {
        if let Ok(rx) = daemon.browse(service) {
            receivers.push((rx, kind, service));
        }
    }
    let mut out = Vec::new();
    let mut http = Vec::new();
    let deadline = tokio::time::Instant::now() + timeout;
    for (rx, kind, service) in receivers {
        while let Ok(Ok(ev)) = tokio::time::timeout_at(deadline, rx.recv_async()).await {
            if let mdns_sd::ServiceEvent::ServiceResolved(info) = ev {
                let Some(ip) = info.get_addresses_v4().into_iter().next() else { continue };
                let name = info.get_fullname().trim_end_matches(service).trim_end_matches('.').to_string();
                let port = info.get_port();
                match kind {
                    Some(kind) => out.push(Found { kind, host: host_port(*ip, port), name, user: None }),
                    None => match http_service_kind(info.get_property_val_str("product"), &name, port) {
                        Some(HttpKind::Duet) => {
                            out.push(Found { kind: Kind::Duet, host: host_port(*ip, port), name, user: None })
                        }
                        Some(HttpKind::Check) => http.push(HttpService { ip: *ip, port, name }),
                        None => {}
                    },
                }
            }
        }
    }
    let _ = daemon.shutdown();
    (out, http)
}

#[derive(Debug, PartialEq)]
enum HttpKind {
    /// RepRapFirmware (rekord TXT `product`).
    Duet,
    /// Może być Duetem (DSF) albo Repetier-Serverem – sprawdzić przez HTTP.
    Check,
}

/// Rozpoznanie usługi `_http._tcp` z mDNS.
fn http_service_kind(product: Option<&str>, name: &str, port: u16) -> Option<HttpKind> {
    if product.is_some_and(|p| p.contains("RepRapFirmware")) {
        return Some(HttpKind::Duet);
    }
    let lower = name.to_lowercase();
    (lower.contains("duet") || lower.contains("repetier") || port == 3344).then_some(HttpKind::Check)
}

/// Nazwa Dueta, jeśli pod adresem `base` (np. `http://192.168.1.30`) odpowiada RepRapFirmware:
/// model obiektów `rr_model` (RRF 3 samodzielnie) albo `/machine/status` (DSF na SBC).
pub async fn probe_duet(client: &reqwest::Client, base: &str) -> Option<String> {
    let base = base.trim_end_matches('/');
    let rrf = |v: &serde_json::Value| {
        v["firmwareName"]
            .as_str()
            .is_some_and(|f| f.contains("RepRapFirmware"))
            .then(|| v["name"].as_str().unwrap_or("Duet").to_string())
    };
    if let Ok(r) = client.get(format!("{base}/rr_model?key=boards")).send().await {
        if r.status().as_u16() == 401 {
            // Hasło ustawione: RRF odrzuca zapytanie stroną „Your Duet rejected the HTTP request”.
            let body = r.text().await.unwrap_or_default();
            return body.contains("Duet").then(|| "Duet".to_string());
        }
        if let Ok(v) = r.json::<serde_json::Value>().await
            && v["key"] == "boards"
            && let Some(board) = v["result"].get(0).and_then(rrf)
        {
            let mut name = board;
            if let Ok(n) = client.get(format!("{base}/rr_model?key=network")).send().await
                && let Ok(nv) = n.json::<serde_json::Value>().await
                && let Some(h) = nv["result"]["name"].as_str().filter(|h| !h.is_empty())
            {
                name = h.to_string();
            }
            return Some(name);
        }
    }
    let r = client.get(format!("{base}/machine/status")).send().await.ok()?;
    let v = r.json::<serde_json::Value>().await.ok()?;
    let board = v["boards"].get(0).and_then(rrf)?;
    Some(v["network"]["name"].as_str().filter(|h| !h.is_empty()).map(str::to_string).unwrap_or(board))
}

/// Drukarki Repetier-Servera pod adresem `base` (np. `http://192.168.1.40:3344`):
/// `(nazwa, slug)`; serwer bez drukarek – jeden wpis z nazwą serwera i bez sluga.
pub async fn probe_repetier(client: &reqwest::Client, base: &str) -> Vec<(String, Option<String>)> {
    let base = base.trim_end_matches('/');
    let Ok(r) = client.get(format!("{base}/printer/info")).send().await else { return Vec::new() };
    let Ok(v) = r.json::<serde_json::Value>().await else { return Vec::new() };
    let Some(printers) = v["printers"].as_array() else { return Vec::new() };
    if !v["version"].is_string() || !(v["name"].is_string() || v.get("apikey").is_some()) {
        return Vec::new();
    }
    let server = v["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("Repetier-Server").to_string();
    let mut out: Vec<(String, Option<String>)> = printers
        .iter()
        .filter_map(|p| {
            // Slug trafia do ścieżek adresów – tylko bezpieczne znaki.
            let slug = p["slug"].as_str().filter(|s| crate::repetier::valid_slug(s))?;
            let name = p["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(slug);
            Some((format!("{name} ({server})"), Some(slug.to_string())))
        })
        .collect();
    if out.is_empty() {
        out.push((server, None));
    }
    out
}

/// Wpisy Repetier-Servera dla adresu.
async fn repetier_found(client: &reqwest::Client, ip: Ipv4Addr, port: u16) -> Vec<Found> {
    probe_repetier(client, &format!("http://{ip}:{port}"))
        .await
        .into_iter()
        .map(|(name, user)| Found { kind: Kind::Repetier, host: host_port(ip, port), name, user })
        .collect()
}

/// Sprawdza usługi `_http._tcp` z mDNS (Duet, Repetier-Server).
async fn check_http(client: reqwest::Client, svc: HttpService) -> Vec<Found> {
    let mut out = repetier_found(&client, svc.ip, svc.port).await;
    if out.is_empty() && probe_duet(&client, &format!("http://{}", host_port(svc.ip, svc.port))).await.is_some() {
        out.push(Found { kind: Kind::Duet, host: host_port(svc.ip, svc.port), name: svc.name, user: None });
    }
    out
}

/// Klient HTTP wyszukiwania: krótki limit czasu i bez przekierowań (odpowiedź spod
/// przekierowania mogłaby udawać drukarkę pod innym adresem albo prowadzić poza sieć lokalną).
pub fn probe_client(timeout: Duration) -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(timeout)
        .connect_timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()
}

async fn probe_creality(ip: Ipv4Addr) -> Option<Found> {
    // Creality OS (WebSocket 9999) – tylko sprawdzenie, czy port jest otwarty.
    let ok = tokio::time::timeout(Duration::from_millis(800), tokio::net::TcpStream::connect((ip, 9999))).await;
    matches!(ok, Ok(Ok(_))).then(|| Found {
        kind: Kind::Creality,
        host: ip.to_string(),
        name: format!("Creality {ip}"),
        user: None,
    })
}

async fn probe_moonraker(client: &reqwest::Client, ip: Ipv4Addr, port: u16) -> Option<Found> {
    let base = format!("http://{}", host_port(ip, port));
    let r = client.get(format!("{base}/server/info")).send().await.ok()?;
    let code = r.status().as_u16();
    let v = r.json::<serde_json::Value>().await.ok()?;
    if !(v["result"]["moonraker_version"].is_string() || (code == 401 || code == 403) && v["error"].is_object()) {
        return None;
    }
    let mut name = format!("Klipper {ip}");
    if let Ok(pi) = client.get(format!("{base}/printer/info")).send().await
        && let Ok(pv) = pi.json::<serde_json::Value>().await
        && let Some(h) = pv["result"]["hostname"].as_str()
    {
        name = h.to_string();
    }
    Some(Found { kind: Kind::Moonraker, host: host_port(ip, port), name, user: None })
}

/// Port HTTP (80 w sieci): OctoPrint / PrusaLink, a gdy serwer w ogóle odpowiada – Duet.
async fn probe_http(client: &reqwest::Client, ip: Ipv4Addr, port: u16) -> Vec<Found> {
    let mut out = Vec::new();
    let host = host_port(ip, port);
    // Brak połączenia (port zamknięty, nikt nie odpowiada) – Duet też nie, bez kolejnych zapytań.
    let Ok(r) = client.get(format!("http://{host}/api/version")).send().await else { return out };
    let digest_prusa =
        r.headers().get("www-authenticate").and_then(|h| h.to_str().ok()).is_some_and(|h| h.contains("Printer API"));
    let code = r.status().as_u16();
    let v = r.json::<serde_json::Value>().await.unwrap_or_default();
    let text = v["text"].as_str().unwrap_or_default();
    if digest_prusa || text.contains("PrusaLink") {
        let name = v["hostname"].as_str().map(str::to_string).unwrap_or_else(|| format!("Prusa {ip}"));
        out.push(Found { kind: Kind::Prusalink, host: host.clone(), name, user: None });
    } else if text.contains("Moonraker") {
        // Warstwa zgodności Moonrakera (`octoprint_compat`) – to Klipper, nie OctoPrint.
    } else if (code == 200 && v["server"].is_string() && v["api"].is_string()) || text.starts_with("OctoPrint") {
        out.push(Found { kind: Kind::Octoprint, host: host.clone(), name: format!("OctoPrint {ip}"), user: None });
    }
    // Duet (RepRapFirmware / DSF)
    if let Some(board) = probe_duet(client, &format!("http://{host}")).await {
        out.push(Found { kind: Kind::Duet, host, name: format!("{board} {ip}"), user: None });
    }
    out
}

/// Porty sprawdzane przy skanie (zmienne tylko w testach).
#[derive(Debug, Clone, Copy)]
pub struct ProbePorts {
    pub moonraker: u16,
    pub http: u16,
    pub repetier: u16,
}

impl Default for ProbePorts {
    fn default() -> Self {
        ProbePorts { moonraker: 7125, http: 80, repetier: 3344 }
    }
}

/// Sprawdza jeden adres: niezależne usługi równolegle (dawniej po kolei – przy limicie
/// czasu 1,2 s na zapytanie adres bez drukarki zajmował kilka sekund).
pub async fn probe_host(client: &reqwest::Client, ip: Ipv4Addr, ports: ProbePorts) -> Vec<Found> {
    let (creality, moonraker, http, repetier) = tokio::join!(
        probe_creality(ip),
        probe_moonraker(client, ip, ports.moonraker),
        probe_http(client, ip, ports.http),
        repetier_found(client, ip, ports.repetier)
    );
    creality.into_iter().chain(moonraker).chain(http).chain(repetier).collect()
}

async fn probe(client: reqwest::Client, ip: Ipv4Addr) -> Vec<Found> {
    probe_host(&client, ip, ProbePorts::default()).await
}

async fn scan(timeout: Duration) -> Vec<Found> {
    let Some(me) = local_ipv4() else { return Vec::new() };
    let Some(client) = probe_client(timeout) else { return Vec::new() };
    let [a, b, c, own] = me.octets();
    let mut set = tokio::task::JoinSet::new();
    for d in 1..=254u8 {
        if d != own {
            set.spawn(probe(client.clone(), Ipv4Addr::new(a, b, c, d)));
        }
    }
    let mut out = Vec::new();
    while let Some(r) = set.join_next().await {
        out.extend(r.unwrap_or_default());
    }
    out
}

/// Ogłoszenie SSDP drukarki Bambu Lab → wpis.
pub fn parse_bambu_ssdp(msg: &str) -> Option<Found> {
    let mut fields = HashMap::new();
    for line in msg.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            fields.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let nt = fields.get("nt").or(fields.get("st"))?;
    if !nt.contains("bambulab-com:device:3dprinter") {
        return None;
    }
    let ip: Ipv4Addr = fields.get("location")?.trim_start_matches("http://").split([':', '/']).next()?.parse().ok()?;
    let serial = fields.get("usn").filter(|s| !s.is_empty())?.clone();
    let name =
        fields.get("devname.bambu.com").filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| format!("Bambu Lab {ip}"));
    Some(Found { kind: Kind::Bambu, host: ip.to_string(), name, user: Some(serial) })
}

/// Nasłuch ogłoszeń Bambu Lab (drukarki rozsyłają je co kilka sekund) i zapytanie M-SEARCH.
async fn bambu_ssdp(timeout: Duration) -> Vec<Found> {
    let mut sockets = Vec::new();
    for port in [2021u16, 1990] {
        if let Ok(s) = tokio::net::UdpSocket::bind(("0.0.0.0", port)).await {
            if port == 1990 {
                let _ = s.join_multicast_v4(Ipv4Addr::new(239, 255, 255, 250), Ipv4Addr::UNSPECIFIED);
            }
            sockets.push(s);
        }
    }
    if let Ok(s) = tokio::net::UdpSocket::bind(("0.0.0.0", 0)).await {
        let q = "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1990\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: urn:bambulab-com:device:3dprinter:1\r\n\r\n";
        let _ = s.send_to(q.as_bytes(), ("239.255.255.250", 1990)).await;
        sockets.push(s);
    }
    let deadline = tokio::time::Instant::now() + timeout;
    let mut set = tokio::task::JoinSet::new();
    for s in sockets {
        set.spawn(async move {
            let mut out = Vec::new();
            let mut buf = [0u8; 2048];
            while let Ok(Ok((n, _))) = tokio::time::timeout_at(deadline, s.recv_from(&mut buf)).await {
                out.extend(parse_bambu_ssdp(&String::from_utf8_lossy(&buf[..n])));
            }
            out
        });
    }
    let mut out = Vec::new();
    while let Some(r) = set.join_next().await {
        out.extend(r.unwrap_or_default());
    }
    out
}

/// Drukarki widoczne w sieci (mDNS + skan podsieci + SSDP Bambu), bez duplikatów, posortowane po adresie.
pub async fn discover() -> Vec<Found> {
    let ((mut m, http), s, b) = tokio::join!(
        mdns(Duration::from_secs(3)),
        scan(Duration::from_millis(1200)),
        bambu_ssdp(Duration::from_secs(4))
    );
    if !http.is_empty()
        && let Some(client) = probe_client(Duration::from_secs(2))
    {
        let mut set = tokio::task::JoinSet::new();
        for svc in http {
            set.spawn(check_http(client.clone(), svc));
        }
        while let Some(r) = set.join_next().await {
            m.extend(r.unwrap_or_default());
        }
    }
    let mut by_key: HashMap<(String, String, String), Found> = HashMap::new();
    // Najpierw skan, potem mDNS – nazwa z mDNS jest czytelniejsza.
    let usb = crate::marlin::usb_ports().into_iter().map(|(port, label)| Found {
        kind: Kind::Marlin,
        name: format!("{label} ({port})"),
        host: port,
        user: None,
    });
    for f in s.into_iter().chain(m).chain(b).chain(usb) {
        let ip = f.host.split(':').next().unwrap_or_default().to_string();
        // Repetier-Server: osobny wpis dla każdej drukarki serwera.
        let user = if f.kind == Kind::Repetier { f.user.clone().unwrap_or_default() } else { String::new() };
        by_key.insert((ip, format!("{:?}", f.kind), user), f);
    }
    let klipper: Vec<String> =
        by_key.iter().filter(|(_, f)| f.kind == Kind::Moonraker).map(|((ip, _, _), _)| ip.clone()).collect();
    // OctoPrint na tym samym adresie co Moonraker to jego warstwa zgodności; Creality
    // z Moonrakerem (root) obsługujemy przez Moonrakera.
    by_key.retain(|(ip, _, _), f| !matches!(f.kind, Kind::Octoprint | Kind::Creality) || !klipper.contains(ip));
    let mut out: Vec<Found> = by_key.into_values().collect();
    out.sort_by_key(|f| {
        let ip: Ipv4Addr = f.host.split(':').next().and_then(|h| h.parse().ok()).unwrap_or(Ipv4Addr::UNSPECIFIED);
        (ip, format!("{:?}", f.kind), f.host.clone())
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bambu_announcement() {
        let msg = "NOTIFY * HTTP/1.1\r\nHOST: 239.255.255.250:1990\r\nServer: UPnP/1.0\r\nLocation: 192.168.1.20\r\n\
NT: urn:bambulab-com:device:3dprinter:1\r\nUSN: 01S00C123456789\r\nCache-Control: max-age=1800\r\n\
DevModel.bambu.com: C11\r\nDevName.bambu.com: P1P warsztat\r\nDevConnect.bambu.com: lan\r\n\r\n";
        let f = parse_bambu_ssdp(msg).unwrap();
        assert_eq!((f.kind, f.host.as_str(), f.name.as_str()), (Kind::Bambu, "192.168.1.20", "P1P warsztat"));
        assert_eq!(f.user.as_deref(), Some("01S00C123456789"));
        assert!(parse_bambu_ssdp("NOTIFY * HTTP/1.1\r\nNT: upnp:rootdevice\r\nLocation: 1.2.3.4\r\n").is_none());
    }

    #[test]
    fn http_services_from_mdns() {
        // RRF: TXT `product=RepRapFirmware for Duet 3 MB6HC`, `version=…`.
        assert_eq!(http_service_kind(Some("RepRapFirmware for Duet 3 MB6HC"), "My Printer", 80), Some(HttpKind::Duet));
        assert_eq!(http_service_kind(None, "duet3", 80), Some(HttpKind::Check));
        assert_eq!(http_service_kind(None, "Repetier-Server", 80), Some(HttpKind::Check));
        assert_eq!(http_service_kind(None, "warsztat", 3344), Some(HttpKind::Check));
        assert_eq!(http_service_kind(None, "Router", 80), None);
    }
}
