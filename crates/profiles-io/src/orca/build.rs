// SPDX-License-Identifier: AGPL-3.0-or-later
//! Generator wbudowanej biblioteki presetów (`profiles/<producent>/`) z profili producentów
//! OrcaSlicera (i opcjonalnie PrusaSlicera) – `plyline-cli presets build-library`.
//!
//! Wartości przechodzą przez to samo mapowanie co import ([`super::map`]); generator dokłada
//! tylko układ pakietów:
//!
//! - jeden pakiet na producenta: `_vendor.json`, `printer_model/` (model z listą dysz i okładką),
//!   `printer/` (model × dysza, identyfikatory `<producent>.<model>.<dysza>`, tagi `vendor:`,
//!   `model:`, `nozzle:`), `filament/` i `process/` z warunkami zgodności na tagach,
//! - dziedziczenie jak w profilach źródłowych: każdy preset przechowuje tylko różnice względem
//!   swojego (niewybieralnego) rodzica – liczone na ustawieniach po mapowaniu, więc wynik po
//!   rozwinięciu `inherits` jest dokładnie taki jak pełne mapowanie presetu,
//! - identyczne filamenty/procesy (po rozwinięciu) są łączone w jeden z sumą zgodnych drukarek,
//! - stała kolejność kluczy i deterministyczny zapis – ponowne wygenerowanie daje stabilne różnice.

use super::{App, Kind, OrcaLibrary, OrcaPreset, alias, compatible_with, first_str, map, slug};
use config::{Origin, PresetFile, PresetType, Schema};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Producenci Orca, którzy nie są producentami drukarek.
const SKIPPED_VENDORS: &[&str] = &["OrcaArena", "Custom", "OrcaFilamentLibrary"];

/// Stałe identyfikatory pakietów (zgodne z wcześniejszymi wersjami biblioteki).
const VENDOR_IDS: &[(&str, &str)] = &[
    ("BBL", "bambu"),
    ("Prusa", "prusa"),
    ("Prusa Research", "prusa"),
    ("PrusaResearch", "prusa"),
    ("Creality", "creality"),
];

/// Nazwy wyświetlane producentów, gdy źródło podaje inną (Orca: „Bambulab”).
const VENDOR_NAMES: &[(&str, &str)] =
    &[("BBL", "Bambu Lab"), ("Prusa", "Prusa Research"), ("PrusaResearch", "Prusa Research")];

/// Słowa zarezerwowane w identyfikatorach (`<producent>.printer.<baza>` itd.).
const RESERVED: &[&str] = &["printer", "filament", "process", "model"];

/// Opcje generatora.
#[derive(Debug, Clone)]
pub struct LibraryOptions {
    /// Producenci (nazwa Orca/PrusaSlicer albo identyfikator pakietu); pusta lista – wszyscy.
    pub vendors: Vec<String>,
    /// Wersja zapisywana w `_vendor.json`.
    pub package_version: String,
    /// Opis źródła w polu `source` i w opisie zmian, np. „OrcaSlicer 2.5.0”.
    pub source_name: String,
    /// Polecenie, którym wygenerowano bibliotekę (do opisu zmian).
    pub command: String,
    /// Katalogi profili z obrazami modeli (`<producent>/<model>_cover.png`); puste – bez okładek.
    pub cover_dirs: Vec<PathBuf>,
    /// Najdłuższy bok okładki po pomniejszeniu (px).
    pub cover_size: u32,
    /// Największy rozmiar okładki (bajty); większe są pomijane.
    pub cover_max_bytes: usize,
    /// Ustawienia wspólnych presetów bazowych (`fdm.printer.common` …), po których dziedziczą
    /// korzenie wygenerowanych łańcuchów – różnice są liczone względem nich.
    pub roots: HashMap<PresetType, IndexMap<String, Value>>,
}

impl Default for LibraryOptions {
    fn default() -> Self {
        LibraryOptions {
            vendors: Vec::new(),
            package_version: "1.0.0".into(),
            source_name: "OrcaSlicer".into(),
            command: String::new(),
            cover_dirs: Vec::new(),
            cover_size: 96,
            cover_max_bytes: 30 * 1024,
            roots: HashMap::new(),
        }
    }
}

/// Wygenerowany pakiet producenta.
#[derive(Debug, Clone)]
pub struct Package {
    /// Identyfikator = nazwa katalogu (`bambu`, `creality`…).
    pub id: String,
    pub name: String,
    pub version: String,
    pub changelog: String,
    pub presets: Vec<PresetFile>,
    /// Inne pliki: ścieżka względna → zawartość (okładki modeli).
    pub files: Vec<(String, Vec<u8>)>,
    pub stats: PackageStats,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct PackageStats {
    pub source_vendor: String,
    pub source_version: String,
    pub models: usize,
    pub printers: usize,
    pub filaments: usize,
    pub processes: usize,
    pub bases: usize,
    pub covers: usize,
    /// Filamenty/procesy połączone z identycznymi.
    pub merged: usize,
    /// Drukarki z dodatkowym wentylatorem, sterowaniem komorą, wyciągiem, kilkoma ekstruderami.
    pub aux_fan: usize,
    pub chamber: usize,
    pub exhaust: usize,
    pub multi_extruder: usize,
}

/// Raport generatora.
#[derive(Debug, Default)]
pub struct LibraryReport {
    /// Pominięci producenci / presety z powodem.
    pub skipped: Vec<String>,
    pub warnings: Vec<String>,
    /// Klucze źródłowe bez odpowiednika (klucz → liczba presetów).
    pub unmapped: BTreeMap<String, usize>,
}

/// Identyfikator pakietu producenta.
pub fn vendor_id(vendor: &str) -> String {
    VENDOR_IDS.iter().find(|(v, _)| *v == vendor).map(|(_, id)| id.to_string()).unwrap_or_else(|| slug(vendor))
}

/// Zwarty fragment identyfikatora modelu: małe litery i cyfry; odstępy znikają („K1 Max” →
/// `k1max`), inne znaki i odstęp między dwiema cyframi to `_` („Voron 2.4 350” → `2_4_350`).
pub fn model_slug(name: &str) -> String {
    let mut out = String::new();
    for word in name.split_whitespace() {
        let w = slug(word);
        if w.is_empty() {
            continue;
        }
        let digit_join = out.ends_with(|c: char| c.is_ascii_digit()) && w.starts_with(|c: char| c.is_ascii_digit());
        if digit_join {
            out.push('_');
        }
        out.push_str(&w);
    }
    if RESERVED.contains(&out.as_str()) { format!("m_{out}") } else { out }
}

/// Wolny identyfikator `base` albo `base_<skrót>` – początek SHA-256 pełnej nazwy źródłowej
/// (zależy tylko od tej nazwy, nie od kolejności; dłuższy przy dalszej kolizji).
fn unique_id(base: &str, name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    let hash = config::bundles::sha256_hex(name.as_bytes());
    (6..=hash.len())
        .map(|n| format!("{base}_{}", &hash[..n]))
        .find(|id| !taken(id))
        .unwrap_or_else(|| format!("{base}_{hash}"))
}

/// Średnica dyszy w identyfikatorach i tagach: `0.4`, `0.25`, `1.0`.
fn nozzle_str(d: f64) -> String {
    if d.fract() == 0.0 { format!("{d:.1}") } else { format!("{}", (d * 1000.0).round() / 1000.0) }
}

/// Nazwa modelu bez nazwy producenta na początku („Creality K1 Max” → „K1 Max”).
fn strip_vendor<'a>(model: &'a str, prefixes: &[&str]) -> &'a str {
    let mut best = model;
    for p in prefixes.iter().filter(|p| !p.is_empty()) {
        if model.len() > p.len() && model[..p.len()].eq_ignore_ascii_case(p) {
            let rest = &model[p.len()..];
            if rest.starts_with([' ', '-', '_']) {
                let rest = rest.trim_start_matches([' ', '-', '_']);
                if !rest.is_empty() && rest.len() < best.len() {
                    best = rest;
                }
            }
        }
    }
    best
}

