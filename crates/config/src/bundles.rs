// SPDX-License-Identifier: AGPL-3.0-or-later
//! Pakiety presetów producentów (vendor bundles) i ich aktualizacje.
//!
//! Każdy podkatalog `profiles/<vendor>/` to jeden pakiet z plikiem [`VENDOR_META`]
//! (`_vendor.json`: identyfikator, wersja, opis zmian). Wydanie publikuje archiwa `.zip` pakietów
//! i indeks `profiles-index.json` ([`ProfilesIndex`]); aplikacja instaluje nowsze pakiety do
//! „pamięci producentów” w danych użytkownika ([`install_bundle`]). Przy wczytywaniu
//! ([`load_system`]) pakiet z pamięci zastępuje wbudowany tylko wtedy, gdy ma nowszą wersję –
//! wbudowane presety zostają rezerwą.
//!
//! Indeks jest podpisany (Ed25519, [`crate::signing`]) i sprawdzany przed odczytaniem; zawiera
//! czas wygenerowania ([`ProfilesIndex::generated`]), więc aplikacja odrzuca indeks starszy od
//! ostatnio przyjętego ([`check_fresh`]). Archiwum przed aktywacją jest sprawdzane: suma SHA-256
//! i rozmiar z indeksu, bezpieczne nazwy plików (bez wyjścia poza katalog, nazw urządzeń Windows,
//! dowiązań i zbyt dużych plików), tylko pliki `.json`, każdy preset przechodzi walidację
//! względem schematu. Katalog producenta jest podmieniany w całości, a obok zapisywany jest
//! manifest ([`CacheManifest`]) sprawdzany przy każdym wczytaniu.
//!
//! Wybór producentów ([`load_library_selected`]): wczytywane są tylko pakiety włączonych
//! producentów (i zawsze [`ALWAYS_ENABLED`]) oraz pakiety, od których zależą wczytane presety
//! użytkownika albo wskazane presety (np. „Moje drukarki”) – wyłączenie producenta nie psuje
//! presetów, które z niego dziedziczą.
//!
//! Mały instalator ma tylko pakiet `generic`; pozostałe pakiety są pobierane do pamięci
//! producentów tą samą podpisaną ścieżką co aktualizacje. Pakiet z pamięci bez wbudowanego
//! odpowiednika jest używany wprost ([`system_sources`]); brakujące pakiety, od których zależą
//! presety użytkownika, wskazuje [`missing_packages`].

use crate::diag::{Diagnostic, Severity};
use crate::library::PresetLibrary;
use crate::preset::Origin;
use crate::schema::Schema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Plik metadanych pakietu w katalogu producenta (nie jest presetem, `load_dir` go pomija).
pub const VENDOR_META: &str = "_vendor.json";
/// Wartość pola `format` indeksu.
pub const INDEX_FORMAT: &str = "plyline-profiles-index";
/// Nazwa pliku indeksu w wydaniu.
pub const INDEX_FILE: &str = "profiles-index.json";
/// Obsługiwana wersja formatu indeksu (2: podpis i wymagany czas `generated`).
pub const INDEX_VERSION: u32 = 2;
/// Plik podpisu indeksu (obok indeksu).
pub const SIG_SUFFIX: &str = ".sig";
/// Przyrostek manifestu zainstalowanego pakietu w pamięci (`<vendor>.manifest.json`).
pub const MANIFEST_SUFFIX: &str = ".manifest.json";
/// Najwięcej części wersji i największa część.
pub const MAX_VERSION_PARTS: usize = 4;
pub const MAX_VERSION_PART: u64 = 9999;
/// Największa głębokość ścieżki w archiwum.
pub const MAX_DEPTH: usize = 8;
/// Największy indeks.
pub const MAX_INDEX_SIZE: u64 = 1024 * 1024;
/// Największe archiwum pakietu.
pub const MAX_ARCHIVE_SIZE: u64 = 32 * 1024 * 1024;
/// Największy pojedynczy plik w archiwum (po rozpakowaniu).
pub const MAX_ENTRY_SIZE: u64 = 2 * 1024 * 1024;
/// Największy łączny rozmiar po rozpakowaniu.
pub const MAX_UNPACKED_SIZE: u64 = 64 * 1024 * 1024;
/// Najwięcej wpisów w archiwum.
pub const MAX_ENTRIES: usize = 10_000;
/// Największy obrazek w pakiecie (miniatury modeli `metadata.cover`).
pub const MAX_IMAGE_SIZE: u64 = 1024 * 1024;

/// Obrazek modelu dozwolony w pakiecie obok presetów `.json`: PNG, JPEG albo WebP.
pub fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["png", "jpg", "jpeg", "webp"].contains(&e.to_ascii_lowercase().as_str()))
}

/// Największy bok obrazka modelu (px) – miniatura; większe odrzucane (ochrona przed
/// „bombami” – mały plik, ogromny obraz po zdekodowaniu).
pub const MAX_IMAGE_SIDE: u32 = 512;

/// Wymiary obrazka PNG (IHDR), JPEG (SOFn) albo WebP (VP8 / VP8L / VP8X) z nagłówka, bez
/// dekodowania; `None` – nie jest to obrazek żadnego z tych formatów albo nagłówek uszkodzony.
pub fn image_size(data: &[u8]) -> Option<(u32, u32)> {
    let be16 = |i: usize| Some(u16::from_be_bytes(data.get(i..i + 2)?.try_into().ok()?) as u32);
    let le = |i: usize, n: usize| -> Option<u32> {
        Some(data.get(i..i + n)?.iter().rev().fold(0u32, |a, b| (a << 8) | *b as u32))
    };
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        if data.get(12..16)? != b"IHDR" {
            return None;
        }
        let w = u32::from_be_bytes(data.get(16..20)?.try_into().ok()?);
        let h = u32::from_be_bytes(data.get(20..24)?.try_into().ok()?);
        return Some((w, h));
    }
    if data.starts_with(&[0xff, 0xd8, 0xff]) {
        let mut i = 2;
        while i + 4 <= data.len() {
            if data[i] != 0xff {
                return None;
            }
            let m = data[i + 1];
            match m {
                0xff => i += 1,
                0x01 | 0xd0..=0xd8 => i += 2,
                0xc0..=0xcf if !matches!(m, 0xc4 | 0xc8 | 0xcc) => return Some((be16(i + 7)?, be16(i + 5)?)),
                0xd9 | 0xda => return None,
                _ => i += 2 + be16(i + 2)? as usize,
            }
        }
        return None;
    }
    if data.len() > 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return match data.get(12..16)? {
            b"VP8 " => Some((le(26, 2)? & 0x3fff, le(28, 2)? & 0x3fff)),
            b"VP8L" => {
                let b = le(21, 4)?;
                Some(((b & 0x3fff) + 1, ((b >> 14) & 0x3fff) + 1))
            }
            b"VP8X" => Some((le(24, 3)? + 1, le(27, 3)? + 1)),
            _ => None,
        };
    }
    None
}

/// Sprawdza obrazek modelu: PNG/JPEG/WebP z poprawnym nagłówkiem, boki 1…[`MAX_IMAGE_SIDE`] px.
pub fn check_image(data: &[u8]) -> Result<(), String> {
    match image_size(data) {
        None => Err(i18n::tr!("not a PNG, JPEG or WebP picture")),
        Some((w, h)) if w == 0 || h == 0 || w > MAX_IMAGE_SIDE || h > MAX_IMAGE_SIDE => Err(i18n::tr!(
            "picture too large: {w}×{h} px (at most {max} px per side)",
            w = w,
            h = h,
            max = MAX_IMAGE_SIDE
        )),
        Some(_) => Ok(()),
    }
}

