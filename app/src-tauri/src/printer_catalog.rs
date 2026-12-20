// SPDX-License-Identifier: AGPL-3.0-or-later
//! Katalog drukarek systemowych do wyboru w kreatorze: producent → model (`printer_model`) →
//! dysze (preset drukarki dla każdej średnicy). Obejmuje wszystkich zainstalowanych producentów,
//! także wyłączonych w wyborze producentów – budowany z samych plików drukarek i modeli
//! (bez filamentów i procesów), raz na wersję biblioteki systemowej, i trzymany w pamięci.
//!
//! Kontrakt danych presetu `printer_model` (pakiety producentów):
//! `metadata.vendor` (nazwa producenta), `metadata.model` (nazwa modelu), `metadata.nozzles`
//! (średnice – informacyjnie; wybieralne są dysze, dla których istnieje preset drukarki)
//! i opcjonalnie `metadata.cover` – ścieżka małego obrazka PNG/JPEG/WebP względem katalogu
//! pakietu producenta (np. `covers/k1max.png`), podawana przez [`printer_cover`].

use crate::{AppState, CmdResult};
use config::bundles::VendorSource;
use config::{Origin, PresetLibrary, PresetType};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use tauri::State;

/// Największy obrazek modelu (miniatura do karty w kreatorze).
const MAX_COVER_SIZE: u64 = 1024 * 1024;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CatalogNozzle {
    /// Średnica dyszy (mm).
    pub nozzle: f64,
    /// Preset drukarki.
    pub printer: String,
    pub name: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CatalogModel {
    /// Preset `printer_model` (albo drukarki, gdy nie ma modelu).
    pub id: String,
    pub model: String,
    /// Czy model ma obrazek (`metadata.cover` o poprawnej postaci).
    pub cover: bool,
    pub nozzles: Vec<CatalogNozzle>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CatalogVendor {
    /// Producent z `metadata.vendor`; `None` – drukarki bez producenta („Inne”, tłumaczone
    /// w interfejsie i zawsze na końcu).
    pub name: Option<String>,
    pub models: Vec<CatalogModel>,
}

/// Katalog z wersją biblioteki systemowej (klucz pamięci obrazków w interfejsie).
#[derive(Serialize, Clone, Debug)]
pub struct PrinterCatalog {
    pub rev: u64,
    pub vendors: Arc<Vec<CatalogVendor>>,
}

/// Drukarki wszystkich zainstalowanych producentów (także wyłączonych): osobna mała biblioteka
/// samych drukarek i modeli ([`config::bundles::load_printers`]) – katalog, obrazki modeli,
/// liczby drukarek producentów i producent wybranej w kreatorze drukarki.
pub(crate) struct CatalogData {
    /// Wersja biblioteki systemowej, z której zbudowano dane.
    pub rev: u64,
    pub lib: PresetLibrary,
    pub sources: Vec<VendorSource>,
    pub vendors: Arc<Vec<CatalogVendor>>,
}

/// Ostatnio zbudowane dane katalogu.
pub(crate) type CatalogCache = Mutex<Option<Arc<CatalogData>>>;

/// Dane katalogu dla pakietów `sources` (wszystkie, włączone czy nie).
pub(crate) fn catalog_for(bundled: &Path, sources: Vec<VendorSource>, rev: u64) -> CatalogData {
    let mut lib = PresetLibrary::new();
    config::bundles::load_printers(&mut lib, bundled, &sources);
    let vendors = Arc::new(build(&lib, &sources));
    CatalogData { rev, lib, sources, vendors }
}

/// Dane katalogu (z pamięci, gdy biblioteka systemowa się nie zmieniła – zmiany presetów
/// użytkownika ich nie unieważniają).
pub(crate) fn catalog_data(state: &AppState) -> CmdResult<Arc<CatalogData>> {
    let rev = state.system_rev.load(Ordering::SeqCst);
    let cached = state.printer_catalog.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if let Some(c) = cached.filter(|c| c.rev == rev) {
        return Ok(c);
    }
    // Budowa poza blokadą pamięci (równoległe wywołania najwyżej zbudują ją dwa razy).
    let sources = state.vendors.read().map_err(|e| e.to_string())?.clone();
    let data = Arc::new(catalog_for(&state.system_dir, sources, rev));
    *state.printer_catalog.lock().unwrap_or_else(PoisonError::into_inner) = Some(data.clone());
    Ok(data)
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

/// Buduje katalog z wybieralnych drukarek systemowych biblioteki; `vendors` – katalogi pakietów
/// (obrazek modelu oznaczany tylko, gdy plik istnieje w pakiecie).
pub fn build(lib: &PresetLibrary, vendors: &[VendorSource]) -> Vec<CatalogVendor> {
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
            cover: model_id.is_some_and(|m| cover_path(lib, vendors, m).is_ok()),
            id,
            nozzles: Vec::new(),
        });
        entry.nozzles.push(CatalogNozzle { nozzle, printer: p.file.id.clone(), name: p.file.name.clone() });
    }
    let mut by_vendor: HashMap<Option<String>, Vec<CatalogModel>> = HashMap::new();
    for ((vendor, _), mut m) in models {
        m.nozzles.sort_by(|a, b| a.nozzle.total_cmp(&b.nozzle).then_with(|| name_key(&a.name).cmp(&name_key(&b.name))));
        by_vendor.entry(vendor).or_default().push(m);
    }
    let mut out: Vec<CatalogVendor> = by_vendor
        .into_iter()
        .map(|(name, mut models)| {
            models.sort_by(|a, b| name_key(&a.model).cmp(&name_key(&b.model)).then_with(|| a.id.cmp(&b.id)));
            CatalogVendor { name, models }
        })
        .collect();
    // Bez producenta na końcu.
    out.sort_by(|a, b| {
        a.name
            .is_none()
            .cmp(&b.name.is_none())
            .then_with(|| a.name.as_deref().map(name_key).cmp(&b.name.as_deref().map(name_key)))
    });
    out
}

