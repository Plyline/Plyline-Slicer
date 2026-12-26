// SPDX-License-Identifier: AGPL-3.0-or-later
//! Aktualizacje presetów producentów przez sieć (jak pakiety producentów w PrusaSlicer).
//!
//! Indeks `profiles-index.json` (domyślnie z wydań GitHub, adres do zmiany w ustawieniach) wymienia
//! pakiety z wersją, SHA-256, rozmiarem i adresem archiwum. **Autentyczność**: indeks musi mieć
//! podpis Ed25519 (`profiles-index.json.sig`) kluczem wbudowanym w aplikację
//! (`profiles/update-keys.pub`); podpis jest sprawdzany przed odczytaniem indeksu, a archiwa – sumą
//! SHA-256 z podpisanego indeksu. Bez wbudowanego klucza aktualizacje są wyłączone („nie
//! skonfigurowane”). Własne źródło bez podpisu działa tylko po wyraźnej zgodzie użytkownika.
//! Indeks starszy od ostatnio przyjętego (albo z cofniętą wersją pakietu) jest odrzucany.
//!
//! **Zgoda**: sprawdzanie zwraca wpisy (id, wersja, SHA-256); podgląd pobiera pakiety i pokazuje
//! różnice presetów (z oznaczeniem G-code, temperatur, limitów i poleceń firmware); instalacja
//! przyjmuje dokładnie te wpisy i odmawia, gdy ponownie pobrany indeks się różni. Przed instalacją
//! zawsze powstaje migawka konfiguracji.
//!
//! **Sieć**: tylko HTTPS (HTTP wyłącznie dla niepodpisanego własnego źródła), najwyżej 3
//! przekierowania bez obniżenia do HTTP, archiwa na tym samym serwerze co indeks, bez adresów
//! prywatnych/lokalnych (poza hostem własnego źródła ustawionego przez użytkownika), limity czasu
//! i rozmiaru; `file://` tylko dla ścieżek lokalnych (bez UNC). Nic poza zapytaniem o pliki nie
//! jest wysyłane.

use crate::snapshots::{self, SnapshotMeta};
use crate::{AppState, CmdResult};
use config::Schema;
use config::bundle_diff::{self, KeyCategory, PackageDiff};
use config::bundles::{self, IndexEntry, IndexSeen, ProfilesIndex, VendorSource};
use config::signing::{self, PublicKey};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tauri::State;

/// Domyślny indeks: najnowsze wydanie osobnego repozytorium presetów (damian5602/plyline-profiles).
/// Jedyne miejsce adresu domyślnego źródła.
pub const DEFAULT_INDEX_URL: &str =
    "https://github.com/damian5602/plyline-profiles/releases/latest/download/profiles-index.json";
/// Zaufane klucze publiczne wbudowane w aplikację.
const EMBEDDED_KEYS: &str = include_str!("../../../profiles/update-keys.pub");
/// Najczęstsze automatyczne sprawdzanie.
const CHECK_INTERVAL_S: u64 = 24 * 3600;
/// Najwięcej przekierowań.
const MAX_REDIRECTS: usize = 3;
/// Limity tekstów z indeksu i pakietów pokazywanych w interfejsie.
pub(crate) const MAX_NAME: usize = 200;
pub(crate) const MAX_CHANGELOG: usize = 4000;
const MAX_VALUE: usize = 2000;

/// Klucze z `profiles/update-keys.pub` (błędny plik – brak kluczy, aktualizacje wyłączone).
pub fn embedded_keys() -> Vec<PublicKey> {
    signing::parse_public_keys(EMBEDDED_KEYS).unwrap_or_default()
}

// ---------- teksty spoza aplikacji ----------

/// Tekst z indeksu/pakietu do pokazania: bez znaków sterujących i niewidocznych (kierunek
/// tekstu, zerowa szerokość…), poza końcami wierszy gdy `multiline`; najwyżej `max` znaków.
pub fn clean_text(s: &str, max: usize, multiline: bool) -> String {
    let mut out: String = s
        .chars()
        .filter(|&c| (multiline && c == '\n') || !crate::post_process::is_hidden_char(c))
        .take(max + 1)
        .collect();
    if out.chars().count() > max {
        out = out.chars().take(max).collect::<String>() + "…";
    }
    out
}

/// Wartość presetu do pokazania: znaki niewidoczne jako widoczne `\u{…}` (nie usuwane – G-code
/// pokazuje to, co trafi do drukarki), skrócona do `max` znaków.
pub fn visible_text(s: &str, max: usize) -> String {
    let mut out = String::new();
    for (n, c) in s.chars().enumerate() {
        if n >= max {
            out.push('…');
            break;
        }
        if c != '\n' && crate::post_process::is_hidden_char(c) {
            out.push_str(&format!("\\u{{{:X}}}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

// ---------- adresy ----------

/// Ścieżka z adresu `file://`: na Windows tylko `file:///C:/…` (litera dysku, bez UNC `//`,
/// `\\`, `\\?\`, `\\.\`), gdzie indziej `file:///…`; host pusty albo `localhost`. Kodowanie
/// `%XX` jest dekodowane; `..`, `.`, `\`, znak NUL, zapytanie i fragment – odmowa.
fn file_url_path(url: &str) -> Option<PathBuf> {
    let rest = url.get(..7).filter(|s| s.eq_ignore_ascii_case("file://")).map(|_| &url[7..])?;
    let slash = rest.find('/')?;
    let host = &rest[..slash];
    if !(host.is_empty() || host.eq_ignore_ascii_case("localhost")) {
        return None;
    }
    let raw = &rest[slash..];
    if raw.starts_with("//") || raw.contains(['\\', '?', '#']) {
        return None;
    }
    let decoded = percent_decode(raw)?;
    if decoded.contains(['\\', '\0']) || decoded.starts_with("//") {
        return None;
    }
    if decoded.split('/').any(|seg| seg == ".." || seg == ".") {
        return None;
    }
    if cfg!(windows) {
        let b = decoded.as_bytes();
        let drive = b.len() >= 4 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' && b[3] == b'/';
        // Na Windows `:` poza literą dysku oznacza strumień NTFS.
        (drive && !decoded[3..].contains(':')).then(|| PathBuf::from(&decoded[1..]))
    } else {
        Some(PathBuf::from(decoded))
    }
}

/// Dekodowanie `%XX` (UTF-8); błędne kodowanie – `None`.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub(crate) fn is_file_url(url: &str) -> bool {
    url.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:"))
}

fn scheme_of(url: &str) -> String {
    url.split_once("://").map(|(s, _)| s.to_ascii_lowercase()).unwrap_or_default()
}

/// Adres niedostępny z internetu (pętla zwrotna, sieć prywatna, link-local, CGNAT, multicast…).
fn blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || o[0] >= 240
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return blocked_ip(IpAddr::V4(v4));
            }
            let s = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] == 0x2001 && s[1] == 0xdb8)
                || (s[0] == 0x64 && s[1] == 0xff9b)
        }
    }
}

