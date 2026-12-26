// SPDX-License-Identifier: AGPL-3.0-or-later
//! `plyline-cli` – operacje na presetach i modelach z wiersza poleceń.

use clap::{Parser, Subcommand};
use config::{
    Entry, Layer, Origin, PresetLibrary, PresetType, ResolvedConfig, Schema, Selection, Severity, UserLayer, resolve,
};
use i18n::{tr, trn};
use indexmap::IndexMap;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "plyline-cli", version, about = "Plyline Slicer – command-line tool")]
struct Cli {
    /// System preset directory (default: `profiles` or $SLICER_PROFILES).
    #[arg(long, global = true)]
    profiles: Option<PathBuf>,
    /// User preset directory.
    #[arg(long, global = true)]
    user: Option<PathBuf>,
    /// Message language: loads `lang/<CODE>.json` (default: English).
    #[arg(long, global = true, value_name = "CODE")]
    lang: Option<String>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Preset operations.
    #[command(subcommand)]
    Presets(PresetsCmd),
    /// Resolved configuration for a printer + filaments + process selection.
    Config {
        #[arg(long)]
        printer: String,
        /// Filament for each extruder in turn (can be given several times).
        #[arg(long)]
        filament: Vec<String>,
        #[arg(long)]
        process: Option<String>,
        /// Override `key=value` (value as JSON, e.g. 0.2, true, "text", "=formula").
        #[arg(long = "set", value_name = "KEY=VALUE")]
        set: Vec<String>,
        /// Also show default values from the schema.
        #[arg(long)]
        all: bool,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Model information (STL, OBJ, 3MF or STEP).
    Mesh { file: PathBuf },
    /// Slice a model (STL, OBJ, 3MF or STEP) to G-code; several objects are sliced together as placed in the file.
    Slice {
        file: PathBuf,
        #[arg(long)]
        printer: String,
        /// Filament for each extruder in turn (can be given several times).
        #[arg(long)]
        filament: Vec<String>,
        #[arg(long)]
        process: Option<String>,
        /// Override `key=value` (as in `config`).
        #[arg(long = "set", value_name = "KEY=VALUE")]
        set: Vec<String>,
        /// Output file (default: next to the model, with the .gcode extension).
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Do not center the model on the bed (use the coordinates from the file).
        #[arg(long)]
        keep_position: bool,
        /// Print the duration of each slicing stage.
        #[arg(long)]
        timings: bool,
        /// Run the `post_process` scripts from the configuration (they execute arbitrary programs).
        #[arg(long)]
        allow_post_process: bool,
    },
    /// Calibration model sliced straight to G-code (height ranges as in the app).
    Calib {
        /// temperature | flow | pa | retraction
        kind: String,
        #[arg(long)]
        start: f64,
        #[arg(long)]
        end: f64,
        #[arg(long)]
        step: f64,
        #[arg(long)]
        printer: String,
        #[arg(long)]
        filament: Vec<String>,
        #[arg(long)]
        process: Option<String>,
        #[arg(long = "set", value_name = "KEY=VALUE")]
        set: Vec<String>,
        /// G-code file.
        #[arg(short, long)]
        output: PathBuf,
        /// Also save the mesh (STL) – without height ranges.
        #[arg(long)]
        stl: Option<PathBuf>,
        /// Run the `post_process` scripts from the configuration (they execute arbitrary programs).
        #[arg(long)]
        allow_post_process: bool,
    },
    /// Settings schema as JSON.
    Schema,
    /// Import presets from other slicers.
    #[command(subcommand)]
    Import(ImportCmd),
}

#[derive(Subcommand)]
enum ImportCmd {
    /// OrcaSlicer: a printer with matching filaments and processes.
    Orca {
        /// Printer name in Orca (can be given several times). Without it – list printers.
        #[arg(long)]
        printer: Vec<String>,
        /// Orca system profile directory (.opc files or vendor directories); can be given several times.
        /// Default: the OrcaSlicer installation and data on this system.
        #[arg(long = "orca-system")]
        orca_system: Vec<PathBuf>,
        /// Orca user preset directory (`…/OrcaSlicer/user`).
        #[arg(long = "orca-user")]
        orca_user: Option<PathBuf>,
        /// File exported from Orca (.json, .orca_printer, .orca_filament, .zip); can be given several times.
        /// All filaments and processes it contains are imported.
        #[arg(long)]
        file: Vec<PathBuf>,
        /// The whole Orca filament library (default: only filaments enabled in Orca).
        #[arg(long)]
        library: bool,
        /// Output directory (default: the `--user` directory); without it – summary only.
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// PrusaSlicer: a printer with matching filaments and processes.
    Prusa {
        /// Printer name in PrusaSlicer (can be given several times). Without it – list printers.
        #[arg(long)]
        printer: Vec<String>,
        /// Vendor bundle directory (`*.ini`, also a `<vendor>/<version>.ini` repository);
        /// can be given several times. Default: the PrusaSlicer installation and data on this system.
        #[arg(long = "prusa-system")]
        prusa_system: Vec<PathBuf>,
        /// PrusaSlicer data directory with user presets (`…/PrusaSlicer`).
        #[arg(long = "prusa-data")]
        prusa_data: Option<PathBuf>,
        /// PrusaSlicer .ini file (preset, config bundle, full config); can be given several times.
        #[arg(long)]
        file: Vec<PathBuf>,
        /// Output directory (default: the `--user` directory); without it – summary only.
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum PresetsCmd {
    /// List presets.
    List {
        #[arg(long, value_parser = parse_kind)]
        kind: Option<PresetType>,
        /// Also show base presets (instantiable = false).
        #[arg(long)]
        all: bool,
    },
    /// Validate all presets (exit code 1 on errors).
    Validate {
        /// Warnings also give exit code 1.
        #[arg(long)]
        strict: bool,
    },
    /// Filaments and processes compatible with a printer.
    Compatible {
        #[arg(long)]
        printer: String,
    },
    /// Show a preset with inheritance expanded.
    Show { id: String },
    /// Build per-vendor archives (`<vendor>-<version>.zip`) and `profiles-index.json` for
    /// online preset updates (published as release assets).
    Bundle {
        /// Output folder.
        #[arg(long)]
        out: PathBuf,
        /// Absolute address prefix of the archives in the index (default: relative to the index).
        /// Must be on the same host as the index.
        #[arg(long)]
        base_url: Option<String>,
        /// Secret key file from `presets keygen`; writes `profiles-index.json.sig`. Without it the
        /// key is read from the PLYLINE_UPDATE_KEY environment variable (the key file's text),
        /// if set; otherwise the index is not signed.
        #[arg(long)]
        sign_key: Option<PathBuf>,
        /// Index generation time (Unix seconds; default: SOURCE_DATE_EPOCH or now). Must grow
        /// from release to release – the app rejects an index older than the last one it saw.
        #[arg(long)]
        generated: Option<u64>,
    },
    /// Generate the bundled vendor packages (`<out>/<vendor>/`) from OrcaSlicer vendor profiles
    /// (and PrusaSlicer's, which replace Orca's Prusa profiles when given).
    BuildLibrary {
        /// OrcaSlicer system profile directory (`resources/profiles`: .opc files and vendor folders
        /// with model images); can be given several times (later ones win).
        #[arg(long)]
        orca: Vec<PathBuf>,
        /// PrusaSlicer vendor bundle directory (`resources/profiles`) or `.ini` file.
        #[arg(long)]
        prusa: Vec<PathBuf>,
        /// Only these vendors (Orca vendor name such as `BBL` or package id such as `bambu`);
        /// can be given several times. Default: all printer vendors.
        #[arg(long)]
        vendor: Vec<String>,
        /// Package version written to every `_vendor.json` (required: raise it with every
        /// regeneration so installed copies and online updates see the change).
        #[arg(long)]
        package_version: String,
        /// Source description used in `source` fields, e.g. "OrcaSlicer 2.5.0".
        #[arg(long, default_value = "OrcaSlicer")]
        source_name: String,
        /// Do not include model cover images.
        #[arg(long)]
        no_covers: bool,
        /// Output folder (usually `profiles`); vendor package folders in it are replaced.
        #[arg(short, long)]
        out: PathBuf,
    },
    /// Generate an Ed25519 key pair for signing preset updates: `plyline-update.key` (secret)
    /// and `plyline-update.pub` (add its line to `profiles/update-keys.pub`).
    Keygen {
        /// Output folder – must not be inside a Git repository.
        #[arg(long)]
        out: PathBuf,
    },
}

/// Polecenie do opisu zmian pakietu – bez ścieżek z tego komputera (pliki wynikowe takie
/// same na każdym komputerze): katalogi źródeł jako `<OrcaSlicer>/resources/profiles` itp.
fn neutral_command(
    orca: &[PathBuf],
    prusa: &[PathBuf],
    vendors: &[String],
    package_version: &str,
    source_name: &str,
    no_covers: bool,
    out: &Path,
) -> String {
    let neutral = |p: &Path, app: &str| {
        let s = p.to_string_lossy().replace('\\', "/");
        if s.trim_end_matches('/').ends_with("resources/profiles") {
            format!("<{app}>/resources/profiles")
        } else if p.extension().is_some_and(|e| e == "ini") {
            format!("<{}>", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
        } else {
            format!("<{app} profiles>")
        }
    };
    let mut command = String::from("plyline-cli presets build-library");
    for d in orca {
        command += &format!(" --orca \"{}\"", neutral(d, "OrcaSlicer"));
    }
    for d in prusa {
        command += &format!(" --prusa \"{}\"", neutral(d, "PrusaSlicer"));
    }
    for v in vendors {
        command += &format!(" --vendor \"{v}\"");
    }
    command += &format!(" --package-version {package_version} --source-name \"{source_name}\"");
    if no_covers {
        command += " --no-covers";
    }
    let out_name = if out.file_name().is_some_and(|n| n == "profiles") { "profiles" } else { "<out>" };
    command + " -o " + out_name
}

fn build_library(
    orca: &[PathBuf],
    prusa: &[PathBuf],
    vendors: &[String],
    package_version: &str,
    source_name: &str,
    no_covers: bool,
    out: &Path,
) -> Result<(), String> {
    use profiles_io::orca::{self, build};
    if orca.is_empty() && prusa.is_empty() {
        return Err(tr!("give --orca and/or --prusa profile directories"));
    }
    if config::bundles::parse_version(package_version).is_none() {
        return Err(tr!("invalid version `{version}`", version = package_version));
    }
    let start = std::time::Instant::now();
    let mut lib = orca::OrcaLibrary::load(orca, None);
    if !prusa.is_empty() {
        let (dirs, files): (Vec<PathBuf>, Vec<PathBuf>) = prusa.iter().cloned().partition(|p| p.is_dir());
        lib.load_prusa(&dirs, None);
        lib.load_files(&files);
    }
    for e in &lib.errors {
        eprintln!("{}", tr!("warning: {msg}", msg = e));
    }
    // Wspólne bazy (`fdm.*.common`) z pakietu `generic` w folderze wyjściowym.
    let mut generic = PresetLibrary::new();
    let generic_dir = out.join("generic");
    if !generic_dir.is_dir() {
        eprintln!(
            "{}",
            tr!(
                "warning: {dir} not found – presets will store full settings instead of differences from the common bases",
                dir = generic_dir.display()
            )
        );
    }
    generic.load_dir(&generic_dir, Origin::System);
    let mut roots = HashMap::new();
    for kind in [PresetType::Printer, PresetType::Filament, PresetType::Process] {
        if let Ok(flat) = generic.flatten(&format!("fdm.{kind}.common")) {
            roots.insert(kind, flat.settings.into_iter().map(|(k, v)| (k, v.raw)).collect());
        }
    }
    let opts_command = neutral_command(orca, prusa, vendors, package_version, source_name, no_covers, out);
    let opts = build::LibraryOptions {
        vendors: vendors.to_vec(),
        package_version: package_version.to_string(),
        source_name: source_name.to_string(),
        command: opts_command,
        cover_dirs: if no_covers { Vec::new() } else { orca.to_vec() },
        roots,
        ..Default::default()
    };
    let (packages, report) = build::build_library(&lib, Schema::builtin(), &opts);
    let mut total = (0, 0, 0, 0);
    for p in &packages {
        build::write_package(out, p)?;
        let s = &p.stats;
        println!(
            "{:<16} {:<24} printers {:>4}  models {:>3}  filaments {:>5}  processes {:>4}  covers {:>3}",
            p.id,
            format!("{} {}", s.source_vendor, s.source_version),
            s.printers,
            s.models,
            s.filaments,
            s.processes,
            s.covers
        );
        total.0 += s.printers;
        total.1 += s.models;
        total.2 += s.filaments;
        total.3 += s.processes;
    }
    for s in &report.skipped {
        println!("{}", tr!("skipped: {msg}", msg = s));
    }
    let mut unmapped: Vec<_> = report.unmapped.iter().collect();
    unmapped.sort_by(|a, b| b.1.cmp(a.1));
    println!(
        "{}",
        tr!(
            "no equivalent ({count}): {keys}",
            count = unmapped.len(),
            keys = unmapped.iter().map(|(k, n)| format!("{k} ({n})")).collect::<Vec<_>>().join(", ")
        )
    );
    println!(
        "{}",
        tr!(
            "{packages} packages: {printers} printers ({models} models), {filaments} filaments, {processes} processes in {secs} s",
            packages = packages.len(),
            printers = total.0,
            models = total.1,
            filaments = total.2,
            processes = total.3,
            secs = format!("{:.1}", start.elapsed().as_secs_f64())
        )
    );
    Ok(())
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn source_date_epoch() -> Option<u64> {
    std::env::var("SOURCE_DATE_EPOCH").ok()?.trim().parse().ok()
}

fn read_secret_key(path: &Path) -> Result<config::signing::SecretKey, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    config::signing::SecretKey::parse(&text)
}

/// Najbliższy folder nadrzędny z repozytorium Git (`.git`), jeśli jest.
fn git_repo_of(dir: &Path) -> Option<PathBuf> {
    let abs = std::path::absolute(dir).ok()?;
    abs.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf)
}

/// Tworzy parę kluczy w `out` (nie nadpisuje istniejących plików, nie w repozytorium Git).
fn keygen(out: &Path) -> Result<(PathBuf, PathBuf), String> {
    if let Some(repo) = git_repo_of(out) {
        return Err(tr!(
            "{dir} is inside the Git repository {repo} – keep the secret key outside any repository",
            dir = out.display(),
            repo = repo.display()
        ));
    }
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| e.to_string())?;
    let key = config::signing::SecretKey::from_seed(&seed);
    seed.fill(0);
    let (secret, public) = (out.join("plyline-update.key"), out.join("plyline-update.pub"));
    let write_new = |path: &Path, text: &str| -> Result<(), String> {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        f.write_all(text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
    };
    write_new(&secret, &key.to_file())?;
    write_new(&public, &(key.public().to_line("plyline preset updates") + "\n"))?;
    Ok((secret, public))
}

fn parse_kind(s: &str) -> Result<PresetType, String> {
    serde_json::from_value(serde_json::Value::String(s.to_string()))
        .map_err(|_| tr!("allowed: printer_model, printer, filament, process"))
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(code) = &cli.lang {
        if let Err(e) = set_language(code) {
            eprintln!("{}", tr!("warning: {msg}", msg = e));
        }
    }
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{}", tr!("error: {err}", err = e));
            ExitCode::FAILURE
        }
    }
}

/// Wczytuje `lang/<kod>.json` (katalog bieżący, potem katalog programu i jego nadrzędne)
/// i ustawia słownik komunikatów.
fn set_language(code: &str) -> Result<(), String> {
    if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(tr!("invalid language code `{code}`", code = code));
    }
    let name = format!("{code}.json");
    let mut dirs = vec![PathBuf::from("lang")];
    if let Some(exe_dir) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
        dirs.extend(exe_dir.ancestors().take(5).map(|d| d.join("lang")));
    }
    let Some(path) = dirs.iter().map(|d| d.join(&name)).find(|p| p.is_file()) else {
        if code == "en" {
            i18n::set_dictionary(None);
            return Ok(());
        }
        return Err(tr!("language file lang/{file} not found", file = name));
    };
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let serde_json::Value::Object(obj) = json else {
        return Err(tr!("{path}: not a JSON object", path = path.display()));
    };
    let map: HashMap<String, String> =
        obj.into_iter().filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string()))).collect();
    i18n::set_dictionary(Some(map));
    Ok(())
}