/// Nazwa drukarki bez średnicy dyszy na końcu (PrusaSlicer: „Original Prusa MK4S 0.4 nozzle”).
fn strip_nozzle_suffix(name: &str) -> String {
    let re = regex::Regex::new(r"(?i)\s*\(?\s*[a-z]*\d+(\.\d+)?\s*(mm)?\s*nozzle\)?\s*$").unwrap();
    re.replace(name, "").trim().to_string()
}

/// Liczby całkowite zapisane jako `256.0` → `256` (czytelniejsze pliki, te same wartości).
fn normalize(v: &mut Value) {
    match v {
        Value::Number(n) => {
            if let Some(f) = n.as_f64()
                && !n.is_i64()
                && !n.is_u64()
                && f.fract() == 0.0
                && f.abs() < 1e15
            {
                *v = json!(f as i64);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(normalize),
        _ => {}
    }
}

fn normalized(mut m: IndexMap<String, Value>) -> IndexMap<String, Value> {
    m.values_mut().for_each(normalize);
    m.sort_keys();
    m
}

/// Ustawienia do zapisania w presecie, którego rodzic ma `parent`: wartości różne od rodzica
/// i wartości domyślne kluczy, które rodzic ustawia, a preset nie.
fn diff(schema: &Schema, full: &IndexMap<String, Value>, parent: &IndexMap<String, Value>) -> IndexMap<String, Value> {
    let mut out = IndexMap::new();
    for (k, v) in full {
        if parent.get(k) != Some(v) {
            out.insert(k.clone(), v.clone());
        }
    }
    for (k, v) in parent {
        if !full.contains_key(k)
            && let Some(def) = schema.get(k)
        {
            let mut d = def.default.clone();
            normalize(&mut d);
            if *v != d {
                out.insert(k.clone(), d);
            }
        }
    }
    out.sort_keys();
    out
}

/// Pełne ustawienia (po mapowaniu) jednego presetu źródłowego.
#[derive(Clone, Default)]
struct Mapped {
    settings: IndexMap<String, Value>,
    overrides: IndexMap<String, Value>,
}

/// Preset w trakcie generowania.
struct Node {
    /// Nazwa źródłowa.
    name: String,
    id: String,
    kind: Kind,
    mapped: Mapped,
    /// Rodzic: nazwa źródłowa niewybieralnego przodka albo `None` (wspólna baza `fdm.*`).
    parent: Option<String>,
}

struct Ctx<'a> {
    lib: &'a OrcaLibrary,
    schema: &'a Schema,
    opts: &'a LibraryOptions,
    report: &'a mut LibraryReport,
    vid: String,
    source_prefix: String,
    /// Identyfikatory presetów źródłowych (rodzaj, nazwa) → id, przydzielone z góry.
    ids: HashMap<(Kind, String), String>,
}

impl Ctx<'_> {
    fn source(&self, name: &str) -> String {
        format!("{}: {name}", self.source_prefix)
    }

    fn map(&mut self, kind: Kind, app: App, name: &str, nozzle: f64) -> Option<Mapped> {
        let flat = match self.lib.flatten(kind, name) {
            Ok(f) => f,
            Err(e) => {
                self.report.skipped.push(format!("{}: {name}: {e}", self.vid));
                return None;
            }
        };
        let mut rep = super::ImportReport::default();
        let file = match kind {
            Kind::Machine => {
                let mut f = map::printer(self.schema, app, name, "", &flat, &mut rep);
                fix_printer(&self.vid, &flat, &mut f);
                f
            }
            Kind::Filament => map::filament(self.schema, app, name, &flat, &mut rep),
            Kind::Process => map::process(self.schema, app, name, &flat, nozzle, &mut rep),
        };
        for (k, n) in rep.unmapped {
            *self.report.unmapped.entry(k).or_default() += n;
        }
        for w in rep.warnings {
            if self.report.warnings.len() < 2000 {
                self.report.warnings.push(format!("{}: {w}", self.vid));
            }
        }
        Some(Mapped { settings: normalized(file.settings), overrides: normalized(file.overrides) })
    }

    /// Najbliższy niewybieralny przodek presetu (wybieralnych rodziców pomijamy: ich tagi
    /// i warunki zgodności przeszłyby na dzieci).
    fn base_parent(&self, kind: Kind, name: &str) -> Option<String> {
        self.lib
            .lineage(kind, name)
            .into_iter()
            .skip(1)
            .find(|n| self.lib.get(kind, n).is_some_and(|p| !p.instantiable))
    }

    /// Przydziela identyfikatory `<producent>.<rodzaj>.<nazwa>` presetom `names` i ich przodkom:
    /// z własnej nazwy; przy kolizji fragmentu najmniejsza nazwa (porządek leksykograficzny)
    /// zachowuje go, pozostałe dostają skrót swojej nazwy ([`unique_id`]).
    fn assign_ids<'n>(&mut self, kind: Kind, names: impl Iterator<Item = &'n str>) {
        let mut all: BTreeSet<String> = BTreeSet::new();
        for n in names {
            all.extend(self.lib.lineage(kind, n));
        }
        let mut taken: BTreeSet<String> = self.ids.values().cloned().collect();
        for name in all {
            if self.ids.contains_key(&(kind, name.clone())) {
                continue;
            }
            let base = format!("{}.{}.{}", self.vid, kind_word(kind), slug(&name.replace('+', " plus")));
            let id = unique_id(&base, &name, |id| taken.contains(id));
            taken.insert(id.clone());
            self.ids.insert((kind, name), id);
        }
    }

    fn id_of(&self, kind: Kind, name: &str) -> String {
        self.ids
            .get(&(kind, name.to_string()))
            .cloned()
            .unwrap_or_else(|| format!("{}.{}.{}", self.vid, kind_word(kind), slug(name)))
    }

    /// Dodaje preset i jego przodków-bazy do `nodes` (mapowanie raz na preset).
    fn add_chain(
        &mut self,
        nodes: &mut IndexMap<String, Node>,
        kind: Kind,
        app: App,
        name: &str,
        id: String,
        nozzle: f64,
    ) -> bool {
        if nodes.contains_key(name) {
            return true;
        }
        let Some(mapped) = self.map(kind, app, name, nozzle) else { return false };
        let mut parent = self.base_parent(kind, name);
        if let Some(p) = parent.clone() {
            let pid = self.id_of(kind, &p);
            if !self.add_chain(nodes, kind, app, &p, pid, 0.4) {
                parent = None;
            }
        }
        // Nadpisanie filamentu, którego dziecko nie ma, nie da się „usunąć” – wtedy bez rodzica.
        if let Some(p) = &parent
            && nodes[p].mapped.overrides.keys().any(|k| !mapped.overrides.contains_key(k))
        {
            parent = None;
        }
        nodes.insert(name.to_string(), Node { name: name.to_string(), id, kind, mapped, parent });
        true
    }
}

fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Machine => "printer",
        Kind::Filament => "filament",
        Kind::Process => "process",
    }
}

fn preset_type(kind: Kind) -> PresetType {
    match kind {
        Kind::Machine => PresetType::Printer,
        Kind::Filament => PresetType::Filament,
        Kind::Process => PresetType::Process,
    }
}

/// Kod modelu z `M862.3 P "MK4S"` w G-code startowym Prusy.
fn prusa_model_code(start: &str) -> Option<String> {
    let re = regex::Regex::new(r#"M862\.3\s+P\s*"?([A-Za-z0-9.]+)"?"#).unwrap();
    re.captures(start).map(|c| c[1].to_string())
}

/// Firmware Buddy (MK4/MK3.9/MK3.5/MINI/XL/CORE One) – odmiana G-code `prusa`.
fn prusa_buddy(code: &str) -> bool {
    let c = code.to_ascii_uppercase();
    ["MK4", "MK3.9", "MK3.5", "MINI", "XL", "COREONE"].iter().any(|p| c.starts_with(p))
}

/// Poprawki po mapowaniu, zależne od producenta (odmiany G-code tej aplikacji).
fn fix_printer(vid: &str, flat: &IndexMap<String, Value>, f: &mut PresetFile) {
    let model = first_str(flat.get("printer_model"));
    let name = f.name.clone();
    match vid {
        // Orca zapisuje drukarki Bambu jako `klipper`; nasza odmiana `bambu` daje nagłówek
        // firmware Bambu i paczkę .gcode.3mf.
        "bambu" => {
            f.settings.insert("gcode_flavor".into(), json!("bambu"));
            // Dodatkowy wentylator chłodzenia (M106 P2): w profilach Orca/Bambu Studio zawsze
            // `auxiliary_fan = 0` (firmware Bambu steruje nim z `additional_cooling_fan_speed`),
            // a mają go X1/X1C/X1E, P1S, P2S, H2D/H2D Pro/H2S/H2C i X2D (A1, A1 mini, A2L i P1P – nie).
            const AUX: &[&str] = &["X1", "X1 Carbon", "X1E", "P1S", "P2S", "H2D", "H2D Pro", "H2S", "H2C", "X2D"];
            let short = model.trim_start_matches("Bambu Lab ").trim();
            if AUX.contains(&short) {
                f.settings.insert("auxiliary_fan".into(), json!(true));
            }
        }
        // Creality K1 / K1 Max / K1C (też z CFS): wentylator komory `[temperature_fan chamber_fan]`
        // w fabrycznym printer.cfg – cel temperatury natywnym poleceniem Klippera (makro `M191`
        // tych drukarek grzeje stół do 100 °C, więc nie `M141`/`M191`). Komora nie jest
        // grzana: cel tylko otwiera wyciąg powyżej temperatury z filamentu, bez czekania.
        "creality" => {
            const CHAMBER: &[&str] = &["K1", "K1 Max", "K1C", "K1_CFS-C", "K1 Max_CFS-C", "K1C_CFS-C"];
            if CHAMBER.contains(&model.trim_start_matches("Creality ").trim()) {
                f.settings.insert("support_chamber_temp_control".into(), json!(true));
                f.settings.insert("chamber_temp_command".into(), json!("set_temperature_fan_target"));
                f.settings.insert("chamber_fan_name".into(), json!("chamber_fan"));
            }
        }
        // Prusa: kod modelu dla `M862.3` / .bgcode z G-code startowego; firmware Buddy – odmiana
        // `prusa` (M572, M486, M73), starsze (MK3S, 8-bit) – Marlin (Orca podaje tu `klipper`).
        "prusa" => {
            let start = f.settings.get("start_gcode").and_then(Value::as_str).unwrap_or("").to_string();
            if let Some(code) = prusa_model_code(&start) {
                let flavor = if prusa_buddy(&code) { "prusa" } else { "marlin2" };
                // Komora sterowana (M141) – CORE One / CORE One L / INDX, jak przy imporcie z
                // PrusaSlicera.
                if code.starts_with("COREONE") {
                    f.settings.insert("support_chamber_temp_control".into(), json!(true));
                }
                f.settings.insert("printer_model".into(), json!(code));
                f.settings.insert("gcode_flavor".into(), json!(flavor));
            }
        }
        _ => {}
    }
    // Dysza wysokoprzepływowa: `HF` w nazwie modelu/drukarki (Prusa „MK4S HF0.4”, „CORE One HF”)
    // albo rodzaj dyszy Bambu `High Flow`.
    let hf_name = regex::Regex::new(r"\bHF(\b|\d)").unwrap();
    let hf_volume = ["nozzle_volume_type", "default_nozzle_volume_type"]
        .iter()
        .any(|k| first_str(flat.get(*k)).eq_ignore_ascii_case("high flow"));
    if hf_name.is_match(&model) || hf_name.is_match(&name) || hf_volume {
        f.settings.insert("nozzle_high_flow".into(), json!(true));
    }
}

/// Drukarka pakietu.
struct PrinterOut {
    src: String,
    id: String,
    model: usize,
    nozzle: String,
}

struct ModelOut {
    display: String,
    slug: String,
    nozzles: BTreeSet<String>,
    printers: Vec<usize>,
}

/// Buduje pakiety wszystkich (albo wybranych) producentów z `lib`.
pub fn build_library(lib: &OrcaLibrary, schema: &Schema, opts: &LibraryOptions) -> (Vec<Package>, LibraryReport) {
    let mut report = LibraryReport::default();
    let mut vendors: BTreeMap<String, (App, String)> = BTreeMap::new();
    for p in lib.printers() {
        if p.user {
            continue;
        }
        if SKIPPED_VENDORS.contains(&p.vendor.as_str()) {
            continue;
        }
        vendors.entry(p.vendor.clone()).or_insert((p.app, p.vendor.clone()));
    }
    for v in SKIPPED_VENDORS {
        if lib.vendors.contains_key(*v) {
            report.skipped.push(format!("{v}: not a printer vendor"));
        }
    }
    let wanted = |v: &str| {
        opts.vendors.is_empty() || opts.vendors.iter().any(|w| w.eq_ignore_ascii_case(v) || *w == vendor_id(v))
    };
    // Ten sam pakiet z dwóch źródeł (Orca „Prusa” i PrusaSlicer „Prusa Research”): PrusaSlicer wygrywa.
    let mut by_id: BTreeMap<String, (String, App)> = BTreeMap::new();
    for (v, (app, _)) in &vendors {
        if !wanted(v) {
            continue;
        }
        let id = vendor_id(v);
        if id == "generic" || !config::bundles::valid_vendor_id(&id) {
            report.skipped.push(format!("{v}: invalid package id `{id}`"));
            continue;
        }
        match by_id.get(&id) {
            Some((_, App::Prusa)) => report.skipped.push(format!("{v} (OrcaSlicer): replaced by PrusaSlicer profiles")),
            Some((old, _)) if *app == App::Prusa => {
                report.skipped.push(format!("{old} (OrcaSlicer): replaced by PrusaSlicer profiles"));
                by_id.insert(id, (v.clone(), *app));
            }
            _ => {
                by_id.insert(id, (v.clone(), *app));
            }
        }
    }
    let mut out = Vec::new();
    for (vid, (vendor, app)) in by_id {
        if let Some(pkg) = build_vendor(lib, schema, opts, &mut report, &vid, &vendor, app) {
            out.push(pkg);
        }
    }
    (out, report)
}

#[allow(clippy::too_many_arguments)]
fn build_vendor(
    lib: &OrcaLibrary,
    schema: &Schema,
    opts: &LibraryOptions,
    report: &mut LibraryReport,
    vid: &str,
    vendor: &str,
    app: App,
) -> Option<Package> {
    let display = VENDOR_NAMES
        .iter()
        .find(|(v, _)| *v == vendor)
        .map(|(_, n)| n.to_string())
        .or_else(|| lib.vendor_names.get(vendor).cloned())
        .unwrap_or_else(|| vendor.to_string());
    let version = lib.vendors.get(vendor).cloned().unwrap_or_default();
    let source_label = match app {
        App::Prusa => "PrusaSlicer".to_string(),
        _ => opts.source_name.clone(),
    };
    let source_prefix = format!("{source_label} vendor profile {vendor} {version}").trim_end().to_string();
    let mut cx = Ctx { lib, schema, opts, report, vid: vid.to_string(), source_prefix, ids: HashMap::new() };

    // ---------- drukarki i modele ----------
    let mut printers: Vec<PrinterOut> = Vec::new();
    let mut models: Vec<ModelOut> = Vec::new();
    let mut model_index: HashMap<String, usize> = HashMap::new();
    let first_word = display.split_whitespace().next().unwrap_or("").to_string();
    let src_name = lib.vendor_names.get(vendor).cloned().unwrap_or_default();
    let prefixes = [display.as_str(), vendor, first_word.as_str(), src_name.as_str(), "Original Prusa", "Prusa"];
    let mut used_slugs: HashMap<String, String> = HashMap::new();
    // W kolejności nazw: przy kolizji identyfikatorów najmniejsza nazwa zachowuje prosty.
    let mut entries: Vec<_> =
        lib.printers().into_iter().filter(|p| !p.user && p.vendor == vendor && p.app == app).collect();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    for e in &entries {
        let flat = lib.flatten(Kind::Machine, &e.name).unwrap_or_default();
        let model_name = match app {
            App::Orca => first_str(flat.get("printer_model")),
            _ => strip_nozzle_suffix(&e.name),
        };
        let model_name = if model_name.trim().is_empty() { strip_nozzle_suffix(&e.name) } else { model_name };
        let Some(d) = first_str(flat.get("nozzle_diameter")).parse::<f64>().ok().filter(|d| *d > 0.0) else {
            cx.report.skipped.push(format!("{vid}: {}: no nozzle diameter", e.name));
            continue;
        };
        let mi = *model_index.entry(model_name.clone()).or_insert_with(|| {
            let mut s = model_slug(strip_vendor(&model_name, &prefixes));
            if s.is_empty() {
                s = model_slug(&model_name);
            }
            if used_slugs.get(&s).is_some_and(|m| *m != model_name) {
                s = unique_id(&s, &model_name, |id| used_slugs.contains_key(id));
            }
            used_slugs.insert(s.clone(), model_name.clone());
            models.push(ModelOut {
                display: model_name.clone(),
                slug: s,
                nozzles: BTreeSet::new(),
                printers: Vec::new(),
            });
            models.len() - 1
        });
        let nozzle = nozzle_str(d);
        // Wariant z literami (PrusaSlicer `HF0.4`) – część identyfikatora.
        let variant = first_str(flat.get("printer_variant"));
        let mut part = if !variant.is_empty() && variant.parse::<f64>().is_err() && variant.contains(&nozzle) {
            variant.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.').collect()
        } else {
            nozzle.clone()
        };
        let taken = |part: &str| printers.iter().any(|p| p.id == format!("{vid}.{}.{part}", models[mi].slug));
        if taken(&part) {
            part = unique_id(&part, &e.name, taken);
        }
        let id = format!("{vid}.{}.{part}", models[mi].slug);
        models[mi].nozzles.insert(nozzle.clone());
        models[mi].printers.push(printers.len());
        printers.push(PrinterOut { src: e.name.clone(), id, model: mi, nozzle });
    }
    if printers.is_empty() {
        cx.report.skipped.push(format!("{vendor}: no printers"));
        return None;
    }

    let mut stats =
        PackageStats { source_vendor: vendor.to_string(), source_version: version.clone(), ..Default::default() };
    let mut presets: Vec<PresetFile> = Vec::new();
    let mut nodes: IndexMap<String, Node> = IndexMap::new();
    // Drukarki mają własne identyfikatory; zajmujemy je przed bazami.
    for p in &printers {
        cx.ids.insert((Kind::Machine, p.src.clone()), p.id.clone());
    }
    cx.assign_ids(Kind::Machine, printers.iter().map(|p| p.src.as_str()));
    for p in &printers {
        cx.add_chain(&mut nodes, Kind::Machine, app, &p.src, p.id.clone(), 0.4);
    }
    // Wspólna baza modelu: ustawienia równe we wszystkich drukarkach modelu (G-code startowy,
    // stół…), gdy mają tego samego rodzica – drukarki przechowują tylko to, co zależy od dyszy.
    for m in &models {
        if m.printers.len() < 2 {
            continue;
        }
        let names: Vec<&str> = m.printers.iter().map(|i| printers[*i].src.as_str()).collect();
        if names.iter().any(|n| !nodes.contains_key(*n)) {
            continue;
        }
        let parent = nodes[names[0]].parent.clone();
        if names.iter().any(|n| nodes[*n].parent != parent) {
            continue;
        }
        let first = &nodes[names[0]].mapped.settings;
        let common: IndexMap<String, Value> = first
            .iter()
            .filter(|(k, v)| names[1..].iter().all(|n| nodes[*n].mapped.settings.get(*k) == Some(*v)))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let node =
            Node { name: String::new(), id: String::new(), kind: Kind::Machine, mapped: Mapped::default(), parent };
        let mut full = parent_settings(&cx, &nodes, &node);
        if common.iter().all(|(k, v)| full.get(k) == Some(v)) {
            continue;
        }
        full.extend(common);
        full.sort_keys();
        let key = format!("{} (common)", m.display);
        let node = Node {
            name: key.clone(),
            id: format!("{vid}.printer.{}_common", m.slug),
            kind: Kind::Machine,
            mapped: Mapped { settings: full, overrides: IndexMap::new() },
            parent: node.parent,
        };
        nodes.insert(key.clone(), node);
        for n in names {
            nodes.get_mut(n).unwrap().parent = Some(key.clone());
        }
    }
    let ambiguous = ambiguous_printers(&printers, &models);
    let printer_of: HashMap<&str, usize> = printers.iter().enumerate().map(|(i, p)| (p.src.as_str(), i)).collect();
    emit_nodes(&cx, &nodes, &mut presets, |node, file| {
        if let Some(&i) = printer_of.get(node.name.as_str()) {
            let p = &printers[i];
            let m = &models[p.model];
            file.printer_model = Some(format!("{vid}.model.{}", m.slug));
            file.tags =
                vec![format!("vendor:{vid}"), format!("model:{vid}.{}", m.slug), format!("nozzle:{}", p.nozzle)];
            if ambiguous.contains(&i) {
                file.tags.push(format!("printer:{}", p.id));
            }
        }
    });
    for p in &printers {
        let s = &nodes[&p.src].mapped.settings;
        let b = |k: &str| s.get(k).and_then(Value::as_bool).unwrap_or(false);
        stats.aux_fan += b("auxiliary_fan") as usize;
        stats.chamber += b("support_chamber_temp_control") as usize;
        stats.exhaust += b("support_air_filtration") as usize;
        stats.multi_extruder += (s.get("extruder_count").and_then(Value::as_i64).unwrap_or(1) > 1) as usize;
    }

    // ---------- modele ----------
    let mut files = Vec::new();
    for m in &models {
        let mut f = PresetFile::new(format!("{vid}.model.{}", m.slug), PresetType::PrinterModel, m.display.clone());
        f.origin = Origin::System;
        let mut nozzles: Vec<f64> = m.nozzles.iter().filter_map(|n| n.parse().ok()).collect();
        nozzles.sort_by(f64::total_cmp);
        f.metadata.insert("vendor".into(), json!(display));
        f.metadata.insert("model".into(), json!(m.display));
        f.metadata.insert("nozzles".into(), json!(nozzles));
        if let Some(png) = cover(opts, vendor, &m.display, cx.report) {
            let rel = format!("cover/{}.png", m.slug);
            f.metadata.insert("cover".into(), json!(rel));
            files.push((rel, png));
            stats.covers += 1;
        }
        f.metadata.values_mut().for_each(normalize);
        f.source = Some(cx.source(&m.display));
        presets.push(f);
    }

    // ---------- filamenty i procesy ----------
    let ctxs: Vec<_> = printers.iter().map(|p| lib.printer_ctx(&p.src)).collect();
    for kind in [Kind::Filament, Kind::Process] {
        let mut cands: Vec<&OrcaPreset> = lib
            .presets
            .values()
            .filter(|q| q.kind == kind && q.instantiable && !q.user && q.app == app && q.vendor == vendor)
            .collect();
        cands.sort_by(|a, b| a.name.cmp(&b.name));
        let mut nodes: IndexMap<String, Node> = IndexMap::new();
        let mut compat: IndexMap<String, BTreeSet<usize>> = IndexMap::new();
        cx.assign_ids(kind, cands.iter().map(|q| q.name.as_str()));
        for q in cands {
            let Ok(flat) = lib.flatten(kind, &q.name) else { continue };
            let set: BTreeSet<usize> = (0..printers.len()).filter(|i| compatible_with(&flat, &ctxs[*i])).collect();
            if set.is_empty() {
                continue;
            }
            // Proces: szerokości linii w % liczone od dyszy zgodnych drukarek (najczęstszej).
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            for i in &set {
                *counts.entry(printers[*i].nozzle.clone()).or_default() += 1;
            }
            let nozzle = counts.iter().max_by_key(|(_, c)| **c).and_then(|(n, _)| n.parse().ok()).unwrap_or(0.4);
            let id = cx.id_of(kind, &q.name);
            if cx.add_chain(&mut nodes, kind, app, &q.name, id, nozzle) {
                compat.insert(q.name.clone(), set);
            }
        }
        // Łączenie identycznych (ten sam rodzic, ustawienia, nadpisania i nazwa bez „@…”).
        let mut groups: IndexMap<String, (String, BTreeSet<usize>)> = IndexMap::new();
        let mut merged_away: BTreeSet<String> = BTreeSet::new();
        for (name, set) in &compat {
            let node = &nodes[name];
            let key = serde_json::to_string(&(
                &node.parent,
                diff(schema, &node.mapped.settings, &parent_settings(&cx, &nodes, node)),
                &node.mapped.overrides,
                alias(name),
            ))
            .unwrap_or_default();
            match groups.get_mut(&key) {
                Some((first, s)) => {
                    s.extend(set.iter().copied());
                    merged_away.insert(name.clone());
                    stats.merged += 1;
                    let _ = first;
                }
                None => {
                    groups.insert(key, (name.clone(), set.clone()));
                }
            }
        }
        let sets: HashMap<String, BTreeSet<usize>> = groups.into_values().collect();
        // Nazwa wyświetlana: bez „@…”, chyba że dla którejś drukarki byłyby dwie takie same.
        let mut per_printer: HashMap<(usize, String), usize> = HashMap::new();
        for (name, set) in &sets {
            for i in set {
                *per_printer.entry((*i, alias(name).to_string())).or_default() += 1;
            }
        }
        let generic_names = ["Generic PLA", "Generic PETG", "Generic ABS", "Generic ASA", "Generic TPU 95A"];
        let display_name = |name: &str| {
            let a = alias(name);
            let clash = generic_names.contains(&a)
                || sets[name].iter().any(|i| per_printer.get(&(*i, a.to_string())).copied().unwrap_or(0) > 1);
            if clash { name.to_string() } else { a.to_string() }
        };
        let models_ref = &models;
        let printers_ref = &printers;
        let ambiguous_ref = &ambiguous;
        let nodes_ref = &nodes;
        let keep: IndexMap<String, Node> = nodes_ref
            .iter()
            .filter(|(n, _)| !merged_away.contains(*n))
            .map(|(n, node)| {
                (
                    n.clone(),
                    Node {
                        name: node.name.clone(),
                        id: node.id.clone(),
                        kind: node.kind,
                        mapped: node.mapped.clone(),
                        parent: node.parent.clone(),
                    },
                )
            })
            .collect();
        let before = presets.len();
        emit_nodes(&cx, &keep, &mut presets, |node, file| {
            if let Some(set) = sets.get(&node.name) {
                file.name = display_name(&node.name);
                file.compatible = Some(condition(vid, set, printers_ref, models_ref, ambiguous_ref));
            }
        });
        let leaves = presets[before..].iter().filter(|p| p.instantiable).count();
        match kind {
            Kind::Filament => stats.filaments = leaves,
            _ => stats.processes = leaves,
        }
    }
    stats.models = models.len();
    stats.printers = printers.len();
    stats.bases = presets.iter().filter(|p| !p.instantiable).count();

    presets.sort_by(|a, b| (a.kind, &a.id).cmp(&(b.kind, &b.id)));
    let changelog = format!(
        "Generated from {} vendor profiles \"{vendor}\" {version}{}: {} printers ({} models), {} filaments, {} processes.",
        source_label,
        if opts.command.is_empty() { String::new() } else { format!(" with `{}`", opts.command) },
        stats.printers,
        stats.models,
        stats.filaments,
        stats.processes
    );
    Some(Package {
        id: vid.to_string(),
        name: display,
        version: opts.package_version.clone(),
        changelog,
        presets,
        files,
        stats,
    })
}

/// Pełne ustawienia rodzica węzła (albo wspólnej bazy `fdm.*`).
fn parent_settings(cx: &Ctx, nodes: &IndexMap<String, Node>, node: &Node) -> IndexMap<String, Value> {
    match &node.parent {
        Some(p) => nodes[p].mapped.settings.clone(),
        None => cx.opts.roots.get(&preset_type(node.kind)).cloned().map(normalized).unwrap_or_default(),
    }
}

/// Zamienia węzły na pliki presetów (bazy niewybieralne, liście z `finish`).
fn emit_nodes(
    cx: &Ctx,
    nodes: &IndexMap<String, Node>,
    out: &mut Vec<PresetFile>,
    mut finish: impl FnMut(&Node, &mut PresetFile),
) {
    // Bazy tylko wtedy, gdy któryś zapisany preset po nich dziedziczy.
    let mut used: BTreeSet<&str> = BTreeSet::new();
    for node in nodes.values() {
        if cx.lib.get(node.kind, &node.name).is_some_and(|p| p.instantiable) {
            let mut cur = node;
            while let Some(p) = &cur.parent {
                if !used.insert(p.as_str()) {
                    break;
                }
                cur = &nodes[p];
            }
        }
    }
    for node in nodes.values() {
        let instantiable = cx.lib.get(node.kind, &node.name).is_some_and(|p| p.instantiable);
        if !instantiable && !used.contains(node.name.as_str()) {
            continue;
        }
        let pt = preset_type(node.kind);
        let mut f = PresetFile::new(node.id.clone(), pt, node.name.clone());
        f.origin = Origin::System;
        f.instantiable = instantiable;
        f.inherits = Some(match &node.parent {
            Some(p) => nodes[p].id.clone(),
            None => format!("fdm.{}.common", kind_word(node.kind)),
        });
        f.settings = diff(cx.schema, &node.mapped.settings, &parent_settings(cx, nodes, node));
        let parent_ov = node.parent.as_ref().map(|p| nodes[p].mapped.overrides.clone()).unwrap_or_default();
        f.overrides = node
            .mapped
            .overrides
            .iter()
            .filter(|(k, v)| parent_ov.get(*k) != Some(v))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        f.source = Some(cx.source(&node.name));
        if instantiable {
            finish(node, &mut f);
        }
        out.push(f);
    }
}

/// Drukarki modeli, w których jakaś para (model, dysza) ma kilka drukarek – warunki muszą je
/// rozróżniać tagiem `printer:`. Tag dostają wszystkie drukarki takiego modelu, bo warunek
/// częściowego modelu wymienia wtedy pojedyncze drukarki (także te jednoznaczne).
fn ambiguous_printers(printers: &[PrinterOut], models: &[ModelOut]) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    for m in models {
        let mut nozzles = BTreeSet::new();
        if m.printers.iter().any(|p| !nozzles.insert(&printers[*p].nozzle)) {
            out.extend(m.printers.iter().copied());
        }
    }
    out
}

