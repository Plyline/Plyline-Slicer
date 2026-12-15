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
//! Archiwum przed aktywacją jest sprawdzane: suma SHA-256 i rozmiar z indeksu, brak ścieżek
//! wychodzących poza katalog, dowiązań i zbyt dużych plików, tylko pliki `.json`, każdy preset
//! przechodzi walidację względem schematu. Katalog producenta jest podmieniany w całości.

use crate::diag::{Diagnostic, Severity};
use crate::library::PresetLibrary;
use crate::preset::Origin;
use crate::schema::Schema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Plik metadanych pakietu w katalogu producenta (nie jest presetem, `load_dir` go pomija).
pub const VENDOR_META: &str = "_vendor.json";
/// Wartość pola `format` indeksu.
pub const INDEX_FORMAT: &str = "plyline-profiles-index";
/// Nazwa pliku indeksu w wydaniu.
pub const INDEX_FILE: &str = "profiles-index.json";
/// Obsługiwana wersja formatu indeksu.
pub const INDEX_VERSION: u32 = 1;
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
    /// Kiedy zbudowano indeks (informacyjnie).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated: Option<String>,
    pub vendors: Vec<IndexEntry>,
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
}

// ---------- wersje ----------

/// „v1.2.3”, „1.2”, „1.2.3-beta” → [1, 2, 3] (końcowe zera pomijane, część po `-`/`+` też).
pub fn parse_version(s: &str) -> Option<Vec<u64>> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    if core.is_empty() {
        return None;
    }
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok()).collect::<Option<Vec<_>>>()?;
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

/// Adres archiwum: bezwzględny bez zmian, względny – obok indeksu. Indeks pobrany przez sieć
/// nie może wskazywać `file://`.
pub fn resolve_url(index_url: &str, url: &str) -> Result<String, String> {
    let url = url.trim();
    let full = if scheme(url).is_some() {
        url.to_string()
    } else {
        if url.starts_with('/') || url.contains("..") || url.contains('\\') || url.contains('?') {
            return Err(i18n::tr!("Address not allowed: {url}", url = url));
        }
        let base = index_url.split(['?', '#']).next().unwrap_or(index_url);
        let dir =
            base.rfind('/').map(|i| &base[..=i]).ok_or_else(|| i18n::tr!("Address not allowed: {url}", url = base))?;
        format!("{dir}{url}")
    };
    let is_file = |u: &str| scheme(u).is_some_and(|s| s.eq_ignore_ascii_case("file"));
    // Indeks z sieci nie może wskazywać plików lokalnych.
    if !allowed_url(&full) || (is_file(&full) && !is_file(index_url)) {
        return Err(i18n::tr!("Address not allowed: {url}", url = full));
    }
    Ok(full)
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
    let path = dir.join(VENDOR_META);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_ENTRY_SIZE {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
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

/// Katalogi producentów do wczytania: wbudowany albo z pamięci, gdy ta ma nowszą wersję.
/// Katalogi w pamięci zaczynające się od `.` (tymczasowe) są pomijane.
pub fn system_sources(bundled: &Path, cache: Option<&Path>) -> Vec<VendorSource> {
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
            }
        })
        .collect();
    let Some(cache) = cache else { return out };
    for (vendor, dir) in subdirs(cache) {
        if !valid_vendor_id(&vendor) {
            continue;
        }
        let Some(meta) = read_vendor_meta(&dir).filter(|m| m.vendor == vendor && parse_version(&m.version).is_some())
        else {
            continue;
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
            }),
        }
    }
    out.sort_by(|a, b| a.vendor.cmp(&b.vendor));
    out
}

/// Wczytuje presety systemowe: pliki z głównego katalogu `bundled` i katalogi producentów
/// według [`system_sources`].
pub fn load_system(
    lib: &mut PresetLibrary,
    bundled: &Path,
    cache: Option<&Path>,
) -> (Vec<VendorSource>, Vec<Diagnostic>) {
    let mut diags = Vec::new();
    if let Err(e) = std::fs::read_dir(bundled) {
        diags.push(Diagnostic::error(
            None,
            None,
            i18n::tr!("Cannot read {path}: {err}", path = bundled.display(), err = e),
        ));
        return (Vec::new(), diags);
    }
    let mut root: Vec<PathBuf> = std::fs::read_dir(bundled)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "json"))
        .filter(|p| p.file_name().is_some_and(|n| n != VENDOR_META))
        .collect();
    root.sort();
    for p in root {
        if let Err(e) = lib.load_file(&p, Origin::System) {
            diags.push(Diagnostic::error(None, None, e.to_string()));
        }
    }
    let sources = system_sources(bundled, cache);
    for s in &sources {
        diags.extend(lib.load_dir(&s.dir, Origin::System));
    }
    (sources, diags)
}