/// `_vendor.json`: opis pakietu producenta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VendorMeta {
    /// Identyfikator = nazwa katalogu (`prusa`, `bambu`…).
    pub vendor: String,
    /// Wersja pakietu (`1.0.0`); porównywana przez [`compare_versions`].
    pub version: String,
    /// Nazwa wyświetlana.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Opis zmian tej wersji (zwykły tekst / Markdown).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changelog: Option<String>,
}

/// Indeks pakietów (`profiles-index.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfilesIndex {
    pub format: String,
    pub version: u32,
    /// Kiedy zbudowano indeks (sekundy od epoki Unix; podpisane razem z indeksem). Indeks
    /// starszy od ostatnio przyjętego jest odrzucany (ochrona przed cofnięciem/zamrożeniem).
    pub generated: u64,
    pub vendors: Vec<IndexEntry>,
    /// Katalog drukarek wydania ([`crate::catalog::CATALOG_FILE`]); opcjonalny – starsze wydania
    /// go nie mają, starsze aplikacje pomijają to pole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog: Option<CatalogRef>,
}

/// Plik katalogu drukarek wskazany w indeksie: adres (względny – obok indeksu), SHA-256 i rozmiar.
/// Podpis indeksu obejmuje sumę, więc katalog jest tak samo wiarygodny jak archiwa pakietów.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogRef {
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

/// Jeden pakiet w indeksie.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndexEntry {
    /// Identyfikator producenta (nazwa katalogu).
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub version: String,
    /// Adres archiwum `.zip`; względny – względem adresu indeksu.
    pub url: String,
    /// SHA-256 archiwum (64 znaki szesnastkowe).
    pub sha256: String,
    /// Rozmiar archiwum w bajtach.
    pub size: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub changelog: String,
    /// Najstarsza wersja aplikacji, która rozumie ten pakiet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_app_version: Option<String>,
}

/// Skąd wczytano presety producenta.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VendorSource {
    pub vendor: String,
    pub name: Option<String>,
    pub dir: PathBuf,
    /// Wersja użyta (z pamięci albo wbudowana).
    pub version: Option<String>,
    /// Wersja wbudowana w aplikację.
    pub bundled_version: Option<String>,
    /// Wersja w pamięci producentów (także gdy starsza i pominięta).
    pub cached_version: Option<String>,
    /// Czy użyto pakietu z pamięci.
    pub from_cache: bool,
    /// Pakiet w pamięci nie przeszedł sprawdzenia manifestu (używany jest wbudowany).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_error: Option<String>,
    /// Producent wybrany przez użytkownika (ustawienie „Producenci”; bez ustawienia – wszyscy).
    pub enabled: bool,
    /// Pakiet wczytany do biblioteki: włączony albo potrzebny presetom użytkownika / drukarkom.
    pub loaded: bool,
    /// Wyłączony, ale wczytany, bo potrzebują go te presety (identyfikatory, najwyżej
    /// [`MAX_NEEDED_BY`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needed_by: Vec<String>,
}

/// Pakiet zawsze włączony (wspólne presety bazowe `fdm.*.common` i generyczne).
pub const ALWAYS_ENABLED: &str = "generic";
/// Najwięcej presetów zapamiętanych w [`VendorSource::needed_by`].
pub const MAX_NEEDED_BY: usize = 20;

/// Czy producent `vendor` jest włączony w wyborze `enabled` (`None` – wszyscy).
pub fn vendor_enabled(enabled: Option<&BTreeSet<String>>, vendor: &str) -> bool {
    vendor == ALWAYS_ENABLED || enabled.is_none_or(|e| e.contains(vendor))
}

// ---------- wersje ----------

/// „v1.2.3”, „1.2”, „1.2.3-beta” → [1, 2, 3] (końcowe zera pomijane, część po `-`/`+` też).
/// Najwyżej [`MAX_VERSION_PARTS`] części, każda najwyżej [`MAX_VERSION_PART`] (same cyfry).
pub fn parse_version(s: &str) -> Option<Vec<u64>> {
    if s.len() > 64 {
        return None;
    }
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    if core.is_empty() || core.split('.').count() > MAX_VERSION_PARTS {
        return None;
    }
    let mut parts = core
        .split('.')
        .map(|p| {
            (!p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit()))
                .then(|| p.parse::<u64>().ok())
                .flatten()
                .filter(|&n| n <= MAX_VERSION_PART)
        })
        .collect::<Option<Vec<_>>>()?;
    while parts.len() > 1 && parts.last() == Some(&0) {
        parts.pop();
    }
    Some(parts)
}

/// Porównanie wersji; `None`, gdy któraś jest niepoprawna.
pub fn compare_versions(a: &str, b: &str) -> Option<Ordering> {
    Some(parse_version(a)?.cmp(&parse_version(b)?))
}

/// Czy `candidate` jest nowsza od `current` (brak `current` – każda poprawna jest nowsza).
pub fn is_newer(candidate: &str, current: Option<&str>) -> bool {
    match current {
        None => parse_version(candidate).is_some(),
        Some(cur) => compare_versions(candidate, cur) == Some(Ordering::Greater),
    }
}

/// Poprawny identyfikator producenta: małe litery, cyfry, `-`, `_` (bezpieczny jako nazwa katalogu).
pub fn valid_vendor_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && !id.starts_with(['-', '_'])
}

// ---------- indeks ----------

/// Wczytuje i sprawdza indeks.
pub fn parse_index(text: &str) -> Result<ProfilesIndex, String> {
    let index: ProfilesIndex = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| i18n::tr!("Invalid preset update index: {err}", err = e))?;
    if index.format != INDEX_FORMAT {
        return Err(i18n::tr!("Not a preset update index (format `{format}`)", format = index.format));
    }
    if index.version != INDEX_VERSION {
        return Err(i18n::tr!("Unsupported preset update index version {version}", version = index.version));
    }
    if index.generated == 0 {
        return Err(i18n::tr!("The preset update index has no generation time"));
    }
    let mut seen = HashSet::new();
    for e in &index.vendors {
        let bad = |what: &str| i18n::tr!("Preset update index, vendor `{id}`: {what}", id = e.id, what = what);
        if !valid_vendor_id(&e.id) {
            return Err(bad(&i18n::tr!("invalid identifier")));
        }
        if !seen.insert(e.id.as_str()) {
            return Err(bad(&i18n::tr!("listed twice")));
        }
        if parse_version(&e.version).is_none() {
            return Err(bad(&i18n::tr!("invalid version `{version}`", version = e.version)));
        }
        if e.sha256.len() != 64 || !e.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(bad(&i18n::tr!("invalid SHA-256")));
        }
        if e.size == 0 || e.size > MAX_ARCHIVE_SIZE {
            return Err(bad(&i18n::tr!("invalid archive size")));
        }
        if e.url.trim().is_empty() {
            return Err(bad(&i18n::tr!("missing address")));
        }
    }
    if let Some(c) = &index.catalog {
        let valid = c.sha256.len() == 64
            && c.sha256.chars().all(|c| c.is_ascii_hexdigit())
            && c.size > 0
            && c.size <= crate::catalog::MAX_CATALOG_SIZE
            && !c.url.trim().is_empty();
        if !valid {
            return Err(i18n::tr!("Preset update index: invalid printer catalog entry"));
        }
    }
    Ok(index)
}

fn scheme(url: &str) -> Option<&str> {
    let (s, _) = url.split_once("://")?;
    (!s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))).then_some(s)
}

