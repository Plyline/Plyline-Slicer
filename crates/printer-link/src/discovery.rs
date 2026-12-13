// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wyszukiwanie drukarek w sieci lokalnej:
//! - mDNS/Zeroconf (`_moonraker._tcp`, `_octoprint._tcp`, `_prusa-link._tcp`),
//! - skan podsieci /24 komputera: Moonraker na porcie 7125, OctoPrint i PrusaLink
//!   przez `/api/version` na porcie 80 (wiele instalacji Klippera nie ogłasza się w mDNS).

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

async fn mdns(timeout: Duration) -> Vec<Found> {
    let Ok(daemon) = mdns_sd::ServiceDaemon::new() else { return Vec::new() };
    let mut receivers = Vec::new();
    for (service, kind) in SERVICES {
        if let Ok(rx) = daemon.browse(service) {
            receivers.push((rx, kind, service));
        }
    }
    let mut out = Vec::new();
    let deadline = tokio::time::Instant::now() + timeout;
    for (rx, kind, service) in receivers {
        while let Ok(Ok(ev)) = tokio::time::timeout_at(deadline, rx.recv_async()).await {
            if let mdns_sd::ServiceEvent::ServiceResolved(info) = ev {
                let Some(ip) = info.get_addresses_v4().into_iter().next() else { continue };
                let name = info.get_fullname().trim_end_matches(service).trim_end_matches('.').to_string();
                out.push(Found { kind, host: host_port(*ip, info.get_port()), name });
            }
        }
    }
    let _ = daemon.shutdown();
    out
}

async fn probe(client: reqwest::Client, ip: Ipv4Addr) -> Vec<Found> {
    let mut out = Vec::new();
    // Moonraker
    if let Ok(r) = client.get(format!("http://{ip}:7125/server/info")).send().await {
        let code = r.status().as_u16();
        if let Ok(v) = r.json::<serde_json::Value>().await
            && (v["result"]["moonraker_version"].is_string() || (code == 401 || code == 403) && v["error"].is_object())
        {
            let mut name = format!("Klipper {ip}");
            if let Ok(pi) = client.get(format!("http://{ip}:7125/printer/info")).send().await
                && let Ok(pv) = pi.json::<serde_json::Value>().await
                && let Some(h) = pv["result"]["hostname"].as_str()
            {
                name = h.to_string();
            }
            out.push(Found { kind: Kind::Moonraker, host: host_port(ip, 7125), name });
        }
    }
    // OctoPrint / PrusaLink
    if let Ok(r) = client.get(format!("http://{ip}/api/version")).send().await {
        let digest_prusa = r
            .headers()
            .get("www-authenticate")
            .and_then(|h| h.to_str().ok())
            .is_some_and(|h| h.contains("Printer API"));
        let code = r.status().as_u16();
        let v = r.json::<serde_json::Value>().await.unwrap_or_default();
        let text = v["text"].as_str().unwrap_or_default();
        if digest_prusa || text.contains("PrusaLink") {
            let name = v["hostname"].as_str().map(str::to_string).unwrap_or_else(|| format!("Prusa {ip}"));
            out.push(Found { kind: Kind::Prusalink, host: ip.to_string(), name });
        } else if text.contains("Moonraker") {
            // Warstwa zgodności Moonrakera (`octoprint_compat`) – to Klipper, nie OctoPrint.
        } else if (code == 200 && v["server"].is_string() && v["api"].is_string()) || text.starts_with("OctoPrint") {
            out.push(Found { kind: Kind::Octoprint, host: ip.to_string(), name: format!("OctoPrint {ip}") });
        }
    }
    out
}

async fn scan(timeout: Duration) -> Vec<Found> {
    let Some(me) = local_ipv4() else { return Vec::new() };
    let Ok(client) = reqwest::Client::builder().timeout(timeout).connect_timeout(timeout).build() else {
        return Vec::new();
    };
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

/// Drukarki widoczne w sieci (mDNS + skan podsieci), bez duplikatów, posortowane po adresie.
pub async fn discover() -> Vec<Found> {
    let (m, s) = tokio::join!(mdns(Duration::from_secs(3)), scan(Duration::from_millis(1200)));
    let mut by_key: HashMap<(String, String), Found> = HashMap::new();
    // Najpierw skan, potem mDNS – nazwa z mDNS jest czytelniejsza.
    for f in s.into_iter().chain(m) {
        let ip = f.host.split(':').next().unwrap_or_default().to_string();
        by_key.insert((ip, format!("{:?}", f.kind)), f);
    }
    let klipper: Vec<String> =
        by_key.iter().filter(|(_, f)| f.kind == Kind::Moonraker).map(|((ip, _), _)| ip.clone()).collect();
    // OctoPrint na tym samym adresie co Moonraker to jego warstwa zgodności.
    by_key.retain(|(ip, _), f| f.kind != Kind::Octoprint || !klipper.contains(ip));
    let mut out: Vec<Found> = by_key.into_values().collect();
    out.sort_by_key(|f| {
        let ip: Ipv4Addr = f.host.split(':').next().and_then(|h| h.parse().ok()).unwrap_or(Ipv4Addr::UNSPECIFIED);
        (ip, format!("{:?}", f.kind))
    });
    out
}