/// Czas etapów (`slice --timings`): przed silnikiem, etapy silnika (wcięte), po silniku.
fn print_timings(
    before: &[(String, std::time::Duration)],
    engine: &[(slicer::Stage, std::time::Duration)],
    after: &[(String, std::time::Duration)],
) {
    use slicer::Stage;
    let stage = |s: Stage| match s {
        Stage::Prepare => tr!("preparation"),
        Stage::Slice => tr!("mesh slicing"),
        Stage::Walls => tr!("perimeters"),
        Stage::Surfaces => tr!("surface classification"),
        Stage::Infill => tr!("infill and paths"),
        Stage::Supports => tr!("supports"),
        Stage::Ordering => tr!("skirt, prime tower, path order and travel"),
    };
    let mut rows: Vec<(String, std::time::Duration)> = before.to_vec();
    rows.extend(engine.iter().map(|(s, d)| (format!("  {}", stage(*s)), *d)));
    rows.extend(after.iter().cloned());
    let total: std::time::Duration = before.iter().chain(after).map(|r| r.1).sum();
    rows.push((tr!("total"), total));
    let w = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0) + 2;
    println!();
    println!("{}", tr!("Stage timings:"));
    for (label, d) in &rows {
        row(&format!("  {label}"), w + 2, format!("{:>9.1} ms", d.as_secs_f64() * 1000.0));
    }
}

