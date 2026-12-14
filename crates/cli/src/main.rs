// SPDX-License-Identifier: AGPL-3.0-or-later
//! `slicer-cli` – operacje na presetach i modelach z wiersza poleceń.

use clap::{Parser, Subcommand};
use config::{
    Entry, Layer, Origin, PresetLibrary, PresetType, ResolvedConfig, Schema, Selection, Severity, UserLayer, resolve,
};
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
    /// Cięcie modelu STL do G-code.
    Slice {
        file: PathBuf,
        #[arg(long)]
        printer: String,
        /// Filament dla kolejnych ekstruderów (można podać kilka razy).
        #[arg(long)]
        filament: Vec<String>,
        #[arg(long)]
        process: Option<String>,
        /// Nadpisanie `klucz=wartość` (jak w `config`).
        #[arg(long = "set", value_name = "KLUCZ=WARTOŚĆ")]
        set: Vec<String>,
        /// Plik wynikowy (domyślnie obok modelu, z rozszerzeniem .gcode).
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Nie centruj modelu na stole (użyj współrzędnych z pliku).
        #[arg(long)]
        keep_position: bool,
    },
    /// Model kalibracyjny pocięty od razu do G-code (zakresy wysokości jak w aplikacji).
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
        #[arg(long = "set", value_name = "KLUCZ=WARTOŚĆ")]
        set: Vec<String>,
        /// Plik G-code.
        #[arg(short, long)]
        output: PathBuf,
        /// Zapisz też siatkę (STL) – bez zakresów wysokości.
        #[arg(long)]
        stl: Option<PathBuf>,
    },
    /// Schemat ustawień jako JSON.
    Schema,
    /// Import presetów z innych slicerów.
    #[command(subcommand)]
    Import(ImportCmd),
}

