// SPDX-License-Identifier: AGPL-3.0-or-later
//! Katalog drukarek systemowych: producent → model (`printer_model`) → dysze (preset drukarki dla
//! każdej średnicy) – do wyboru drukarek w kreatorze.
//!
//! Kontrakt danych presetu `printer_model` (pakiety producentów): `metadata.vendor` (nazwa
//! producenta), `metadata.model` (nazwa modelu), `metadata.nozzles` (średnice – informacyjnie;
//! wybieralne są dysze, dla których istnieje preset drukarki) i opcjonalnie `metadata.cover`
//! (obrazek modelu w pakiecie).
//!
//! **Katalog wydania** ([`CATALOG_FILE`], [`CatalogFile`]): mały plik publikowany razem
//! z archiwami pakietów – modele drukarek każdego pakietu (bez obrazków). Aplikacja z samym
//! pakietem `generic` (mały instalator) pokazuje z niego w kreatorze drukarki producentów, których
//! pakietów jeszcze nie pobrano. Plik jest wskazany w podpisanym indeksie razem z sumą SHA-256
//! i rozmiarem ([`crate::bundles::CatalogRef`]) – bez zgodnej sumy nie jest używany.

use crate::bundles::{self, VendorSource};
use crate::{Origin, PresetLibrary, PresetType};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

/// Nazwa pliku katalogu w wydaniu (obok indeksu).
pub const CATALOG_FILE: &str = "printer-catalog.json";
/// Wartość pola `format` katalogu.
pub const CATALOG_FORMAT: &str = "plyline-printer-catalog";
/// Obsługiwana wersja formatu katalogu.
pub const CATALOG_VERSION: u32 = 1;
/// Największy plik katalogu.
pub const MAX_CATALOG_SIZE: u64 = 8 * 1024 * 1024;
/// Najwięcej modeli w katalogu (wszystkie pakiety razem).
pub const MAX_CATALOG_MODELS: usize = 20_000;
/// Najwięcej dysz jednego modelu.
pub const MAX_MODEL_NOZZLES: usize = 64;
/// Najdłuższy tekst (nazwa, identyfikator) w katalogu.
pub const MAX_CATALOG_TEXT: usize = 200;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CatalogNozzle {
    /// Średnica dyszy (mm).
    pub nozzle: f64,
    /// Preset drukarki.
    pub printer: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CatalogModel {
    /// Preset `printer_model` (albo drukarki, gdy nie ma modelu).
    pub id: String,
    pub model: String,
    /// Czy model ma obrazek (`metadata.cover` o poprawnej postaci, plik w pakiecie).
    #[serde(default)]
    pub cover: bool,
    pub nozzles: Vec<CatalogNozzle>,
    /// Pakiet producenta do pobrania, gdy model pochodzi z katalogu wydania, a pakiet nie jest
    /// zainstalowany; `None` – drukarka zainstalowana.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CatalogVendor {
    /// Producent z `metadata.vendor`; `None` – drukarki bez producenta („Inne”, tłumaczone
    /// w interfejsie i zawsze na końcu).
    pub name: Option<String>,
    pub models: Vec<CatalogModel>,
}

fn meta_text<'a>(lib: &'a PresetLibrary, model: Option<&str>, key: &str) -> Option<&'a str> {
    lib.get(model?)?.file.metadata.get(key)?.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// Średnica dyszy z ustawienia (liczba albo lista na ekstrudery).
fn nozzle_of(v: &serde_json::Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_array()?.first()?.as_f64())
}

/// Natural-ish order: case-insensitive, then exact.
fn name_key(s: &str) -> (String, String) {
    (s.to_lowercase(), s.to_string())
}

/// Porządek katalogu: dysze po średnicy, modele po nazwie, producenci po nazwie (bez producenta
/// na końcu).
fn sort_catalog(out: &mut [CatalogVendor]) {
    for v in out.iter_mut() {
        for m in &mut v.models {
            m.nozzles
                .sort_by(|a, b| a.nozzle.total_cmp(&b.nozzle).then_with(|| name_key(&a.name).cmp(&name_key(&b.name))));
        }
        v.models.sort_by(|a, b| name_key(&a.model).cmp(&name_key(&b.model)).then_with(|| a.id.cmp(&b.id)));
    }
    out.sort_by(|a, b| {
        a.name
            .is_none()
            .cmp(&b.name.is_none())
            .then_with(|| a.name.as_deref().map(name_key).cmp(&b.name.as_deref().map(name_key)))
    });
}