/// Zasady połączeń dla jednego źródła aktualizacji.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetPolicy {
    /// Host, któremu wolno mieć adres prywatny (własne źródło użytkownika w sieci lokalnej).
    pub allow_host: Option<String>,
    /// Dozwolone `http://` (tylko niepodpisane własne źródło).
    pub allow_http: bool,
}

impl NetPolicy {
    fn host_allowed(&self, host: &str) -> bool {
        self.allow_host.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(host.trim_matches(['[', ']'])))
    }

    /// Sprawdza adres przed połączeniem: schemat i adres IP podany wprost.
    fn check_url(&self, url: &reqwest::Url) -> Result<(), String> {
        let not_allowed = || i18n::tr!("Address not allowed: {url}", url = url.as_str());
        match url.scheme() {
            "https" => {}
            "http" if self.allow_http => {}
            _ => return Err(not_allowed()),
        }
        let host = url.host_str().ok_or_else(not_allowed)?;
        let ip = host.trim_matches(['[', ']']).parse::<IpAddr>().ok();
        if ip.is_some_and(blocked_ip) && !self.host_allowed(host) {
            return Err(not_allowed());
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(not_allowed());
        }
        Ok(())
    }
}

/// Rozwiązywanie nazw bez adresów prywatnych (poza dozwolonym hostem) – nazwa wskazująca
/// sieć lokalną nie da się użyć do zapytań w głąb sieci użytkownika.
struct GuardedResolver(NetPolicy);

impl reqwest::dns::Resolve for GuardedResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        let allow = self.0.host_allowed(&host);
        Box::pin(async move {
            let addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((host.as_str(), 0)).await?.filter(|a| allow || !blocked_ip(a.ip())).collect();
            if addrs.is_empty() {
                let e = std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    i18n::tr!("{host} resolves only to local or private addresses", host = host),
                );
                return Err(Box::new(e) as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

fn client(policy: &NetPolicy) -> Result<reqwest::Client, String> {
    let redirect_policy = policy.clone();
    let redirects = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() > MAX_REDIRECTS {
            return attempt.error(i18n::tr!("too many redirects"));
        }
        let downgrade = attempt.url().scheme() == "http" && attempt.previous().iter().any(|u| u.scheme() == "https");
        if downgrade {
            return attempt.error(i18n::tr!("redirect from https to http"));
        }
        match redirect_policy.check_url(attempt.url()) {
            Ok(()) => attempt.follow(),
            Err(e) => attempt.error(e),
        }
    });
    reqwest::Client::builder()
        .user_agent(concat!("plyline/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .redirect(redirects)
        .https_only(!policy.allow_http)
        .dns_resolver(Arc::new(GuardedResolver(policy.clone())))
        .build()
        .map_err(|e| e.to_string())
}

/// Pobiera plik (najwyżej `max` bajtów). Komunikaty błędów są gotowe do pokazania.
pub async fn fetch(url: &str, max: u64, policy: &NetPolicy) -> Result<Vec<u8>, String> {
    fetch_progress(url, max, policy, |_| {}).await
}

pub async fn fetch_progress(
    url: &str,
    max: u64,
    policy: &NetPolicy,
    progress: impl Fn(u64),
) -> Result<Vec<u8>, String> {
    fetch_optional(url, max, policy, progress)
        .await?
        .ok_or_else(|| i18n::tr!("No preset updates are published at {url} (HTTP 404).", url = url))
}

/// Brak opublikowanego kanału (HTTP 404) to inny stan niż awaria połączenia.
pub async fn fetch_optional(
    url: &str,
    max: u64,
    policy: &NetPolicy,
    progress: impl Fn(u64),
) -> Result<Option<Vec<u8>>, String> {
    let not_allowed = || i18n::tr!("Address not allowed: {url}", url = url.chars().take(200).collect::<String>());
    if is_file_url(url) {
        let path = file_url_path(url).ok_or_else(not_allowed)?;
        return tokio::task::spawn_blocking(move || {
            bundles::read_limited(&path, max).map_err(|e| {
                if e.contains("too large") {
                    i18n::tr!("{url}: the file is too large", url = path.display())
                } else {
                    e
                }
            })
        })
        .await
        .map_err(|e| e.to_string())?
        .map(Some);
    }
    let parsed = reqwest::Url::parse(url).map_err(|_| not_allowed())?;
    policy.check_url(&parsed)?;
    let mut resp = client(policy)?
        .get(parsed)
        .send()
        .await
        .map_err(|e| i18n::tr!("Cannot connect to {url}: {err}", url = url, err = error_chain(&e)))?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(i18n::tr!("{url}: HTTP {status}", url = url, status = status.as_u16()));
    }
    if resp.content_length().is_some_and(|n| n > max) {
        return Err(i18n::tr!("{url}: the file is too large", url = url));
    }
    let mut data = Vec::new();
    let mut last = std::time::Instant::now();
    while let Some(chunk) = resp.chunk().await.map_err(|e| i18n::tr!("Download error: {err}", err = e))? {
        data.extend_from_slice(&chunk);
        if last.elapsed().as_millis() >= 200 {
            progress(data.len() as u64);
            last = std::time::Instant::now();
        }
        if data.len() as u64 > max {
            return Err(i18n::tr!("{url}: the file is too large", url = url));
        }
    }
    progress(data.len() as u64);
    Ok(Some(data))
}

/// Błąd z przyczynami (reqwest chowa powód odmowy przekierowania/rozwiązania nazwy).
fn error_chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        let t = c.to_string();
        if !s.contains(&t) {
            s.push_str(": ");
            s.push_str(&t);
        }
        cur = c.source();
    }
    s
}

// ---------- źródło i indeks ----------

/// Źródło aktualizacji z ustawień.
#[derive(Clone, Debug)]
pub struct Source {
    pub url: String,
    /// Adres ustawiony przez użytkownika (nie domyślny).
    pub custom: bool,
    /// Zgoda użytkownika na niepodpisane własne źródło.
    pub allow_unsigned: bool,
    pub keys: Vec<PublicKey>,
}

impl Source {
    /// Indeks bez podpisu: tylko własne źródło za zgodą użytkownika.
    pub fn unsigned(&self) -> bool {
        self.custom && self.allow_unsigned
    }

    pub fn configured(&self) -> bool {
        self.unsigned() || !self.keys.is_empty()
    }