/// Wczytuje model (STL, OBJ, 3MF, STEP) jako jedną siatkę: kilka obiektów pliku
/// zostaje razem, w położeniach z pliku. Ostrzeżenia konwersji idą na stderr.
fn load_model(file: &Path) -> Result<mesh::TriangleMesh, String> {
    let objects = load_objects(file)?;
    Ok(mesh::primitives::merge(objects.iter().map(|(_, m)| m)))
}

/// Obiekty pliku modelu (nazwa, siatka); błąd, gdy plik nie ma trójkątów.
fn load_objects(file: &Path) -> Result<Vec<(String, mesh::TriangleMesh)>, String> {
    let (objects, warnings) = mesh::load_with_warnings(file)?;
    for w in &warnings {
        eprintln!("{w}");
    }
    if objects.iter().all(|(_, m)| m.is_empty()) {
        return Err(tr!("the file contains no triangles"));
    }
    Ok(objects)
}

/// Wiersz „etykieta: wartość” z wyrównaniem wartości do kolumny.
/// Zapis G-code, z przetwarzaniem końcowym tylko po `--allow-post-process`.
fn write_gcode(path: &Path, text: &str, cfg: &ResolvedConfig, allow: bool) -> Result<(), String> {
    let mut pp = gcode::post_process::PostProcess::from_config(cfg);
    if !pp.is_empty() && !allow {
        eprintln!(
            "{}",
            tr!(
                "warning: the configuration has post-processing scripts – skipped (run them with --allow-post-process):\n{scripts}",
                scripts = pp.script_text()
            )
        );
        pp = gcode::post_process::PostProcess::default();
    }
    pp.export(text.as_bytes(), path)
}

