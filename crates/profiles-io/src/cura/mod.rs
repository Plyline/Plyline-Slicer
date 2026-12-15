// SPDX-License-Identifier: AGPL-3.0-or-later
//! Import profili Cury: eksport profilu (`.curaprofile`), pojedyncze kontenery `.inst.cfg`
//! (`quality_changes`, `user`, `definition_changes`…) i definicje drukarek (`.def.json`).
//!
//! Profil Cury zawiera tylko różnice względem profilu jakości drukarki, więc import tworzy
//! preset procesu dziedziczący po najbliższym presecie systemowym (wysokość warstwy, dysza),
//! a gdy profil zmienia temperatury/chłodzenie/retrakcję – także preset filamentu (retrakcja
//! trafia do jego nadpisań). Z definicji drukarki powstaje preset drukarki. Formuły Cury
//! (`=layer_height * 2`) są wyliczane małym ewaluatorem ([`expr`]); te, których nie da się
//! wyliczyć, są pomijane z ostrzeżeniem.

pub mod cfg;
pub mod expr;
mod map;

use crate::orca::{ImportReport, ImportResult, Kind, PresetRef, slug};
use cfg::{Container, Definition, RawVal};
use config::{Kind as VKind, Origin, PresetFile, PresetLibrary, PresetType, Schema, SettingDef};
use expr::Val;
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Czy plik wygląda na plik Cury (po rozszerzeniu).
pub fn is_cura_file(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    name.ends_with(".curaprofile") || name.ends_with(".inst.cfg") || name.ends_with(".def.json")
}

/// Profil albo drukarka do wyboru w imporcie.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CuraEntry {
    /// `Process` – profil (proces, ewentualnie filament), `Machine` – drukarka.
    pub kind: Kind,
    pub name: String,
    /// „File: …”.
    pub source: String,
    /// Definicja drukarki, dla której zapisano profil.
    pub definition: String,
}

/// Wczytane pliki Cury.
#[derive(Debug, Default)]
pub struct CuraBundle {
    pub containers: Vec<Container>,
    pub definitions: Vec<Definition>,
    /// Pliki, których nie dało się odczytać.
    pub errors: Vec<String>,
}

fn file_label(path: &str) -> String {
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    i18n::tr!("File: {name}", name = name)
}

impl CuraBundle {
    pub fn load_files(&mut self, paths: &[PathBuf]) {
        for path in paths {
            let res = std::fs::read(path).map_err(|e| e.to_string()).and_then(|bytes| {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.add_file(&name, &bytes)
            });
            match res {
                Ok(0) => self.errors.push(i18n::tr!("{path}: no presets in the file", path = path.display())),
                Ok(_) => {}
                Err(e) => self.errors.push(format!("{}: {e}", path.display())),
            }
        }
    }

    /// Dodaje plik o podanej nazwie; zwraca liczbę wczytanych kontenerów/definicji.
    pub fn add_file(&mut self, name: &str, bytes: &[u8]) -> Result<usize, String> {
        let label = file_label(name);
        let lower = name.to_lowercase();
        if let Some(id) = lower.strip_suffix(".def.json") {
            let id = name.get(..id.len()).unwrap_or(id);
            self.definitions.push(cfg::parse_def_json(bytes, id, &label)?);
            return Ok(1);
        }
        let containers = if lower.ends_with(".curaprofile") || bytes.starts_with(b"PK") {
            let (containers, skipped) = cfg::parse_curaprofile(bytes, &label)?;
            for e in skipped {
                self.errors.push(i18n::tr!("{file}: skipped archive entry {entry}", file = name, entry = e));
            }
            containers
        } else {
            vec![cfg::parse_inst_cfg(&String::from_utf8_lossy(bytes), &label)?]
        };
        let n = containers.len();
        let stem = name.split('.').next().unwrap_or(name).to_string();
        for mut c in containers {
            if c.name.trim().is_empty() {
                c.name = stem.clone();
            }
            self.containers.push(c);
        }
        Ok(n)
    }

