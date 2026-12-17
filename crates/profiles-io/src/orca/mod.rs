// SPDX-License-Identifier: AGPL-3.0-or-later
//! Import z OrcaSlicera: profile systemowe (`.opc` albo katalogi JSON producentów),
//! presety użytkownika (JSON), rozwiązywanie dziedziczenia (`inherits`, `include`),
//! zgodność filamentów i procesów z drukarką (`compatible_printers`,
//! `compatible_printers_condition`) i zamiana na presety tej aplikacji.

pub mod build;
mod cond;
mod map;
pub mod opc;
pub mod prusa;

use config::{Origin, PresetFile, PresetType, Schema};
use indexmap::IndexMap;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

pub use map::{ConnectionHint, ImportReport};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Machine,
    Filament,
    Process,
}

impl Kind {
    fn from_dir(s: &str) -> Option<Kind> {
        match s {
            "machine" | "printer" => Some(Kind::Machine),
            "filament" => Some(Kind::Filament),
            "process" | "print" => Some(Kind::Process),
            _ => None,
        }
    }
}

/// Program, z którego pochodzi preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum App {
    #[default]
    Orca,
    Prusa,
    /// Cura (import w module [`crate::cura`]).
    Cura,
}

impl App {
    /// Przedrostek identyfikatorów i tagów presetów.
    pub fn prefix(self) -> &'static str {
        match self {
            App::Orca => "orca",
            App::Prusa => "prusa",
            App::Cura => "cura",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            App::Orca => "OrcaSlicer",
            App::Prusa => "PrusaSlicer",
            App::Cura => "Cura",
        }
    }
}

/// Preset Orca/PrusaSlicera w postaci źródłowej: własne wartości (bez odziedziczonych),
/// klucze w nazewnictwie Orca (PrusaSlicer jest tłumaczony przy wczytywaniu).
#[derive(Debug, Clone)]
pub struct OrcaPreset {
    pub app: App,
    pub kind: Kind,
    pub name: String,
    pub inherits: Option<String>,
    pub includes: Vec<String>,
    pub instantiable: bool,
    /// Producent (nazwa pliku `.opc` / katalogu) albo „Użytkownik”.
    pub vendor: String,
    pub user: bool,
    /// Dawne nazwy (presety użytkownika mogą dziedziczyć po starej nazwie).
    pub renamed_from: Vec<String>,
    pub config: IndexMap<String, Value>,
}

/// Drukarka do wyboru w imporcie.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PrinterEntry {
    pub app: App,
    pub name: String,
    pub vendor: String,
    /// Preset użytkownika (np. kopia drukarki systemowej z własnymi zmianami).
    pub user: bool,
    pub nozzle: String,
}

/// Własny filament lub proces do wyboru w imporcie.
#[derive(Debug, Clone, serde::Serialize)]
pub struct UserPresetEntry {
    pub app: App,
    pub kind: Kind,
    pub name: String,
    /// „User” albo „File: …” (w bieżącym języku).
    pub source: String,
    /// Preset wczytany z pliku (nie z katalogu użytkownika Orca).
    pub from_file: bool,
    pub inherits: Option<String>,
}

/// Wskazanie presetu.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PresetRef {
    pub kind: Kind,
    pub name: String,
    /// Program źródłowy; `Some(App::Cura)` – profil albo drukarka z plików Cury.
    #[serde(default)]
    pub app: Option<App>,
}

/// Wszystkie presety Orca z podanych źródeł.
#[derive(Debug, Default)]
pub struct OrcaLibrary {
    presets: HashMap<(Kind, String), OrcaPreset>,
    /// Dawna nazwa → obecna.
    renames: HashMap<(Kind, String), String>,
    /// Wersje producentów (do opisu źródła).
    pub vendors: IndexMap<String, String>,
    /// Nazwy wyświetlane producentów (`BBL` → „Bambu Lab”).
    pub vendor_names: IndexMap<String, String>,
    /// Pliki, których nie dało się odczytać.
    pub errors: Vec<String>,
    /// Etykiety źródeł presetów wczytanych z plików.
    file_sources: std::collections::HashSet<String>,
}

/// Domyślne położenia OrcaSlicera w systemie: katalogi profili systemowych
/// (najpierw instalacja, potem zaktualizowane w danych użytkownika) i presety użytkownika.
pub fn default_locations() -> (Vec<PathBuf>, Option<PathBuf>) {
    let mut system = Vec::new();
    let mut user = None;
    let mut push = |p: PathBuf| {
        if p.is_dir() {
            system.push(p);
        }
    };
    #[cfg(windows)]
    {
        for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
            if let Some(pf) = std::env::var_os(var) {
                push(PathBuf::from(pf).join("OrcaSlicer").join("resources").join("profiles"));
            }
        }
    }
    #[cfg(target_os = "macos")]
    push(PathBuf::from("/Applications/OrcaSlicer.app/Contents/Resources/profiles"));
    #[cfg(target_os = "linux")]
    {
        push(PathBuf::from("/usr/share/OrcaSlicer/resources/profiles"));
        push(PathBuf::from("/opt/OrcaSlicer/resources/profiles"));
    }
    let data = data_dir();
    if let Some(d) = &data {
        push(d.join("system"));
        let u = d.join("user");
        if u.is_dir() {
            user = Some(u);
        }
    }
    system.dedup();
    (system, user)
}