    pub fn policy(&self) -> NetPolicy {
        let host = self
            .custom
            .then(|| {
                reqwest::Url::parse(&self.url)
                    .ok()
                    .and_then(|u| u.host_str().map(|h| h.trim_matches(['[', ']']).to_string()))
            })
            .flatten();
        NetPolicy { allow_host: host, allow_http: self.unsigned() && scheme_of(&self.url) == "http" }
    }

    /// Czy źródła można użyć (adres, klucze).
    pub fn check(&self) -> Result<(), String> {
        if !self.configured() {
            return Err(i18n::tr!(
                "Preset updates are not configured: this build has no public key to verify them. Use a custom source you trust (with the unsigned option) or a build with update keys."
            ));
        }
        match scheme_of(&self.url).as_str() {
            "https" => Ok(()),
            "file" if file_url_path(&self.url).is_some() => Ok(()),
            "http" if self.unsigned() => Ok(()),
            _ => Err(i18n::tr!("Use an https:// or file:// address (http:// only for an unsigned custom source)")),
        }
    }
}

/// Pobiera indeks, sprawdza podpis (przed odczytaniem), format i świeżość względem `seen`.
/// Zwraca indeks i czy był podpisany.
pub async fn fetch_index(src: &Source, seen: Option<&IndexSeen>) -> Result<(ProfilesIndex, bool), String> {
    src.check()?;
    let policy = src.policy();
    let bytes = fetch(&src.url, bundles::MAX_INDEX_SIZE, &policy).await?;
    let index = if src.unsigned() {
        bundles::verify_index(&bytes, None, &[])?
    } else {
        let sig = fetch(&bundles::signature_url(&src.url), signing::MAX_SIG_SIZE, &policy)
            .await
            .map_err(|e| i18n::tr!("The preset update index has no valid signature: {err}", err = e))?;
        bundles::verify_index(&bytes, Some(&sig), &src.keys)?
    };
    bundles::check_fresh(&index, seen)?;
    Ok((index, !src.unsigned()))
}

/// Pobiera archiwum pakietu, sprawdza je i rozpakowuje do katalogu tymczasowego.
async fn download_staged(
    index_url: &str,
    entry: &IndexEntry,
    policy: &NetPolicy,
    cache: &Path,
    bundled: &Path,
) -> Result<bundles::Staged, String> {
    let url = bundles::resolve_url(index_url, &entry.url)?;
    if is_file_url(&url) != is_file_url(index_url) {
        return Err(i18n::tr!("Address not allowed: {url}", url = url));
    }
    let bytes = fetch(&url, entry.size, policy).await?;
    let (cache, bundled, entry) = (cache.to_path_buf(), bundled.to_path_buf(), entry.clone());
    tokio::task::spawn_blocking(move || bundles::stage_bundle(&cache, &bundled, &entry, &bytes, Schema::builtin()))
        .await
        .map_err(|e| e.to_string())?
}

/// Pobiera archiwum pakietu i instaluje je do pamięci producentów.
pub async fn download_and_install(
    index_url: &str,
    entry: &IndexEntry,
    policy: &NetPolicy,
    cache: &Path,
    bundled: &Path,
) -> Result<config::bundles::VendorMeta, String> {
    let staged = download_staged(index_url, entry, policy, cache, bundled).await?;
    let (cache, entry) = (cache.to_path_buf(), entry.clone());
    tokio::task::spawn_blocking(move || bundles::commit_staged(&cache, &entry, staged))
        .await
        .map_err(|e| e.to_string())?
}

/// Czy aktualizacja pakietu `id` jest oferowana: tylko zainstalowany pakiet, gdy jest wczytany
/// (włączony albo potrzebny presetom użytkownika); wyłączone nie przypominają o sobie. Pakiety
/// spoza zainstalowanych nie są „aktualizacjami” – sekcja Producenci pokazuje je jako „do
/// pobrania” ([`crate::vendor_download`]), także w małym instalatorze, gdzie byłyby to wszystkie.
pub fn offered(id: &str, installed: &[VendorSource], _selection: bool) -> bool {
    installed.iter().find(|s| s.vendor == id).is_some_and(|s| s.loaded)
}

/// Pakiety z indeksu nowsze od zainstalowanych (tylko oferowane – [`offered`]).
fn newer(index: &ProfilesIndex, installed: &[VendorSource], selection: bool) -> Vec<IndexEntry> {
    bundles::available_updates(index, installed, env!("CARGO_PKG_VERSION"))
        .into_iter()
        .filter(|e| offered(&e.id, installed, selection))
        .cloned()
        .collect()
}

/// Czy zapisany jest wybór producentów.
fn has_selection(state: &AppState) -> Result<bool, String> {
    Ok(state.settings.lock().map_err(|e| e.to_string())?.data.enabled_vendors.is_some())
}

/// Wpisy indeksu dokładnie odpowiadające zgodzie użytkownika `refs` (id, wersja, SHA-256).
fn bind_consent(
    index: &ProfilesIndex,
    installed: &[VendorSource],
    selection: bool,
    refs: &[UpdateRef],
) -> Result<Vec<IndexEntry>, String> {
    let available = newer(index, installed, selection);
    refs.iter()
        .map(|r| {
            available
                .iter()
                .find(|e| e.id == r.id && e.version == r.version && e.sha256.eq_ignore_ascii_case(&r.sha256))
                .cloned()
                .ok_or_else(|| {
                    i18n::tr!(
                        "The update `{id}` {version} is no longer offered as reviewed (the index changed) – check for updates again",
                        id = clean_text(&r.id, 64, false),
                        version = clean_text(&r.version, 32, false)
                    )
                })
        })
        .collect()
}

// ---------- polecenia ----------

#[derive(Serialize)]
pub struct UpdatesInfo {
    /// Adres używany teraz.
    url: String,
    /// Adres własny (brak – domyślny).
    custom_url: Option<String>,
    default_url: &'static str,
    auto: bool,
    last_check: Option<u64>,
    vendors: Vec<VendorSource>,
    /// Czy aktualizacje mogą działać (jest klucz albo zgoda na niepodpisane własne źródło).
    configured: bool,
    /// Identyfikatory wbudowanych kluczy.
    keys: Vec<String>,
    /// Zgoda na niepodpisane własne źródło.
    allow_unsigned: bool,
}

#[derive(Serialize, Clone)]
pub struct PresetUpdate {
    id: String,
    name: String,
    version: String,
    /// Wersja używana teraz (brak – nowy producent).
    current: Option<String>,
    changelog: String,
    size: u64,
    sha256: String,
    /// Indeks był podpisany zaufanym kluczem.
    signed: bool,
}