    fn def(&self, id: &str) -> Option<&Definition> {
        self.definitions.iter().find(|d| d.id == id)
    }

    /// Łańcuch dziedziczenia definicji wśród wczytanych (od `id` w górę).
    fn chain(&self, id: &str) -> Vec<&Definition> {
        let mut out: Vec<&Definition> = Vec::new();
        let mut cur = Some(id.to_string());
        while let Some(c) = cur {
            let Some(d) = self.def(&c) else { break };
            if out.iter().any(|x| x.id == d.id) {
                break;
            }
            out.push(d);
            cur = d.inherits.clone();
        }
        out
    }

    /// Drukarki: definicje maszyn, po których nie dziedziczy żadna inna wczytana definicja,
    /// i zmiany definicji (`definition_changes`) bez wczytanej definicji. Drukarki o tej samej
    /// nazwie dostają w nazwie identyfikator definicji.
    fn printers(&self) -> Vec<Printer> {
        let mut out = self.printers_raw();
        let keys: Vec<(String, String)> =
            out.iter().map(|p| (p.name.clone(), p.def.clone().or(p.dc_name.clone()).unwrap_or_default())).collect();
        for (p, name) in out.iter_mut().zip(distinct_names(&keys)) {
            p.name = name;
        }
        out
    }

    fn printers_raw(&self) -> Vec<Printer> {
        let mut out = Vec::new();
        for d in &self.definitions {
            let base = matches!(d.id.as_str(), "fdmprinter" | "fdmextruder");
            let parent = self.definitions.iter().any(|o| o.inherits.as_deref() == Some(&d.id) && !o.extruder);
            if !d.extruder && !base && !parent {
                out.push(Printer {
                    name: d.name.clone(),
                    def: Some(d.id.clone()),
                    file: d.file.clone(),
                    dc_name: None,
                });
            }
        }
        for c in self.containers.iter().filter(|c| c.kind == "definition_changes") {
            let covered = out
                .iter()
                .any(|p| p.def.as_deref().is_some_and(|d| self.chain(d).iter().any(|x| x.id == c.definition)));
            if !covered && !out.iter().any(|p| p.dc_name.as_deref() == Some(&c.name)) {
                let name = c.name.trim_end_matches("_settings").to_string();
                out.push(Printer { name, def: None, file: c.file.clone(), dc_name: Some(c.name.clone()) });
            }
        }
        out
    }

    /// Profile: kontenery inne niż zmiany definicji / warianty, pogrupowane po nazwie i drukarce
    /// (definicji). Profile o tej samej nazwie dla różnych drukarek to osobne pozycje – w nazwie
    /// dostają identyfikator definicji („Fine (creality_ender3)”).
    fn profiles(&self) -> IndexMap<String, Vec<&Container>> {
        let mut groups: IndexMap<(String, String), Vec<&Container>> = IndexMap::new();
        for c in &self.containers {
            if matches!(c.kind.as_str(), "definition_changes" | "variant") {
                continue;
            }
            groups.entry((c.name.clone(), c.definition.clone())).or_default().push(c);
        }
        let keys: Vec<(String, String)> = groups.keys().cloned().collect();
        distinct_names(&keys).into_iter().zip(groups.into_values()).collect()
    }