/// Buduje katalog z wybieralnych drukarek systemowych biblioteki; `has_cover(model)` – czy
/// model ma obrazek.
pub fn build(lib: &PresetLibrary, has_cover: impl Fn(&str) -> bool) -> Vec<CatalogVendor> {
    // (producent, klucz modelu) → model
    type Key = (Option<String>, String);
    let mut models: HashMap<Key, CatalogModel> = HashMap::new();
    for p in lib.of_kind(PresetType::Printer).filter(|p| p.file.instantiable && p.file.origin == Origin::System) {
        let Ok(flat) = lib.flatten(&p.file.id) else { continue };
        let model_id = flat.printer_model.as_deref().filter(|m| lib.get(m).is_some());
        let vendor = meta_text(lib, model_id, "vendor").map(str::to_string);
        let nozzle = flat.settings.get("nozzle_diameter").and_then(|d| nozzle_of(&d.raw)).unwrap_or(0.4);
        let id = model_id.unwrap_or(&p.file.id).to_string();
        let entry = models.entry((vendor, id.clone())).or_insert_with(|| CatalogModel {
            model: meta_text(lib, model_id, "model").map(str::to_string).unwrap_or_else(|| p.file.name.clone()),
            cover: model_id.is_some_and(&has_cover),
            id,
            nozzles: Vec::new(),
            download: None,
        });
        entry.nozzles.push(CatalogNozzle { nozzle, printer: p.file.id.clone(), name: p.file.name.clone() });
    }
    let mut by_vendor: HashMap<Option<String>, Vec<CatalogModel>> = HashMap::new();
    for ((vendor, _), m) in models {
        by_vendor.entry(vendor).or_default().push(m);
    }
    let mut out: Vec<CatalogVendor> =
        by_vendor.into_iter().map(|(name, models)| CatalogVendor { name, models }).collect();
    sort_catalog(&mut out);
    out
}

/// Katalog zainstalowanych drukarek uzupełniony o modele `remote` (z katalogu wydania, pakiety
/// niezainstalowane): modele dołączane do producenta o tej samej nazwie, model o identyfikatorze
/// już obecnym jest pomijany (zainstalowany ma pierwszeństwo).
pub fn merge(installed: &[CatalogVendor], remote: Vec<CatalogVendor>) -> Vec<CatalogVendor> {
    let mut out = installed.to_vec();
    let mut ids: HashSet<String> = installed.iter().flat_map(|v| v.models.iter().map(|m| m.id.clone())).collect();
    for v in remote {
        let models: Vec<CatalogModel> = v.models.into_iter().filter(|m| ids.insert(m.id.clone())).collect();
        if models.is_empty() {
            continue;
        }
        match out.iter_mut().find(|o| o.name == v.name) {
            Some(o) => o.models.extend(models),
            None => out.push(CatalogVendor { name: v.name, models }),
        }
    }
    sort_catalog(&mut out);
    out
}

// ---------- katalog wydania ----------

/// `printer-catalog.json`: modele drukarek każdego pakietu wydania.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CatalogFile {
    pub format: String,
    pub version: u32,
    pub packages: Vec<CatalogPackage>,
}

/// Modele drukarek jednego pakietu producenta.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CatalogPackage {
    /// Identyfikator pakietu (nazwa katalogu producenta).
    pub id: String,
    /// Wersja pakietu, z której zbudowano wpis.
    pub version: String,
    pub vendors: Vec<CatalogVendor>,
}

impl CatalogPackage {
    /// Liczba drukarek (presetów do wybrania) i modeli.
    pub fn counts(&self) -> (usize, usize) {
        let models = self.vendors.iter().map(|v| v.models.len()).sum();
        let printers = self.vendors.iter().flat_map(|v| &v.models).map(|m| m.nozzles.len()).sum();
        (printers, models)
    }
}