/// Dozwolone adresy: `https://`, `http://` i `file://`.
pub fn allowed_url(url: &str) -> bool {
    matches!(scheme(url).map(|s| s.to_ascii_lowercase()).as_deref(), Some("https" | "http" | "file"))
}

/// Część adresu po `scheme://` do pierwszego `/`, `?` albo `#` (host z portem), małymi literami.
pub fn url_authority(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    Some(rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase())
}

/// Adres podpisu indeksu: `<ścieżka indeksu>.sig` (z zachowaniem zapytania).
pub fn signature_url(index_url: &str) -> String {
    match index_url.find(['?', '#']) {
        Some(i) => format!("{}{SIG_SUFFIX}{}", &index_url[..i], &index_url[i..]),
        None => format!("{index_url}{SIG_SUFFIX}"),
    }
}

/// Adres archiwum: względny – obok indeksu; bezwzględny musi mieć ten sam schemat i host co
/// indeks (bez obniżenia `https` → `http`, bez przekierowania na inny serwer, bez `file://`
/// z indeksu pobranego przez sieć).
pub fn resolve_url(index_url: &str, url: &str) -> Result<String, String> {
    let url = url.trim();
    let not_allowed = |u: &str| i18n::tr!("Address not allowed: {url}", url = u.chars().take(200).collect::<String>());
    let full = if scheme(url).is_some() {
        let same_scheme = scheme(url).map(str::to_ascii_lowercase) == scheme(index_url).map(str::to_ascii_lowercase);
        if !same_scheme || url_authority(url) != url_authority(index_url) {
            return Err(not_allowed(url));
        }
        url.to_string()
    } else {
        if url.starts_with('/') || url.contains("..") || url.contains('\\') || url.contains(['?', '#', '@', '%']) {
            return Err(not_allowed(url));
        }
        let base = index_url.split(['?', '#']).next().unwrap_or(index_url);
        let dir = base.rfind('/').map(|i| &base[..=i]).ok_or_else(|| not_allowed(base))?;
        format!("{dir}{url}")
    };
    if !allowed_url(&full) || url_authority(&full).is_some_and(|a| a.contains('@')) {
        return Err(not_allowed(&full));
    }
    Ok(full)
}

/// Ostatnio przyjęty indeks danego źródła: czas wygenerowania i wersje pakietów.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IndexSeen {
    pub generated: u64,
    #[serde(default)]
    pub versions: BTreeMap<String, String>,
}

/// Odrzuca indeks starszy od ostatnio przyjętego albo z cofniętą wersją któregoś pakietu
/// (atak przez podsunięcie starego, poprawnie podpisanego indeksu).
pub fn check_fresh(index: &ProfilesIndex, seen: Option<&IndexSeen>) -> Result<(), String> {
    let Some(seen) = seen else { return Ok(()) };
    if index.generated < seen.generated {
        return Err(i18n::tr!(
            "The preset update index is older than the one already seen ({got} < {seen}) – possible rollback, ignored",
            got = index.generated,
            seen = seen.generated
        ));
    }
    for e in &index.vendors {
        if let Some(prev) = seen.versions.get(&e.id)
            && compare_versions(&e.version, prev) == Some(Ordering::Less)
        {
            return Err(i18n::tr!(
                "The preset update index lowers `{id}` from {seen} to {got} – possible rollback, ignored",
                id = e.id,
                seen = prev,
                got = e.version
            ));
        }
    }
    Ok(())
}

/// Stan po przyjęciu indeksu `index` (najnowszy czas, najwyższe wersje).
pub fn remember_index(index: &ProfilesIndex, seen: Option<&IndexSeen>) -> IndexSeen {
    let mut out = seen.cloned().unwrap_or_default();
    out.generated = out.generated.max(index.generated);
    for e in &index.vendors {
        let keep = out.versions.get(&e.id).is_some_and(|v| compare_versions(v, &e.version) == Some(Ordering::Greater));
        if !keep {
            out.versions.insert(e.id.clone(), e.version.clone());
        }
    }
    out
}

/// Pakiety z indeksu nowsze od zainstalowanych, dla wersji aplikacji `app_version`.
pub fn available_updates<'a>(
    index: &'a ProfilesIndex,
    installed: &[VendorSource],
    app_version: &str,
) -> Vec<&'a IndexEntry> {
    index
        .vendors
        .iter()
        .filter(|e| {
            e.min_app_version.as_deref().is_none_or(|min| compare_versions(app_version, min) != Some(Ordering::Less))
        })
        .filter(|e| {
            let current = installed.iter().find(|s| s.vendor == e.id).and_then(|s| s.version.as_deref());
            is_newer(&e.version, current)
        })
        .collect()
}

// ---------- wczytywanie ----------

/// `_vendor.json` z katalogu (brak lub błąd – `None`).
pub fn read_vendor_meta(dir: &Path) -> Option<VendorMeta> {
    let bytes = read_limited(&dir.join(VENDOR_META), MAX_ENTRY_SIZE).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

/// Czyta zwykły plik (nie dowiązanie, nie katalog) o rozmiarze najwyżej `max` bajtów.
/// Rodzaj i rozmiar sprawdzane także na otwartym uchwycie (plik podmieniony między
/// sprawdzeniem ścieżki a otwarciem nie przejdzie).
pub fn read_limited(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let not_file = || i18n::tr!("{path}: not a regular file", path = path.display());
    let too_large = || i18n::tr!("{path}: the file is too large", path = path.display());
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(not_file());
    }
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let handle = f.metadata().map_err(|e| format!("{}: {e}", path.display()))?;
    if !handle.is_file() {
        return Err(not_file());
    }
    if handle.len() > max {
        return Err(too_large());
    }
    let mut data = Vec::new();
    f.take(max + 1).read_to_end(&mut data).map_err(|e| format!("{}: {e}", path.display()))?;
    if data.len() as u64 > max {
        return Err(too_large());
    }
    Ok(data)
}

fn subdirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .collect();
    out.sort();
    out
}

/// Manifest pakietu zainstalowanego w pamięci producentów (`<cache>/<vendor>.manifest.json`):
/// skąd pochodzi i sumy wszystkich plików. Pakiet niezgodny z manifestem nie jest używany.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CacheManifest {
    pub vendor: String,
    pub version: String,
    /// SHA-256 zainstalowanego archiwum (z podpisanego indeksu).
    pub archive_sha256: String,
    /// Ścieżka względna (z `/`) → SHA-256 pliku.
    pub files: BTreeMap<String, String>,
}

pub fn manifest_path(cache: &Path, vendor: &str) -> PathBuf {
    cache.join(format!("{vendor}{MANIFEST_SUFFIX}"))
}