    /// Co można zaimportować.
    pub fn entries(&self) -> Vec<CuraEntry> {
        let mut out: Vec<CuraEntry> = self
            .printers()
            .into_iter()
            .map(|p| CuraEntry {
                kind: Kind::Machine,
                name: p.name,
                source: p.file,
                definition: p.def.unwrap_or_default(),
            })
            .collect();
        for (name, group) in self.profiles() {
            out.push(CuraEntry {
                kind: Kind::Process,
                name,
                source: group[0].file.clone(),
                definition: group[0].definition.clone(),
            });
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.containers.is_empty() && self.definitions.is_empty()
    }

    /// Drukarka pasująca do definicji profilu (wczytana definicja z nią w łańcuchu albo
    /// jedyna wczytana drukarka).
    fn printer_for(&self, definition: &str) -> Option<Printer> {
        let printers = self.printers();
        let by_chain = printers.iter().position(|p| {
            p.def.as_deref().is_some_and(|d| self.chain(d).iter().any(|x| x.id == definition))
                || p.dc_name.is_some()
                    && self.containers.iter().any(|c| Some(&c.name) == p.dc_name.as_ref() && c.definition == definition)
        });
        match by_chain {
            Some(i) => printers.into_iter().nth(i),
            None if printers.len() == 1 => printers.into_iter().next(),
            None => None,
        }
    }

    /// Warstwy wartości drukarki: zmiany definicji, ekstruder 0, łańcuch definicji
    /// (bez `fdmprinter`/`fdmextruder` – te są tylko wartościami bazowymi).
    fn printer_layers(&self, p: &Printer) -> Vec<&IndexMap<String, RawVal>> {
        let chain: Vec<&Definition> = p.def.as_deref().map(|d| self.chain(d)).unwrap_or_default();
        let ids: Vec<&str> = chain.iter().map(|d| d.id.as_str()).collect();
        let mut layers = Vec::new();
        for c in self.containers.iter().filter(|c| matches!(c.kind.as_str(), "definition_changes" | "variant")) {
            let mine = ids.contains(&c.definition.as_str()) || p.dc_name.as_deref() == Some(&c.name);
            if mine && c.position.is_none_or(|x| x == 0) {
                layers.push(&c.values);
            }
        }
        for d in self.definitions.iter().filter(|d| d.extruder && d.position.is_none_or(|x| x == 0)) {
            if d.machine.as_deref().is_some_and(|m| ids.contains(&m)) {
                layers.push(&d.values);
            }
        }
        for d in chain.iter().filter(|d| !matches!(d.id.as_str(), "fdmprinter" | "fdmextruder")) {
            layers.push(&d.values);
        }
        layers
    }

    fn base_layers(&self) -> Vec<&IndexMap<String, RawVal>> {
        ["fdmextruder", "fdmprinter"].iter().filter_map(|id| self.def(id)).map(|d| &d.values).collect()
    }
}

/// Nazwy do wyboru: `(nazwa, rozróżnik)` → sama nazwa, gdy jedyna, inaczej „nazwa (rozróżnik)”
/// (a przy dalszych powtórzeniach – z kolejnym numerem).
fn distinct_names(items: &[(String, String)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(items.len());
    for (name, by) in items {
        let dup = items.iter().filter(|(n, _)| n == name).count() > 1;
        let mut candidate = if dup && !by.is_empty() { format!("{name} ({by})") } else { name.clone() };
        let base = candidate.clone();
        let mut n = 2;
        while out.contains(&candidate) {
            candidate = format!("{base} ({n})");
            n += 1;
        }
        out.push(candidate);
    }
    out
}

/// Identyfikatory presetów jednego importu: różne dla różnych presetów (także o nazwach
/// dających ten sam `slug`) i nienadpisujące presetów użytkownika z innego źródła.
struct Ids<'a> {
    lib: &'a PresetLibrary,
    used: std::collections::HashSet<String>,
}

impl Ids<'_> {
    fn take(&mut self, base: String, source: &str) -> String {
        let free = |id: &str, used: &std::collections::HashSet<String>| {
            !used.contains(id)
                // Ten sam profil zaimportowany ponownie (to samo źródło) – aktualizacja, nie kolizja.
                && self.lib.get(id).is_none_or(|p| p.file.source.as_deref() == Some(source))
        };
        let mut id = base.clone();
        let mut n = 2;
        while !free(&id, &self.used) {
            id = format!("{base}_{n}");
            n += 1;
        }
        self.used.insert(id.clone());
        id
    }
}

struct Printer {
    name: String,
    def: Option<String>,
    file: String,
    dc_name: Option<String>,
}