fn row(label: &str, width: usize, value: impl std::fmt::Display) {
    println!("{:<width$}{value}", format!("{label}:"));
}

fn system_dir(cli: &Cli) -> PathBuf {
    cli.profiles
        .clone()
        .or_else(|| std::env::var_os("SLICER_PROFILES").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("profiles"))
}

fn load_library(cli: &Cli) -> Result<PresetLibrary, String> {
    let system = system_dir(cli);
    let mut lib = PresetLibrary::new();
    let mut diags = lib.load_dir(&system, Origin::System);
    if let Some(user) = &cli.user {
        diags.extend(lib.load_dir(user, Origin::User));
    }
    for d in &diags {
        eprintln!("{d}");
    }
    if lib.is_empty() {
        return Err(tr!("no presets in {dir}", dir = system.display()));
    }
    Ok(lib)
}

fn selection(
    printer: &str,
    filament: &[String],
    process: &Option<String>,
    set: &[String],
) -> Result<Selection, String> {
    let mut sel = Selection {
        printer: printer.to_string(),
        filaments: filament.to_vec(),
        process: process.clone(),
        user_layers: Vec::new(),
    };
    if !set.is_empty() {
        let mut values = IndexMap::new();
        for kv in set {
            let (k, v) = kv.split_once('=').ok_or_else(|| tr!("`{arg}`: expected KEY=VALUE", arg = kv))?;
            let v = serde_json::from_str(v).unwrap_or_else(|_| serde_json::Value::String(v.to_string()));
            values.insert(k.to_string(), v);
        }
        sel.user_layers.push(UserLayer { label: "--set".into(), values, extruder: None });
    }
    Ok(sel)
}

fn layer_label(layer: &Layer) -> String {
    match layer {
        Layer::Default => tr!("default"),
        Layer::Printer => tr!("printer"),
        Layer::Filament(i) => tr!("filament #{n}", n = i),
        Layer::FilamentOverride(i) => tr!("filament #{n} (override)", n = i),
        Layer::Process => tr!("process"),
        Layer::User(i) => tr!("user #{n}", n = i),
    }
}