/// Sumy SHA-256 wszystkich plików drzewa; dowiązania, zbyt wiele albo zbyt duże pliki – błąd.
pub fn hash_tree(dir: &Path) -> Result<BTreeMap<String, String>, String> {
    fn walk(dir: &Path, prefix: &str, out: &mut BTreeMap<String, String>) -> Result<(), String> {
        let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for e in rd {
            let e = e.map_err(|e| format!("{}: {e}", dir.display()))?;
            let name = e.file_name().into_string().map_err(|n| format!("{}", n.to_string_lossy()))?;
            let ty = e.file_type().map_err(|err| format!("{}: {err}", e.path().display()))?;
            let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            if ty.is_dir() {
                walk(&e.path(), &rel, out)?;
            } else if ty.is_file() {
                if out.len() >= MAX_ENTRIES {
                    return Err(i18n::tr!("too many files"));
                }
                out.insert(rel, sha256_hex(&read_limited(&e.path(), MAX_ENTRY_SIZE)?));
            } else {
                return Err(i18n::tr!("{path}: links are not allowed", path = e.path().display()));
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    walk(dir, "", &mut out)?;
    Ok(out)
}

/// Zapisuje manifest zainstalowanego pakietu (przez plik tymczasowy i zmianę nazwy).
pub fn write_manifest(cache: &Path, vendor: &str, version: &str, archive_sha256: &str) -> Result<(), String> {
    let files = hash_tree(&cache.join(vendor))?;
    let m = CacheManifest {
        vendor: vendor.into(),
        version: version.into(),
        archive_sha256: archive_sha256.to_ascii_lowercase(),
        files,
    };
    let text = serde_json::to_string_pretty(&m).map_err(|e| e.to_string())? + "\n";
    let tmp = unique_temp(cache, &format!("new-{vendor}-manifest"));
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let path = manifest_path(cache, vendor);
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// Sprawdza pakiet `cache/<vendor>` z jego manifestem; zwraca `_vendor.json`.
pub fn verify_cached(cache: &Path, vendor: &str) -> Result<VendorMeta, String> {
    let bad = |why: String| i18n::tr!("the installed package does not match its manifest ({why})", why = why);
    let bytes = read_limited(&manifest_path(cache, vendor), MAX_INDEX_SIZE).map_err(bad)?;
    let m: CacheManifest = serde_json::from_slice(&bytes).map_err(|e| bad(e.to_string()))?;
    let meta = read_vendor_meta(&cache.join(vendor)).ok_or_else(|| bad(VENDOR_META.to_string()))?;
    if m.vendor != vendor || meta.vendor != vendor {
        return Err(bad(i18n::tr!("vendor")));
    }
    if parse_version(&meta.version).is_none() || compare_versions(&meta.version, &m.version) != Some(Ordering::Equal) {
        return Err(bad(i18n::tr!("version")));
    }
    if hash_tree(&cache.join(vendor)).map_err(bad)? != m.files {
        return Err(bad(i18n::tr!("files changed")));
    }
    Ok(meta)
}

/// Problem z pakietem w pamięci producentów: (producent, opis).
pub type CacheProblem = (String, String);

/// Katalogi producentów do wczytania: wbudowany albo z pamięci, gdy ta ma nowszą wersję
/// i zgadza się z manifestem. Katalogi w pamięci zaczynające się od `.` (tymczasowe) są pomijane.
pub fn system_sources(bundled: &Path, cache: Option<&Path>) -> Vec<VendorSource> {
    system_sources_checked(bundled, cache).0
}

/// Jak [`system_sources`], razem z pakietami w pamięci odrzuconymi przy sprawdzaniu.
pub fn system_sources_checked(bundled: &Path, cache: Option<&Path>) -> (Vec<VendorSource>, Vec<CacheProblem>) {
    let mut out: Vec<VendorSource> = subdirs(bundled)
        .into_iter()
        .map(|(vendor, dir)| {
            let meta = read_vendor_meta(&dir);
            VendorSource {
                vendor,
                name: meta.as_ref().and_then(|m| m.name.clone()),
                dir,
                version: meta.as_ref().map(|m| m.version.clone()),
                bundled_version: meta.map(|m| m.version),
                cached_version: None,
                from_cache: false,
                cache_error: None,
                enabled: true,
                loaded: true,
                needed_by: Vec::new(),
            }
        })
        .collect();
    let mut problems = Vec::new();
    let Some(cache) = cache else { return (out, problems) };
    for (vendor, dir) in subdirs(cache) {
        if !valid_vendor_id(&vendor) {
            continue;
        }
        let meta = match verify_cached(cache, &vendor) {
            Ok(m) => m,
            Err(e) => {
                if let Some(s) = out.iter_mut().find(|s| s.vendor == vendor) {
                    s.cache_error = Some(e.clone());
                }
                problems.push((vendor, e));
                continue;
            }
        };
        match out.iter_mut().find(|s| s.vendor == vendor) {
            Some(s) => {
                s.cached_version = Some(meta.version.clone());
                if is_newer(&meta.version, s.bundled_version.as_deref()) {
                    s.dir = dir;
                    s.version = Some(meta.version);
                    s.name = meta.name.or(s.name.take());
                    s.from_cache = true;
                }
            }
            None => out.push(VendorSource {
                vendor,
                name: meta.name,
                dir,
                version: Some(meta.version.clone()),
                bundled_version: None,
                cached_version: Some(meta.version),
                from_cache: true,
                cache_error: None,
                enabled: true,
                loaded: true,
                needed_by: Vec::new(),
            }),
        }
    }
    out.sort_by(|a, b| a.vendor.cmp(&b.vendor));
    (out, problems)
}

/// Pliki presetów z głównego katalogu `bundled` (poza katalogami producentów).
fn root_files(bundled: &Path) -> Vec<PathBuf> {
    let mut root: Vec<PathBuf> = std::fs::read_dir(bundled)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "json"))
        .filter(|p| p.file_name().is_some_and(|n| n != VENDOR_META))
        .collect();
    root.sort();
    root
}

fn load_root(lib: &mut PresetLibrary, bundled: &Path, diags: &mut Vec<Diagnostic>) {
    for p in root_files(bundled) {
        if let Err(e) = lib.load_file(&p, Origin::System) {
            diags.push(Diagnostic::error(None, None, e.to_string()));
        }
    }
}

/// Wczytuje pliki z głównego katalogu `bundled` i katalogi producentów `sources` (tylko
/// [`VendorSource::loaded`]).
pub fn load_sources(lib: &mut PresetLibrary, bundled: &Path, sources: &[VendorSource]) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    load_root(lib, bundled, &mut diags);
    for s in sources.iter().filter(|s| s.loaded) {
        diags.extend(lib.load_dir(&s.dir, Origin::System));
    }
    diags
}

/// Pakiety do wczytania z ostrzeżeniami o odrzuconych aktualizacjach; `None` – katalog
/// `bundled` nie istnieje (błąd w `diags`).
fn checked_sources(bundled: &Path, cache: Option<&Path>, diags: &mut Vec<Diagnostic>) -> Option<Vec<VendorSource>> {
    if let Err(e) = std::fs::read_dir(bundled) {
        diags.push(Diagnostic::error(
            None,
            None,
            i18n::tr!("Cannot read {path}: {err}", path = bundled.display(), err = e),
        ));
        return None;
    }
    let (sources, problems) = system_sources_checked(bundled, cache);
    for (vendor, err) in problems {
        diags.push(Diagnostic::warning(
            None,
            None,
            i18n::tr!("Installed preset update `{vendor}` is ignored: {err}", vendor = vendor, err = err),
        ));
    }
    Some(sources)
}

/// Wczytuje presety systemowe: pliki z głównego katalogu `bundled` i katalogi producentów
/// według [`system_sources`]. Pakiety w pamięci niezgodne z manifestem – ostrzeżenie.
pub fn load_system(
    lib: &mut PresetLibrary,
    bundled: &Path,
    cache: Option<&Path>,
) -> (Vec<VendorSource>, Vec<Diagnostic>) {
    let mut diags = Vec::new();
    let Some(sources) = checked_sources(bundled, cache, &mut diags) else { return (Vec::new(), diags) };
    diags.extend(load_sources(lib, bundled, &sources));
    (sources, diags)
}

// ---------- wybór producentów ----------

/// Najwięcej brakujących presetów szukanych w pakietach wyłączonych producentów w jednym
/// przebiegu (ochrona przed długim szukaniem przy wielu zepsutych odwołaniach).
pub const MAX_LOOKUPS: usize = 256;

/// Pakiet spośród `sources` (z `only_unloaded` – tylko niewczytanych), który zawiera plik
/// presetu `id` (`<id>.json` w katalogu pakietu albo w jego podkatalogach typów – tak zapisuje
/// presety `presets build-library` i instalacja pakietów). Najpierw sprawdzany jest pakiet
/// z przedrostka identyfikatora (`prusa.…` → `prusa`), potem pozostałe. Identyfikator, którego
/// pliku nie ma w żadnym pakiecie, nie wskazuje niczego (nie jest wczytywany „na zapas”).
pub fn package_with_preset(sources: &[VendorSource], id: &str, only_unloaded: bool) -> Option<usize> {
    let file = format!("{}.json", crate::preset_file_stem(id));
    let holds = |s: &VendorSource| {
        (!only_unloaded || !s.loaded)
            && (s.dir.join(&file).is_file() || subdirs(&s.dir).iter().any(|(_, d)| d.join(&file).is_file()))
    };
    let prefix = id.split_once('.').map(|(p, _)| p);
    sources
        .iter()
        .position(|s| Some(s.vendor.as_str()) == prefix && holds(s))
        .or_else(|| sources.iter().position(|s| Some(s.vendor.as_str()) != prefix && holds(s)))
}

/// Pakiet, z którego pochodzi preset `id` wczytany do `lib`; dla presetu użytkownika –
/// pakiet najbliższego presetu systemowego w łańcuchu `inherits`. `None` – preset samodzielny,
/// nieznany albo z głównego katalogu presetów.
pub fn package_of(lib: &PresetLibrary, sources: &[VendorSource], id: &str) -> Option<usize> {
    let mut seen = HashSet::new();
    let mut cur = id.to_string();
    loop {
        if !seen.insert(cur.clone()) {
            return None;
        }
        let p = lib.get(&cur)?;
        if p.file.origin == Origin::System {
            let path = p.path.as_deref()?;
            return sources
                .iter()
                .enumerate()
                .filter(|(_, s)| path.starts_with(&s.dir))
                .max_by_key(|(_, s)| s.dir.as_os_str().len())
                .map(|(i, _)| i);
        }
        cur = p.file.inherits.clone()?;
    }
}

/// Odwołania do presetów, których nie ma w bibliotece: (brakujący preset, kto go potrzebuje).
/// Rodzic `inherits` i model `printer_model` każdego presetu oraz presety `required`.
fn missing_refs(lib: &PresetLibrary, required: &[String]) -> Vec<(String, String)> {
    let mut refs = Vec::new();
    for p in lib.iter() {
        for r in [&p.file.inherits, &p.file.printer_model].into_iter().flatten() {
            if lib.get(r).is_none() {
                refs.push((r.clone(), p.file.id.clone()));
            }
        }
    }
    // Presety użytkownika przed systemowymi (czytelniejsze `needed_by`), potem po identyfikatorach.
    refs.sort_by(|a, b| {
        let system = |id: &str| lib.get(id).is_none_or(|p| p.file.origin != Origin::User);
        system(&a.1).cmp(&system(&b.1)).then_with(|| a.cmp(b))
    });
    // Presety `required` zawsze pierwsze.
    let mut out: Vec<(String, String)> =
        required.iter().filter(|id| lib.get(id).is_none()).map(|id| (id.clone(), id.clone())).collect();
    out.extend(refs);
    out
}

/// Dowczytuje pakiety wyłączonych producentów, od których zależą presety w `lib` albo które
/// zawierają presety `required` – aż nic więcej nie brakuje (albo braków nie ma w żadnym
/// pakiecie). Zaznacza je w `sources` jako wczytane z listą [`VendorSource::needed_by`].
pub fn load_needed(
    lib: &mut PresetLibrary,
    sources: &mut [VendorSource],
    required: &[String],
    diags: &mut Vec<Diagnostic>,
) {
    // Każdy przebieg wczytuje co najmniej jeden pakiet.
    for _ in 0..sources.len() {
        let mut found: BTreeMap<String, Option<usize>> = BTreeMap::new();
        let mut add: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        // Szukanie presetów `required` nie liczy się do limitu (zepsute odwołania presetów
        // użytkownika nie mogą zablokować „Moich drukarek”).
        let mut lookups = 0;
        for (id, by) in missing_refs(lib, required) {
            let pkg = match found.get(&id) {
                Some(p) => *p,
                None => {
                    let is_required = required.contains(&id);
                    if !is_required && lookups >= MAX_LOOKUPS {
                        continue;
                    }
                    lookups += usize::from(!is_required);
                    let p = package_with_preset(sources, &id, true);
                    found.insert(id, p);
                    p
                }
            };
            if let Some(i) = pkg {
                add.entry(i).or_default().push(by);
            }
        }
        if add.is_empty() {
            return;
        }
        for (i, by) in add {
            let s = &mut sources[i];
            s.loaded = true;
            for b in by {
                if s.needed_by.len() < MAX_NEEDED_BY && !s.needed_by.contains(&b) {
                    s.needed_by.push(b);
                }
            }
            diags.extend(lib.load_dir(&s.dir, Origin::System));
        }
    }
}

/// Biblioteka presetów z wyborem producentów: presety systemowe włączonych producentów
/// (`enabled`; `None` – wszyscy, [`ALWAYS_ENABLED`] zawsze), presety użytkownika z `user`
/// oraz – żeby wyłączenie producenta niczego nie zepsuło – pakiety wyłączonych producentów, od
/// których zależą wczytane presety (np. preset użytkownika dziedziczący z ich presetu) albo
/// które zawierają presety `required` (np. „Moje drukarki”), zob. [`load_needed`].
/// Zwraca wszystkie zainstalowane pakiety z [`VendorSource::enabled`] i [`VendorSource::loaded`].
pub fn load_library_selected(
    bundled: &Path,
    cache: Option<&Path>,
    user: Option<&Path>,
    enabled: Option<&BTreeSet<String>>,
    required: &[String],
) -> (PresetLibrary, Vec<VendorSource>, Vec<Diagnostic>) {
    let mut lib = PresetLibrary::new();
    let mut diags = Vec::new();
    let checked = checked_sources(bundled, cache, &mut diags);
    let readable = checked.is_some();
    let mut sources = checked.unwrap_or_default();
    for s in &mut sources {
        s.enabled = vendor_enabled(enabled, &s.vendor);
        s.loaded = s.enabled;
    }
    if readable {
        diags.extend(load_sources(&mut lib, bundled, &sources));
    }
    if let Some(u) = user {
        diags.extend(lib.load_dir(u, Origin::User));
    }
    if enabled.is_some() {
        load_needed(&mut lib, &mut sources, required, &mut diags);
    }
    diags.extend(unresolved_user_presets(&lib));
    (lib, sources, diags)
}

/// Najwięcej presetów użytkownika wymienionych z nazwy w ostrzeżeniach o brakującym presecie
/// bazowym (reszta – jedno podsumowanie).
pub const MAX_UNRESOLVED_LISTED: usize = 5;

/// Ostrzeżenia o presetach użytkownika, których preset bazowy (gdzieś w łańcuchu `inherits`) nie
/// jest wczytany – np. po przejściu z pełnego instalatora na mały, zanim pakiet producenta
/// zostanie pobrany. Presety zostają w bibliotece (nic nie jest usuwane ani zmieniane).
pub fn unresolved_user_presets(lib: &PresetLibrary) -> Vec<Diagnostic> {
    let mut broken: Vec<(String, String, String)> = Vec::new();
    for p in lib.iter().filter(|p| p.file.origin == Origin::User) {
        let mut seen = HashSet::new();
        let mut cur = p.file.inherits.clone();
        while let Some(parent) = cur {
            if !seen.insert(parent.clone()) {
                break;
            }
            match lib.get(&parent) {
                Some(next) => cur = next.file.inherits.clone(),
                None => {
                    // Brak presetu użytkownika (np. usuniętego) to nie brak pakietu producenta.
                    let prefix = parent.split('.').next().unwrap_or_default();
                    if !NOT_PACKAGES.contains(&prefix) {
                        broken.push((p.file.id.clone(), p.file.name.clone(), parent));
                    }
                    break;
                }
            }
        }
    }
    broken.sort();
    let mut out: Vec<Diagnostic> = broken
        .iter()
        .take(MAX_UNRESOLVED_LISTED)
        .map(|(id, name, parent)| {
            Diagnostic::warning(
                Some(id),
                None,
                i18n::tr!(
                    "Your preset “{name}” is based on `{parent}`, which is not installed – download the manufacturer's presets (Preset manager → Manufacturers). The preset is kept unchanged.",
                    name = name,
                    parent = parent
                ),
            )
        })
        .collect();
    if broken.len() > MAX_UNRESOLVED_LISTED {
        out.push(Diagnostic::warning(
            None,
            None,
            i18n::trn!(
                broken.len() - MAX_UNRESOLVED_LISTED,
                "…and {n} more preset based on presets that are not installed|…and {n} more presets based on presets that are not installed"
            ),
        ));
    }
    out
}

/// Przedrostki identyfikatorów, które nie są pakietami producentów (presety użytkownika, wspólne
/// presety bazowe, biblioteka zaimportowana z OrcaSlicera).
const NOT_PACKAGES: [&str; 3] = ["user", "fdm", "orca"];

/// Pakiet producenta, którego brakuje: wybrany przez użytkownika albo potrzebny presetom.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MissingPackage {
    pub id: String,
    /// Jest w wyborze producentów (`enabled_vendors`).
    pub chosen: bool,
    /// Presety, które go potrzebują (identyfikatory, najwyżej [`MAX_NEEDED_BY`]).
    pub needed_by: Vec<String>,
}