/// Przybliżona wysokość warstwy typu jakości Cury, gdy profil jej nie zmienia
/// (nazwy z `resources/quality/**`: `super`/`high`… – drobne, `draft`/`low`… – grube).
fn quality_layer(quality_type: &str) -> f64 {
    match quality_type.to_lowercase().as_str() {
        "ultra" | "super" | "high" | "fine" | "extra_fine" | "very_fine" | "superdraft_fine" => 0.12,
        "draft" | "fast" | "low" | "coarse" | "extra_coarse" | "verydraft" | "superdraft" | "extra_fast" => 0.28,
        _ => 0.2,
    }
}

static NOZZLE_COND: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"nozzle_diameter\[0\]\s*==\s*([0-9.]+)").unwrap());

/// Preset systemowy: identyfikator i ustawienia po rozwinięciu dziedziczenia.
struct Base {
    id: String,
    name: String,
    settings: IndexMap<String, Value>,
}

fn flat_settings(lib: &PresetLibrary, id: &str) -> Option<(IndexMap<String, Value>, Option<String>)> {
    let flat = lib.flatten(id).ok()?;
    Some((flat.settings.into_iter().map(|(k, d)| (k, d.raw)).collect(), flat.compatible))
}

/// Najbliższy systemowy preset procesu: wysokość warstwy, potem zgodność dyszy.
fn pick_process(lib: &PresetLibrary, layer: f64, nozzle: f64) -> Base {
    let mut best: Option<(f64, Base)> = None;
    for p in lib.of_kind(PresetType::Process).filter(|p| p.file.origin == Origin::System && p.file.instantiable) {
        let Some((settings, compatible)) = flat_settings(lib, &p.file.id) else { continue };
        let Some(lh) = settings.get("layer_height").and_then(Value::as_f64) else { continue };
        let other_nozzle = compatible
            .as_deref()
            .and_then(|c| NOZZLE_COND.captures(c))
            .and_then(|c| c[1].parse::<f64>().ok())
            .is_some_and(|n| (n - nozzle).abs() > 1e-6);
        let score = (lh - layer).abs() + if other_nozzle { 1.0 } else { 0.0 };
        let better = match &best {
            None => true,
            Some((s, b)) => score < *s - 1e-9 || ((score - *s).abs() <= 1e-9 && p.file.id < b.id),
        };
        if better {
            best = Some((score, Base { id: p.file.id.clone(), name: p.file.name.clone(), settings }));
        }
    }
    best.map(|(_, b)| b).unwrap_or_else(|| Base {
        id: "fdm.process.common".into(),
        name: "fdm.process.common".into(),
        settings: flat_settings(lib, "fdm.process.common").map(|s| s.0).unwrap_or_default(),
    })
}

/// Systemowy filament danego rodzaju (najpierw „generic”), inaczej PLA albo wspólna baza.
fn pick_filament(lib: &PresetLibrary, kind: &str) -> Base {
    let mut found: Vec<Base> = Vec::new();
    for p in lib.of_kind(PresetType::Filament).filter(|p| p.file.origin == Origin::System && p.file.instantiable) {
        let Some((settings, _)) = flat_settings(lib, &p.file.id) else { continue };
        found.push(Base { id: p.file.id.clone(), name: p.file.name.clone(), settings });
    }
    found.sort_by_key(|b| (!b.id.contains("generic"), b.id.clone()));
    let of = |k: &str| found.iter().position(|b| b.settings.get("filament_type").and_then(Value::as_str) == Some(k));
    match of(kind).or_else(|| of("PLA")) {
        Some(i) => found.swap_remove(i),
        None => Base {
            id: "fdm.filament.common".into(),
            name: "fdm.filament.common".into(),
            settings: flat_settings(lib, "fdm.filament.common").map(|s| s.0).unwrap_or_default(),
        },
    }
}

static MATERIAL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)\b(petg|pla|abs|asa|tpu|nylon|pa|pc|pva|hips|pp|pet)\b").unwrap()
});

