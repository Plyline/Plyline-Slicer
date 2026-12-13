// SPDX-License-Identifier: AGPL-3.0-or-later
//! `slicer-cli` – operacje na presetach i modelach z wiersza poleceń.

use clap::{Parser, Subcommand};
use config::{Entry, Layer, Origin, PresetLibrary, PresetType, Schema, Selection, Severity, UserLayer, resolve};
use indexmap::IndexMap;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "slicer-cli", version, about = "Slicer FDM – narzędzie wiersza poleceń")]
struct Cli {
    /// Katalog presetów systemowych (domyślnie `profiles` lub $SLICER_PROFILES).
    #[arg(long, global = true)]
    profiles: Option<PathBuf>,
    /// Katalog presetów użytkownika.
    #[arg(long, global = true)]
    user: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Operacje na presetach.
    #[command(subcommand)]
    Presets(PresetsCmd),
    /// Rozwiązana konfiguracja dla wyboru drukarka + filamenty + proces.
    Config {
        #[arg(long)]
        printer: String,
        /// Filament dla kolejnych ekstruderów (można podać kilka razy).
        #[arg(long)]
        filament: Vec<String>,
        #[arg(long)]
        process: Option<String>,
        /// Nadpisanie `klucz=wartość` (wartość jako JSON, np. 0.2, true, "napis", "=formuła").
        #[arg(long = "set", value_name = "KLUCZ=WARTOŚĆ")]
        set: Vec<String>,
        /// Pokaż też wartości domyślne ze schematu.
        #[arg(long)]
        all: bool,
        /// Wynik jako JSON.
        #[arg(long)]
        json: bool,
    },
    /// Informacje o modelu (STL).
    Mesh { file: PathBuf },
    /// Schemat ustawień jako JSON.
    Schema,
}

#[derive(Subcommand)]
enum PresetsCmd {
    /// Lista presetów.
    List {
        #[arg(long, value_parser = parse_kind)]
        kind: Option<PresetType>,
        /// Pokaż też presety bazowe (instantiable = false).
        #[arg(long)]
        all: bool,
    },
    /// Walidacja wszystkich presetów (kod wyjścia 1 przy błędach).
    Validate {
        /// Ostrzeżenia też kończą się kodem 1.
        #[arg(long)]
        strict: bool,
    },
    /// Filamenty i procesy pasujące do drukarki.
    Compatible {
        #[arg(long)]
        printer: String,
    },
    /// Pokaż preset po rozwinięciu dziedziczenia.
    Show { id: String },
}

fn parse_kind(s: &str) -> Result<PresetType, String> {
    serde_json::from_value(serde_json::Value::String(s.to_string()))
        .map_err(|_| "dozwolone: printer_model, printer, filament, process".to_string())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("błąd: {e}");
            ExitCode::FAILURE
        }
    }
}

fn load_library(cli: &Cli) -> Result<PresetLibrary, String> {
    let system = cli
        .profiles
        .clone()
        .or_else(|| std::env::var_os("SLICER_PROFILES").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("profiles"));
    let mut lib = PresetLibrary::new();
    let mut diags = lib.load_dir(&system, Origin::System);
    if let Some(user) = &cli.user {
        diags.extend(lib.load_dir(user, Origin::User));
    }
    for d in &diags {
        eprintln!("{d}");
    }
    if lib.is_empty() {
        return Err(format!("brak presetów w {}", system.display()));
    }
    Ok(lib)
}

fn layer_label(layer: &Layer) -> String {
    match layer {
        Layer::Default => "domyślne".into(),
        Layer::Printer => "drukarka".into(),
        Layer::Filament(i) => format!("filament #{i}"),
        Layer::FilamentOverride(i) => format!("filament #{i} (override)"),
        Layer::Process => "proces".into(),
        Layer::User(i) => format!("użytkownik #{i}"),
    }
}

fn run(cli: Cli) -> Result<ExitCode, String> {
    let schema = Schema::builtin();
    match &cli.cmd {
        Cmd::Schema => {
            let defs: Vec<_> = schema.iter().collect();
            println!("{}", serde_json::to_string_pretty(&defs).map_err(|e| e.to_string())?);
        }
        Cmd::Mesh { file } => {
            let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
            let mesh = mesh::stl::parse(&bytes).map_err(|e| e.to_string())?;
            let bb = mesh.bounding_box().expect("niepusta siatka");
            let s = mesh.stats();
            let size = bb.size();
            println!("plik:        {}", file.display());
            println!("trójkąty:    {}", s.triangles);
            println!("wierzchołki: {}", s.vertices);
            println!("wymiary:     {:.2} × {:.2} × {:.2} mm", size.x, size.y, size.z);
            println!("objętość:    {:.2} cm³", mesh.volume() / 1000.0);
            println!("powierzchnia:{:.2} cm²", mesh.surface_area() / 100.0);
            if s.is_watertight() && s.degenerate == 0 {
                println!("siatka:      szczelna");
            } else {
                println!(
                    "siatka:      PROBLEMY – otwarte krawędzie: {}, niemanifoldowe: {}, odwrócone: {}, zdegenerowane trójkąty: {}",
                    s.open_edges, s.non_manifold_edges, s.flipped_edges, s.degenerate
                );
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
                let base = if p.file.instantiable { "" } else { " (bazowy)" };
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
            println!("{} presetów, błędy: {errors}, ostrzeżenia: {warnings}", lib.len());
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
        Cmd::Presets(PresetsCmd::Show { id }) => {
            let lib = load_library(&cli)?;
            let flat = lib.flatten(id).map_err(|e| e.to_string())?;
            println!("{} ({}) – {}", flat.id, flat.kind, flat.name);
            println!("łańcuch:   {}", flat.chain.join(" → "));
            if !flat.tags.is_empty() {
                println!("tagi:      {}", flat.tags.join(", "));
            }
            if let Some(c) = &flat.compatible {
                println!("pasuje do: {c}");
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
            let mut sel = Selection {
                printer: printer.clone(),
                filaments: filament.clone(),
                process: process.clone(),
                user_layers: Vec::new(),
            };
            if !set.is_empty() {
                let mut values = IndexMap::new();
                for kv in set {
                    let (k, v) = kv.split_once('=').ok_or_else(|| format!("`{kv}`: oczekiwano KLUCZ=WARTOŚĆ"))?;
                    let v = serde_json::from_str(v).unwrap_or_else(|_| serde_json::Value::String(v.to_string()));
                    values.insert(k.to_string(), v);
                }
                sel.user_layers.push(UserLayer { label: "--set".into(), values });
            }
            let cfg = resolve(&lib, schema, &sel).map_err(|e| e.to_string())?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?);
            } else {
                println!("ekstrudery: {}", cfg.extruders);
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