/// Katalog wydania z pakietów `profiles` (wszystkie katalogi producentów): drukarki i modele
/// wczytane bez filamentów i procesów, każdy model przypisany pakietowi, z którego pochodzi jego
/// preset drukarki. Obrazków nie ma (mały plik).
pub fn package_catalog(profiles: &Path) -> CatalogFile {
    let sources: Vec<VendorSource> = bundles::system_sources(profiles, None);
    let mut lib = PresetLibrary::new();
    bundles::load_printers(&mut lib, profiles, &sources);
    let mut by_pkg: BTreeMap<String, BTreeMap<Option<String>, Vec<CatalogModel>>> = BTreeMap::new();
    for v in build(&lib, |_| false) {
        for m in v.models {
            let pkg = m.nozzles.first().and_then(|n| bundles::package_of(&lib, &sources, &n.printer));
            if let Some(i) = pkg {
                by_pkg.entry(sources[i].vendor.clone()).or_default().entry(v.name.clone()).or_default().push(m);
            }
        }
    }
    let packages = by_pkg
        .into_iter()
        .map(|(id, vendors)| {
            let version = sources.iter().find(|s| s.vendor == id).and_then(|s| s.version.clone()).unwrap_or_default();
            let mut vendors: Vec<CatalogVendor> =
                vendors.into_iter().map(|(name, models)| CatalogVendor { name, models }).collect();
            sort_catalog(&mut vendors);
            CatalogPackage { id, version, vendors }
        })
        .collect();
    CatalogFile { format: CATALOG_FORMAT.into(), version: CATALOG_VERSION, packages }
}

/// Identyfikator presetu z katalogu: `[A-Za-z0-9._-]`, bez `.` na początku, najwyżej
/// [`MAX_CATALOG_TEXT`] znaków (jak identyfikatory pakietów producentów).
fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_CATALOG_TEXT
        && !id.starts_with('.')
        && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn text_ok(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= MAX_CATALOG_TEXT
}

/// Wczytuje i sprawdza katalog wydania (format, wersja, identyfikatory, długości, liczby).
/// Każdy model dostaje [`CatalogModel::download`] = identyfikator pakietu i `cover = false`
/// (obrazki pakietów niezainstalowanych nie są znane).
pub fn parse_catalog(bytes: &[u8]) -> Result<CatalogFile, String> {
    let bad = |what: String| i18n::tr!("Invalid printer catalog: {what}", what = what);
    let text = std::str::from_utf8(bytes).map_err(|e| bad(e.to_string()))?;
    let mut file: CatalogFile =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| bad(e.to_string()))?;
    if file.format != CATALOG_FORMAT {
        return Err(bad(i18n::tr!("format `{format}`", format = file.format.chars().take(64).collect::<String>())));
    }
    if file.version != CATALOG_VERSION {
        return Err(bad(i18n::tr!("unsupported version {version}", version = file.version)));
    }
    let mut seen = HashSet::new();
    let mut total = 0usize;
    for p in &mut file.packages {
        if !bundles::valid_vendor_id(&p.id) || !seen.insert(p.id.clone()) {
            return Err(bad(i18n::tr!("package `{id}`", id = p.id.chars().take(64).collect::<String>())));
        }
        if bundles::parse_version(&p.version).is_none() {
            return Err(bad(i18n::tr!("package `{id}`: version", id = p.id)));
        }
        for v in &mut p.vendors {
            if v.name.as_deref().is_some_and(|n| !text_ok(n)) {
                return Err(bad(i18n::tr!("package `{id}`: vendor name", id = p.id)));
            }
            for m in &mut v.models {
                total += 1;
                let ok_model = safe_id(&m.id)
                    && text_ok(&m.model)
                    && !m.nozzles.is_empty()
                    && m.nozzles.len() <= MAX_MODEL_NOZZLES
                    && m.nozzles.iter().all(|n| {
                        n.nozzle.is_finite()
                            && n.nozzle > 0.0
                            && n.nozzle <= 10.0
                            && safe_id(&n.printer)
                            && text_ok(&n.name)
                    });
                if !ok_model {
                    return Err(bad(i18n::tr!(
                        "package `{id}`: model `{model}`",
                        id = p.id,
                        model = m.id.chars().take(64).collect::<String>()
                    )));
                }
                m.cover = false;
                m.download = Some(p.id.clone());
            }
        }
    }
    if total > MAX_CATALOG_MODELS {
        return Err(bad(i18n::tr!("too many models")));
    }
    Ok(file)
}

/// Sprawdza pobrany katalog z wpisem podpisanego indeksu (rozmiar, SHA-256), potem go wczytuje.
pub fn verify_catalog(bytes: &[u8], r: &bundles::CatalogRef) -> Result<CatalogFile, String> {
    if bytes.len() as u64 != r.size {
        return Err(i18n::tr!(
            "The printer catalog has {got} bytes instead of {expected}",
            got = bytes.len(),
            expected = r.size
        ));
    }
    if !bundles::sha256_hex(bytes).eq_ignore_ascii_case(&r.sha256) {
        return Err(i18n::tr!("The SHA-256 checksum of the printer catalog does not match the index"));
    }
    parse_catalog(bytes)
}