/// Pakiety producentów, których nie ma ani wbudowanych, ani w pamięci producentów (np. po
/// przejściu z pełnego instalatora na mały): z wyboru producentów `enabled` oraz z przedrostka
/// (`prusa.…` → `prusa`) brakujących presetów, od których zależą presety `lib` albo presety
/// `required` („Moje drukarki”, bieżący wybór). To kandydaci – czy pakiet istnieje, rozstrzyga
/// indeks wydania.
pub fn missing_packages(
    lib: &PresetLibrary,
    sources: &[VendorSource],
    enabled: Option<&BTreeSet<String>>,
    required: &[String],
) -> Vec<MissingPackage> {
    let installed: HashSet<&str> = sources.iter().map(|s| s.vendor.as_str()).collect();
    let candidate = |id: &str| valid_vendor_id(id) && !installed.contains(id) && !NOT_PACKAGES.contains(&id);
    let mut out: BTreeMap<String, MissingPackage> = BTreeMap::new();
    for v in enabled.into_iter().flatten() {
        if v != ALWAYS_ENABLED && candidate(v) {
            out.insert(v.clone(), MissingPackage { id: v.clone(), chosen: true, needed_by: Vec::new() });
        }
    }
    for (id, by) in missing_refs(lib, required) {
        let Some((prefix, _)) = id.split_once('.') else { continue };
        if prefix == ALWAYS_ENABLED || !candidate(prefix) {
            continue;
        }
        let e = out.entry(prefix.to_string()).or_insert_with(|| MissingPackage {
            id: prefix.to_string(),
            chosen: false,
            needed_by: Vec::new(),
        });
        if e.needed_by.len() < MAX_NEEDED_BY && !e.needed_by.contains(&by) {
            e.needed_by.push(by);
        }
    }
    out.into_values().collect()
}