/// Warunek zgodności z drukarkami `set` na tagach: cały producent, całe modele albo modele
/// z wybranymi dyszami.
fn condition(
    vid: &str,
    set: &BTreeSet<usize>,
    printers: &[PrinterOut],
    models: &[ModelOut],
    ambiguous: &BTreeSet<usize>,
) -> String {
    if set.len() == printers.len() {
        return format!("has_tag('vendor:{vid}')");
    }
    let tag = |t: String| format!("has_tag('{t}')");
    let mut full: Vec<String> = Vec::new();
    let mut partial: BTreeMap<Vec<String>, Vec<String>> = BTreeMap::new();
    let mut single: Vec<String> = Vec::new();
    for m in models {
        let inside: Vec<usize> = m.printers.iter().copied().filter(|i| set.contains(i)).collect();
        if inside.is_empty() {
            continue;
        }
        if inside.len() == m.printers.len() {
            full.push(tag(format!("model:{vid}.{}", m.slug)));
            continue;
        }
        if inside.iter().any(|i| ambiguous.contains(i)) {
            single.extend(inside.iter().map(|i| tag(format!("printer:{}", printers[*i].id))));
            continue;
        }
        let nozzles: BTreeSet<String> = inside.iter().map(|i| printers[*i].nozzle.clone()).collect();
        partial.entry(nozzles.into_iter().collect()).or_default().push(tag(format!("model:{vid}.{}", m.slug)));
    }
    let any = |v: &[String]| if v.len() == 1 { v[0].clone() } else { format!("({})", v.join(" || ")) };
    let mut terms = Vec::new();
    if !full.is_empty() {
        terms.push(full.join(" || "));
    }
    for (nozzles, ms) in partial {
        let n: Vec<String> = nozzles.into_iter().map(|n| tag(format!("nozzle:{n}"))).collect();
        terms.push(format!("{} && {}", any(&ms), any(&n)));
    }
    terms.extend(single);
    terms.join(" || ")
}