fn data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.map(|b| b.join("OrcaSlicer")).filter(|p| p.is_dir())
}

/// Klucze opisu presetu w plikach JSON Orca – nie są ustawieniami.
const META: &[&str] = &[
    "type",
    "name",
    "inherits",
    "from",
    "instantiation",
    "setting_id",
    "filament_id",
    "include",
    "includes",
    "version",
    "is_custom_defined",
    "base_id",
    "user_id",
    "updated_time",
    "description",
    "renamed_from",
];

impl OrcaLibrary {
    /// Wczytuje profile systemowe z katalogów (pliki `.opc` i podkatalogi JSON producentów);
    /// późniejszy katalog nadpisuje wcześniejszy. Potem presety użytkownika.
    pub fn load(system_dirs: &[PathBuf], user_dir: Option<&Path>) -> OrcaLibrary {
        let mut lib = OrcaLibrary::default();
        for dir in system_dirs {
            lib.load_system_dir(dir);
        }
        if let Some(u) = user_dir {
            lib.load_user_dir(u);
        }
        lib
    }

    pub fn add(&mut self, p: OrcaPreset) {
        for old in &p.renamed_from {
            self.renames.insert((p.kind, old.clone()), p.name.clone());
        }
        self.presets.insert((p.kind, p.name.clone()), p);
    }

    /// Preset po nazwie, także dawnej (`renamed_from`).
    pub fn get(&self, kind: Kind, name: &str) -> Option<&OrcaPreset> {
        let key = (kind, name.to_string());
        self.presets.get(&key).or_else(|| self.renames.get(&key).and_then(|n| self.presets.get(&(kind, n.clone()))))
    }

    pub fn len(&self) -> usize {
        self.presets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.presets.is_empty()
    }

