// SPDX-License-Identifier: AGPL-3.0-or-later
//! Rozpoznawanie Dueta i Repetier-Servera przy wyszukiwaniu drukarek – na atrapie serwera HTTP.
//! Odpowiedzi wzorowane na dokumentacji: RRF `rr_model` (Duet3D/RepRapFirmware wiki
//! „HTTP requests”), DSF `/machine/status`, Repetier-Server `/printer/info`
//! (repetier-server.com/manuals/programming/API).

use printer_link::discovery::{probe_duet, probe_repetier};
use serde_json::json;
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