/// Rodzaj materiału z metadanych (`material = generic_pla_175`), nazwy profilu albo pliku.
fn guess_material(group: &[&Container]) -> Option<&'static str> {
    let mut texts: Vec<String> = Vec::new();
    for c in group {
        if let Some(m) = c.metadata.get("material") {
            texts.push(m.clone());
        }
    }
    for c in group {
        texts.push(c.name.clone());
        texts.push(c.file.clone());
    }
    texts.iter().find_map(|t| {
        let t = t.replace(['_', '-', '.', '+'], " ");
        let m = MATERIAL.captures(&t)?;
        Some(match m[1].to_uppercase().as_str() {
            "PETG" => "PETG",
            "PLA" => "PLA",
            "ABS" => "ABS",
            "ASA" => "ASA",
            "TPU" => "TPU",
            "NYLON" | "PA" => "PA",
            "PC" => "PC",
            "PVA" => "PVA",
            "HIPS" => "HIPS",
            "PP" => "PP",
            _ => "PET",
        })
    })
}

/// Wartość w typie schematu.
fn coerce(schema: &Schema, def: &SettingDef, v: &Value) -> Result<Value, String> {
    let text = match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let out = match def.kind {
        VKind::Bool => json!(v.as_bool().unwrap_or_else(|| v.as_f64().is_some_and(|x| x != 0.0))),
        VKind::Int | VKind::Float => {
            let x = v.as_f64().ok_or_else(|| i18n::tr!("`{text}` is not a number", text = text))?;
            if def.min.is_some_and(|m| x < m - 1e-9) || def.max.is_some_and(|m| x > m + 1e-9) {
                return Err(i18n::tr!("`{text}` out of range – the default value is kept", text = text));
            }
            if def.kind == VKind::Int { json!(x.round() as i64) } else { json!(x) }
        }
        VKind::Enum => {
            if !def.values.contains(&text) {
                return Err(i18n::tr!("value `{text}` has no equivalent", text = text));
            }
            json!(text)
        }
        VKind::String | VKind::Gcode => json!(text),
    };
    schema.coerce(def, &out).map_err(|e| e.to_string())?;
    Ok(out)
}

fn same(a: &Value, b: Option<&Value>) -> bool {
    match (a.as_f64(), b.and_then(Value::as_f64)) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-9,
        _ => Some(a) == b,
    }
}

fn new_file(ids: &mut Ids, kind: PresetType, name: &str, inherits: &str, source: String) -> PresetFile {
    let k = match kind {
        PresetType::Printer => "printer",
        PresetType::Filament => "filament",
        _ => "process",
    };
    let id = ids.take(format!("cura.{k}.{}", slug(name)), &source);
    let mut f = PresetFile::new(id, kind, name);
    f.inherits = Some(inherits.to_string());
    f.origin = Origin::User;
    f.tags = vec!["source:cura".into()];
    f.source = Some(source);
    f
}

fn warn(report: &mut ImportReport, msg: String) {
    if report.warnings.len() < 200 {
        report.warnings.push(msg);
    }
}

/// Ostrzeżenie o formułach pominiętych przy wyliczaniu.
fn report_failed(report: &mut ImportReport, name: &str, failed: &std::collections::BTreeMap<String, String>) {
    if !failed.is_empty() {
        let list = failed.iter().map(|(k, e)| format!("{k} ({e})")).collect::<Vec<_>>().join(", ");
        warn(
            report,
            i18n::tr!("{name}: skipped settings that could not be converted: {list}", name = name, list = list),
        );
    }
}