    fn load_system_dir(&mut self, dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if ext == "opc" {
                match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| opc::read(&b)) {
                    Ok((vendor, presets)) => {
                        self.vendors.insert(vendor.name.clone(), vendor.version.clone());
                        if !vendor.full_name.is_empty() {
                            self.vendor_names.insert(vendor.name.clone(), vendor.full_name.clone());
                        }
                        for p in presets {
                            self.add(p);
                        }
                    }
                    Err(e) => self.errors.push(format!("{}: {e}", path.display())),
                }
            } else if path.is_dir() {
                // Starszy układ: <producent>/{machine,filament,process}/**/*.json
                let vendor = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                for sub in ["machine", "filament", "process"] {
                    let d = path.join(sub);
                    if d.is_dir() {
                        self.load_json_tree(&d, Kind::from_dir(sub).unwrap(), &vendor, false);
                    }
                }
            }
        }
    }

    fn load_user_dir(&mut self, dir: &Path) {
        // user/<id użytkownika lub "default">/{machine,filament,process}/(base/)*.json
        let Ok(users) = std::fs::read_dir(dir) else { return };
        for u in users.flatten() {
            for sub in ["machine", "filament", "process"] {
                let d = u.path().join(sub);
                if d.is_dir() {
                    self.load_json_tree(&d, Kind::from_dir(sub).unwrap(), &i18n::tr!("User"), true);
                }
            }
        }
    }

    fn load_json_tree(&mut self, dir: &Path, kind: Kind, vendor: &str, user: bool) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                self.load_json_tree(&path, kind, vendor, user);
            } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")) {
                match std::fs::read(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|b| parse_json_preset(&b, kind, vendor, user))
                {
                    Ok(Some(p)) => self.add(p),
                    Ok(None) => {}
                    Err(e) => self.errors.push(format!("{}: {e}", path.display())),
                }
            }
        }
    }

    /// Pełne ustawienia presetu: rodzic → dołączone presety → własne wartości.
    pub fn flatten(&self, kind: Kind, name: &str) -> Result<IndexMap<String, Value>, String> {
        let mut out = IndexMap::new();
        self.flatten_into(kind, name, &mut out, 0)?;
        Ok(out)
    }

    fn flatten_into(
        &self,
        kind: Kind,
        name: &str,
        out: &mut IndexMap<String, Value>,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 24 {
            return Err(i18n::tr!("inheritance too deep (cycle?) at “{name}”", name = name));
        }
        let p = self.get(kind, name).ok_or_else(|| i18n::tr!("preset “{name}” not found", name = name))?;
        if let Some(parent) = &p.inherits {
            // Presety użytkownika PrusaSlicera zawierają pełne ustawienia – brak rodzica
            // (profile producenta niezainstalowane) nie przeszkadza.
            let full = p.app == App::Prusa && p.user;
            if !(full && self.get(kind, parent).is_none()) {
                self.flatten_into(kind, parent, out, depth + 1)?;
            }
        }
        for inc in &p.includes {
            self.flatten_into(kind, inc, out, depth + 1)?;
        }
        for (k, v) in &p.config {
            out.insert(k.clone(), v.clone());
        }
        Ok(())
    }

    /// Nazwy przodków (sama nazwa, potem rodzice).
    fn lineage(&self, kind: Kind, name: &str) -> Vec<String> {
        let mut out = vec![name.to_string()];
        let mut cur = name.to_string();
        while let Some(parent) = self
            .get(kind, &cur)
            .and_then(|p| p.inherits.as_ref())
            .and_then(|n| self.get(kind, n))
            .map(|p| p.name.clone())
        {
            if out.contains(&parent) || out.len() > 24 {
                break;
            }
            out.push(parent.clone());
            cur = parent;
        }
        out
    }

    /// Drukarki do wyboru (tylko wybieralne), posortowane: producent, nazwa.
    pub fn printers(&self) -> Vec<PrinterEntry> {
        let mut out: Vec<PrinterEntry> = self
            .presets
            .values()
            .filter(|p| p.kind == Kind::Machine && p.instantiable)
            .filter_map(|p| {
                let flat = self.flatten(Kind::Machine, &p.name).unwrap_or_default();
                if p.app == App::Prusa {
                    // Drukarki żywiczne (SLA) i szablony bez modelu pomijamy.
                    if first_str(flat.get("printer_technology")) == "SLA" {
                        return None;
                    }
                    if !p.user && first_str(flat.get("printer_model")).is_empty() {
                        return None;
                    }
                }
                let vendor = if p.user {
                    // Drukarka użytkownika: producent jej systemowego przodka.
                    self.lineage(Kind::Machine, &p.name)
                        .iter()
                        .filter_map(|n| self.get(Kind::Machine, n))
                        .find(|q| !q.user)
                        .map(|q| q.vendor.clone())
                        .unwrap_or_else(|| p.vendor.clone())
                } else {
                    p.vendor.clone()
                };
                Some(PrinterEntry {
                    app: p.app,
                    name: p.name.clone(),
                    vendor,
                    user: p.user,
                    nozzle: first_str(flat.get("nozzle_diameter")),
                })
            })
            .collect();
        out.sort_by(|a, b| (!a.user, a.app, &a.vendor, &a.name).cmp(&(!b.user, b.app, &b.vendor, &b.name)));
        out
    }

    /// Czy filament/proces pasuje do drukarki – tak jak w Orca: lista nazw drukarek
    /// (także przodków drukarki), a gdy jest pusta – warunek; brak obu = pasuje.
    pub fn compatible(&self, kind: Kind, name: &str, printer: &str) -> bool {
        let Ok(flat) = self.flatten(kind, name) else { return false };
        compatible_with(&flat, &self.printer_ctx(printer))
    }

    /// Nazwy drukarki i jej przodków (także dawne) oraz jej pełne ustawienia – do wielokrotnego
    /// sprawdzania zgodności ([`compatible_with`]).
    pub(crate) fn printer_ctx(&self, printer: &str) -> PrinterCtx {
        let mut names = self.lineage(Kind::Machine, printer);
        for n in names.clone() {
            if let Some(p) = self.get(Kind::Machine, &n) {
                names.extend(p.renamed_from.iter().cloned());
            }
        }
        let mut flat = self.flatten(Kind::Machine, printer).unwrap_or_default();
        if !flat.contains_key("num_extruders") {
            let n = match flat.get("nozzle_diameter") {
                Some(Value::Array(a)) => a.len().max(1),
                _ => 1,
            };
            flat.insert("num_extruders".into(), Value::String(n.to_string()));
        }
        PrinterCtx { names, flat }
    }

    /// Własne filamenty i procesy (presety użytkownika Orca i z plików).
    pub fn user_presets(&self) -> Vec<UserPresetEntry> {
        let mut out: Vec<UserPresetEntry> = self
            .presets
            .values()
            .filter(|p| p.user && p.instantiable && p.kind != Kind::Machine)
            .map(|p| UserPresetEntry {
                app: p.app,
                kind: p.kind,
                name: p.name.clone(),
                source: p.vendor.clone(),
                from_file: self.file_sources.contains(&p.vendor),
                inherits: p.inherits.clone(),
            })
            .collect();
        out.sort_by(|a, b| (a.kind, a.app, &a.source, &a.name).cmp(&(b.kind, b.app, &b.source, &b.name)));
        out
    }

    /// Dodaje presety z plików wyeksportowanych z Orca: pojedyncze `.json` albo paczki
    /// (`.orca_printer`, `.orca_filament`, `.zip` – archiwa z plikami JSON presetów).
    pub fn load_files(&mut self, paths: &[PathBuf]) {
        for path in paths {
            let label =
                i18n::tr!("File: {name}", name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
            self.file_sources.insert(label.clone());
            let bytes = match std::fs::read(path) {
                Ok(b) => b,
                Err(e) => {
                    self.errors.push(format!("{}: {e}", path.display()));
                    continue;
                }
            };
            let ini = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ini"));
            let res = if ini {
                let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                prusa::parse_ini(&String::from_utf8_lossy(&bytes), &label, true, None, &stem).map(
                    |(vendor, presets)| {
                        if let Some((name, version)) = vendor {
                            self.vendors.insert(name, version);
                        }
                        let n = presets.len();
                        presets.into_iter().for_each(|p| self.add(p));
                        n
                    },
                )
            } else if bytes.starts_with(b"PK") {
                self.load_bundle(&bytes, &label)
            } else {
                parse_json_preset(&bytes, Kind::Filament, &label, true).and_then(|p| {
                    let p = p.ok_or_else(|| i18n::tr!("the file is not an Orca preset (no name field)"))?;
                    self.add(p);
                    Ok(1)
                })
            };
            match res {
                Ok(0) => self.errors.push(i18n::tr!("{path}: no presets in the file", path = path.display())),
                Ok(_) => {}
                Err(e) => self.errors.push(format!("{}: {e}", path.display())),
            }
        }
    }

    fn load_bundle(&mut self, bytes: &[u8], label: &str) -> Result<usize, String> {
        let mut zip =
            zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| i18n::tr!("archive: {err}", err = e))?;
        let mut n = 0;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
            let name = f.name().map_err(|e| e.to_string())?.replace('\\', "/");
            if !name.to_lowercase().ends_with(".json") || name.ends_with("bundle_structure.json") || f.size() > 16 << 20
            {
                continue;
            }
            // Rodzaj z katalogu (printer/, filament/, process/), gdy plik nie ma pola `type`.
            let kind = name.split('/').find_map(Kind::from_dir).unwrap_or(Kind::Filament);
            let mut buf = Vec::new();
            std::io::Read::read_to_end(&mut f, &mut buf).map_err(|e| e.to_string())?;
            if let Some(p) = parse_json_preset(&buf, kind, label, true)? {
                self.add(p);
                n += 1;
            }
        }
        Ok(n)
    }

    fn of_kind(&self, kind: Kind) -> impl Iterator<Item = &OrcaPreset> {
        self.presets.values().filter(move |p| p.kind == kind && p.instantiable)
    }
}