/// Same drukarki i modele drukarek (`printer/`, `printer_model/`) wszystkich pakietów
/// `sources` – włączonych czy nie – oraz pliki z głównego katalogu i wspólne presety bazowe:
/// katalog drukarek w kreatorze i liczby drukarek producentów bez wczytywania filamentów
/// i procesów. Pakiet bez tych podkatalogów jest wczytywany w całości.
pub fn load_printers(lib: &mut PresetLibrary, bundled: &Path, sources: &[VendorSource]) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    load_root(lib, bundled, &mut diags);
    for s in sources {
        let kinds: Vec<PathBuf> =
            ["printer", "printer_model"].iter().map(|k| s.dir.join(k)).filter(|d| d.is_dir()).collect();
        if kinds.is_empty() {
            diags.extend(lib.load_dir(&s.dir, Origin::System));
        }
        for d in kinds {
            diags.extend(lib.load_dir(&d, Origin::System));
        }
    }
    diags
}

// ---------- archiwa ----------

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Nazwa zarezerwowana w Windows (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`),
/// także z rozszerzeniem (`nul.json`).
pub fn reserved_windows_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).trim_end_matches(' ').to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0')
}

/// Bezpieczna część ścieżki: znaki `[A-Za-z0-9._ -]`, bez `.` na początku, bez `.`/spacji na
/// końcu (Windows je obcina), bez nazw urządzeń Windows.
fn safe_segment(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 128
        && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ' ' | '-'))
        && !part.starts_with(['.', ' ', '-'])
        && !part.ends_with(['.', ' '])
        && !reserved_windows_name(part)
}

/// Bezpieczna ścieżka względna wpisu archiwum (tylko zwykłe nazwy, `/` jako separator,
/// najwyżej [`MAX_DEPTH`] poziomów).
pub fn safe_entry_path(name: &str) -> Option<PathBuf> {
    let trimmed = name.strip_suffix('/').unwrap_or(name);
    if trimmed.is_empty() || trimmed.split('/').count() > MAX_DEPTH {
        return None;
    }
    let mut out = PathBuf::new();
    for part in trimmed.split('/') {
        if !safe_segment(part) {
            return None;
        }
        out.push(part);
    }
    Some(out)
}

/// Rozpakowuje archiwum pakietu do pustego katalogu `dest` i zwraca liczbę plików.
/// Odrzuca całe archiwum przy niebezpiecznej nazwie, dowiązaniu, pliku innym niż `.json`
/// albo obrazek modelu (PNG/JPEG/WebP z poprawną sygnaturą, do [`MAX_IMAGE_SIZE`]), zbyt dużym
/// pliku lub zbyt wielu wpisach.
pub fn extract_bundle(bytes: &[u8], dest: &Path) -> Result<usize, String> {
    let err = |e: &dyn std::fmt::Display| i18n::tr!("Invalid preset archive: {err}", err = e);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| err(&e))?;
    if zip.len() > MAX_ENTRIES {
        return Err(err(&i18n::tr!("too many files")));
    }
    let mut total = 0u64;
    let mut files = 0usize;
    let mut seen = HashSet::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| err(&e))?;
        let name = f.name().map_err(|e| err(&e))?.to_string();
        let shown: String = name.chars().filter(|c| !c.is_control()).take(120).collect();
        let rel = safe_entry_path(&name).ok_or_else(|| err(&i18n::tr!("path not allowed: {name}", name = shown)))?;
        if f.is_symlink() || f.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            return Err(err(&i18n::tr!("links are not allowed: {name}", name = shown)));
        }
        if f.is_dir() {
            continue;
        }
        let image = is_image_path(&rel);
        if !rel.extension().is_some_and(|e| e == "json") && !image {
            return Err(err(&i18n::tr!("only .json files and pictures are allowed: {name}", name = shown)));
        }
        let limit = if image { MAX_IMAGE_SIZE } else { MAX_ENTRY_SIZE };
        if f.size() > limit {
            return Err(err(&i18n::tr!("file too large: {name}", name = shown)));
        }
        // Wielkość liter: dwa wpisy różniące się tylko nią nadpisałyby się na Windows.
        if !seen.insert(name.to_lowercase()) {
            return Err(err(&i18n::tr!("duplicate file: {name}", name = shown)));
        }
        let mut data = Vec::new();
        f.by_ref().take(limit + 1).read_to_end(&mut data).map_err(|e| err(&e))?;
        if data.len() as u64 > limit {
            return Err(err(&i18n::tr!("file too large: {name}", name = shown)));
        }
        if image && let Err(e) = check_image(&data) {
            return Err(err(&format!("{shown}: {e}")));
        }
        total += data.len() as u64;
        if total > MAX_UNPACKED_SIZE {
            return Err(err(&i18n::tr!("too large after unpacking")));
        }
        let path = dest.join(&rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| err(&e))?;
        }
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| err(&e))?;
        out.write_all(&data).map_err(|e| err(&e))?;
        files += 1;
    }
    Ok(files)
}

fn unique_temp(parent: &Path, tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    parent.join(format!(".{tag}-{}-{nanos}", std::process::id()))
}

/// Sprawdza rozpakowany pakiet `dir` producenta `vendor` razem z pozostałymi presetami
/// systemowymi (rodzice z innych pakietów). Zwraca liczbę presetów pakietu.
pub fn validate_bundle_dir(
    dir: &Path,
    vendor: &str,
    bundled: &Path,
    cache: Option<&Path>,
    schema: &Schema,
) -> Result<usize, String> {
    let mut own = PresetLibrary::new();
    let load = own.load_dir(dir, Origin::System);
    let first_error =
        |diags: &[Diagnostic]| diags.iter().find(|d| d.severity == Severity::Error).map(|d| d.to_string());
    if let Some(e) = first_error(&load) {
        return Err(e);
    }
    if own.is_empty() {
        return Err(i18n::tr!("The preset package contains no presets"));
    }
    let ids: HashSet<String> = own.iter().map(|p| p.file.id.clone()).collect();

    let mut lib = PresetLibrary::new();
    let mut diags = Vec::new();
    for s in system_sources(bundled, cache).iter().filter(|s| s.vendor != vendor) {
        lib.load_dir(&s.dir, Origin::System);
    }
    for p in own.iter() {
        if let Err(e) = lib.add(p.file.clone(), p.path.clone()) {
            diags.push(Diagnostic::error(Some(&p.file.id), None, e.to_string()));
        }
    }
    diags.extend(lib.validate(schema).into_iter().filter(|d| d.preset.as_ref().is_some_and(|id| ids.contains(id))));
    match first_error(&diags) {
        Some(e) => Err(e),
        None => Ok(ids.len()),
    }
}

/// Pakiet rozpakowany i sprawdzony, jeszcze nieaktywny (katalog tymczasowy w pamięci).
#[derive(Debug)]
pub struct Staged {
    pub dir: PathBuf,
    pub meta: VendorMeta,
    pub presets: usize,
}

impl Staged {
    /// Usuwa katalog tymczasowy (pakiet nie jest instalowany).
    pub fn discard(self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Sprawdza archiwum (rozmiar i SHA-256 z indeksu), rozpakowuje je do katalogu tymczasowego
/// w `cache`, sprawdza `_vendor.json` i presety. Przy błędzie nic nie zostaje.
pub fn stage_bundle(
    cache: &Path,
    bundled: &Path,
    entry: &IndexEntry,
    bytes: &[u8],
    schema: &Schema,
) -> Result<Staged, String> {
    if !valid_vendor_id(&entry.id) {
        return Err(i18n::tr!("Invalid vendor identifier `{id}`", id = entry.id));
    }
    if bytes.len() as u64 != entry.size {
        return Err(i18n::tr!(
            "The downloaded package has {got} bytes instead of {expected}",
            got = bytes.len(),
            expected = entry.size
        ));
    }
    if !sha256_hex(bytes).eq_ignore_ascii_case(&entry.sha256) {
        return Err(i18n::tr!("The SHA-256 checksum of the downloaded package does not match the index"));
    }
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let staging = unique_temp(cache, &format!("new-{}", entry.id));
    std::fs::create_dir_all(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    let result = (|| {
        extract_bundle(bytes, &staging)?;
        let meta = read_vendor_meta(&staging)
            .ok_or_else(|| i18n::tr!("The preset package has no valid {file}", file = VENDOR_META))?;
        if meta.vendor != entry.id || compare_versions(&meta.version, &entry.version) != Some(Ordering::Equal) {
            return Err(i18n::tr!(
                "The preset package is `{vendor}` {version}, the index says `{id}` {expected}",
                vendor = meta.vendor,
                version = meta.version,
                id = entry.id,
                expected = entry.version
            ));
        }
        let presets = validate_bundle_dir(&staging, &entry.id, bundled, Some(cache), schema)?;
        Ok((meta, presets))
    })();
    match result {
        Ok((meta, presets)) => Ok(Staged { dir: staging, meta, presets }),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            Err(e)
        }
    }
}

/// Aktywuje sprawdzony pakiet: podmienia `cache/<vendor>` i zapisuje manifest.
pub fn commit_staged(cache: &Path, entry: &IndexEntry, staged: Staged) -> Result<VendorMeta, String> {
    if let Err(e) = activate(cache, &entry.id, &staged.dir) {
        staged.discard();
        return Err(e);
    }
    write_manifest(cache, &entry.id, &staged.meta.version, &entry.sha256)?;
    Ok(staged.meta)
}

/// Instaluje pakiet z archiwum do `cache/<vendor>`: [`stage_bundle`], potem [`commit_staged`].
/// Przy błędzie sprawdzania nic się nie zmienia.
pub fn install_bundle(
    cache: &Path,
    bundled: &Path,
    entry: &IndexEntry,
    bytes: &[u8],
    schema: &Schema,
) -> Result<VendorMeta, String> {
    let staged = stage_bundle(cache, bundled, entry, bytes, schema)?;
    commit_staged(cache, entry, staged)
}

/// Podmienia `cache/<vendor>` na `staging` (dwie zmiany nazwy; przy błędzie przywraca stary).
fn activate(cache: &Path, vendor: &str, staging: &Path) -> Result<(), String> {
    let target = cache.join(vendor);
    let old = unique_temp(cache, &format!("old-{vendor}"));
    let had_old = target.exists();
    if had_old {
        std::fs::rename(&target, &old).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    if let Err(e) = std::fs::rename(staging, &target) {
        if had_old {
            let _ = std::fs::rename(&old, &target);
        }
        return Err(format!("{}: {e}", target.display()));
    }
    if had_old {
        let _ = std::fs::remove_dir_all(&old);
    }
    Ok(())
}

/// Usuwa pakiet producenta z pamięci (powrót do wersji wbudowanej). Zwraca `false`, gdy nie
/// było czego usuwać.
pub fn remove_cached(cache: &Path, vendor: &str) -> Result<bool, String> {
    if !valid_vendor_id(vendor) {
        return Err(i18n::tr!("Invalid vendor identifier `{id}`", id = vendor));
    }
    let target = cache.join(vendor);
    let manifest = manifest_path(cache, vendor);
    let had_dir = target.exists();
    if had_dir {
        let old = unique_temp(cache, &format!("old-{vendor}"));
        std::fs::rename(&target, &old).map_err(|e| format!("{}: {e}", target.display()))?;
        let _ = std::fs::remove_dir_all(&old);
    }
    let had_manifest = manifest.exists();
    if had_manifest {
        std::fs::remove_file(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    }
    Ok(had_dir || had_manifest)
}

/// Wiek, po którym pozostałości przerwanych operacji są usuwane (młodsze mogą należeć do
/// operacji trwającej w innym oknie aplikacji).
pub const STALE_TEMP_AGE: std::time::Duration = std::time::Duration::from_secs(3600);

/// Czy wpis jest starszy niż [`STALE_TEMP_AGE`].
pub fn is_stale(entry: &std::fs::DirEntry) -> bool {
    entry
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age >= STALE_TEMP_AGE)
}

/// Usuwa stare pozostałości przerwanych instalacji (katalogi i pliki `.new-*`, `.old-*`).
pub fn clean_cache(cache: &Path) {
    for e in std::fs::read_dir(cache).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if (name.starts_with(".new-") || name.starts_with(".old-")) && is_stale(&e) {
            match e.file_type() {
                Ok(t) if t.is_dir() => drop(std::fs::remove_dir_all(e.path())),
                Ok(t) if t.is_file() => drop(std::fs::remove_file(e.path())),
                _ => {}
            }
        }
    }
}

// ---------- indeks podpisany ----------

/// Sprawdza podpis (gdy podany) bajtów indeksu kluczami `keys`, dopiero potem czyta indeks.
/// `sig = None` – indeks niepodpisany (tylko za wyraźną zgodą użytkownika na własne źródło).
pub fn verify_index(
    bytes: &[u8],
    sig: Option<&[u8]>,
    keys: &[crate::signing::PublicKey],
) -> Result<ProfilesIndex, String> {
    if let Some(sig) = sig {
        let sig =
            std::str::from_utf8(sig).map_err(|_| i18n::tr!("The signature of the preset update index is invalid"))?;
        crate::signing::verify(keys, bytes, sig)?;
    }
    let text = std::str::from_utf8(bytes).map_err(|e| i18n::tr!("Invalid preset update index: {err}", err = e))?;
    parse_index(text)
}

// ---------- budowanie pakietów (wydanie) ----------

fn collect_files(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for e in rd {
        let e = e.map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = e.path();
        let ty = e.file_type().map_err(|e| format!("{}: {e}", path.display()))?;
        if ty.is_symlink() {
            return Err(i18n::tr!("{path}: links are not allowed", path = path.display()));
        }
        if ty.is_dir() {
            collect_files(&path, base, out)?;
        } else if path.extension().is_some_and(|x| x == "json") || is_image_path(&path) {
            let rel = path.strip_prefix(base).map_err(|e| e.to_string())?;
            let name = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            if safe_entry_path(&name).is_none() {
                return Err(i18n::tr!(
                    "{path}: file name not allowed in a preset package (use A–Z, a–z, 0–9, `.`, `_`, `-`, space)",
                    path = path.display()
                ));
            }
            out.push((name, path));
        }
    }
    Ok(())
}

/// Archiwum `.zip` katalogu producenta – deterministyczne (posortowane wpisy, stała data).
pub fn pack_vendor_dir(dir: &Path) -> Result<Vec<u8>, String> {
    let mut files = Vec::new();
    collect_files(dir, dir, &mut files)?;
    files.sort();
    let mut buf = std::io::Cursor::new(Vec::new());
    let mut z = zip::ZipWriter::new(&mut buf);
    let opt = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644);
    for (name, path) in files {
        let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        z.start_file(name, opt).map_err(|e| e.to_string())?;
        z.write_all(&data).map_err(|e| e.to_string())?;
    }
    z.finish().map_err(|e| e.to_string())?;
    Ok(buf.into_inner())
}

/// Buduje archiwa wszystkich producentów z `profiles`, katalog drukarek
/// ([`crate::catalog::CATALOG_FILE`]) i indeks w `out`. Każdy katalog
/// producenta musi mieć `_vendor.json` z identyfikatorem równym nazwie katalogu. Adresy
/// archiwów w indeksie są względne, chyba że podano `base_url`. `generated` – czas wydania
/// (sekundy od epoki Unix), musi rosnąć między kolejnymi wydaniami.
pub fn build_bundles(
    profiles: &Path,
    out: &Path,
    base_url: Option<&str>,
    generated: u64,
) -> Result<ProfilesIndex, String> {
    if generated == 0 {
        return Err(i18n::tr!("The preset update index has no generation time"));
    }
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut vendors = Vec::new();
    for (vendor, dir) in subdirs(profiles) {
        let meta = read_vendor_meta(&dir)
            .ok_or_else(|| i18n::tr!("{path}: missing or invalid {file}", path = dir.display(), file = VENDOR_META))?;
        if meta.vendor != vendor || !valid_vendor_id(&vendor) {
            return Err(i18n::tr!(
                "{path}: vendor `{id}` in {file} must equal the folder name",
                path = dir.display(),
                id = meta.vendor,
                file = VENDOR_META
            ));
        }
        if parse_version(&meta.version).is_none() {
            return Err(i18n::tr!("{path}: invalid version `{version}`", path = dir.display(), version = meta.version));
        }
        let bytes = pack_vendor_dir(&dir)?;
        let file = format!("{vendor}-{}.zip", meta.version);
        std::fs::write(out.join(&file), &bytes).map_err(|e| format!("{}: {e}", out.display()))?;
        let url = match base_url {
            Some(b) => format!("{}/{file}", b.trim_end_matches('/')),
            None => file,
        };
        vendors.push(IndexEntry {
            id: vendor,
            name: meta.name,
            version: meta.version,
            url,
            sha256: sha256_hex(&bytes),
            size: bytes.len() as u64,
            changelog: meta.changelog.unwrap_or_default(),
            min_app_version: None,
        });
    }
    // Katalog drukarek wszystkich pakietów (kreator małego instalatora).
    let catalog = crate::catalog::package_catalog(profiles);
    let bytes = serde_json::to_vec(&catalog).map_err(|e| e.to_string())?;
    let file = crate::catalog::CATALOG_FILE;
    std::fs::write(out.join(file), &bytes).map_err(|e| format!("{}: {e}", out.display()))?;
    let url = match base_url {
        Some(b) => format!("{}/{file}", b.trim_end_matches('/')),
        None => file.to_string(),
    };
    let catalog = Some(CatalogRef { url, sha256: sha256_hex(&bytes), size: bytes.len() as u64 });
    let index = ProfilesIndex { format: INDEX_FORMAT.into(), version: INDEX_VERSION, generated, vendors, catalog };
    let text = serde_json::to_string_pretty(&index).map_err(|e| e.to_string())?;
    std::fs::write(out.join(INDEX_FILE), text + "\n").map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(index)
}

/// Podpisuje `out/profiles-index.json` kluczem `key` i zapisuje `out/profiles-index.json.sig`.
pub fn sign_index_file(out: &Path, key: &crate::signing::SecretKey) -> Result<PathBuf, String> {
    let index = out.join(INDEX_FILE);
    let bytes = std::fs::read(&index).map_err(|e| format!("{}: {e}", index.display()))?;
    let path = out.join(format!("{INDEX_FILE}{SIG_SUFFIX}"));
    std::fs::write(&path, key.sign(&bytes)).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}