/// Importuje wybrane drukarki (definicje) i profile. Profile dziedziczą po najbliższych
/// presetach systemowych z `lib`.
pub fn import(bundle: &CuraBundle, schema: &Schema, lib: &PresetLibrary, selected: &[PresetRef]) -> ImportResult {
    let mut report = ImportReport::default();
    let mut presets: Vec<PresetFile> = Vec::new();
    let wanted = |kind: Kind, name: &str| selected.iter().any(|r| r.kind == kind && r.name == name);
    let base_layers = bundle.base_layers();
    let mut ids = Ids { lib, used: Default::default() };

    let mut printer_tags: HashMap<String, String> = HashMap::new();
    for p in bundle.printers().into_iter().filter(|p| wanted(Kind::Machine, &p.name)) {
        let layers = bundle.printer_layers(&p);
        // Ustawienia procesu, od których zależą formuły definicji – typowe wartości.
        let assumed =
            HashMap::from([("layer_height".to_string(), Val::Num(0.2)), ("layer_height_0".to_string(), Val::Num(0.2))]);
        let mut r = map::Resolver::new(layers, base_layers.clone(), assumed);
        let mut m = map::map_settings(&mut r, &[]);
        // Formuły ustawień procesu w definicji nie dotyczą presetu drukarki.
        m.failed.retain(|k, _| k.starts_with("machine_") || k.starts_with("retract"));
        let source = format!("Cura, {}: {}", p.file, p.name);
        let mut file = new_file(&mut ids, PresetType::Printer, &p.name, "fdm.printer.common", source);
        for (k, v) in &m.values {
            let Some(def) = schema.get(k).filter(|d| d.owner == PresetType::Printer) else { continue };
            match coerce(schema, def, v) {
                Ok(v) => _ = file.settings.insert(k.clone(), v),
                Err(e) => warn(&mut report, format!("{}: {k}: {e}", p.name)),
            }
        }
        report_failed(&mut report, &p.name, &m.failed);
        let nozzle = r.get("machine_nozzle_size").ok().and_then(|(v, _)| v.as_f64()).unwrap_or(0.4);
        let tag = format!("cura:{}", file.id.trim_start_matches("cura.printer."));
        file.tags.push(tag.clone());
        file.tags.push(format!("nozzle:{nozzle}"));
        report.nozzles.insert(p.name.clone(), nozzle);
        printer_tags.insert(p.name.clone(), tag);
        presets.push(file);
    }

    let profiles = bundle.profiles();
    for (name, group) in &profiles {
        if wanted(Kind::Process, name) {
            import_profile(bundle, schema, lib, &mut ids, name, group, &printer_tags, &mut report, &mut presets);
        }
    }
    for r in selected {
        let known = match r.kind {
            Kind::Machine => bundle.printers().iter().any(|p| p.name == r.name),
            _ => profiles.contains_key(&r.name),
        };
        if !known {
            report.errors.push(i18n::tr!("preset “{name}” not found", name = r.name));
        }
    }
    report.count(&presets);
    ImportResult { presets, report }
}