/// Drukarka przygotowana do sprawdzania zgodności ([`OrcaLibrary::printer_ctx`]).
pub(crate) struct PrinterCtx {
    names: Vec<String>,
    flat: IndexMap<String, Value>,
}

/// Zgodność spłaszczonego filamentu/procesu z drukarką (jak [`OrcaLibrary::compatible`]).
pub(crate) fn compatible_with(flat: &IndexMap<String, Value>, printer: &PrinterCtx) -> bool {
    let list: Vec<String> = match flat.get("compatible_printers") {
        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    };
    if !list.is_empty() {
        return printer.names.iter().any(|n| list.contains(n));
    }
    let condition = flat.get("compatible_printers_condition").and_then(Value::as_str).unwrap_or("").trim();
    if condition.is_empty() {
        return true;
    }
    // Warunek, którego nie umiemy policzyć, nie wyklucza presetu.
    cond::eval(condition, &printer.flat).unwrap_or(true)
}

pub(crate) fn first_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.first().and_then(Value::as_str).unwrap_or("").to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => (if *b { "1" } else { "0" }).to_string(),
        _ => String::new(),
    }
}

/// Preset z pliku JSON Orca; `None` dla plików, które nie są presetami (np. indeks producenta).
fn parse_json_preset(bytes: &[u8], kind: Kind, vendor: &str, user: bool) -> Result<Option<OrcaPreset>, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("JSON: {e}"))?;
    let Value::Object(obj) = v else { return Ok(None) };
    let Some(name) = obj.get("name").and_then(Value::as_str).map(str::to_string) else {
        return Ok(None);
    };
    let kind = obj.get("type").and_then(Value::as_str).and_then(Kind::from_dir).unwrap_or(kind);
    let inherits = obj.get("inherits").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let includes = match obj.get("include").or_else(|| obj.get("includes")) {
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    };
    let instantiable = obj.get("instantiation").and_then(Value::as_str).map(|s| s != "false").unwrap_or(true);
    let renamed_from = match obj.get("renamed_from") {
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        Some(Value::String(s)) if !s.is_empty() => s.split(';').map(|x| x.trim().to_string()).collect(),
        _ => Vec::new(),
    };
    let config = obj.into_iter().filter(|(k, _)| !META.contains(&k.as_str())).collect();
    Ok(Some(OrcaPreset {
        app: App::Orca,
        kind,
        name,
        inherits,
        includes,
        instantiable,
        vendor: vendor.to_string(),
        user,
        renamed_from,
        config,
    }))
}

/// Co zaimportować.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct ImportOptions {
    /// Nazwy drukarek Orca.
    pub printers: Vec<String>,
    /// Także filamenty ogólnej biblioteki Orca (OrcaFilamentLibrary), pasujące do każdej drukarki.
    #[serde(default)]
    pub include_library: bool,
    /// Filamenty włączone w Orca (nazwy bez sufiksu ` @…`), zwykle z [`selected_filaments`]:
    /// pasujące z biblioteki też są importowane.
    #[serde(default)]
    pub selected_filaments: Vec<String>,
    /// Własne filamenty i procesy: `None` – te pasujące do wybranych drukarek;
    /// lista – dokładnie te (także bez drukarki w imporcie).
    #[serde(default)]
    pub user_presets: Option<Vec<PresetRef>>,
}