/// Katalog drukarek systemowych wszystkich zainstalowanych producentów – także wyłączonych,
/// żeby w kreatorze można było wybrać dowolną drukarkę (jej producent jest wtedy włączany).
#[tauri::command]
pub fn printer_catalog(state: State<AppState>) -> CmdResult<PrinterCatalog> {
    let data = catalog_data(&state)?;
    Ok(PrinterCatalog { rev: data.rev, vendors: data.vendors.clone() })
}

/// Bezpieczna ścieżka względna obrazka: części `[A-Za-z0-9._-]` (bez `..`, bez ukrytych, bez
/// nazw urządzeń Windows), rozdzielone `/`, rozszerzenie png/jpg/jpeg/webp.
fn safe_relative(rel: &str) -> Option<PathBuf> {
    let lower = rel.to_ascii_lowercase();
    if rel.len() > 200 || ![".png", ".jpg", ".jpeg", ".webp"].iter().any(|e| lower.ends_with(e)) {
        return None;
    }
    let mut out = PathBuf::new();
    for part in rel.split('/') {
        let ok = !part.is_empty()
            && !part.starts_with('.')
            && !part.ends_with('.')
            && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            && !config::bundles::reserved_windows_name(part);
        if !ok {
            return None;
        }
        out.push(part);
    }
    Some(out)
}

/// Plik obrazka modelu `model` (preset `printer_model` systemowy): `metadata.cover` względem
/// katalogu pakietu producenta, z którego preset wczytano. Ścieżka po rozwinięciu dowiązań
/// (także pośrednich katalogów) musi leżeć w pakiecie i wskazywać zwykły plik.
pub fn cover_path(lib: &PresetLibrary, vendors: &[VendorSource], model: &str) -> Result<PathBuf, String> {
    let none = || i18n::tr!("The printer model has no picture");
    let p = lib.get(model).ok_or_else(none)?;
    if p.file.kind != PresetType::PrinterModel || p.file.origin != Origin::System {
        return Err(none());
    }
    let rel = p.file.metadata.get("cover").and_then(|v| v.as_str()).and_then(safe_relative).ok_or_else(none)?;
    let file = p.path.as_deref().ok_or_else(none)?;
    // Najdłuższy pasujący katalog pakietu (pakiet z pamięci producentów albo wbudowany).
    let dir = vendors
        .iter()
        .map(|v| v.dir.as_path())
        .filter(|d| file.starts_with(d))
        .max_by_key(|d| d.as_os_str().len())
        .ok_or_else(none)?;
    let root = dir.canonicalize().map_err(|_| none())?;
    let path = dir.join(rel).canonicalize().map_err(|_| none())?;
    if !path.starts_with(&root) || !path.is_file() {
        return Err(none());
    }
    Ok(path)
}