#[allow(clippy::too_many_arguments)]
fn import_profile(
    bundle: &CuraBundle,
    schema: &Schema,
    lib: &PresetLibrary,
    ids: &mut Ids,
    name: &str,
    group: &[&Container],
    printer_tags: &HashMap<String, String>,
    report: &mut ImportReport,
    presets: &mut Vec<PresetFile>,
) {
    // Ekstruder 0 ma pierwszeństwo przed wartościami globalnymi (jak stos ekstrudera w Curze).
    let mut layers: Vec<&IndexMap<String, RawVal>> = Vec::new();
    let mut own: Vec<String> = Vec::new();
    for pass in [Some(0u32), None] {
        for c in group.iter().filter(|c| c.position == pass) {
            layers.push(&c.values);
            own.extend(c.values.keys().filter(|k| !own.contains(k)).cloned().collect::<Vec<_>>());
        }
    }
    if group.iter().any(|c| c.position.is_some_and(|p| p > 0) && !c.values.is_empty()) {
        warn(
            report,
            i18n::tr!(
                "{name}: only the first extruder is imported – values of the other extruders were skipped",
                name = name
            ),
        );
    }
    let printer = group.first().and_then(|c| bundle.printer_for(&c.definition));
    if let Some(p) = &printer {
        layers.extend(bundle.printer_layers(p));
    }
    let base_layers = bundle.base_layers();

    // Wysokość warstwy i dysza – do wyboru presetu bazowego.
    let (target, nozzle, nozzle_set) = {
        let assumed = HashMap::from([("machine_nozzle_size".to_string(), Val::Num(0.4))]);
        let mut r = map::Resolver::new(layers.clone(), base_layers.clone(), assumed);
        let lh = match r.get("layer_height") {
            Ok((v, true)) => v.as_f64(),
            _ => None,
        };
        let quality = group.iter().find_map(|c| c.metadata.get("quality_type")).map(String::as_str).unwrap_or("");
        let (nozzle, set) = match r.get("machine_nozzle_size") {
            Ok((v, t)) => (v.as_f64().unwrap_or(0.4), t),
            Err(_) => (0.4, false),
        };
        (lh.unwrap_or_else(|| quality_layer(quality)), nozzle, set)
    };
    let base = pick_process(lib, target, nozzle);
    let base_lh = base.settings.get("layer_height").and_then(Value::as_f64).unwrap_or(target);
    let base_first = base.settings.get("initial_layer_height").and_then(Value::as_f64).unwrap_or(base_lh);
    let assumed = HashMap::from([
        ("layer_height".to_string(), Val::Num(base_lh)),
        ("layer_height_0".to_string(), Val::Num(base_first)),
        ("machine_nozzle_size".to_string(), Val::Num(nozzle)),
    ]);
    let mut r = map::Resolver::new(layers, base_layers, assumed);
    r.quiet = vec!["machine_nozzle_size"];
    let m = map::map_settings(&mut r, &own);

    let source = format!("Cura, {}: {}", group[0].file, name);
    let mut process = new_file(ids, PresetType::Process, name, &base.id, source.clone());
    let material = guess_material(group).unwrap_or("PLA");
    let fbase = pick_filament(lib, material);
    let mut filament = new_file(ids, PresetType::Filament, name, &fbase.id, source);
    let mut printer_only: Vec<String> = Vec::new();
    for (k, v) in &m.values {
        let Some(def) = schema.get(k) else { continue };
        let v = match coerce(schema, def, v) {
            Ok(v) => v,
            Err(e) => {
                warn(report, format!("{name}: {k}: {e}"));
                continue;
            }
        };
        // Wartość jak w bazie (albo domyślna schematu, gdy baza jej nie ustawia) – bez zapisu.
        let inherited = |b: &Base| same(&v, b.settings.get(k).or(Some(&def.default)));
        match def.owner {
            PresetType::Process if !inherited(&base) => _ = process.settings.insert(k.clone(), v),
            PresetType::Filament if !inherited(&fbase) => _ = filament.settings.insert(k.clone(), v),
            PresetType::Printer if def.filament_overridable => _ = filament.overrides.insert(k.clone(), v),
            PresetType::Printer if printer.is_none() => printer_only.push(k.clone()),
            _ => {}
        }
    }
    report_failed(report, name, &m.failed);
    if !printer_only.is_empty() {
        warn(
            report,
            i18n::tr!(
                "{name}: printer settings skipped (import the printer definition .def.json): {list}",
                name = name,
                list = printer_only.join(", ")
            ),
        );
    }
    for k in m.unmapped {
        *report.unmapped.entry(k).or_default() += 1;
    }

    let tag = printer.as_ref().and_then(|p| printer_tags.get(&p.name));
    let compatible = match tag {
        Some(t) => Some(format!("has_tag('{t}')")),
        None if nozzle_set => Some(format!("nozzle_diameter[0] == {nozzle}")),
        None => None,
    };
    process.compatible = compatible.clone();
    warn(report, i18n::tr!("{name}: based on “{base}”", name = name, base = base.name));
    presets.push(process);
    if !filament.settings.is_empty() || !filament.overrides.is_empty() {
        filament.compatible = tag.map(|t| format!("has_tag('{t}')"));
        if !filament.settings.contains_key("filament_type")
            && fbase.settings.get("filament_type").and_then(Value::as_str) != Some(material)
        {
            filament.settings.insert("filament_type".into(), json!(material));
        }
        presets.push(filament);
    }
}

#[cfg(test)]
mod tests;