/// Nazwa filamentu bez sufiksu ` @…` (tak Orca zapisuje wybrane filamenty).
fn alias(name: &str) -> &str {
    name.split(" @").next().unwrap_or(name).trim()
}

/// Filamenty włączone w Orca (sekcja `filaments` w `OrcaSlicer.conf`).
pub fn selected_filaments() -> Vec<String> {
    let Some(path) = data_dir().map(|d| d.join("OrcaSlicer.conf")) else { return Vec::new() };
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    // Po JSON-ie Orca dopisuje linię z sumą kontrolną.
    let mut de = serde_json::Deserializer::from_str(&text).into_iter::<Value>();
    match de.next() {
        Some(Ok(v)) => v
            .get("filaments")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Wynik importu: presety do zapisania i raport.
pub struct ImportResult {
    pub presets: Vec<PresetFile>,
    pub report: ImportReport,
}

/// Fragment identyfikatora z nazwy: małe litery, cyfry i kropki.
pub fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'ą' => 'a',
            'ć' => 'c',
            'ę' => 'e',
            'ł' => 'l',
            'ń' => 'n',
            'ó' => 'o',
            'ś' => 's',
            'ź' | 'ż' => 'z',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('_') && !s.is_empty() {
            s.push('_');
        }
    }
    s.trim_end_matches('_').to_string()
}

pub fn printer_tag(app: App, name: &str) -> String {
    format!("{}:{}", app.prefix(), slug(name))
}

/// Importuje wybrane drukarki z pasującymi filamentami i procesami.
/// `existing` – identyfikatory już istniejących presetów z ich warunkami zgodności
/// (przy ponownym imporcie innej drukarki warunek filamentu jest rozszerzany).
pub fn import(
    lib: &OrcaLibrary,
    schema: &Schema,
    opts: &ImportOptions,
    existing: &HashMap<String, Option<String>>,
) -> ImportResult {
    let mut report = ImportReport::default();
    let mut presets = Vec::new();
    // Filament/proces → drukarki, z którymi pasuje.
    let mut compat: IndexMap<(Kind, String), BTreeSet<String>> = IndexMap::new();

    for printer in &opts.printers {
        let Some(p) = lib.get(Kind::Machine, printer) else {
            report.errors.push(i18n::tr!("printer “{printer}” not found in the detected profiles", printer = printer));
            continue;
        };
        let flat = match lib.flatten(Kind::Machine, printer) {
            Ok(f) => f,
            Err(e) => {
                report.errors.push(format!("{printer}: {e}"));
                continue;
            }
        };
        let vendor =
            lib.printers().into_iter().find(|e| e.name == *printer).map(|e| e.vendor).unwrap_or(p.vendor.clone());
        let nozzle = first_str(flat.get("nozzle_diameter")).parse::<f64>().unwrap_or(0.4);
        let defaults: Vec<String> = match flat.get("default_filament_profile") {
            Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => Vec::new(),
        };
        let app = p.app;
        let mut file = map::printer(schema, app, printer, &vendor, &flat, &mut report);
        // Połączenie z drukarką – tylko z własnych drukarek użytkownika (nigdy z systemowych).
        if p.user
            && let Some(hint) = map::connection_hint(printer, &file.id, &flat, &mut report)
        {
            report.connections.push(hint);
        }
        file.source = Some(source(lib, app, &vendor, printer));
        presets.push(file);

        for kind in [Kind::Filament, Kind::Process] {
            for q in lib.of_kind(kind) {
                if q.user {
                    // Własne presety: automatycznie tylko bez jawnej listy.
                    if opts.user_presets.is_none() && lib.compatible(kind, &q.name, printer) {
                        compat.entry((kind, q.name.clone())).or_default().insert(printer_tag(app, printer));
                    }
                    continue;
                }
                if q.app != app {
                    continue;
                }
                let wanted = q.vendor == vendor
                    || (kind == Kind::Filament
                        && (opts.include_library
                            || defaults.contains(&q.name)
                            || opts
                                .selected_filaments
                                .iter()
                                .any(|s| s == alias(&q.name) || q.renamed_from.contains(s))))
                    || (kind == Kind::Process && q.vendor != "Custom" && q.vendor == vendor);
                if wanted && lib.compatible(kind, &q.name, printer) {
                    compat.entry((kind, q.name.clone())).or_default().insert(printer_tag(app, printer));
                }
            }
        }
        report.nozzles.insert(printer.clone(), nozzle);
    }

    // Jawnie wybrane własne presety: zgodne z drukarkami z importu, a gdy z żadną –
    // z drukarkami z ich listy `compatible_printers` (pusta lista = z każdą).
    let mut free: BTreeSet<(Kind, String)> = BTreeSet::new();
    for r in opts.user_presets.iter().flatten() {
        let Some(q) = lib.get(r.kind, &r.name) else {
            report.errors.push(i18n::tr!("preset “{name}” not found", name = r.name));
            continue;
        };
        let tags: BTreeSet<String> = opts
            .printers
            .iter()
            .filter_map(|pr| lib.get(Kind::Machine, pr).map(|m| (m.app, pr)))
            .filter(|(app, pr)| *app == q.app && lib.compatible(r.kind, &q.name, pr))
            .map(|(app, pr)| printer_tag(app, pr))
            .collect();
        if tags.is_empty() {
            let flat = lib.flatten(r.kind, &q.name).unwrap_or_default();
            let listed: BTreeSet<String> = match flat.get("compatible_printers") {
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|n| printer_tag(q.app, n)).collect(),
                _ => BTreeSet::new(),
            };
            if listed.is_empty() {
                free.insert((r.kind, q.name.clone()));
            }
            compat.entry((r.kind, q.name.clone())).or_default().extend(listed);
        } else {
            compat.entry((r.kind, q.name.clone())).or_default().extend(tags);
        }
    }

    let nozzle = report.nozzles.values().copied().next().unwrap_or(0.4);
    compat.sort_keys();
    let tag_re = regex::Regex::new(r"has_tag\('([^']+)'\)").unwrap();
    for ((kind, name), tags) in compat {
        let flat = match lib.flatten(kind, &name) {
            Ok(f) => f,
            Err(e) => {
                report.errors.push(format!("{name}: {e}"));
                continue;
            }
        };
        let q = lib.get(kind, &name).unwrap();
        let mut file = match kind {
            Kind::Filament => map::filament(schema, q.app, &name, &flat, &mut report),
            _ => map::process(schema, q.app, &name, &flat, nozzle, &mut report),
        };
        // Warunek zgodności: tagi drukarek z importu (z poprzednimi, jeśli preset już był).
        let mut all = tags;
        if let Some(Some(old)) = existing.get(&file.id) {
            for t in tag_re.captures_iter(old) {
                all.insert(t[1].to_string());
            }
        }
        file.compatible = if free.contains(&(kind, name.clone())) {
            None
        } else {
            Some(all.iter().map(|t| format!("has_tag('{t}')")).collect::<Vec<_>>().join(" or "))
        };
        file.source = Some(source(lib, q.app, &q.vendor, &name));
        presets.push(file);
    }
    report.count(&presets);
    ImportResult { presets, report }
}

