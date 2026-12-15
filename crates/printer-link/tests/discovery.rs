// SPDX-License-Identifier: AGPL-3.0-or-later
//! Rozpoznawanie Dueta i Repetier-Servera przy wyszukiwaniu drukarek – na atrapie serwera HTTP.
//! Odpowiedzi wzorowane na dokumentacji: RRF `rr_model` (Duet3D/RepRapFirmware wiki
//! „HTTP requests”), DSF `/machine/status`, Repetier-Server `/printer/info`
//! (repetier-server.com/manuals/programming/API).

use printer_link::Kind;
use printer_link::discovery::{ProbePorts, probe_client, probe_duet, probe_host, probe_repetier};
use serde_json::json;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn client() -> reqwest::Client {
    reqwest::Client::builder().timeout(std::time::Duration::from_secs(2)).build().unwrap()
}

#[tokio::test]
async fn duet_standalone_rr_model() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/rr_model"))
        .and(query_param("key", "boards"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"key": "boards", "flags": "", "result": [
            {"firmwareName": "RepRapFirmware", "firmwareVersion": "3.5.2", "name": "Duet 3 MB6HC", "shortName": "MB6HC"}
        ]})))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/rr_model"))
        .and(query_param("key", "network"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"key": "network", "flags": "", "result": {
            "hostname": "duet3", "name": "Voron Duet", "interfaces": []
        }})))
        .mount(&s)
        .await;
    assert_eq!(probe_duet(&client(), &s.uri()).await.as_deref(), Some("Voron Duet"));
}

#[tokio::test]
async fn duet_with_password_is_recognised() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/rr_model"))
        .respond_with(
            ResponseTemplate::new(401).set_body_string(
                "<html><body><p>Your Duet rejected the HTTP request: Not authorized</p></body></html>",
            ),
        )
        .mount(&s)
        .await;
    assert_eq!(probe_duet(&client(), &s.uri()).await.as_deref(), Some("Duet"));
}

#[tokio::test]
async fn duet_sbc_machine_status() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/machine/status"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "boards": [{"firmwareName": "RepRapFirmware", "firmwareVersion": "3.5.2", "name": "Duet 3 MB6HC"}],
            "network": {"hostname": "duet3", "name": ""},
            "state": {"status": "idle"}
        })))
        .mount(&s)
        .await;
    // `/rr_model` nie istnieje w DSF (404) – drugie zapytanie rozstrzyga.
    assert_eq!(probe_duet(&client(), &s.uri()).await.as_deref(), Some("Duet 3 MB6HC"));
}

#[tokio::test]
async fn other_servers_are_not_duet_or_repetier() {
    let s = MockServer::start().await;
    // OctoPrint / Mainsail: brak tych ścieżek, a 401 bez strony Dueta.
    Mock::given(method("GET"))
        .and(path("/rr_model"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({"error": "Unauthorized"})))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/printer/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"result": {"state": "ready", "hostname": "k1"}})))
        .mount(&s)
        .await;
    assert_eq!(probe_duet(&client(), &s.uri()).await, None);
    assert!(probe_repetier(&client(), &s.uri()).await.is_empty());
}

#[tokio::test]
async fn repetier_server_printers() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/printer/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "apikey": "7075e377-7472-447a-b77e-86d481995e7b",
            "name": "Warsztat",
            "printers": [
                {"active": true, "name": "Prusa i3", "online": 1, "slug": "Prusa_i3"},
                {"active": true, "name": "Delta", "online": 0, "slug": "Delta"}
            ],
            "servername": "Repetier-Server",
            "version": "1.4.16"
        })))
        .mount(&s)
        .await;
    let found = probe_repetier(&client(), &s.uri()).await;
    assert_eq!(
        found,
        [
            ("Prusa i3 (Warsztat)".to_string(), Some("Prusa_i3".to_string())),
            ("Delta (Warsztat)".to_string(), Some("Delta".to_string()))
        ]
    );
}

#[tokio::test]
async fn repetier_slugs_unsafe_in_urls_are_skipped() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/printer/info"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "name": "Warsztat",
            "printers": [
                {"name": "Zły", "slug": "../../etc"},
                {"name": "Spacja", "slug": "a b"},
                {"name": "Dobry", "slug": "Prusa-i3_mk3"}
            ],
            "version": "1.4.16"
        })))
        .mount(&s)
        .await;
    let found = probe_repetier(&client(), &s.uri()).await;
    assert_eq!(found, [("Dobry (Warsztat)".to_string(), Some("Prusa-i3_mk3".to_string()))]);
    assert!(printer_link::repetier::valid_slug("Delta_2-x"));
    for bad in ["", "..", "a/b", "a?b", "ą", "a%2F"] {
        assert!(!printer_link::repetier::valid_slug(bad), "{bad}");
    }
}

fn port(s: &MockServer) -> u16 {
    s.address().port()
}

#[tokio::test]
async fn probe_does_not_follow_redirects() {
    // Serwer pod skanowanym adresem przekierowuje na „OctoPrint” gdzie indziej – to nie drukarka.
    let octo = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/version"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"api": "0.1", "server": "1.9.3", "text": "OctoPrint 1.9.3"})),
        )
        .mount(&octo)
        .await;
    let redirect = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", format!("{}/api/version", octo.uri()).as_str()),
        )
        .mount(&redirect)
        .await;
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed_port = closed.local_addr().unwrap().port();
    drop(closed);
    let ports = ProbePorts { moonraker: closed_port, http: port(&redirect), repetier: closed_port };
    let found = probe_host(&probe_client(Duration::from_secs(2)).unwrap(), Ipv4Addr::LOCALHOST, ports).await;
    assert!(found.iter().all(|f| f.kind == Kind::Creality), "{found:?}");
    // Bez przekierowania ten sam serwer jest rozpoznany.
    let ports = ProbePorts { http: port(&octo), ..ports };
    let found = probe_host(&probe_client(Duration::from_secs(2)).unwrap(), Ipv4Addr::LOCALHOST, ports).await;
    assert!(found.iter().any(|f| f.kind == Kind::Octoprint), "{found:?}");
}

#[tokio::test]
async fn probe_checks_services_concurrently() {
    // Każda usługa odpowiada po 1 s; po kolei sprawdzenie trwałoby ponad 3 s.
    let slow = || ResponseTemplate::new(200).set_delay(Duration::from_secs(1));
    let moon = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/server/info"))
        .respond_with(slow().set_body_json(json!({"result": {"moonraker_version": "v0.9.3"}})))
        .mount(&moon)
        .await;
    let http = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/version"))
        .respond_with(slow().set_body_json(json!({"api": "0.1", "server": "1.9.3", "text": "OctoPrint 1.9.3"})))
        .mount(&http)
        .await;
    let rep = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/printer/info"))
        .respond_with(
            slow().set_body_json(json!({"name": "S", "printers": [{"name": "P", "slug": "p"}], "version": "1"})),
        )
        .mount(&rep)
        .await;
    let ports = ProbePorts { moonraker: port(&moon), http: port(&http), repetier: port(&rep) };
    let t = Instant::now();
    let found = probe_host(&probe_client(Duration::from_secs(5)).unwrap(), Ipv4Addr::LOCALHOST, ports).await;
    let took = t.elapsed();
    let kinds: Vec<Kind> = found.iter().map(|f| f.kind).filter(|k| *k != Kind::Creality).collect();
    assert_eq!(kinds, [Kind::Moonraker, Kind::Octoprint, Kind::Repetier]);
    assert!(took < Duration::from_millis(2800), "{took:?}");
}
