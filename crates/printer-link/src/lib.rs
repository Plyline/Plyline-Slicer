// SPDX-License-Identifier: AGPL-3.0-or-later
//! Komunikacja z drukarkami w sieci lokalnej.
//!
//! Wspólny interfejs ([`Printer`]) dla protokołów:
//! - [`moonraker`] – Klipper (Mainsail/Fluidd, Creality K1/K2 z Moonrakerem),
//! - [`octoprint`] – OctoPrint,
//! - [`prusalink`] – PrusaLink (MK4/MK4S, MK3.9, MINI+, XL, CORE One).
//!
//! Status odczytywany jest odpytywaniem (polling); subskrypcje WebSocket – później.

pub mod digest;
pub mod moonraker;
pub mod octoprint;
pub mod prusalink;

use serde::{Deserialize, Serialize};
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Moonraker,
    Octoprint,
    Prusalink,
}

/// Dane połączenia. `secret` to klucz API (Moonraker, OctoPrint, PrusaLink)
/// albo hasło (PrusaLink z Digest – wtedy `user` jest ustawiony, zwykle `maker`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Connection {
    pub kind: Kind,
    /// Adres, np. `192.168.1.50`, `k1max.local:7125`, `http://octopi.local`.
    pub host: String,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default, skip_serializing)]
    pub secret: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Gotowa, nic nie drukuje.
    Idle,
    Printing,
    Paused,
    /// Wydruk zakończony (czeka na zdjęcie z płyty / potwierdzenie).
    Finished,
    Cancelled,
    /// Zajęta czymś innym (np. kalibracja, rozgrzewanie bez zadania).
    Busy,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Temp {
    pub actual: f64,
    pub target: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    pub state: State,
    /// Komunikat drukarki (błąd, stan Klippera itp.).
    pub message: Option<String>,
    pub file: Option<String>,
    /// 0..1
    pub progress: Option<f64>,
    pub elapsed_s: Option<f64>,
    pub remaining_s: Option<f64>,
    pub nozzle: Option<Temp>,
    pub bed: Option<Temp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Pause,
    Resume,
    Cancel,
}