fn run(cli: Cli) -> Result<ExitCode, String> {
    let schema = Schema::builtin();
    match &cli.cmd {
        Cmd::Import(cmd) => {
            use profiles_io::orca;
            let (lib, printer, file, library, out) = match cmd {
                ImportCmd::Orca { printer, orca_system, orca_user, file, library, out } => {
                    let (mut sys, mut usr) = orca::default_locations();
                    if !orca_system.is_empty() {
                        sys = orca_system.clone();
                        usr = None;
                    }
                    if orca_user.is_some() {
                        usr = orca_user.clone();
                    }
                    let mut lib = orca::OrcaLibrary::load(&sys, usr.as_deref());
                    lib.load_files(file);
                    (lib, printer, file, *library, out)
                }
                ImportCmd::Prusa { printer, prusa_system, prusa_data, file, out } => {
                    let (mut sys, mut data) = orca::prusa::default_locations();
                    if !prusa_system.is_empty() {
                        sys = prusa_system.clone();
                        data = None;
                    }
                    if prusa_data.is_some() {
                        data = prusa_data.clone();
                    }
                    let mut lib = orca::OrcaLibrary::default();
                    lib.load_prusa(&sys, data.as_deref());
                    lib.load_files(file);
                    (lib, printer, file, false, out)
                }
            };
            for e in &lib.errors {
                eprintln!("{}", tr!("warning: {msg}", msg = e));
            }
            if lib.is_empty() {
                return Err(tr!("no profiles found (give a profile directory or a file)"));
            }
            if printer.is_empty() && file.is_empty() {
                for u in lib.user_presets() {
                    println!("* {:?}: {} | {}", u.kind, u.name, u.source);
                }
                for p in lib.printers() {
                    let nozzle = tr!("nozzle {size}", size = p.nozzle);
                    println!("{}{} | {} | {nozzle}", if p.user { "* " } else { "" }, p.name, p.vendor);
                }
                return Ok(ExitCode::SUCCESS);
            }
            let opts = orca::ImportOptions {
                printers: printer.clone(),
                include_library: library,
                selected_filaments: orca::selected_filaments(),
                // Z plików: wszystkie zawarte w nich filamenty i procesy.
                user_presets: (!file.is_empty()).then(|| {
                    lib.user_presets()
                        .into_iter()
                        .filter(|u| u.from_file)
                        .map(|u| orca::PresetRef { kind: u.kind, name: u.name, app: None })
                        .collect()
                }),
            };
            let r = orca::import(&lib, Schema::builtin(), &opts, &Default::default());
            let rep = &r.report;
            println!(
                "{}",
                tr!(
                    "printers: {printers}, filaments: {filaments}, processes: {processes}",
                    printers = rep.printers,
                    filaments = rep.filaments,
                    processes = rep.processes
                )
            );
            for e in &rep.errors {
                eprintln!("{}", tr!("error: {err}", err = e));
            }
            for w in rep.warnings.iter().take(40) {
                println!("{}", tr!("note: {msg}", msg = w));
            }
            let mut unmapped: Vec<_> = rep.unmapped.iter().collect();
            unmapped.sort_by(|a, b| b.1.cmp(a.1));
            println!(
                "{}",
                tr!(
                    "no equivalent ({count}): {keys}",
                    count = unmapped.len(),
                    keys = unmapped.iter().take(30).map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(", ")
                )
            );
            if let Some(dir) = out.clone().or_else(|| cli.user.clone()) {
                for p in &r.presets {
                    config::write_preset(&dir, p).map_err(|e| format!("{}: {e}", dir.display()))?;
                }
                println!(
                    "{}",
                    trn!(r.presets.len(), "saved {n} preset to {dir}|saved {n} presets to {dir}", dir = dir.display())
                );
            }
            if !rep.errors.is_empty() {
                return Ok(ExitCode::FAILURE);
            }
        }
        Cmd::Schema => {
            let defs: Vec<_> = schema.iter().collect();
            println!("{}", serde_json::to_string_pretty(&defs).map_err(|e| e.to_string())?);
        }
        Cmd::Mesh { file } => {
            let mesh = load_model(file)?;
            let bb = mesh.bounding_box().expect("non-empty mesh");
            let s = mesh.stats();
            let size = bb.size();
            let labels = [
                tr!("file"),
                tr!("triangles"),
                tr!("vertices"),
                tr!("size"),
                tr!("volume"),
                tr!("surface area"),
                tr!("mesh"),
            ];
            let w = labels.iter().map(|l| l.chars().count()).max().unwrap_or(0) + 2;
            row(&labels[0], w, file.display());
            row(&labels[1], w, s.triangles);
            row(&labels[2], w, s.vertices);
            row(&labels[3], w, format!("{:.2} × {:.2} × {:.2} mm", size.x, size.y, size.z));
            row(&labels[4], w, format!("{:.2} cm³", mesh.volume() / 1000.0));
            row(&labels[5], w, format!("{:.2} cm²", mesh.surface_area() / 100.0));
            if s.is_watertight() && s.degenerate == 0 {
                row(&labels[6], w, tr!("watertight"));
            } else {
                row(
                    &labels[6],
                    w,
                    tr!(
                        "PROBLEMS – open edges: {open}, non-manifold: {nonmanifold}, flipped: {flipped}, degenerate triangles: {degenerate}",
                        open = s.open_edges,
                        nonmanifold = s.non_manifold_edges,
                        flipped = s.flipped_edges,
                        degenerate = s.degenerate
                    ),
                );
            }
        }
        Cmd::Slice { file, printer, filament, process, set, output, keep_position, timings, allow_post_process } => {
            let lib = load_library(&cli)?;
            let sel = selection(printer, filament, process, set)?;
            let cfg = resolve(&lib, schema, &sel).map_err(|e| e.to_string())?;
            for d in &cfg.diagnostics {
                eprintln!("{d}");
            }
            if cfg.has_errors() {
                return Err(tr!("configuration contains errors"));
            }
            let t_load = std::time::Instant::now();
            let mut parts = load_objects(file)?;
            let mut mesh = mesh::primitives::merge(parts.iter().map(|(_, m)| m));
            if !keep_position {
                let bx = cfg.f64("bed_size_x").unwrap_or(0.0);
                let by = cfg.f64("bed_size_y").unwrap_or(0.0);
                let center = cfg.get("bed_origin").and_then(|v| v.as_str().map(|s| s == "center")).unwrap_or(false);
                let before = mesh.bounding_box().map(|b| b.min);
                mesh.place_on_bed(if center { (0.0, 0.0) } else { (bx / 2.0, by / 2.0) });
                // Obiekty przesunięte razem z całym modelem.
                if let (Some(a), Some(b)) = (before, mesh.bounding_box().map(|b| b.min)) {
                    for (_, m) in &mut parts {
                        m.translate(b - a);
                    }
                }
            }
            // Druk po obiekcie: obiekty pliku (np. 3MF) cięte osobno, każdy na stole.
            let sequential = cfg.get("print_sequence").and_then(|v| v.as_str().map(|s| s == "by_object")) == Some(true)
                && parts.iter().filter(|(_, m)| !m.is_empty()).count() > 1;
            let load_time = t_load.elapsed();
            let t0 = std::time::Instant::now();
            let result = if sequential {
                for (_, m) in &mut parts {
                    if let Some(bb) = m.bounding_box() {
                        m.translate(core_geom::Vec3::new(0.0, 0.0, -bb.min.z));
                    }
                }
                // Miniatura i obrysy obiektów z obiektami na stole.
                mesh = mesh::primitives::merge(parts.iter().map(|(_, m)| m));
                let objs: Vec<slicer::SliceObject> = parts
                    .iter()
                    .map(|(_, m)| slicer::SliceObject {
                        mesh: m,
                        config: None,
                        ranges: vec![],
                        paint: None,
                        layer_profile: None,
                    })
                    .collect();
                let names: Vec<&str> = parts.iter().map(|(n, _)| n.as_str()).collect();
                slicer::slice_named_with_progress(&objs, &names, &cfg, &|_, _| {})
            } else {
                slicer::slice(&mesh, &cfg)
            }
            .map_err(|e| e.to_string())?;
            let engine_time = t0.elapsed();
            let name = |id: &Option<String>| {
                id.as_ref().and_then(|i| lib.get(i)).map(|p| p.file.name.clone()).unwrap_or_default()
            };
            let job = gcode::JobInfo {
                printer: name(&Some(printer.clone())),
                filament: name(&filament.first().cloned()),
                process: name(process),
                objects: if sequential {
                    parts.iter().map(|(n, m)| gcode::objects::ObjectInfo::from_mesh(n, m)).collect()
                } else {
                    vec![gcode::objects::ObjectInfo::from_mesh(
                        &file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                        &mesh,
                    )]
                },
                mesh: Some(std::sync::Arc::new(mesh)),
                layer_actions: Vec::new(),
            };
            gcode::validate(&result, &cfg, &job)?;
            let t_gen = std::time::Instant::now();
            let out = gcode::generate(&result, &cfg, &job).checked()?;
            let gen_time = t_gen.elapsed();
            let elapsed = t0.elapsed();
            let path = output.clone().unwrap_or_else(|| file.with_extension("gcode"));
            let t_write = std::time::Instant::now();
            write_gcode(&path, &out.text, &cfg, *allow_post_process)?;
            let write_time = t_write.elapsed();
            for w in result.warnings.iter().chain(&out.warnings) {
                eprintln!("{}", tr!("warning: {msg}", msg = w));
            }
            let s = &out.stats;
            let ex: Vec<String> =
                (1..=s.extruders.len()).map(|i| format!("  {}", tr!("filament {n}", n = i))).collect();
            let labels = [
                tr!("saved"),
                tr!("layers"),
                tr!("print time"),
                tr!("filament"),
                tr!("filament changes"),
                tr!("cost"),
                tr!("slicing time"),
            ];
            let w = labels.iter().chain(&ex).map(|l| l.chars().count()).max().unwrap_or(0) + 2;
            row(&labels[0], w, path.display());
            row(&labels[1], w, s.layers);
            row(
                &labels[2],
                w,
                tr!(
                    "{time} (travel and retractions: {travel})",
                    time = gcode::format_time(s.time_s),
                    travel = gcode::format_time(s.travel_s)
                ),
            );
            row(
                &labels[3],
                w,
                format!("{:.2} m, {:.1} g, {:.2} cm³", s.filament_mm / 1000.0, s.filament_g, s.filament_cm3),
            );
            for (label, e) in ex.iter().zip(&s.extruders) {
                row(label, w, format!("{:.2} m, {:.1} g", e.filament_mm / 1000.0, e.filament_g));
            }
            if s.tool_changes > 0 {
                row(&labels[4], w, s.tool_changes);
            }
            if s.cost > 0.0 {
                row(&labels[5], w, format!("{:.2}", s.cost));
            }
            row(&labels[6], w, format!("{:.2} s", elapsed.as_secs_f64()));
            if *timings {
                print_timings(
                    &[(tr!("loading the model"), load_time), (tr!("slicing engine"), engine_time)],
                    &result.timings,
                    &[(tr!("G-code generation"), gen_time), (tr!("writing the file"), write_time)],
                );
            }
        }
        Cmd::Calib { kind, start, end, step, printer, filament, process, set, output, stl, allow_post_process } => {
            use slicer::calib::{CalibKind, CalibRequest};
            let kind = match kind.as_str() {
                "temperature" | "temp" => CalibKind::Temperature,
                "flow" => CalibKind::Flow,
                "pa" | "pressure_advance" => CalibKind::PressureAdvance,
                "retraction" => CalibKind::Retraction,
                k => return Err(tr!("unknown calibration `{kind}` (temperature, flow, pa, retraction)", kind = k)),
            };
            let c = slicer::calib::generate(&CalibRequest { kind, start: *start, end: *end, step: *step })?;
            let lib = load_library(&cli)?;
            let resolve_with =
                |extra: &[&serde_json::Map<String, serde_json::Value>]| -> Result<ResolvedConfig, String> {
                    let mut sel = selection(printer, filament, process, set)?;
                    for (i, e) in extra.iter().enumerate() {
                        if !e.is_empty() {
                            let values = e.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                            sel.user_layers.push(UserLayer {
                                label: tr!("calibration {n}", n = i),
                                values,
                                extruder: None,
                            });
                        }
                    }
                    let cfg = resolve(&lib, schema, &sel).map_err(|e| e.to_string())?;
                    if cfg.has_errors() {
                        let msgs: Vec<String> = cfg.diagnostics.iter().map(|d| d.to_string()).collect();
                        return Err(msgs.join("; "));
                    }
                    Ok(cfg)
                };
            let cfg = resolve_with(&[])?;
            let bx = cfg.f64("bed_size_x").unwrap_or(0.0);
            let by = cfg.f64("bed_size_y").unwrap_or(0.0);
            let centered = cfg.get("bed_origin").and_then(|v| v.as_str().map(|s| s == "center")).unwrap_or(false);
            let (cx, cy) = if centered { (0.0, 0.0) } else { (bx / 2.0, by / 2.0) };
            // Kilka obiektów (test przepływu): siatka co 25 mm wokół środka stołu.
            let n = c.objects.len();
            let cols = (n as f64).sqrt().ceil() as usize;
            let rows = n.div_ceil(cols);
            let mut meshes = Vec::new();
            let mut cfgs = Vec::new();
            for (i, o) in c.objects.iter().enumerate() {
                let (col, row) = (i % cols, i / cols);
                let mut m = o.mesh.clone();
                m.translate(core_geom::Vec3::new(
                    cx + (col as f64 - (cols - 1) as f64 / 2.0) * 25.0,
                    cy + (row as f64 - (rows - 1) as f64 / 2.0) * 25.0,
                    0.0,
                ));
                let oc = if o.changes.is_empty() { None } else { Some(resolve_with(&[&o.changes])?) };
                let rc: Vec<ResolvedConfig> =
                    o.ranges.iter().map(|r| resolve_with(&[&o.changes, &r.changes])).collect::<Result<_, _>>()?;
                meshes.push(m);
                cfgs.push((oc, rc));
            }
            let objs: Vec<slicer::SliceObject> = c
                .objects
                .iter()
                .zip(&meshes)
                .zip(&cfgs)
                .map(|((o, m), (oc, rc))| slicer::SliceObject {
                    mesh: m,
                    config: oc.as_ref(),
                    ranges: o
                        .ranges
                        .iter()
                        .zip(rc)
                        .map(|(r, cfg)| slicer::HeightRange { from_z: r.from_z, to_z: r.to_z, config: cfg })
                        .collect(),
                    paint: None,
                    layer_profile: None,
                })
                .collect();
            let result = slicer::slice_objects(&objs, &cfg).map_err(|e| e.to_string())?;
            let job = gcode::JobInfo {
                objects: c
                    .objects
                    .iter()
                    .zip(&meshes)
                    .map(|(o, m)| gcode::objects::ObjectInfo::from_mesh(&o.name, m))
                    .collect(),
                ..Default::default()
            };
            gcode::validate(&result, &cfg, &job)?;
            let out = gcode::generate(&result, &cfg, &job).checked()?;
            write_gcode(output, &out.text, &cfg, *allow_post_process)?;
            if let Some(p) = stl {
                let mut all = mesh::TriangleMesh::default();
                for m in &meshes {
                    let base = all.vertices.len() as u32;
                    all.vertices.extend(&m.vertices);
                    all.triangles.extend(m.triangles.iter().map(|t| t.map(|i| i + base)));
                }
                std::fs::write(p, mesh::stl::write_binary(&all)).map_err(|e| format!("{}: {e}", p.display()))?;
            }
            for w in result.warnings.iter().chain(&out.warnings) {
                eprintln!("{}", tr!("warning: {msg}", msg = w));
            }
            println!(
                "{}",
                trn!(
                    out.stats.layers,
                    "saved: {path} ({n} layer, {time})|saved: {path} ({n} layers, {time})",
                    path = output.display(),
                    time = gcode::format_time(out.stats.time_s)
                )
            );
            println!("{}", c.instructions);
            for s in &c.steps {
                println!("  {} – {}", s.value, s.place);
            }
        }
        Cmd::Presets(PresetsCmd::List { kind, all }) => {
            let lib = load_library(&cli)?;
            let mut items: Vec<_> = lib
                .iter()
                .filter(|p| kind.is_none_or(|k| p.file.kind == k))
                .filter(|p| *all || p.file.instantiable)
                .collect();
            items.sort_by(|a, b| (a.file.kind, &a.file.name).cmp(&(b.file.kind, &b.file.name)));
            for p in items {
                let base = if p.file.instantiable { String::new() } else { format!(" ({})", tr!("base preset")) };
                println!("{:<13} {:<45} {}{base}", p.file.kind.to_string(), p.file.id, p.file.name);
            }
        }
        Cmd::Presets(PresetsCmd::Validate { strict }) => {
            let lib = load_library(&cli)?;
            let diags = lib.validate(schema);
            for d in &diags {
                println!("{d}");
            }
            let errors = diags.iter().filter(|d| d.severity == Severity::Error).count();
            let warnings = diags.len() - errors;
            println!(
                "{}",
                trn!(
                    lib.len(),
                    "{n} preset, errors: {errors}, warnings: {warnings}|{n} presets, errors: {errors}, warnings: {warnings}",
                    errors = errors,
                    warnings = warnings
                )
            );
            if errors > 0 || (*strict && warnings > 0) {
                return Ok(ExitCode::FAILURE);
            }
        }
        Cmd::Presets(PresetsCmd::Compatible { printer }) => {
            let lib = load_library(&cli)?;
            for kind in [PresetType::Filament, PresetType::Process] {
                println!("{kind}:");
                for p in lib.compatible_presets(schema, kind, printer) {
                    println!("  {:<45} {}", p.file.id, p.file.name);
                }
            }
        }
        Cmd::Presets(PresetsCmd::BuildLibrary {
            orca,
            prusa,
            vendor,
            package_version,
            source_name,
            no_covers,
            out,
        }) => {
            build_library(orca, prusa, vendor, package_version, source_name, *no_covers, out)?;
        }
        Cmd::Presets(PresetsCmd::Keygen { out }) => {
            let (secret, public) = keygen(out)?;
            println!("{}", tr!("secret key: {path}", path = secret.display()));
            println!("{}", tr!("public key: {path}", path = public.display()));
            println!(
                "{}",
                tr!(
                    "Add the public key line to profiles/update-keys.pub and store the secret key file's text as the PLYLINE_UPDATE_KEY secret. Never commit the secret key."
                )
            );
        }
        Cmd::Presets(PresetsCmd::Bundle { out, base_url, sign_key, generated }) => {
            let lib = load_library(&cli)?;
            let errors: Vec<_> = lib.validate(schema).into_iter().filter(|d| d.severity == Severity::Error).collect();
            if !errors.is_empty() {
                for d in &errors {
                    eprintln!("{d}");
                }
                return Ok(ExitCode::FAILURE);
            }
            let key = match sign_key {
                Some(path) => Some(read_secret_key(path)?),
                None => match std::env::var("PLYLINE_UPDATE_KEY") {
                    Ok(text) if !text.trim().is_empty() => Some(config::signing::SecretKey::parse(&text)?),
                    _ => None,
                },
            };
            let generated = generated.or_else(source_date_epoch).unwrap_or_else(now_secs);
            let index = config::bundles::build_bundles(&system_dir(&cli), out, base_url.as_deref(), generated)?;
            for e in &index.vendors {
                println!("{:<12} {:<10} {:>9} B  {}", e.id, e.version, e.size, e.url);
            }
            if let Some(c) = &index.catalog {
                println!("{:<12} {:<10} {:>9} B  {}", tr!("catalog"), "", c.size, c.url);
            }
            println!("{}", out.join(config::bundles::INDEX_FILE).display());
            match key {
                Some(key) => {
                    let sig = config::bundles::sign_index_file(out, &key)?;
                    println!("{}", tr!("signed with key {id}: {path}", id = key.public().id, path = sig.display()));
                }
                None => eprintln!("{}", tr!("warning: the index is not signed (no --sign-key or PLYLINE_UPDATE_KEY)")),
            }
        }
        Cmd::Presets(PresetsCmd::Show { id }) => {
            let lib = load_library(&cli)?;
            let flat = lib.flatten(id).map_err(|e| e.to_string())?;
            println!("{} ({}) – {}", flat.id, flat.kind, flat.name);
            let labels = [tr!("chain"), tr!("tags"), tr!("compatible with")];
            let w = labels.iter().map(|l| l.chars().count()).max().unwrap_or(0) + 2;
            row(&labels[0], w, flat.chain.join(" → "));
            if !flat.tags.is_empty() {
                row(&labels[1], w, flat.tags.join(", "));
            }
            if let Some(c) = &flat.compatible {
                row(&labels[2], w, c);
            }
            for (k, d) in &flat.settings {
                println!("  {k:<38} = {:<20} ({})", d.raw.to_string(), d.defined_in);
            }
            for (k, d) in &flat.overrides {
                println!("  override {k:<29} = {:<20} ({})", d.raw.to_string(), d.defined_in);
            }
        }
        Cmd::Config { printer, filament, process, set, all, json } => {
            let lib = load_library(&cli)?;
            let sel = selection(printer, filament, process, set)?;
            let cfg = resolve(&lib, schema, &sel).map_err(|e| e.to_string())?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?);
            } else {
                println!("{}", tr!("extruders: {n}", n = cfg.extruders));
                for (key, entry) in &cfg.entries {
                    let items = match entry {
                        Entry::Global(r) => vec![r],
                        Entry::PerExtruder(rs) => rs.iter().collect(),
                    };
                    if !all && items.iter().all(|r| r.source.layer == Layer::Default) {
                        continue;
                    }
                    for (i, r) in items.iter().enumerate() {
                        let name = if items.len() > 1 { format!("{key}[{i}]") } else { key.clone() };
                        let mut value = r.value.to_string().replace('\n', "\\n");
                        if value.chars().count() > 40 {
                            value = value.chars().take(37).collect::<String>() + "...";
                        }
                        let from = match &r.source.preset {
                            Some(p) => format!("{} ← {p}", layer_label(&r.source.layer)),
                            None => layer_label(&r.source.layer),
                        };
                        let formula = r.formula.as_ref().map(|f| format!("  [={f}]")).unwrap_or_default();
                        println!("  {name:<38} = {value:<40} {from}{formula}");
                    }
                }
            }
            for d in &cfg.diagnostics {
                eprintln!("{d}");
            }
            if cfg.has_errors() {
                return Ok(ExitCode::FAILURE);
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