#[derive(Subcommand)]
enum ImportCmd {
    /// OrcaSlicer: drukarka z pasującymi filamentami i procesami.
    Orca {
        /// Nazwa drukarki w Orca (można podać kilka razy). Bez niej – lista drukarek.
        #[arg(long)]
        printer: Vec<String>,
        /// Katalog profili systemowych Orca (pliki .opc lub katalogi producentów); można kilka.
        /// Domyślnie instalacja i dane OrcaSlicera w systemie.
        #[arg(long = "orca-system")]
        orca_system: Vec<PathBuf>,
        /// Katalog presetów użytkownika Orca (`…/OrcaSlicer/user`).
        #[arg(long = "orca-user")]
        orca_user: Option<PathBuf>,
        /// Plik wyeksportowany z Orca (.json, .orca_printer, .orca_filament, .zip); można kilka.
        /// Zawarte w nim filamenty i procesy są importowane w całości.
        #[arg(long)]
        file: Vec<PathBuf>,
        /// Cała biblioteka filamentów Orca (domyślnie tylko filamenty włączone w Orca).
        #[arg(long)]
        library: bool,
        /// Katalog zapisu (domyślnie katalog `--user`); bez niego tylko podsumowanie.
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// PrusaSlicer: drukarka z pasującymi filamentami i procesami.
    Prusa {
        /// Nazwa drukarki w PrusaSlicerze (można podać kilka razy). Bez niej – lista drukarek.
        #[arg(long)]
        printer: Vec<String>,
        /// Katalog paczek producentów (`*.ini`, także repozytorium `<producent>/<wersja>.ini`);
        /// można kilka. Domyślnie instalacja i dane PrusaSlicera w systemie.
        #[arg(long = "prusa-system")]
        prusa_system: Vec<PathBuf>,
        /// Katalog danych PrusaSlicera z presetami użytkownika (`…/PrusaSlicer`).
        #[arg(long = "prusa-data")]
        prusa_data: Option<PathBuf>,
        /// Plik .ini z PrusaSlicera (preset, paczka konfiguracji, pełna konfiguracja); można kilka.
        #[arg(long)]
        file: Vec<PathBuf>,
        /// Katalog zapisu (domyślnie katalog `--user`); bez niego tylko podsumowanie.
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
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
            let (k, v) = kv.split_once('=').ok_or_else(|| format!("`{kv}`: oczekiwano KLUCZ=WARTOŚĆ"))?;
            let v = serde_json::from_str(v).unwrap_or_else(|_| serde_json::Value::String(v.to_string()));
            values.insert(k.to_string(), v);
        }
        sel.user_layers.push(UserLayer { label: "--set".into(), values, extruder: None });
    }
    Ok(sel)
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
                eprintln!("ostrzeżenie: {e}");
            }
            if lib.is_empty() {
                return Err("nie znaleziono profili (podaj katalog profili albo plik)".into());
            }
            if printer.is_empty() && file.is_empty() {
                for u in lib.user_presets() {
                    println!("* {:?}: {} | {}", u.kind, u.name, u.source);
                }
                for p in lib.printers() {
                    println!("{}{} | {} | dysza {}", if p.user { "* " } else { "" }, p.name, p.vendor, p.nozzle);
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
                        .filter(|u| u.source.starts_with("Plik: "))
                        .map(|u| orca::PresetRef { kind: u.kind, name: u.name })
                        .collect()
                }),
            };
            let r = orca::import(&lib, Schema::builtin(), &opts, &Default::default());
            let rep = &r.report;
            println!("drukarki: {}, filamenty: {}, procesy: {}", rep.printers, rep.filaments, rep.processes);
            for e in &rep.errors {
                eprintln!("błąd: {e}");
            }
            for w in rep.warnings.iter().take(40) {
                println!("uwaga: {w}");
            }
            let mut unmapped: Vec<_> = rep.unmapped.iter().collect();
            unmapped.sort_by(|a, b| b.1.cmp(a.1));
            println!(
                "bez odpowiednika ({}): {}",
                unmapped.len(),
                unmapped.iter().take(30).map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(", ")
            );
            if let Some(dir) = out.clone().or_else(|| cli.user.clone()) {
                for p in &r.presets {
                    config::write_preset(&dir, p).map_err(|e| format!("{}: {e}", dir.display()))?;
                }
                println!("zapisano {} presetów w {}", r.presets.len(), dir.display());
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
        Cmd::Slice { file, printer, filament, process, set, output, keep_position } => {
            let lib = load_library(&cli)?;
            let sel = selection(printer, filament, process, set)?;
            let cfg = resolve(&lib, schema, &sel).map_err(|e| e.to_string())?;
            for d in &cfg.diagnostics {
                eprintln!("{d}");
            }
            if cfg.has_errors() {
                return Err("konfiguracja zawiera błędy".into());
            }
            let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
            let mut mesh = mesh::stl::parse(&bytes).map_err(|e| e.to_string())?;
            if !keep_position {
                let bx = cfg.f64("bed_size_x").unwrap_or(0.0);
                let by = cfg.f64("bed_size_y").unwrap_or(0.0);
                let center = cfg.get("bed_origin").and_then(|v| v.as_str().map(|s| s == "center")).unwrap_or(false);
                mesh.place_on_bed(if center { (0.0, 0.0) } else { (bx / 2.0, by / 2.0) });
            }
            let t0 = std::time::Instant::now();
            let result = slicer::slice(&mesh, &cfg).map_err(|e| e.to_string())?;
            let name = |id: &Option<String>| {
                id.as_ref().and_then(|i| lib.get(i)).map(|p| p.file.name.clone()).unwrap_or_default()
            };
            let job = gcode::JobInfo {
                printer: name(&Some(printer.clone())),
                filament: name(&filament.first().cloned()),
                process: name(process),
                objects: vec![gcode::objects::ObjectInfo::from_mesh(
                    &file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    &mesh,
                )],
                mesh: Some(std::sync::Arc::new(mesh)),
            };
            let out = gcode::generate(&result, &cfg, &job);
            let elapsed = t0.elapsed();
            let path = output.clone().unwrap_or_else(|| file.with_extension("gcode"));
            std::fs::write(&path, &out.text).map_err(|e| format!("{}: {e}", path.display()))?;
            for w in result.warnings.iter().chain(&out.warnings) {
                eprintln!("ostrzeżenie: {w}");
            }
            let s = &out.stats;
            println!("zapisano:      {}", path.display());
            println!("warstwy:       {}", s.layers);
            println!(
                "czas druku:    {} (przejazdy i retrakcje: {})",
                gcode::format_time(s.time_s),
                gcode::format_time(s.travel_s)
            );
            println!(
                "filament:      {:.2} m, {:.1} g, {:.2} cm³",
                s.filament_mm / 1000.0,
                s.filament_g,
                s.filament_cm3
            );
            for (i, e) in s.extruders.iter().enumerate() {
                println!("  filament {}:   {:.2} m, {:.1} g", i + 1, e.filament_mm / 1000.0, e.filament_g);
            }
            if s.tool_changes > 0 {
                println!("zmiany filam.: {}", s.tool_changes);
            }
            if s.cost > 0.0 {
                println!("koszt:         {:.2}", s.cost);
            }
            println!("czas cięcia:   {:.2} s", elapsed.as_secs_f64());
        }
        Cmd::Calib { kind, start, end, step, printer, filament, process, set, output, stl } => {
            use slicer::calib::{CalibKind, CalibRequest};
            let kind = match kind.as_str() {
                "temperature" | "temp" => CalibKind::Temperature,
                "flow" => CalibKind::Flow,
                "pa" | "pressure_advance" => CalibKind::PressureAdvance,
                "retraction" => CalibKind::Retraction,
                k => return Err(format!("nieznana kalibracja `{k}` (temperature, flow, pa, retraction)")),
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
                                label: format!("kalibracja {i}"),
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
            let out = gcode::generate(&result, &cfg, &job);
            std::fs::write(output, &out.text).map_err(|e| format!("{}: {e}", output.display()))?;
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
                eprintln!("ostrzeżenie: {w}");
            }
            println!(
                "zapisano: {} ({} warstw, {})",
                output.display(),
                out.stats.layers,
                gcode::format_time(out.stats.time_s)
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
            let sel = selection(printer, filament, process, set)?;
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