/// Czyta obrazek (zwykły plik do [`MAX_COVER_SIZE`]) i sprawdza nagłówek PNG/JPEG/WebP oraz
/// wymiary (najwyżej [`config::bundles::MAX_IMAGE_SIDE`] px na bok).
/// Komunikaty bez ścieżek.
pub fn read_cover(path: &Path) -> Result<Vec<u8>, String> {
    let data = config::bundles::read_limited(path, MAX_COVER_SIZE)
        .map_err(|_| i18n::tr!("The picture of the printer model cannot be read"))?;
    if config::bundles::image_size(&data).is_none() {
        return Err(i18n::tr!("The picture of the printer model is not a PNG, JPEG or WebP image"));
    }
    config::bundles::check_image(&data).map_err(|_| i18n::tr!("The picture of the printer model is too large"))?;
    Ok(data)
}

/// Obrazek modelu drukarki (bajty pliku) – tylko z `metadata.cover` presetu systemowego.
#[tauri::command]
pub fn printer_cover(state: State<AppState>, model: String) -> CmdResult<tauri::ipc::Response> {
    let data = catalog_data(&state)?;
    let path = cover_path(&data.lib, &data.sources, &model)?;
    Ok(tauri::ipc::Response::new(read_cover(&path)?))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::time::Instant;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let d = std::env::temp_dir().join(format!("plyline-catalog-{tag}-{}", std::process::id()));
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

    const NOZZLES: [f64; 4] = [0.2, 0.4, 0.6, 0.8];
    /// Nagłówek PNG 64×64 (wystarcza do sprawdzenia wymiarów).
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x40\0\0\0\x40\x08\x06\0\0\0";

    fn write(path: &Path, v: serde_json::Value) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_string(&v).unwrap()).unwrap();
    }

    /// Syntetyczna biblioteka producentów w układzie `profiles/`: `vendors` × `models` × 4 dysze,
    /// na producenta 20 filamentów (warunek na producenta) i procesy na dyszę (warunek na dyszę),
    /// obrazki co drugiego modelu. Pliki wspólne (`generic`) z repozytorium.
    pub(crate) fn synthetic_profiles(root: &Path, vendors: usize, models: usize) {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles/generic");
        for e in std::fs::read_dir(&repo).unwrap().flatten() {
            let src = e.path();
            if src.is_dir() {
                for f in std::fs::read_dir(&src).unwrap().flatten() {
                    let dst = root.join("generic").join(e.file_name()).join(f.file_name());
                    std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
                    std::fs::copy(f.path(), dst).unwrap();
                }
            } else {
                std::fs::create_dir_all(root.join("generic")).unwrap();
                std::fs::copy(&src, root.join("generic").join(e.file_name())).unwrap();
            }
        }
        for v in 0..vendors {
            let vid = format!("vendor{v:02}");
            let dir = root.join(&vid);
            write(
                &dir.join("_vendor.json"),
                serde_json::json!({"vendor": vid, "version": "1.0.0", "name": format!("Vendor {v:02}")}),
            );
            write(
                &dir.join("printer").join(format!("{vid}.common.json")),
                serde_json::json!({"schema": 1, "id": format!("{vid}.common"), "type": "printer", "name": format!("{vid} common"),
                    "inherits": "fdm.printer.common", "instantiable": false, "origin": "system", "tags": [format!("vendor:{vid}")],
                    "settings": {"gcode_flavor": "klipper"}}),
            );
            for m in 0..models {
                let mid = format!("{vid}.model.m{m:02}");
                let mut meta = serde_json::json!({"vendor": format!("Vendor {v:02}"), "model": format!("Vendor {v:02} Model {m:02}"), "nozzles": NOZZLES});
                if m % 2 == 0 {
                    meta["cover"] = format!("covers/m{m:02}.png").into();
                    std::fs::create_dir_all(dir.join("covers")).unwrap();
                    std::fs::write(dir.join("covers").join(format!("m{m:02}.png")), PNG).unwrap();
                }
                write(
                    &dir.join("printer_model").join(format!("{mid}.json")),
                    serde_json::json!({"schema": 1, "id": mid, "type": "printer_model", "name": format!("Vendor {v:02} Model {m:02}"),
                        "origin": "system", "metadata": meta}),
                );
                for n in NOZZLES {
                    let pid = format!("{vid}.m{m:02}.{n}");
                    write(
                        &dir.join("printer").join(format!("{pid}.json")),
                        serde_json::json!({"schema": 1, "id": pid, "type": "printer", "name": format!("Vendor {v:02} Model {m:02} {n} nozzle"),
                            "inherits": format!("{vid}.common"), "origin": "system", "printer_model": mid,
                            "settings": {"nozzle_diameter": n, "bed_size_x": 200 + m, "bed_size_y": 200 + m}}),
                    );
                }
            }
            for f in 0..20 {
                let id = format!("{vid}.filament.f{f:02}");
                write(
                    &dir.join("filament").join(format!("{id}.json")),
                    serde_json::json!({"schema": 1, "id": id, "type": "filament", "name": format!("Vendor {v:02} Filament {f:02}"),
                        "inherits": "fdm.filament.common", "origin": "system", "compatible": format!("has_tag('vendor:{vid}')")}),
                );
            }
            for n in NOZZLES {
                for h in ["0.08", "0.12", "0.16", "0.20", "0.28"] {
                    let id = format!("{vid}.process.{h}.{n}");
                    write(
                        &dir.join("process").join(format!("{id}.json")),
                        serde_json::json!({"schema": 1, "id": id, "type": "process", "name": format!("{h}mm Vendor {v:02} @{n}"),
                            "inherits": "fdm.process.common", "origin": "system",
                            "compatible": format!("has_tag('vendor:{vid}') and nozzle_diameter[0] == {n}")}),
                    );
                }
            }
        }
    }

    fn load(root: &Path) -> (PresetLibrary, Vec<VendorSource>) {
        let mut lib = PresetLibrary::new();
        let (vendors, diags) = config::bundles::load_system(&mut lib, root, None);
        assert!(diags.iter().all(|d| d.severity != config::Severity::Error), "{diags:?}");
        (lib, vendors)
    }

    #[test]
    fn catalog_groups_vendors_models_and_nozzles() {
        let tmp = Tmp::new("small");
        synthetic_profiles(&tmp.0, 3, 2);
        let (lib, vendors) = load(&tmp.0);
        let cat = build(&lib, &vendors);
        assert_eq!(
            cat.iter().map(|v| v.name.as_deref().unwrap()).collect::<Vec<_>>(),
            ["Vendor 00", "Vendor 01", "Vendor 02"]
        );
        let m = &cat[1].models[0];
        assert_eq!((m.id.as_str(), m.model.as_str(), m.cover), ("vendor01.model.m00", "Vendor 01 Model 00", true));
        assert!(!cat[1].models[1].cover);
        assert_eq!(m.nozzles.iter().map(|n| n.nozzle).collect::<Vec<_>>(), NOZZLES);
        assert_eq!(m.nozzles[2].printer, "vendor01.m00.0.6");
    }

    #[test]
    fn printers_without_model_go_to_other_last() {
        let tmp = Tmp::new("other");
        synthetic_profiles(&tmp.0, 1, 1);
        // Producent nazwany dosłownie „Other” nie łączy się z drukarkami bez producenta.
        write(
            &tmp.0.join("zz").join("printer_model").join("o.json"),
            serde_json::json!({"schema": 1, "id": "o.model", "type": "printer_model", "name": "O", "origin": "system",
                "metadata": {"vendor": "Other", "model": "Other X"}}),
        );
        write(
            &tmp.0.join("zz").join("printer").join("o.json"),
            serde_json::json!({"schema": 1, "id": "o.x", "type": "printer", "name": "Other X 0.4", "inherits": "fdm.printer.common",
                "origin": "system", "printer_model": "o.model", "settings": {"nozzle_diameter": 0.4}}),
        );
        write(
            &tmp.0.join("zz").join("printer").join("lone.json"),
            serde_json::json!({"schema": 1, "id": "lone", "type": "printer", "name": "Lone printer", "inherits": "fdm.printer.common",
                "origin": "system", "settings": {"nozzle_diameter": [0.5]}}),
        );
        let (lib, vendors) = load(&tmp.0);
        let cat = build(&lib, &vendors);
        assert_eq!(cat.iter().map(|v| v.name.as_deref()).collect::<Vec<_>>(), [Some("Other"), Some("Vendor 00"), None]);
        let last = cat.last().unwrap();
        assert_eq!(last.models[0].model, "Lone printer");
        assert_eq!(last.models[0].nozzles[0].nozzle, 0.5);
    }

    #[test]
    fn cover_only_from_vendor_package() {
        let tmp = Tmp::new("cover");
        synthetic_profiles(&tmp.0, 1, 2);
        let (mut lib, vendors) = load(&tmp.0);
        let path = cover_path(&lib, &vendors, "vendor00.model.m00").unwrap();
        assert_eq!(read_cover(&path).unwrap(), PNG);
        // „Bomba”: mały plik z ogromnymi wymiarami.
        let mut huge = PNG.to_vec();
        huge[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
        std::fs::write(&path, &huge).unwrap();
        assert!(read_cover(&path).is_err());
        std::fs::write(&path, PNG).unwrap();
        // Bez obrazka, nie model, nieznany.
        for id in ["vendor00.model.m01", "vendor00.m00.0.4", "nope"] {
            assert!(cover_path(&lib, &vendors, id).is_err(), "{id}");
        }
        // Ścieżki poza pakietem i nie-obrazki są odrzucane.
        for bad in [
            "../generic/x.png",
            "/etc/x.png",
            "C:/x.png",
            "covers/../../x.png",
            ".hidden.png",
            "covers\\x.png",
            "a.json",
            "",
            "nul.png",
            "covers/CON.png",
            "com1/x.png",
            "lpt9.cover.png",
            "covers./x.png",
        ] {
            assert!(safe_relative(bad).is_none(), "{bad}");
            let mut p = lib.get("vendor00.model.m00").unwrap().clone();
            p.file.metadata.insert("cover".into(), bad.into());
            lib.upsert(p.file, p.path);
            assert!(cover_path(&lib, &vendors, "vendor00.model.m00").is_err(), "{bad}");
        }
        // Preset użytkownika nie wskazuje plików.
        let mut user = config::PresetFile::new("u.model", PresetType::PrinterModel, "U");
        user.metadata.insert("cover".into(), "covers/m00.png".into());
        lib.add(user, Some(tmp.0.join("vendor00/u.json"))).unwrap();
        assert!(cover_path(&lib, &vendors, "u.model").is_err());
        // Obrazek w metadanych, ale bez pliku – bez znacznika w katalogu.
        let mut p = lib.get("vendor00.model.m00").unwrap().clone();
        p.file.metadata.insert("cover".into(), "covers/missing.png".into());
        lib.upsert(p.file, p.path);
        assert!(cover_path(&lib, &vendors, "vendor00.model.m00").is_err());
        assert!(!build(&lib, &vendors)[0].models[0].cover);
        // Katalog w pakiecie będący dowiązaniem poza pakiet (gdy system pozwala je tworzyć).
        let outside = tmp.0.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("x.png"), PNG).unwrap();
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&outside, tmp.0.join("vendor00/linked")).is_ok();
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_dir(&outside, tmp.0.join("vendor00/linked")).is_ok();
        if linked {
            let mut p = lib.get("vendor00.model.m00").unwrap().clone();
            p.file.metadata.insert("cover".into(), "linked/x.png".into());
            lib.upsert(p.file, p.path);
            assert!(cover_path(&lib, &vendors, "vendor00.model.m00").is_err());
        }
        // Plik, który nie jest obrazkiem; komunikat bez ścieżki.
        std::fs::write(tmp.0.join("vendor00/covers/m00.png"), b"<svg/>").unwrap();
        let err = read_cover(&path).unwrap_err();
        assert!(!err.contains("m00.png"), "{err}");
    }

    /// Pomiar na bibliotece rozmiaru docelowego (70 producentów × 15 modeli × 4 dysze).
    /// `cargo test -p plyline synthetic_library_scale -- --nocapture` wypisuje czasy.
    #[test]
    fn synthetic_library_scale() {
        let tmp = Tmp::new("scale");
        synthetic_profiles(&tmp.0, 70, 15);
        let t = Instant::now();
        let (lib, sources) = load(&tmp.0);
        let load_ms = t.elapsed().as_millis();
        let printers = lib.of_kind(PresetType::Printer).filter(|p| p.file.instantiable).count();
        assert_eq!(printers, 70 * 15 * 4);

        let t = Instant::now();
        let cat = build(&lib, &sources);
        let build_ms = t.elapsed().as_millis();
        assert_eq!(cat.len(), 70);
        assert_eq!(cat.iter().map(|v| v.models.len()).sum::<usize>(), 70 * 15);
        let json = serde_json::to_string(&cat).unwrap();

        let schema = config::Schema::builtin();
        let t = Instant::now();
        let fil = lib.compatible_presets(schema, PresetType::Filament, "vendor33.m07.0.6");
        let proc = lib.compatible_presets(schema, PresetType::Process, "vendor33.m07.0.6");
        let compat_ms = t.elapsed().as_millis();
        // 20 filamentów producenta + 5 generycznych; procesy producenta dla 0.6.
        assert_eq!(fil.len(), 25, "{:?}", fil.iter().map(|p| &p.file.id).collect::<Vec<_>>());
        assert_eq!(proc.iter().filter(|p| p.file.id.starts_with("vendor33.")).count(), 5);
        // Menedżer presetów: 3 filamenty użytkownika, zgodność z „Moimi drukarkami”.
        let mut lib = lib;
        for i in 0..3 {
            let mut f = config::PresetFile::new(format!("user.fil.{i}"), PresetType::Filament, format!("My PLA {i}"));
            f.inherits = Some("vendor05.filament.f01".into());
            f.origin = Origin::User;
            lib.add(f, None).unwrap();
        }
        let mine: Vec<String> = ["vendor05.m00.0.4", "vendor05.m01.0.6", "vendor40.m03.0.4"].map(String::from).into();
        let t = Instant::now();
        let infos = crate::preset_manager::infos(&lib, schema, Some(&mine));
        let infos_ms = t.elapsed().as_millis();
        assert_eq!(infos.iter().find(|i| i.id == "user.fil.0").unwrap().printers, &mine[..2]);
        eprintln!(
            "synthetic library: {printers} printers, {} presets; load {load_ms} ms, catalog {build_ms} ms ({} KiB JSON), \
             compatible filaments+processes {compat_ms} ms, preset manager (3 my printers) {infos_ms} ms",
            lib.len(),
            json.len() / 1024
        );
    }

    /// Wbudowana biblioteka producentów (`profiles/`): kontrakt kreatora – każdy model ma
    /// producenta i nazwę, każdy `metadata.cover` wskazuje poprawny obrazek w pakiecie.
    /// `cargo test -p plyline bundled_library_catalog -- --nocapture` wypisuje czasy.
    #[test]
    fn bundled_library_catalog() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
        let t = Instant::now();
        let (lib, sources) = load(&root);
        let load_ms = t.elapsed().as_millis();
        let t = Instant::now();
        let cat = build(&lib, &sources);
        let build_ms = t.elapsed().as_millis();
        assert!(cat.iter().all(|v| v.name.is_some()), "printers without a vendor");
        // Katalog z samych plików drukarek i modeli (wybór producentów) = katalog z pełnej biblioteki.
        let t = Instant::now();
        let slim = catalog_for(&root, sources.clone(), 0);
        let slim_ms = t.elapsed().as_millis();
        assert!(*slim.vendors == cat, "catalog from printer files differs from the full-library catalog");
        let models: Vec<&CatalogModel> = cat.iter().flat_map(|v| &v.models).collect();
        let printers: usize = models.iter().map(|m| m.nozzles.len()).sum();
        let mut covers = 0;
        for p in lib.of_kind(PresetType::PrinterModel).filter(|p| p.file.origin == Origin::System) {
            let meta = &p.file.metadata;
            for k in ["vendor", "model"] {
                assert!(
                    meta.get(k).and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty()),
                    "{}: {k}",
                    p.file.id
                );
            }
            if meta.contains_key("cover") {
                let path = cover_path(&lib, &sources, &p.file.id).unwrap_or_else(|e| panic!("{}: {e}", p.file.id));
                read_cover(&path).unwrap_or_else(|e| panic!("{}: {e}", p.file.id));
                covers += 1;
            }
        }
        assert!(models.iter().filter(|m| m.cover).count() == covers && covers > 300, "{covers} covers");
        eprintln!(
            "bundled library: {} vendors, {} models, {printers} printers, {covers} covers; load {load_ms} ms, catalog {build_ms} ms, \
             catalog from printer files only {slim_ms} ms",
            cat.len(),
            models.len()
        );
    }
}