fn source(lib: &OrcaLibrary, app: App, vendor: &str, name: &str) -> String {
    let label = app.label();
    match lib.vendors.get(vendor) {
        Some(v) => i18n::tr!(
            "{app}, {vendor} profiles {version}: {name}",
            app = label,
            vendor = vendor,
            version = v,
            name = name
        ),
        None => format!("{label}, {vendor}: {name}"),
    }
}

/// Szkielet presetu tej aplikacji: identyfikator `<orca|prusa>.<rodzaj>.<nazwa>`,
/// dziedziczy po wspólnym presecie danego rodzaju.
pub(crate) fn preset_file(app: App, kind: PresetType, name: &str) -> PresetFile {
    let (k, inherits) = match kind {
        PresetType::Printer => ("printer", "fdm.printer.common"),
        PresetType::Filament => ("filament", "fdm.filament.common"),
        _ => ("process", "fdm.process.common"),
    };
    let mut f = PresetFile::new(format!("{}.{k}.{}", app.prefix(), slug(name)), kind, name);
    f.inherits = Some(inherits.to_string());
    f.origin = Origin::User;
    f.tags = vec![match app {
        App::Orca => "source:orca".into(),
        App::Prusa => "source:prusaslicer".into(),
        App::Cura => "source:cura".into(),
    }];
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn preset(kind: Kind, name: &str, inherits: Option<&str>, vendor: &str, cfg: Value) -> OrcaPreset {
        OrcaPreset {
            app: App::Orca,
            kind,
            name: name.into(),
            inherits: inherits.map(str::to_string),
            includes: vec![],
            instantiable: true,
            vendor: vendor.into(),
            user: vendor == "Użytkownik",
            renamed_from: vec![],
            config: cfg.as_object().unwrap().clone().into_iter().collect(),
        }
    }

    pub(crate) fn library() -> OrcaLibrary {
        let mut lib = OrcaLibrary::default();
        let mut base = preset(
            Kind::Machine,
            "fdm_acme_common",
            None,
            "Acme",
            json!({
                "printable_area": ["0x0", "250x0", "250x210", "0x210"],
                "printable_height": "220",
                "nozzle_diameter": ["0.4"],
                "gcode_flavor": "klipper",
                "machine_start_gcode": "START_PRINT EXTRUDER_TEMP=[nozzle_temperature_initial_layer] BED_TEMP=[bed_temperature_initial_layer_single]",
                "retraction_length": ["0.8"],
                "z_hop": ["0.4"],
                "printer_structure": "corexy",
                "thumbnails": ["96x96/PNG", "300x300/PNG"],
                "default_filament_profile": ["Acme PLA"]
            }),
        );
        base.instantiable = false;
        lib.add(base);
        lib.add(preset(Kind::Machine, "Acme One 0.4", Some("fdm_acme_common"), "Acme", json!({})));
        lib.add(preset(
            Kind::Machine,
            "Acme One 0.4 - moja",
            Some("Acme One 0.4"),
            "Użytkownik",
            json!({"retraction_length": ["0.5"]}),
        ));
        lib.add(preset(
            Kind::Filament,
            "Acme PLA",
            None,
            "Acme",
            json!({
                "filament_type": ["PLA"], "nozzle_temperature": ["210"], "hot_plate_temp": ["60"],
                "fan_max_speed": ["100"], "filament_flow_ratio": ["0.98"],
                "compatible_printers": ["Acme One 0.4"]
            }),
        ));
        lib.add(preset(
            Kind::Filament,
            "Acme PETG",
            None,
            "Acme",
            json!({
                "filament_type": ["PETG"], "compatible_printers": ["Inna drukarka"]
            }),
        ));
        lib.add(preset(
            Kind::Filament,
            "Generic PLA @System",
            None,
            "OrcaFilamentLibrary",
            json!({"filament_type": ["PLA"]}),
        ));
        lib.add(preset(
            Kind::Process,
            "0.20mm Acme",
            None,
            "Acme",
            json!({
                "layer_height": "0.2", "sparse_infill_density": "15%", "sparse_infill_pattern": "adaptivecubic",
                "wall_sequence": "inner wall/outer wall", "seam_position": "back", "ironing_type": "no ironing",
                "outer_wall_line_width": "105%", "support_type": "tree(auto)", "brim_type": "auto_brim",
                "compatible_printers_condition": "nozzle_diameter[0]==0.4 and printer_structure=~/core.*/"
            }),
        ));
        lib.add(preset(
            Kind::Process,
            "0.20mm Acme 0.6",
            None,
            "Acme",
            json!({
                "layer_height": "0.2", "compatible_printers_condition": "nozzle_diameter[0]==0.6"
            }),
        ));
        let mut renamed = preset(
            Kind::Filament,
            "Generic PETG @Acme",
            None,
            "Acme",
            json!({
                "filament_type": ["PETG"], "nozzle_temperature": ["240"], "compatible_printers": ["Acme One 0.4"]
            }),
        );
        renamed.renamed_from = vec!["Acme Generic PETG".into()];
        lib.add(renamed);
        // Własny filament dziedziczący po dawnej nazwie, z pustą listą drukarek (= każda).
        lib.add(preset(
            Kind::Filament,
            "Mój PETG",
            Some("Acme Generic PETG"),
            "Użytkownik",
            json!({
                "nozzle_temperature": ["235"], "compatible_printers": []
            }),
        ));
        lib.vendors.insert("Acme".into(), "1.2.3".into());
        lib
    }

    #[test]
    fn user_presets_and_renamed_parents() {
        let lib = library();
        let f = lib.flatten(Kind::Filament, "Mój PETG").unwrap();
        assert_eq!(f["filament_type"], json!(["PETG"]));
        assert_eq!(f["nozzle_temperature"], json!(["235"]));
        let users = lib.user_presets();
        assert_eq!(users.len(), 1);
        let schema = Schema::builtin();
        // Automatycznie – razem z drukarką.
        let opts = ImportOptions { printers: vec!["Acme One 0.4".into()], ..Default::default() };
        let r = import(&lib, schema, &opts, &HashMap::new());
        assert!(r.presets.iter().any(|p| p.name == "Mój PETG"));
        // Jawnie, bez drukarki: pasuje do każdej drukarki.
        let opts = ImportOptions {
            user_presets: Some(vec![PresetRef { kind: Kind::Filament, name: "Mój PETG".into(), app: None }]),
            ..Default::default()
        };
        let r = import(&lib, schema, &opts, &HashMap::new());
        assert!(r.report.errors.is_empty(), "{:?}", r.report.errors);
        assert_eq!(r.presets.len(), 1);
        assert_eq!(r.presets[0].compatible, None);
        assert_eq!(r.presets[0].settings["nozzle_temperature"].as_f64(), Some(235.0));
        // Pusta lista = żadnych własnych presetów.
        let opts =
            ImportOptions { printers: vec!["Acme One 0.4".into()], user_presets: Some(vec![]), ..Default::default() };
        let r = import(&lib, schema, &opts, &HashMap::new());
        assert!(!r.presets.iter().any(|p| p.name == "Mój PETG"));
    }

    #[test]
    fn bundle_files() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("orca-bundle-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("moje.orca_printer");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        w.start_file("bundle_structure.json", o).unwrap();
        w.write_all(br#"{"printer_preset_name":"Moja"}"#).unwrap();
        w.start_file("printer/Moja.json", o).unwrap();
        w.write_all(br#"{"name":"Moja","inherits":"Acme One 0.4","retraction_length":["0.6"]}"#).unwrap();
        w.start_file("process/Szybki.json", o).unwrap();
        w.write_all(br#"{"name":"Szybki","inherits":"0.20mm Acme","layer_height":"0.28"}"#).unwrap();
        w.finish().unwrap();
        let json_path = dir.join("fil.json");
        std::fs::write(&json_path, r#"{"type":"filament","name":"Z pliku","inherits":"Acme PLA"}"#).unwrap();
        let mut lib = library();
        lib.load_files(&[zip_path, json_path]);
        assert!(lib.errors.is_empty(), "{:?}", lib.errors);
        assert!(lib.printers().iter().any(|p| p.name == "Moja" && p.user && p.vendor == "Acme"));
        let names: Vec<String> = lib.user_presets().into_iter().map(|u| u.name).collect();
        assert!(names.contains(&"Szybki".to_string()) && names.contains(&"Z pliku".to_string()));
        let f = lib.flatten(Kind::Process, "Szybki").unwrap();
        assert_eq!(f["layer_height"], "0.28");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flatten_and_compatibility() {
        let lib = library();
        let f = lib.flatten(Kind::Machine, "Acme One 0.4 - moja").unwrap();
        assert_eq!(f["retraction_length"], json!(["0.5"]));
        assert_eq!(f["printable_height"], "220");
        assert!(lib.compatible(Kind::Filament, "Acme PLA", "Acme One 0.4"));
        // Kopia użytkownika dziedziczy zgodność po drukarce systemowej.
        assert!(lib.compatible(Kind::Filament, "Acme PLA", "Acme One 0.4 - moja"));
        assert!(!lib.compatible(Kind::Filament, "Acme PETG", "Acme One 0.4"));
        assert!(lib.compatible(Kind::Process, "0.20mm Acme", "Acme One 0.4"));
        assert!(!lib.compatible(Kind::Process, "0.20mm Acme 0.6", "Acme One 0.4"));
        let printers = lib.printers();
        assert_eq!(printers.len(), 2, "preset bazowy niewidoczny");
        assert!(printers[0].user && printers[0].vendor == "Acme");
    }

    #[test]
    fn full_set_import() {
        let lib = library();
        let schema = Schema::builtin();
        let opts = ImportOptions { printers: vec!["Acme One 0.4 - moja".into()], ..Default::default() };
        let r = import(&lib, schema, &opts, &HashMap::new());
        assert!(r.report.errors.is_empty(), "{:?}", r.report.errors);
        let names: Vec<&str> = r.presets.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Acme One 0.4 - moja", "Acme PLA", "Generic PETG @Acme", "Mój PETG", "0.20mm Acme"]);
        let by = |n: &str| r.presets.iter().find(|p| p.name == n).unwrap();
        let pr = &r.presets[0];
        for (k, v) in
            [("bed_size_x", 250.0), ("bed_size_y", 210.0), ("max_print_height", 220.0), ("retraction_length", 0.5)]
        {
            assert_eq!(pr.settings[k].as_f64(), Some(v), "{k}");
        }
        assert_eq!(pr.settings["kinematics"], json!("corexy"));
        assert_eq!(pr.settings["thumbnails"], json!("96x96/PNG, 300x300/PNG"));
        assert_eq!(
            pr.settings["start_gcode"],
            json!(
                "START_PRINT EXTRUDER_TEMP={nozzle_temperature_initial_layer} BED_TEMP={bed_temperature_initial_layer_single}"
            )
        );
        assert!(pr.tags.contains(&printer_tag(App::Orca, "Acme One 0.4 - moja")));
        let fil = by("Acme PLA");
        assert_eq!(fil.settings["nozzle_temperature"].as_f64(), Some(210.0));
        assert_eq!(fil.settings["bed_temperature"].as_f64(), Some(60.0));
        assert_eq!(fil.settings["fan_max_speed"].as_f64(), Some(100.0));
        assert_eq!(fil.compatible.as_deref(), Some("has_tag('orca:acme_one_0_4_moja')"));
        let pro = by("0.20mm Acme");
        assert_eq!(pro.settings["sparse_infill_density"].as_f64(), Some(15.0));
        assert_eq!(pro.settings["sparse_infill_pattern"], json!("cubic"));
        assert_eq!(pro.settings["wall_sequence"], json!("inner_outer"));
        assert_eq!(pro.settings["seam_position"], json!("rear"));
        assert_eq!(pro.settings["ironing_type"], json!("none"));
        assert_eq!(pro.settings["support_type"], json!("tree"));
        assert!((pro.settings["outer_wall_line_width"].as_f64().unwrap() - 0.42).abs() < 1e-9);
        // Każdy preset przechodzi walidację schematu.
        for p in &r.presets {
            for (k, v) in &p.settings {
                let def = schema.get(k).unwrap_or_else(|| panic!("{k} poza schematem"));
                let val = schema.coerce(def, v).unwrap_or_else(|e| panic!("{}: {k} = {v}: {e}", p.name));
                let _ = val;
            }
        }
        // Biblioteka filamentów na życzenie.
        let opts = ImportOptions { printers: vec!["Acme One 0.4".into()], include_library: true, ..Default::default() };
        let r = import(&lib, schema, &opts, &HashMap::new());
        assert!(r.presets.iter().any(|p| p.name == "Generic PLA @System"));
        // …albo filamenty włączone w Orca.
        let opts = ImportOptions {
            printers: vec!["Acme One 0.4".into()],
            selected_filaments: vec!["Generic PLA".into()],
            ..Default::default()
        };
        let r = import(&lib, schema, &opts, &HashMap::new());
        assert!(r.presets.iter().any(|p| p.name == "Generic PLA @System"));
    }
}