// ---------- okładki modeli ----------

fn cover(opts: &LibraryOptions, vendor: &str, model: &str, report: &mut LibraryReport) -> Option<Vec<u8>> {
    // Nazwy z plików źródłowych – tylko zwykła nazwa pliku w folderze producenta.
    let plain = |s: &str| !s.is_empty() && !s.contains(['/', '\\', ':', '\0']) && !s.starts_with('.');
    if !plain(vendor) || !plain(model) {
        report.skipped.push(format!("{vendor}/{model}: unsafe cover file name"));
        return None;
    }
    let path =
        opts.cover_dirs.iter().map(|d| d.join(vendor).join(format!("{model}_cover.png"))).find(|p| p.is_file())?;
    let bytes = std::fs::read(&path).ok()?;
    match shrink_png(&bytes, opts.cover_size) {
        Ok(png) if png.len() <= opts.cover_max_bytes => Some(png),
        Ok(png) => {
            report.skipped.push(format!("{}: cover too large ({} B)", path.display(), png.len()));
            None
        }
        Err(e) => {
            report.skipped.push(format!("{}: {e}", path.display()));
            None
        }
    }
}

/// Największy bok źródłowego obrazu modelu (px).
const MAX_SOURCE_SIDE: u32 = 4096;

/// Pomniejsza obraz PNG tak, by dłuższy bok miał najwyżej `size` px (uśrednianie pikseli
/// z kanałem alfa, 5 bitów na kanał), i zapisuje go jako 8-bitowy PNG RGBA (RGB, gdy obraz jest nieprzezroczysty).
pub fn shrink_png(bytes: &[u8], size: u32) -> Result<Vec<u8>, String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().map_err(|e| e.to_string())?;
    // Obrazy modeli Orca mają kilkaset px – większe odrzucamy przed przydziałem pamięci.
    let (iw, ih) = (r.info().width, r.info().height);
    if iw > MAX_SOURCE_SIDE || ih > MAX_SOURCE_SIDE {
        return Err(format!("PNG too large ({iw}×{ih} px)"));
    }
    let mut buf = vec![0; r.output_buffer_size().ok_or("PNG too large")?];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err("indexed PNG not expanded".into()),
    };
    let rgba = |x: usize, y: usize| -> [f64; 4] {
        let p = &buf[(y * w + x) * ch..(y * w + x + 1) * ch];
        match ch {
            1 => [p[0] as f64, p[0] as f64, p[0] as f64, 255.0],
            2 => [p[0] as f64, p[0] as f64, p[0] as f64, p[1] as f64],
            3 => [p[0] as f64, p[1] as f64, p[2] as f64, 255.0],
            _ => [p[0] as f64, p[1] as f64, p[2] as f64, p[3] as f64],
        }
    };
    let scale = (size as f64 / w.max(h) as f64).min(1.0);
    let (nw, nh) = (((w as f64 * scale).round() as usize).max(1), ((h as f64 * scale).round() as usize).max(1));
    let mut out = Vec::with_capacity(nw * nh * 4);
    let mut opaque = true;
    for ny in 0..nh {
        let (y0, y1) = (ny * h / nh, ((ny + 1) * h / nh).max(ny * h / nh + 1));
        for nx in 0..nw {
            let (x0, x1) = (nx * w / nw, ((nx + 1) * w / nw).max(nx * w / nw + 1));
            let mut acc = [0.0; 4];
            let mut n = 0.0;
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = rgba(x, y);
                    let a = p[3] / 255.0;
                    acc[0] += p[0] * a;
                    acc[1] += p[1] * a;
                    acc[2] += p[2] * a;
                    acc[3] += p[3];
                    n += 1.0;
                }
            }
            let a = acc[3] / n;
            let k = if a > 0.0 { 255.0 / (a * n) } else { 0.0 };
            // 5 bitów na kanał (różnica niewidoczna w miniaturze, a plik kompresuje się ~2× lepiej).
            let px = [acc[0] * k, acc[1] * k, acc[2] * k, a].map(|v| {
                let v = v.round().clamp(0.0, 255.0) as u8;
                if v == 255 { v } else { (v & 0xF8) | (v >> 5) }
            });
            opaque &= px[3] == 255;
            out.extend_from_slice(&px);
        }
    }
    let (color, data) = if opaque {
        (png::ColorType::Rgb, out.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect::<Vec<u8>>())
    } else {
        (png::ColorType::Rgba, out)
    };
    let mut png_out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png_out, nw as u32, nh as u32);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::High);
        let mut wr = enc.write_header().map_err(|e| e.to_string())?;
        wr.write_image_data(&data).map_err(|e| e.to_string())?;
    }
    Ok(png_out)
}