#[derive(Debug, Clone, Serialize)]
pub struct Info {
    /// Np. „Moonraker v0.9.3, Klipper v0.12.0”.
    pub description: String,
    /// Czy protokół obsługuje konsolę G-code.
    pub console: bool,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("nie można połączyć się z {0}: {1}")]
    Connect(String, String),
    #[error("odmowa dostępu – sprawdź klucz API lub hasło")]
    Unauthorized,
    #[error("drukarka zwróciła błąd {0}: {1}")]
    Http(u16, String),
    #[error("nieoczekiwana odpowiedź drukarki: {0}")]
    Protocol(String),
    #[error("{0} nie obsługuje tej operacji")]
    Unsupported(&'static str),
    #[error("drukarka jest zajęta: {0}")]
    Busy(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Adres bazowy z wpisu użytkownika: dopisuje `http://`, usuwa końcowy `/`.
pub fn base_url(host: &str) -> String {
    let h = host.trim().trim_end_matches('/');
    if h.starts_with("http://") || h.starts_with("https://") { h.to_string() } else { format!("http://{h}") }
}

pub(crate) fn client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder().timeout(timeout).connect_timeout(Duration::from_secs(5)).build().expect("klient HTTP")
}

pub(crate) fn map_send_err(url: &str, e: reqwest::Error) -> Error {
    Error::Connect(url.to_string(), if e.is_timeout() { "przekroczono czas".into() } else { e.to_string() })
}

/// Sprawdza kod odpowiedzi; przy błędzie zwraca treść (skróconą) w komunikacie.
pub(crate) async fn check(resp: reqwest::Response) -> Result<reqwest::Response> {
    let code = resp.status();
    if code.is_success() {
        return Ok(resp);
    }
    if code.as_u16() == 401 || code.as_u16() == 403 {
        return Err(Error::Unauthorized);
    }
    let mut body = resp.text().await.unwrap_or_default();
    body.truncate(300);
    if code.as_u16() == 409 {
        return Err(Error::Busy(body));
    }
    Err(Error::Http(code.as_u16(), body))
}

/// Połączenie z jedną drukarką.
pub struct Printer {
    conn: Connection,
    base: String,
    http: reqwest::Client,
    upload_http: reqwest::Client,
    /// Ostatnie wyzwanie Digest (PrusaLink) – ponownie używane z rosnącym `nc`.
    digest: std::sync::Mutex<Option<digest::Challenge>>,
}

impl Printer {
    pub fn new(conn: Connection) -> Printer {
        let base = base_url(&conn.host);
        Printer {
            conn,
            base,
            http: client(Duration::from_secs(10)),
            upload_http: client(Duration::from_secs(600)),
            digest: std::sync::Mutex::new(None),
        }
    }

    pub fn kind(&self) -> Kind {
        self.conn.kind
    }

    /// Sprawdza połączenie i uprawnienia; zwraca opis oprogramowania drukarki.
    pub async fn info(&self) -> Result<Info> {
        match self.conn.kind {
            Kind::Moonraker => moonraker::info(self).await,
            Kind::Octoprint => octoprint::info(self).await,
            Kind::Prusalink => prusalink::info(self).await,
        }
    }

    pub async fn status(&self) -> Result<Status> {
        match self.conn.kind {
            Kind::Moonraker => moonraker::status(self).await,
            Kind::Octoprint => octoprint::status(self).await,
            Kind::Prusalink => prusalink::status(self).await,
        }
    }

    /// Wysyła plik G-code; z `start` od razu rozpoczyna druk.
    pub async fn upload(&self, filename: &str, data: Vec<u8>, start: bool) -> Result<()> {
        match self.conn.kind {
            Kind::Moonraker => moonraker::upload(self, filename, data, start).await,
            Kind::Octoprint => octoprint::upload(self, filename, data, start).await,
            Kind::Prusalink => prusalink::upload(self, filename, data, start).await,
        }
    }

    pub async fn command(&self, cmd: Command) -> Result<()> {
        match self.conn.kind {
            Kind::Moonraker => moonraker::command(self, cmd).await,
            Kind::Octoprint => octoprint::command(self, cmd).await,
            Kind::Prusalink => prusalink::command(self, cmd).await,
        }
    }

    /// Wysyła polecenia G-code (konsola). PrusaLink tego nie obsługuje.
    pub async fn gcode(&self, script: &str) -> Result<()> {
        match self.conn.kind {
            Kind::Moonraker => moonraker::gcode(self, script).await,
            Kind::Octoprint => octoprint::gcode(self, script).await,
            Kind::Prusalink => Err(Error::Unsupported("PrusaLink")),
        }
    }

    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// Żądanie z kluczem API w nagłówku `X-Api-Key` (jeśli podany i nie ma użytkownika Digest).
    pub(crate) fn req(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.req_with(&self.http, method, path)
    }

    pub(crate) fn req_with(
        &self,
        client: &reqwest::Client,
        method: reqwest::Method,
        path: &str,
    ) -> reqwest::RequestBuilder {
        let mut r = client.request(method, self.url(path));
        if self.conn.user.is_none()
            && let Some(key) = self.conn.secret.as_deref().filter(|k| !k.is_empty())
        {
            r = r.header("X-Api-Key", key);
        }
        r
    }

    pub(crate) async fn get_json(&self, path: &str) -> Result<serde_json::Value> {
        let url = self.url(path);
        let resp = self.req(reqwest::Method::GET, path).send().await.map_err(|e| map_send_err(&url, e))?;
        check(resp).await?.json().await.map_err(|e| Error::Protocol(e.to_string()))
    }

    pub(crate) async fn post_json(&self, path: &str, body: serde_json::Value) -> Result<()> {
        let url = self.url(path);
        let resp = self.req(reqwest::Method::POST, path).json(&body).send().await.map_err(|e| map_send_err(&url, e))?;
        check(resp).await.map(|_| ())
    }
}

/// Liczba z pola JSON (także z liczb całkowitych).
pub(crate) fn num(v: &serde_json::Value, path: &[&str]) -> Option<f64> {
    let mut cur = v;
    for p in path {
        cur = cur.get(p)?;
    }
    cur.as_f64()
}

pub(crate) fn text(v: &serde_json::Value, path: &[&str]) -> Option<String> {
    let mut cur = v;
    for p in path {
        cur = cur.get(p)?;
    }
    cur.as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_normalizes() {
        assert_eq!(base_url("192.168.1.5"), "http://192.168.1.5");
        assert_eq!(base_url(" k1.local:7125/ "), "http://k1.local:7125");
        assert_eq!(base_url("https://octo.example/"), "https://octo.example");
    }
}