/// Wskazanie aktualizacji zaakceptowanej przez użytkownika.
#[derive(Deserialize, Clone, Debug)]
pub struct UpdateRef {
    pub(crate) id: String,
    pub(crate) version: String,
    pub(crate) sha256: String,
}

#[derive(Serialize)]
pub struct CheckResult {
    /// `false`, gdy automatyczne sprawdzanie jest wyłączone albo było niedawno.
    checked: bool,
    updates: Vec<PresetUpdate>,
    error: Option<String>,
}

#[derive(Serialize)]
pub struct InstallResult {
    installed: Vec<PresetUpdate>,
    errors: Vec<String>,
    snapshot: SnapshotMeta,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct KeyView {
    key: String,
    old: Option<String>,
    new: Option<String>,
    category: Option<KeyCategory>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct PresetView {
    id: String,
    name: String,
    kind: config::PresetType,
    user: bool,
    keys: Vec<KeyView>,
    error: Option<String>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct FirmwareView {
    preset: String,
    key: String,
    code: String,
    line: String,
}

/// Różnice pakietu przygotowane do pokazania (teksty oczyszczone i skrócone).
#[derive(Serialize, Debug, PartialEq)]
pub struct DiffView {
    added: Vec<PresetView>,
    removed: Vec<PresetView>,
    changed: Vec<PresetView>,
    affected: Vec<PresetView>,
    firmware: Vec<FirmwareView>,
    truncated: bool,
}

#[derive(Serialize)]
pub struct PreviewItem {
    update: PresetUpdate,
    diff: Option<DiffView>,
    error: Option<String>,
}

fn value_text(v: &serde_json::Value) -> String {
    let s = match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    visible_text(&s, MAX_VALUE)
}

fn preset_view(p: bundle_diff::PresetDiff) -> PresetView {
    PresetView {
        id: visible_text(&p.id, MAX_NAME),
        name: clean_text(&p.name, MAX_NAME, false),
        kind: p.kind,
        user: p.user,
        keys: p
            .keys
            .into_iter()
            .map(|k| KeyView {
                key: visible_text(&k.key, MAX_NAME),
                old: k.old.as_ref().map(value_text),
                new: k.new.as_ref().map(value_text),
                category: k.category,
            })
            .collect(),
        error: p.error.map(|e| clean_text(&e, MAX_CHANGELOG, false)),
    }
}

pub fn diff_view(d: PackageDiff) -> DiffView {
    let list = |v: Vec<bundle_diff::PresetDiff>| v.into_iter().map(preset_view).collect();
    DiffView {
        added: list(d.added),
        removed: list(d.removed),
        changed: list(d.changed),
        affected: list(d.affected),
        firmware: d
            .firmware
            .into_iter()
            .map(|h| FirmwareView {
                preset: visible_text(&h.preset, MAX_NAME),
                key: visible_text(&h.key, MAX_NAME),
                code: h.code,
                line: visible_text(&h.line, MAX_NAME),
            })
            .collect(),
        truncated: d.truncated,
    }
}

pub(crate) fn source(state: &AppState) -> Result<Source, String> {
    let s = state.settings.lock().map_err(|e| e.to_string())?;
    let custom = s.data.preset_updates_url.clone().filter(|u| !u.trim().is_empty());
    Ok(Source {
        url: custom.clone().unwrap_or_else(|| DEFAULT_INDEX_URL.into()),
        custom: custom.is_some(),
        allow_unsigned: s.data.preset_updates_allow_unsigned,
        keys: embedded_keys(),
    })
}

pub(crate) fn seen(state: &AppState, url: &str) -> Result<Option<IndexSeen>, String> {
    Ok(state.settings.lock().map_err(|e| e.to_string())?.data.preset_index_seen.get(url).cloned())
}

/// Zapamiętuje przyjęty indeks (ochrona przed cofnięciem).
pub(crate) fn remember(state: &AppState, url: &str, index: &ProfilesIndex) -> Result<(), String> {
    let mut s = state.settings.lock().map_err(|e| e.to_string())?;
    let next = bundles::remember_index(index, s.data.preset_index_seen.get(url));
    if s.data.preset_index_seen.get(url) != Some(&next) {
        s.data.preset_index_seen.insert(url.to_string(), next);
        s.save()?;
    }
    Ok(())
}

pub(crate) fn vendors(state: &AppState) -> Result<Vec<VendorSource>, String> {
    Ok(state.vendors.read().map_err(|e| e.to_string())?.clone())
}

fn to_update(e: &IndexEntry, installed: &[VendorSource], signed: bool) -> PresetUpdate {
    let cur = installed.iter().find(|s| s.vendor == e.id);
    let name = e.name.clone().or_else(|| cur.and_then(|c| c.name.clone())).unwrap_or_else(|| e.id.clone());
    PresetUpdate {
        id: e.id.clone(),
        name: clean_text(&name, MAX_NAME, false),
        version: e.version.clone(),
        current: cur.and_then(|c| c.version.clone()),
        changelog: clean_text(&e.changelog, MAX_CHANGELOG, true),
        size: e.size,
        sha256: e.sha256.to_ascii_lowercase(),
        signed,
    }
}

fn info(state: &AppState) -> CmdResult<UpdatesInfo> {
    let s = state.settings.lock().map_err(|e| e.to_string())?.data.clone();
    let src = source(state)?;
    Ok(UpdatesInfo {
        url: src.url.clone(),
        custom_url: s.preset_updates_url,
        default_url: DEFAULT_INDEX_URL,
        auto: s.preset_updates_auto,
        last_check: s.preset_updates_last_check,
        vendors: vendors(state)?,
        configured: src.configured(),
        keys: src.keys.iter().map(|k| k.id.clone()).collect(),
        allow_unsigned: s.preset_updates_allow_unsigned,
    })
}

#[tauri::command]
pub fn preset_updates_info(state: State<AppState>) -> CmdResult<UpdatesInfo> {
    info(&state)
}

/// Zapisuje ustawienia aktualizacji presetów (pusty adres – domyślny). `allow_unsigned` dotyczy
/// tylko własnego źródła; `http://` wymaga tej zgody.
#[tauri::command]
pub fn preset_updates_settings(
    state: State<AppState>,
    auto: bool,
    url: Option<String>,
    allow_unsigned: Option<bool>,
) -> CmdResult<UpdatesInfo> {
    let url = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty() && u != DEFAULT_INDEX_URL);
    let allow_unsigned = allow_unsigned.unwrap_or(false) && url.is_some();
    if let Some(u) = &url {
        let src = Source { url: u.clone(), custom: true, allow_unsigned, keys: vec![] };
        let ok = match scheme_of(u).as_str() {
            "https" => reqwest::Url::parse(u).is_ok_and(|p| src.policy().check_url(&p).is_ok()),
            "http" => allow_unsigned && reqwest::Url::parse(u).is_ok(),
            "file" => file_url_path(u).is_some(),
            _ => false,
        };
        if !ok {
            return Err(i18n::tr!("Use an https:// or file:// address (http:// only for an unsigned custom source)"));
        }
    }
    {
        let mut s = state.settings.lock().map_err(|e| e.to_string())?;
        s.data.preset_updates_auto = auto;
        s.data.preset_updates_url = url;
        s.data.preset_updates_allow_unsigned = allow_unsigned;
        s.save()?;
    }
    // Dane wydania z poprzedniego źródła / zaufania nie mogą zostać użyte.
    *state.online.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    info(&state)
}

/// Sprawdza dostępność aktualizacji presetów. `manual = false` (przy starcie) – tylko gdy
/// włączone, skonfigurowane, nic innego nie trwa i nie częściej niż raz na dobę. Błędy sieci
/// trafiają do `error`, nie przerywają.
#[tauri::command]
pub async fn check_preset_updates(state: State<'_, AppState>, manual: bool) -> CmdResult<CheckResult> {
    let skipped = || CheckResult { checked: false, updates: Vec::new(), error: None };
    let _busy = if manual {
        state.update_lock.lock().await
    } else {
        match state.update_lock.try_lock() {
            Ok(g) => g,
            Err(_) => return Ok(skipped()),
        }
    };
    let src = source(&state)?;
    let now = snapshots::now();
    {
        let mut s = state.settings.lock().map_err(|e| e.to_string())?;
        let recent = s.data.preset_updates_last_check.is_some_and(|t| now.saturating_sub(t) < CHECK_INTERVAL_S);
        if !manual && (!s.data.preset_updates_auto || recent || !src.configured()) {
            return Ok(skipped());
        }
        s.data.preset_updates_last_check = Some(now);
        let _ = s.save();
    }
    let installed = vendors(&state)?;
    Ok(match fetch_index(&src, seen(&state, &src.url)?.as_ref()).await {
        Ok((index, signed)) => {
            remember(&state, &src.url, &index)?;
            let updates = newer(&index, &installed, has_selection(&state)?)
                .iter()
                .map(|e| to_update(e, &installed, signed))
                .collect();
            CheckResult { checked: true, updates, error: None }
        }
        Err(e) => CheckResult { checked: true, updates: Vec::new(), error: Some(e) },
    })
}

/// Podgląd zmian: pobiera wskazane pakiety, sprawdza je jak przy instalacji i zwraca różnice
/// presetów względem obecnego stanu (bez instalowania).
#[tauri::command]
pub async fn preview_preset_updates(
    state: State<'_, AppState>,
    updates: Vec<UpdateRef>,
) -> CmdResult<Vec<PreviewItem>> {
    let _busy = state.update_lock.lock().await;
    let src = source(&state)?;
    let installed = vendors(&state)?;
    let (index, signed) = fetch_index(&src, seen(&state, &src.url)?.as_ref()).await?;
    remember(&state, &src.url, &index)?;
    let todo = bind_consent(&index, &installed, has_selection(&state)?, &updates)?;
    let policy = src.policy();
    let mut out = Vec::new();
    for e in &todo {
        let update = to_update(e, &installed, signed);
        let item = match download_staged(&src.url, e, &policy, &state.vendor_cache, &state.system_dir).await {
            Ok(staged) => {
                let (cache, bundled, user, vendor) =
                    (state.vendor_cache.clone(), state.system_dir.clone(), state.user_dir.clone(), e.id.clone());
                let diff = tokio::task::spawn_blocking(move || {
                    let d = bundle_diff::diff_bundle(&staged.dir, &vendor, &bundled, &cache, Some(&user));
                    staged.discard();
                    d
                })
                .await
                .map_err(|e| e.to_string())?;
                PreviewItem { update, diff: Some(diff_view(diff)), error: None }
            }
            Err(err) => PreviewItem { update, diff: None, error: Some(err) },
        };
        out.push(item);
    }
    Ok(out)
}

/// Instaluje dokładnie te aktualizacje, na które użytkownik się zgodził (id, wersja, SHA-256);
/// odmawia, gdy ponownie pobrany indeks się różni. Migawka, pobranie, sprawdzenie, podmiana
/// katalogów producentów, przeładowanie biblioteki.
#[tauri::command]
pub async fn install_preset_updates(
    state: State<'_, AppState>,
    updates: Vec<UpdateRef>,
    selection: serde_json::Value,
) -> CmdResult<InstallResult> {
    let _busy = state.update_lock.lock().await;
    if updates.is_empty() {
        return Err(i18n::tr!("No preset updates to install"));
    }
    let src = source(&state)?;
    let installed = vendors(&state)?;
    let (index, signed) = fetch_index(&src, seen(&state, &src.url)?.as_ref()).await?;
    remember(&state, &src.url, &index)?;
    let todo = bind_consent(&index, &installed, has_selection(&state)?, &updates)?;
    let detail = todo.iter().map(|e| format!("{} {}", e.id, e.version)).collect::<Vec<_>>().join(", ");
    let snapshot = snapshots::take(&state, "before_update", &detail, selection)?;
    let policy = src.policy();
    let (mut done, mut errors) = (Vec::new(), Vec::new());
    for e in &todo {
        match download_and_install(&src.url, e, &policy, &state.vendor_cache, &state.system_dir).await {
            Ok(_) => done.push(to_update(e, &installed, signed)),
            Err(err) => errors.push(format!("{}: {err}", to_update(e, &installed, signed).name)),
        }
    }
    if !done.is_empty() {
        crate::reload_library(&state)?;
    }
    Ok(InstallResult { installed: done, errors, snapshot })
}

/// Usuwa zainstalowaną aktualizację producenta (powrót do presetów wbudowanych w aplikację);
/// najpierw migawka.
#[tauri::command]
pub async fn reset_vendor_presets(
    state: State<'_, AppState>,
    vendor: String,
    selection: serde_json::Value,
) -> CmdResult<SnapshotMeta> {
    let _busy = state.update_lock.lock().await;
    if !bundles::valid_vendor_id(&vendor) {
        return Err(i18n::tr!("Invalid vendor identifier `{id}`", id = clean_text(&vendor, 64, false)));
    }
    let in_cache =
        state.vendor_cache.join(&vendor).exists() || bundles::manifest_path(&state.vendor_cache, &vendor).exists();
    if !in_cache {
        return Err(i18n::tr!("No installed update for `{id}`", id = vendor));
    }
    // Pakiet pobrany bez wbudowanego odpowiednika (mały instalator): usunięcie zabrałoby presety
    // producenta razem z presetami użytkownika, które z nich dziedziczą.
    if bundles::read_vendor_meta(&state.system_dir.join(&vendor)).is_none() {
        return Err(i18n::tr!(
            "`{id}` was downloaded and has no copy bundled with the app – turn the manufacturer off under Manufacturers instead",
            id = vendor
        ));
    }
    let snapshot = snapshots::take(&state, "before_reset", &vendor, selection)?;
    bundles::remove_cached(&state.vendor_cache, &vendor)?;
    crate::reload_library(&state)?;
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let d = std::env::temp_dir().join(format!("plyline-vu-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Tmp(d)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Mała kopia wbudowanych presetów w `tmp/bundled` (generic, Creality, Prusa – wersje
    /// producentów 1.0.0): testy nie zależą od wersji ani rozmiaru biblioteki producentów.
    fn repo_profiles(tmp: &Tmp) -> PathBuf {
        let root = tmp.0.join("bundled");
        if !root.exists() {
            let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
            for v in ["generic", "creality", "prusa"] {
                copy_dir(&repo.join(v), &root.join(v));
            }
            for v in ["creality", "prusa"] {
                let meta = format!(r#"{{"vendor":"{v}","version":"1.0.0","changelog":"test"}}"#);
                std::fs::write(root.join(v).join(bundles::VENDOR_META), meta).unwrap();
            }
        }
        root
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            if e.path().is_dir() {
                copy_dir(&e.path(), &to.join(e.file_name()));
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }

    fn file_url(p: &Path) -> String {
        let s = p.to_string_lossy().replace('\\', "/");
        if s.starts_with('/') { format!("file://{s}") } else { format!("file:///{s}") }
    }

    fn test_key() -> signing::SecretKey {
        signing::SecretKey::from_seed(&[42; 32])
    }

    /// Wydanie z pakietem `prusa` w wersji `version`, reszta bez zmian; podpisane kluczem testowym.
    fn release_v(tmp: &Tmp, tag: &str, version: &str, generated: u64) -> PathBuf {
        let src = tmp.0.join(format!("src-{tag}"));
        copy_dir(&repo_profiles(tmp), &src);
        std::fs::write(
            src.join("prusa").join(bundles::VENDOR_META),
            format!(
                r#"{{"vendor":"prusa","version":"{version}","name":"Prusa\u202eResearch","changelog":"Better MK4S values\u0007"}}"#
            ),
        )
        .unwrap();
        let out = tmp.0.join(format!("release-{tag}"));
        bundles::build_bundles(&src, &out, None, generated).unwrap();
        bundles::sign_index_file(&out, &test_key()).unwrap();
        out
    }

    fn release(tmp: &Tmp) -> PathBuf {
        release_v(tmp, "a", "1.0.1", 1_700_000_000)
    }

    fn signed_source(url: String) -> Source {
        Source { url, custom: true, allow_unsigned: false, keys: vec![test_key().public()] }
    }

    fn unsigned_source(url: String) -> Source {
        Source { url, custom: true, allow_unsigned: true, keys: vec![] }
    }

    /// Prosty serwer HTTP: odpowiada na kolejne żądania plikami z `dir` (404, gdy brak), a na
    /// ścieżki z `redirects` – przekierowaniem 302.
    fn serve_with(dir: PathBuf, requests: usize, redirects: Vec<(String, String)>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(requests) {
                let mut s = stream.unwrap();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").trim_start_matches('/').to_string();
                let resp = if let Some((_, to)) = redirects.iter().find(|(from, _)| *from == path) {
                    format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .into_bytes()
                } else {
                    match std::fs::read(dir.join(&path)) {
                        Ok(body) => {
                            let mut r = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            )
                            .into_bytes();
                            r.extend(body);
                            r
                        }
                        Err(_) => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                    }
                };
                let _ = s.write_all(&resp);
            }
        });
        format!("http://{addr}")
    }

    fn serve(dir: PathBuf, requests: usize) -> String {
        serve_with(dir, requests, Vec::new())
    }

    fn refs(ups: &[IndexEntry]) -> Vec<UpdateRef> {
        ups.iter()
            .map(|e| UpdateRef { id: e.id.clone(), version: e.version.clone(), sha256: e.sha256.clone() })
            .collect()
    }

    #[test]
    fn file_urls() {
        if cfg!(windows) {
            assert_eq!(file_url_path("file:///C:/m/i.json"), Some(PathBuf::from("C:/m/i.json")));
            assert_eq!(file_url_path("file://localhost/C:/a%20b/i.json"), Some(PathBuf::from("C:/a b/i.json")));
            assert_eq!(
                file_url_path("file:///C:/za%C5%BC%C3%B3%C5%82%C4%87.json"),
                Some(PathBuf::from("C:/zażółć.json"))
            );
            // Bez litery dysku, UNC, ścieżki urządzeń, strumienie NTFS.
            assert_eq!(file_url_path("file:///home/u/i.json"), None);
            assert_eq!(file_url_path("file:////server/share/i.json"), None);
            assert_eq!(file_url_path("file:///%5C%5Cserver/share/i.json"), None);
            assert_eq!(file_url_path("file:///%2F%2Fserver/share/i.json"), None);
            assert_eq!(file_url_path("file:///C:/m/i.json:ads"), None);
            assert_eq!(file_url_path("file:///%5C%5C%3F%5CC:/i.json"), None);
            assert_eq!(file_url_path("file:///%5C%5C.%5Cpipe/x"), None);
        } else {
            assert_eq!(file_url_path("file:///home/u/i.json"), Some(PathBuf::from("/home/u/i.json")));
            assert_eq!(file_url_path("file://localhost/srv/a%20b.json"), Some(PathBuf::from("/srv/a b.json")));
            assert_eq!(file_url_path("file:////server/share"), None);
        }
        assert_eq!(file_url_path("file://server/share/i.json"), None);
        assert_eq!(file_url_path("file:///C:/m/../etc/i.json"), None);
        assert_eq!(file_url_path("file:///C:/m/%2e%2e/i.json"), None);
        assert_eq!(file_url_path("file:///C:/m/./i.json"), None);
        assert_eq!(file_url_path("file:///C:/m\\i.json"), None);
        assert_eq!(file_url_path("file:///C:/m/i.json?x"), None);
        assert_eq!(file_url_path("file:///C:/m/%zz.json"), None);
        assert_eq!(file_url_path("file:///C:/m/%00.json"), None);
        assert_eq!(file_url_path("https://x"), None);
    }

    #[test]
    fn disabled_vendors_are_not_offered_updates() {
        let src = |id: &str, enabled: bool, loaded: bool| VendorSource {
            vendor: id.into(),
            name: None,
            dir: PathBuf::from(id),
            version: Some("1.0.0".into()),
            bundled_version: Some("1.0.0".into()),
            cached_version: None,
            from_cache: false,
            cache_error: None,
            enabled,
            loaded,
            needed_by: Vec::new(),
        };
        // Bez wyboru producentów: wszyscy zainstalowani; pakiet spoza zainstalowanych nigdy (jest
        // „do pobrania” w sekcji Producenci, w małym instalatorze byłyby to wszystkie).
        let all = [src("prusa", true, true), src("bambu", true, true)];
        assert!(offered("bambu", &all, false) && !offered("newco", &all, false));
        assert!(offered("bambu", &all, true) && !offered("newco", &all, true));
        // Z wyborem: wyłączony nie, wyłączony-ale-potrzebny tak, nowy pakiet nie.
        let some = [src("prusa", true, true), src("bambu", false, false), src("creality", false, true)];
        assert!(offered("prusa", &some, true));
        assert!(!offered("bambu", &some, true));
        assert!(offered("creality", &some, true));
        assert!(!offered("newco", &some, true));
    }

    #[test]
    fn untrusted_text_is_cleaned() {
        assert_eq!(clean_text("Prusa\u{202E}Research\u{7}", 200, false), "PrusaResearch");
        assert_eq!(clean_text("a\nb\u{200B}", 200, true), "a\nb");
        assert_eq!(clean_text("a\nb", 200, false), "ab");
        assert_eq!(clean_text(&"x".repeat(300), 200, false).chars().count(), 201);
        assert_eq!(visible_text("M500\u{202E}x", 100), "M500\\u{202E}x");
        assert_eq!(visible_text("G28\nG1", 100), "G28\nG1");
        assert_eq!(visible_text(&"y".repeat(10), 4), "yyyy…");
    }

    #[test]
    fn private_addresses_are_blocked() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.88.74",
            "172.16.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "224.0.0.1",
        ] {
            assert!(blocked_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["140.82.121.4", "1.1.1.1", "2606:4700::1111"] {
            assert!(!blocked_ip(ip.parse().unwrap()), "{ip}");
        }
        let p = NetPolicy::default();
        assert!(p.check_url(&reqwest::Url::parse("https://169.254.169.254/x").unwrap()).is_err());
        assert!(p.check_url(&reqwest::Url::parse("https://[::1]/x").unwrap()).is_err());
        assert!(p.check_url(&reqwest::Url::parse("http://example.com/x").unwrap()).is_err());
        assert!(p.check_url(&reqwest::Url::parse("https://u:p@example.com/x").unwrap()).is_err());
        assert!(p.check_url(&reqwest::Url::parse("https://example.com/x").unwrap()).is_ok());
        // Własne źródło w sieci lokalnej: tylko jego host.
        let lan = NetPolicy { allow_host: Some("192.168.1.5".into()), allow_http: false };
        assert!(lan.check_url(&reqwest::Url::parse("https://192.168.1.5/x").unwrap()).is_ok());
        assert!(lan.check_url(&reqwest::Url::parse("https://192.168.1.6/x").unwrap()).is_err());
    }

    #[test]
    fn source_rules() {
        let none = |url: &str, custom: bool, unsigned: bool| Source {
            url: url.into(),
            custom,
            allow_unsigned: unsigned,
            keys: vec![],
        };
        // Bez kluczy: domyślne źródło wyłączone, z wyjaśnieniem.
        let err = none(DEFAULT_INDEX_URL, false, false).check().unwrap_err();
        assert!(err.contains("not configured"), "{err}");
        // Domyślne źródło nie może być „niepodpisane”.
        assert!(!none(DEFAULT_INDEX_URL, false, true).unsigned());
        assert!(none("https://m.example/i.json", true, true).check().is_ok());
        assert!(none("http://m.example/i.json", true, true).check().is_ok());
        let signed = |url: &str| Source { keys: vec![test_key().public()], ..none(url, true, false) };
        assert!(signed("http://m.example/i.json").check().is_err());
        assert!(signed("https://m.example/i.json").check().is_ok());
        assert!(signed("ftp://m.example/i.json").check().is_err());
        assert!(signed("file://server/share/i.json").check().is_err());
        assert_eq!(signed("https://m.example/i.json").policy().allow_host.as_deref(), Some("m.example"));
        assert!(!signed("https://m.example/i.json").policy().allow_http);
        assert_eq!(Source { custom: false, ..signed(DEFAULT_INDEX_URL) }.policy().allow_host, None);
        // Plik kluczy w repozytorium da się odczytać.
        signing::parse_public_keys(EMBEDDED_KEYS).unwrap();
    }

    #[tokio::test]
    async fn signed_check_preview_and_install_from_file_url() {
        let tmp = Tmp::new("file");
        let out = release(&tmp);
        let src = signed_source(file_url(&out.join(bundles::INDEX_FILE)));
        let installed = bundles::system_sources(&repo_profiles(&tmp), None);
        let (index, signed) = fetch_index(&src, None).await.unwrap();
        assert!(signed);
        let ups = newer(&index, &installed, false);
        assert_eq!(ups.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["prusa"]);
        let u = to_update(&ups[0], &installed, signed);
        assert_eq!(u.current.as_deref(), Some("1.0.0"));
        assert_eq!(u.name, "PrusaResearch");
        assert_eq!(u.changelog, "Better MK4S values");

        // Zgoda dokładnie na te wpisy; inna suma albo wersja – odmowa.
        assert!(bind_consent(&index, &installed, false, &refs(&ups)).is_ok());
        let mut wrong = refs(&ups);
        wrong[0].sha256 = "0".repeat(64);
        assert!(bind_consent(&index, &installed, false, &wrong).is_err());
        let mut wrong = refs(&ups);
        wrong[0].version = "1.0.2".into();
        assert!(bind_consent(&index, &installed, false, &wrong).is_err());

        let cache = tmp.0.join("cache");
        let policy = src.policy();
        let staged = download_staged(&src.url, &ups[0], &policy, &cache, &repo_profiles(&tmp)).await.unwrap();
        let diff = bundle_diff::diff_bundle(&staged.dir, "prusa", &repo_profiles(&tmp), &cache, None);
        staged.discard();
        let view = diff_view(diff);
        assert!(view.firmware.is_empty());

        let meta = download_and_install(&src.url, &ups[0], &policy, &cache, &repo_profiles(&tmp)).await.unwrap();
        assert_eq!(meta.version, "1.0.1");
        let now = bundles::system_sources(&repo_profiles(&tmp), Some(&cache));
        assert!(now.iter().any(|s| s.vendor == "prusa" && s.from_cache && s.version.as_deref() == Some("1.0.1")));
        assert!(newer(&fetch_index(&src, None).await.unwrap().0, &now, false).is_empty());
    }

    #[tokio::test]
    async fn tampered_or_unsigned_index_is_rejected() {
        let tmp = Tmp::new("tamper");
        let out = release(&tmp);
        let url = file_url(&out.join(bundles::INDEX_FILE));
        // Inny zaufany klucz.
        let other =
            Source { keys: vec![signing::SecretKey::from_seed(&[1; 32]).public()], ..signed_source(url.clone()) };
        assert!(fetch_index(&other, None).await.is_err());
        // Bez podpisu.
        std::fs::rename(out.join("profiles-index.json.sig"), out.join("sig.bak")).unwrap();
        let err = fetch_index(&signed_source(url.clone()), None).await.unwrap_err();
        assert!(err.contains("signature"), "{err}");
        // Zgoda na niepodpisane własne źródło – działa, oznaczone jako niepodpisane.
        let (_, signed) = fetch_index(&unsigned_source(url.clone()), None).await.unwrap();
        assert!(!signed);
        // Indeks zmieniony po podpisaniu (podmieniona suma archiwum).
        std::fs::rename(out.join("sig.bak"), out.join("profiles-index.json.sig")).unwrap();
        let path = out.join(bundles::INDEX_FILE);
        let text = std::fs::read_to_string(&path).unwrap();
        let mut index: serde_json::Value = serde_json::from_str(&text).unwrap();
        index["vendors"][0]["sha256"] = serde_json::json!("0".repeat(64));
        std::fs::write(&path, serde_json::to_string_pretty(&index).unwrap()).unwrap();
        let err = fetch_index(&signed_source(url), None).await.unwrap_err();
        assert!(err.contains("signature"), "{err}");
    }

    #[tokio::test]
    async fn rollback_to_older_signed_index_is_rejected() {
        let tmp = Tmp::new("rollback");
        let new = release_v(&tmp, "new", "1.0.2", 1_700_000_200);
        let old = release_v(&tmp, "old", "1.0.1", 1_700_000_100);
        let (index, _) = fetch_index(&signed_source(file_url(&new.join(bundles::INDEX_FILE))), None).await.unwrap();
        let seen = bundles::remember_index(&index, None);
        // Atakujący podsuwa starszy, poprawnie podpisany indeks.
        let err = fetch_index(&signed_source(file_url(&old.join(bundles::INDEX_FILE))), Some(&seen)).await.unwrap_err();
        assert!(err.contains("rollback"), "{err}");
    }

    #[tokio::test]
    async fn http_server_download_and_errors() {
        let tmp = Tmp::new("http");
        let out = release(&tmp);
        // Indeks, archiwum, brakujący plik, podmienione archiwum.
        let base = serve(out.clone(), 4);
        let url = format!("{base}/{}", bundles::INDEX_FILE);
        let src = unsigned_source(url.clone());
        let policy = src.policy();
        assert_eq!(policy.allow_host.as_deref(), Some("127.0.0.1"));
        assert!(policy.allow_http);
        let installed = bundles::system_sources(&repo_profiles(&tmp), None);
        let (index, _) = fetch_index(&src, None).await.unwrap();
        let ups = newer(&index, &installed, false);
        let cache = tmp.0.join("cache");
        download_and_install(&url, &ups[0], &policy, &cache, &repo_profiles(&tmp)).await.unwrap();

        let err = fetch(&format!("{base}/missing-index.json"), 1000, &policy).await.unwrap_err();
        assert!(err.contains("404"), "{err}");

        // Archiwum podmienione na serwerze: suma się nie zgadza, pamięć bez zmian.
        let zip = out.join(&ups[0].url);
        let mut bytes = std::fs::read(&zip).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        std::fs::write(&zip, bytes).unwrap();
        let err = download_and_install(&url, &ups[0], &policy, &tmp.0.join("cache2"), &repo_profiles(&tmp))
            .await
            .unwrap_err();
        assert!(err.contains("SHA-256"), "{err}");
        assert!(!tmp.0.join("cache2/prusa").exists());
    }

    #[tokio::test]
    async fn network_policy_blocks_local_targets_and_bad_redirects() {
        let tmp = Tmp::new("ssrf");
        std::fs::write(tmp.0.join("i.json"), "{}").unwrap();
        let base = serve_with(
            tmp.0.clone(),
            8,
            vec![
                ("to-other".into(), "http://10.0.0.1/i.json".into()),
                ("loop1".into(), "/loop2".into()),
                ("loop2".into(), "/loop3".into()),
                ("loop3".into(), "/loop4".into()),
                ("loop4".into(), "/i.json".into()),
                ("ok".into(), "/i.json".into()),
            ],
        );
        // Domyślne zasady: brak http i adresów lokalnych.
        assert!(fetch(&format!("{base}/i.json"), 100, &NetPolicy::default()).await.is_err());
        let lan = NetPolicy { allow_host: Some("127.0.0.1".into()), allow_http: true };
        assert_eq!(fetch(&format!("{base}/ok"), 100, &lan).await.unwrap(), b"{}");
        // Przekierowanie na inny adres prywatny – odmowa.
        let err = fetch(&format!("{base}/to-other"), 100, &lan).await.unwrap_err();
        assert!(err.contains("not allowed"), "{err}");
        // Za dużo przekierowań.
        assert!(fetch(&format!("{base}/loop1"), 100, &lan).await.is_err());
        // Nazwa rozwiązywana do adresu lokalnego – odmowa (poza dozwolonym hostem).
        let https = NetPolicy::default();
        let err = fetch("https://localhost:1/i.json", 100, &https).await.unwrap_err();
        assert!(err.contains("local") || err.contains("private"), "{err}");
    }

    #[tokio::test]
    async fn unreachable_or_unsupported_addresses() {
        let p = NetPolicy::default();
        assert!(fetch("ftp://example.com/a", 10, &p).await.is_err());
        assert!(fetch("file://server/share/a.json", 10, &p).await.is_err());
        // Zamknięty port – błąd połączenia, nie panika.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let lan = NetPolicy { allow_host: Some("127.0.0.1".into()), allow_http: true };
        assert!(fetch(&format!("http://127.0.0.1:{port}/i.json"), 10, &lan).await.is_err());
        let tmp = Tmp::new("big");
        std::fs::write(tmp.0.join("big.json"), vec![b'x'; 100]).unwrap();
        assert!(fetch(&file_url(&tmp.0.join("big.json")), 10, &p).await.is_err());
        assert_eq!(fetch(&file_url(&tmp.0.join("big.json")), 100, &p).await.unwrap().len(), 100);
        // Katalog zamiast pliku.
        assert!(fetch(&file_url(&tmp.0), 1000, &p).await.is_err());
    }
}