// ---------- zapis ----------

/// Zapisuje pakiet do `root/<id>/` (poprzednia zawartość katalogu pakietu jest usuwana –
/// tylko gdy to pakiet: ma `_vendor.json` albo jest pusty).
pub fn write_package(root: &Path, pkg: &Package) -> Result<usize, String> {
    let dir = root.join(&pkg.id);
    if dir.exists() {
        let is_pkg = dir.join(config::bundles::VENDOR_META).is_file()
            || std::fs::read_dir(&dir).map(|mut r| r.next().is_none()).unwrap_or(false);
        if !is_pkg {
            return Err(format!(
                "{}: not a preset package folder (no {})",
                dir.display(),
                config::bundles::VENDOR_META
            ));
        }
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let write = |rel: &str, data: &[u8]| -> Result<(), String> {
        let path = dir.join(rel);
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        std::fs::write(&path, data).map_err(|e| format!("{}: {e}", path.display()))
    };
    let meta = config::bundles::VendorMeta {
        vendor: pkg.id.clone(),
        version: pkg.version.clone(),
        name: Some(pkg.name.clone()),
        changelog: Some(pkg.changelog.clone()),
    };
    write(config::bundles::VENDOR_META, (serde_json::to_string_pretty(&meta).unwrap() + "\n").as_bytes())?;
    let mut n = 0;
    for p in &pkg.presets {
        let rel = format!("{}/{}.json", p.kind, config::preset_file_stem(&p.id));
        write(&rel, (p.to_json_pretty() + "\n").as_bytes())?;
        n += 1;
    }
    for (rel, data) in &pkg.files {
        write(rel, data)?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions_tag_every_printer_of_an_ambiguous_model() {
        let pr = |id: &str, model: usize, nozzle: &str| PrinterOut {
            src: id.into(),
            id: format!("v.{id}"),
            model,
            nozzle: nozzle.into(),
        };
        // Model 0: dwie drukarki 0.4 (np. różne płyty) i jedna 0.6; model 1: 0.4 i 0.6.
        let printers = vec![
            pr("a04", 0, "0.4"),
            pr("b04", 0, "0.4"),
            pr("a06", 0, "0.6"),
            pr("c04", 1, "0.4"),
            pr("c06", 1, "0.6"),
        ];
        let model = |slug: &str, printers: Vec<usize>| ModelOut {
            display: slug.into(),
            slug: slug.into(),
            nozzles: BTreeSet::new(),
            printers,
        };
        let models = vec![model("m0", vec![0, 1, 2]), model("m1", vec![3, 4])];
        let amb = ambiguous_printers(&printers, &models);
        assert_eq!(amb, BTreeSet::from([0, 1, 2]));
        let set = BTreeSet::from([0, 2, 3]);
        let c = condition("v", &set, &printers, &models, &amb);
        assert_eq!(
            c,
            "has_tag('model:v.m1') && has_tag('nozzle:0.4') || has_tag('printer:v.a04') || has_tag('printer:v.a06')"
        );
        // Każda drukarka z zestawu ma tag, który warunek wymienia, a pozostałe – nie.
        let tags = |i: usize| {
            let p = &printers[i];
            let mut t = vec![format!("model:v.{}", models[p.model].slug), format!("nozzle:{}", p.nozzle)];
            if amb.contains(&i) {
                t.push(format!("printer:{}", p.id));
            }
            t
        };
        for i in 0..printers.len() {
            let t = tags(i);
            let has = |x: &str| t.iter().any(|y| y == x);
            let ok = c
                .split(" || ")
                .any(|term| term.split(" && ").all(|f| has(f.trim_start_matches("has_tag('").trim_end_matches("')"))));
            assert_eq!(ok, set.contains(&i), "printer {i}");
        }
    }

    #[test]
    fn slugs_and_ids() {
        assert_eq!(model_slug("K1 Max"), "k1max");
        assert_eq!(model_slug("A1 mini"), "a1mini");
        assert_eq!(model_slug("Ender-3 V3 SE"), "ender_3v3se");
        assert_eq!(model_slug("2.4 350"), "2_4_350");
        assert_eq!(model_slug("Ender-5 Pro (2019)"), "ender_5pro2019");
        assert_eq!(model_slug("Model"), "m_model");
        assert_eq!(strip_vendor("Creality K1 Max", &["Creality"]), "K1 Max");
        assert_eq!(strip_vendor("Bambu Lab A1", &["Bambu Lab", "BBL", "Bambu"]), "A1");
        assert_eq!(strip_vendor("Prusa", &["Prusa"]), "Prusa");
        assert_eq!(nozzle_str(0.4), "0.4");
        assert_eq!(nozzle_str(1.0), "1.0");
        assert_eq!(nozzle_str(0.25), "0.25");
        assert_eq!(vendor_id("BBL"), "bambu");
        assert_eq!(vendor_id("FELIX Printers"), "felix_printers");
        assert_eq!(strip_nozzle_suffix("Original Prusa MK4S HF0.4 nozzle"), "Original Prusa MK4S");
        assert_eq!(strip_nozzle_suffix("Creality K1 Max (0.4 nozzle)"), "Creality K1 Max");
        assert_eq!(prusa_model_code("M862.3 P \"MK4S\" ; printer model check").as_deref(), Some("MK4S"));
        assert!(prusa_buddy("COREONE") && !prusa_buddy("MK3S"));
    }

    #[test]
    fn diff_restores_defaults() {
        let schema = Schema::builtin();
        let parent: IndexMap<String, Value> =
            [("z_hop".to_string(), json!(0.4)), ("retraction_length".into(), json!(1))].into_iter().collect();
        let child: IndexMap<String, Value> = [("retraction_length".to_string(), json!(1))].into_iter().collect();
        let d = diff(schema, &child, &parent);
        assert_eq!(d.len(), 1);
        assert_eq!(d["z_hop"], schema.get("z_hop").unwrap().default);
    }

    #[test]
    fn shrinks_cover() {
        let mut src = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut src, 240, 240);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            let data: Vec<u8> =
                (0..240 * 240).flat_map(|i| [(i % 240) as u8, 100, 50, if i % 7 == 0 { 0 } else { 255 }]).collect();
            w.write_image_data(&data).unwrap();
        }
        let out = shrink_png(&src, 120).unwrap();
        let dec = png::Decoder::new(std::io::Cursor::new(&out));
        let r = dec.read_info().unwrap();
        assert_eq!((r.info().width, r.info().height), (120, 120));
    }

    /// Mała biblioteka: dwie drukarki jednego modelu i baza, filamenty z listą drukarek.
    #[test]
    fn builds_package() {
        let lib = super::super::tests::library();
        let schema = Schema::builtin();
        let opts = LibraryOptions::default();
        let (pkgs, report) = build_library(&lib, schema, &opts);
        assert_eq!(pkgs.len(), 1, "{:?}", report.skipped);
        let pkg = &pkgs[0];
        assert_eq!(pkg.id, "acme");
        let ids: Vec<&str> = pkg.presets.iter().map(|p| p.id.as_str()).collect();
        assert!(ids.contains(&"acme.printer.fdm_acme_common"), "{ids:?}");
        let printer = pkg.presets.iter().find(|p| p.kind == PresetType::Printer && p.instantiable).unwrap();
        assert_eq!(printer.inherits.as_deref(), Some("acme.printer.fdm_acme_common"));
        assert!(printer.tags.contains(&"vendor:acme".to_string()));
        let fil = pkg.presets.iter().find(|p| p.name == "Acme PLA").unwrap();
        assert!(fil.compatible.as_deref().unwrap().contains("has_tag("), "{:?}", fil.compatible);
        // Zapis i wczytanie: każdy preset rozwija się i przechodzi walidację.
        let dir = std::env::temp_dir().join(format!("plyline-build-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write_package(&dir, pkg).unwrap();
        let mut plib = config::PresetLibrary::new();
        let profiles = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles/generic");
        plib.load_dir(&profiles, Origin::System);
        assert!(plib.load_dir(&dir, Origin::System).is_empty());
        let errors: Vec<_> =
            plib.validate(schema).into_iter().filter(|d| d.severity == config::Severity::Error).collect();
        assert!(errors.is_empty(), "{errors:?}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
