// SPDX-License-Identifier: AGPL-3.0-or-later
//! Katalog drukarek systemowych do wyboru w kreatorze: producent → model (`printer_model`) →
//! dysze (preset drukarki dla każdej średnicy). Liczony raz na wersję biblioteki i trzymany
//! w pamięci – biblioteka producentów ma ponad tysiąc drukarek.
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
use std::sync::Arc;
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
    pub name: String,
    pub models: Vec<CatalogModel>,
}

/// Wersja biblioteki → katalog.
pub(crate) type CatalogCache = std::sync::Mutex<Option<(u64, Arc<Vec<CatalogVendor>>)>>;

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

/// Buduje katalog z wybieralnych drukarek systemowych biblioteki.
pub fn build(lib: &PresetLibrary) -> Vec<CatalogVendor> {
    let other = i18n::tr!("Other");
    // (producent, klucz modelu) → model
    let mut models: HashMap<(String, String), (CatalogModel, String)> = HashMap::new();
    for p in lib.of_kind(PresetType::Printer).filter(|p| p.file.instantiable && p.file.origin == Origin::System) {
        let Ok(flat) = lib.flatten(&p.file.id) else { continue };
        let model_id = flat.printer_model.as_deref().filter(|m| lib.get(m).is_some());
        let vendor = meta_text(lib, model_id, "vendor").map(str::to_string).unwrap_or_else(|| other.clone());
        let model = meta_text(lib, model_id, "model").map(str::to_string).unwrap_or_else(|| p.file.name.clone());
        let cover = meta_text(lib, model_id, "cover").is_some_and(|c| safe_relative(c).is_some());
        let nozzle = flat.settings.get("nozzle_diameter").and_then(|d| nozzle_of(&d.raw)).unwrap_or(0.4);
        let id = model_id.unwrap_or(&p.file.id).to_string();
        let entry = models
            .entry((vendor.clone(), id.clone()))
            .or_insert_with(|| (CatalogModel { id, model, cover, nozzles: Vec::new() }, vendor));
        entry.0.nozzles.push(CatalogNozzle { nozzle, printer: p.file.id.clone(), name: p.file.name.clone() });
    }
    let mut vendors: HashMap<String, Vec<CatalogModel>> = HashMap::new();
    for (mut m, vendor) in models.into_values() {
        m.nozzles.sort_by(|a, b| a.nozzle.total_cmp(&b.nozzle).then_with(|| name_key(&a.name).cmp(&name_key(&b.name))));
        vendors.entry(vendor).or_default().push(m);
    }
    let mut out: Vec<CatalogVendor> = vendors
        .into_iter()
        .map(|(name, mut models)| {
            models.sort_by(|a, b| name_key(&a.model).cmp(&name_key(&b.model)).then_with(|| a.id.cmp(&b.id)));
            CatalogVendor { name, models }
        })
        .collect();
    // „Inne” na końcu.
    out.sort_by(|a, b| {
        (a.name == other).cmp(&(b.name == other)).then_with(|| name_key(&a.name).cmp(&name_key(&b.name)))
    });
    out
}

/// Katalog drukarek systemowych (z pamięci, gdy biblioteka się nie zmieniła).
#[tauri::command]
pub fn printer_catalog(state: State<AppState>) -> CmdResult<Arc<Vec<CatalogVendor>>> {
    let rev = crate::plates::library_rev(&state);
    let mut cache = state.printer_catalog.lock().map_err(|e| e.to_string())?;
    if let Some((r, c)) = cache.as_ref()
        && *r == rev
    {
        return Ok(c.clone());
    }
    let lib = state.library.read().map_err(|e| e.to_string())?;
    let catalog = Arc::new(build(&lib));
    *cache = Some((rev, catalog.clone()));
    Ok(catalog)
}

/// Bezpieczna ścieżka względna obrazka: części `[A-Za-z0-9._-]` (bez `..`, bez ukrytych),
/// rozdzielone `/`, rozszerzenie png/jpg/jpeg/webp.
fn safe_relative(rel: &str) -> Option<PathBuf> {
    let lower = rel.to_ascii_lowercase();
    if rel.len() > 200 || ![".png", ".jpg", ".jpeg", ".webp"].iter().any(|e| lower.ends_with(e)) {
        return None;
    }
    let mut out = PathBuf::new();
    for part in rel.split('/') {
        let ok = !part.is_empty()
            && !part.starts_with('.')
            && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if !ok {
            return None;
        }
        out.push(part);
    }
    Some(out)
}

/// Plik obrazka modelu `model` (preset `printer_model` systemowy): `metadata.cover` względem
/// katalogu pakietu producenta, z którego preset wczytano. Inne ścieżki nie są czytane.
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
    Ok(dir.join(rel))
}

/// Czyta obrazek (zwykły plik do [`MAX_COVER_SIZE`]) i sprawdza sygnaturę PNG/JPEG/WebP.
pub fn read_cover(path: &Path) -> Result<Vec<u8>, String> {
    let data = config::bundles::read_limited(path, MAX_COVER_SIZE)?;
    let png = data.starts_with(b"\x89PNG\r\n\x1a\n");
    let jpeg = data.starts_with(&[0xff, 0xd8, 0xff]);
    let webp = data.len() > 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP";
    if !(png || jpeg || webp) {
        return Err(i18n::tr!("{path}: not a PNG, JPEG or WebP picture", path = path.display()));
    }
    Ok(data)
}

/// Obrazek modelu drukarki (bajty pliku) – tylko z `metadata.cover` presetu systemowego.
#[tauri::command]
pub fn printer_cover(state: State<AppState>, model: String) -> CmdResult<tauri::ipc::Response> {
    let path = {
        let lib = state.library.read().map_err(|e| e.to_string())?;
        let vendors = state.vendors.read().map_err(|e| e.to_string())?;
        cover_path(&lib, &vendors, &model)?
    };
    Ok(tauri::ipc::Response::new(read_cover(&path)?))
}

#[cfg(test)]
mod tests {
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
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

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
        let (lib, _) = load(&tmp.0);
        let cat = build(&lib);
        assert_eq!(cat.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Vendor 00", "Vendor 01", "Vendor 02"]);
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
        write(
            &tmp.0.join("zz").join("printer").join("lone.json"),
            serde_json::json!({"schema": 1, "id": "lone", "type": "printer", "name": "Lone printer", "inherits": "fdm.printer.common",
                "origin": "system", "settings": {"nozzle_diameter": [0.5]}}),
        );
        let (lib, _) = load(&tmp.0);
        let cat = build(&lib);
        let last = cat.last().unwrap();
        assert_eq!(last.name, i18n::tr!("Other"));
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
        // Plik, który nie jest obrazkiem.
        std::fs::write(tmp.0.join("vendor00/covers/m00.png"), b"<svg/>").unwrap();
        assert!(read_cover(&path).is_err());
    }

    /// Pomiar na bibliotece rozmiaru docelowego (70 producentów × 15 modeli × 4 dysze).
    /// `cargo test -p plyline synthetic_library_scale -- --nocapture` wypisuje czasy.
    #[test]
    fn synthetic_library_scale() {
        let tmp = Tmp::new("scale");
        synthetic_profiles(&tmp.0, 70, 15);
        let t = Instant::now();
        let (lib, _) = load(&tmp.0);
        let load_ms = t.elapsed().as_millis();
        let printers = lib.of_kind(PresetType::Printer).filter(|p| p.file.instantiable).count();
        assert_eq!(printers, 70 * 15 * 4);

        let t = Instant::now();
        let cat = build(&lib);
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
}