// ---------- archiwa ----------

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Bezpieczna ścieżka względna wpisu archiwum (tylko zwykłe nazwy, `/` jako separator).
fn safe_entry_path(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.starts_with('/') || name.contains('\\') || name.contains('\0') || name.contains(':') {
        return None;
    }
    let mut out = PathBuf::new();
    for part in name.trim_end_matches('/').split('/') {
        if part.is_empty() || part == "." || part == ".." || part.starts_with('.') {
            return None;
        }
        out.push(part);
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Rozpakowuje archiwum pakietu do pustego katalogu `dest` i zwraca liczbę plików.
/// Odrzuca całe archiwum przy ścieżce wychodzącej poza katalog, dowiązaniu, pliku innym niż
/// `.json`, zbyt dużym pliku lub zbyt wielu wpisach.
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
        let rel = safe_entry_path(&name).ok_or_else(|| err(&i18n::tr!("path not allowed: {name}", name = name)))?;
        if f.is_symlink() || f.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            return Err(err(&i18n::tr!("links are not allowed: {name}", name = name)));
        }
        if f.is_dir() {
            continue;
        }
        if !rel.extension().is_some_and(|e| e == "json") {
            return Err(err(&i18n::tr!("only .json files are allowed: {name}", name = name)));
        }
        if f.size() > MAX_ENTRY_SIZE {
            return Err(err(&i18n::tr!("file too large: {name}", name = name)));
        }
        // Wielkość liter: dwa wpisy różniące się tylko nią nadpisałyby się na Windows.
        if !seen.insert(name.to_lowercase()) {
            return Err(err(&i18n::tr!("duplicate file: {name}", name = name)));
        }
        let mut data = Vec::new();
        f.by_ref().take(MAX_ENTRY_SIZE + 1).read_to_end(&mut data).map_err(|e| err(&e))?;
        if data.len() as u64 > MAX_ENTRY_SIZE {
            return Err(err(&i18n::tr!("file too large: {name}", name = name)));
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

/// Instaluje pakiet z archiwum do `cache/<vendor>`: sprawdza rozmiar i SHA-256 z indeksu,
/// rozpakowuje do katalogu tymczasowego, sprawdza `_vendor.json` i presety, po czym podmienia
/// katalog producenta. Przy błędzie nic się nie zmienia.
pub fn install_bundle(
    cache: &Path,
    bundled: &Path,
    entry: &IndexEntry,
    bytes: &[u8],
    schema: &Schema,
) -> Result<VendorMeta, String> {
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
        validate_bundle_dir(&staging, &entry.id, bundled, Some(cache), schema)?;
        activate(cache, &entry.id, &staging)?;
        Ok(meta)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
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

/// Usuwa pozostałości przerwanych instalacji (katalogi `.new-*`, `.old-*`).
pub fn clean_cache(cache: &Path) {
    for e in std::fs::read_dir(cache).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if (name.starts_with(".new-") || name.starts_with(".old-")) && e.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

// ---------- budowanie pakietów (wydanie) ----------

fn collect_files(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for e in rd.flatten() {
        let path = e.path();
        let ty = e.file_type().map_err(|e| format!("{}: {e}", path.display()))?;
        if ty.is_symlink() {
            return Err(i18n::tr!("{path}: links are not allowed", path = path.display()));
        }
        if ty.is_dir() {
            collect_files(&path, base, out)?;
        } else if path.extension().is_some_and(|x| x == "json") {
            let rel = path.strip_prefix(base).map_err(|e| e.to_string())?;
            let name = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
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

/// Buduje archiwa wszystkich producentów z `profiles` i indeks w `out`. Każdy katalog
/// producenta musi mieć `_vendor.json` z identyfikatorem równym nazwie katalogu. Adresy
/// archiwów w indeksie są względne, chyba że podano `base_url`.
pub fn build_bundles(
    profiles: &Path,
    out: &Path,
    base_url: Option<&str>,
    generated: Option<String>,
) -> Result<ProfilesIndex, String> {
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
    let index = ProfilesIndex { format: INDEX_FORMAT.into(), version: INDEX_VERSION, generated, vendors };
    let text = serde_json::to_string_pretty(&index).map_err(|e| e.to_string())?;
    std::fs::write(out.join(INDEX_FILE), text + "\n").map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(index)
}
