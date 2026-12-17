// SPDX-License-Identifier: AGPL-3.0-or-later
//! Formaty plików wynikowych dla konkretnych drukarek:
//!
//! - [`bambu`] – `.gcode.3mf` drukarek Bambu Lab (G-code płyty w paczce 3MF z metadanymi,
//!   miniaturami i sumą MD5, jak „Export plate sliced file” w Bambu Studio),
//! - [`bgcode`] – binarny G-code Prusy (`.bgcode`, format libbgcode: bloki metadanych,
//!   miniatur i G-code z sumami CRC32).
//!
//! [`PlateMeta`] zbiera po cięciu to, czego paczki potrzebują poza samym tekstem G-code
//! (statystyki, filamenty, obiekty, miniatura) – paczka powstaje dopiero przy zapisie albo
//! wysyłce, po skryptach przetwarzania końcowego.

pub mod bambu;
pub mod bgcode;

use crate::{GcodeOutput, JobInfo, thumbnail};
use config::ResolvedConfig;
use slicer::Role;

/// Format zapisu G-code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    /// Zwykły tekst `.gcode`.
    Gcode,
    /// Binarny G-code Prusy `.bgcode`.
    Bgcode,
    /// Paczka Bambu Lab `.gcode.3mf`.
    Gcode3mf,
}

impl OutputFormat {
    /// Format z nazwy pliku (`.gcode.3mf` / `.3mf`, `.bgcode`, reszta – tekst).
    pub fn from_path(path: &str) -> OutputFormat {
        let l = path.to_ascii_lowercase();
        if l.ends_with(".3mf") {
            OutputFormat::Gcode3mf
        } else if l.ends_with(".bgcode") {
            OutputFormat::Bgcode
        } else {
            OutputFormat::Gcode
        }
    }

    /// Domyślny format dla drukarki: Bambu – `.gcode.3mf`, Prusa z `binary_gcode` – `.bgcode`.
    pub fn preferred(meta: &PlateMeta) -> OutputFormat {
        match meta.flavor.as_str() {
            "bambu" => OutputFormat::Gcode3mf,
            "prusa" if meta.binary_gcode => OutputFormat::Bgcode,
            _ => OutputFormat::Gcode,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            OutputFormat::Gcode => "gcode",
            OutputFormat::Bgcode => "bgcode",
            OutputFormat::Gcode3mf => "gcode.3mf",
        }
    }
}

/// Zużycie jednego filamentu (tylko filamenty użyte na płycie).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FilamentUse {
    /// Numer filamentu od 0 (`T<n>`).
    pub index: usize,
    /// Rodzaj (`PLA`, `PETG`…).
    pub kind: String,
    /// Kolor `#RRGGBB`.
    pub color: String,
    pub vendor: String,
    pub used_mm: f64,
    pub used_g: f64,
}

/// Dane płyty potrzebne paczkom poza tekstem G-code.
#[derive(Debug, Clone, Default)]
pub struct PlateMeta {
    /// Odmiana G-code (`gcode_flavor`).
    pub flavor: String,
    /// Binarny G-code włączony w drukarce (`binary_gcode`).
    pub binary_gcode: bool,
    /// Model drukarki (`printer_model`, np. `MK4S`, `Bambu Lab A1`).
    pub printer_model: String,
    /// Nazwy presetów (drukarka, proces, filamenty).
    pub printer_preset: String,
    pub process_preset: String,
    pub filament_presets: Vec<String>,
    /// Średnice dysz kolejnych ekstruderów.
    pub nozzle_diameters: Vec<f64>,
    pub layer_height: f64,
    pub first_layer_height: f64,
    /// Szacowany czas [s], czas pierwszej warstwy [s], masa filamentu [g].
    pub time_s: f64,
    pub first_layer_time_s: f64,
    pub weight_g: f64,
    pub layers: usize,
    pub max_z: f64,
    /// Liczba skonfigurowanych filamentów (także nieużytych).
    pub filament_count: usize,
    pub filaments: Vec<FilamentUse>,
    /// Właściwości wszystkich skonfigurowanych filamentów (indeks = numer filamentu).
    pub filament_types: Vec<String>,
    pub filament_colors: Vec<String>,
    pub filament_densities: Vec<f64>,
    pub filament_diameters: Vec<f64>,
    pub nozzle_temperatures: Vec<f64>,
    pub nozzle_temperatures_initial: Vec<f64>,
    pub bed_temperature: f64,
    pub bed_temperature_initial: f64,
    /// Rodzaj płyty w nazewnictwie Orca (`curr_bed_type`, np. „Textured PEI Plate”); pusty, gdy
    /// drukarka nie ma wyboru płyty.
    pub bed_type: String,
    pub objects: Vec<String>,
    pub support_used: bool,
    pub label_objects: bool,
    /// Miniatura płyty PNG 512×512 i 128×128 (Bambu; puste, gdy nie ma siatki).
    pub thumbnail_png: Vec<u8>,
    pub thumbnail_small_png: Vec<u8>,
    /// Orca `timelapse_type` w `slice_info.config`: 0 tradycyjne (także bez nagrywania), 1 płynne.
    pub timelapse_type: i64,
}

impl PlateMeta {
    /// Metadane z konfiguracji, wyniku generatora i zadania. Miniatury powstają tylko dla
    /// odmiany `bambu` (paczka `.gcode.3mf`); `.bgcode` bierze miniatury z nagłówka G-code.
    pub fn new(cfg: &ResolvedConfig, out: &GcodeOutput, job: &JobInfo) -> PlateMeta {
        let str_of = |k: &str, e: usize| -> String {
            cfg.get_for(k, e).and_then(|r| r.value.as_str().map(str::to_string)).unwrap_or_default()
        };
        let f_of = |k: &str, e: usize| -> f64 { cfg.get_for(k, e).and_then(|r| r.value.as_f64()).unwrap_or(0.0) };
        let n = cfg.extruders.max(1);
        let per = |k: &str| (0..n).map(|e| f_of(k, e)).collect::<Vec<_>>();
        let per_s = |k: &str| (0..n).map(|e| str_of(k, e)).collect::<Vec<_>>();
        let st = &out.stats;
        // Zużycie: przy jednym filamencie statystyki ogólne, przy kilku – na ekstruder.
        let used: Vec<(usize, f64, f64)> = if st.extruders.is_empty() {
            let tool = used_tool(&out.text).min(n - 1);
            vec![(tool, st.filament_mm, st.filament_g)]
        } else {
            st.extruders
                .iter()
                .enumerate()
                .filter(|(_, e)| e.filament_mm > 0.0)
                .map(|(i, e)| (i, e.filament_mm, e.filament_g))
                .collect()
        };
        let filaments = used
            .into_iter()
            .map(|(i, mm, g)| FilamentUse {
                index: i,
                kind: str_of("filament_type", i),
                color: normalize_color(&str_of("filament_colour", i)),
                vendor: str_of("filament_vendor", i),
                used_mm: mm,
                used_g: g,
            })
            .collect();
        let flavor = str_of("gcode_flavor", 0);
        // Odmiana bambu nie dostaje etykiet obiektów (firmware Bambu ma własne).
        let label_objects = flavor != "bambu" && cfg.get("label_objects").and_then(|v| v.as_bool()).unwrap_or(false);
        let support_used = st.roles.iter().any(|r| matches!(r.role, Role::Support | Role::SupportInterface));
        let (thumbnail_png, thumbnail_small_png) = match job.mesh.as_deref() {
            Some(mesh) if flavor == "bambu" && !mesh.triangles.is_empty() => {
                let color = thumbnail::parse_color(&str_of("filament_colour", 0));
                let big = thumbnail::encode_png(&thumbnail::render(mesh, 512, 512, color));
                let small = thumbnail::encode_png(&thumbnail::render(mesh, 128, 128, color));
                (big, small)
            }
            _ => (Vec::new(), Vec::new()),
        };
        PlateMeta {
            printer_model: str_of("printer_model", 0),
            binary_gcode: cfg.get("binary_gcode").and_then(|v| v.as_bool()).unwrap_or(false),
            flavor,
            printer_preset: job.printer.clone(),
            process_preset: job.process.clone(),
            filament_presets: job.filament.split(';').map(|s| s.trim().to_string()).collect(),
            nozzle_diameters: per("nozzle_diameter"),
            layer_height: f_of("layer_height", 0),
            first_layer_height: f_of("initial_layer_height", 0),
            time_s: st.time_s,
            first_layer_time_s: st.layer_times.first().copied().unwrap_or(0.0),
            weight_g: st.filament_g,
            layers: st.layers,
            max_z: max_z(&out.text),
            filament_count: n,
            filaments,
            filament_types: per_s("filament_type"),
            filament_colors: per_s("filament_colour").iter().map(|c| normalize_color(c)).collect(),
            filament_densities: per("filament_density"),
            filament_diameters: per("filament_diameter"),
            nozzle_temperatures: per("nozzle_temperature"),
            nozzle_temperatures_initial: per("nozzle_temperature_initial_layer"),
            // Temperatura stołu wydruku (płyta `curr_bed_type`, `bed_temperature_formula`) – ta sama
            // co w G-code.
            bed_temperature: out.bed_temps.0 as f64,
            bed_temperature_initial: out.bed_temps.1 as f64,
            bed_type: if crate::bed::multi_plate(cfg) { crate::bed::orca_name(cfg).to_string() } else { String::new() },
            objects: job.objects.iter().map(|o| o.name.clone()).collect(),
            support_used,
            label_objects,
            thumbnail_png,
            thumbnail_small_png,
            timelapse_type: i64::from(str_of("timelapse_type", 0) == "smooth"),
        }
    }

    /// Metadane odczytane z samego tekstu G-code tego programu (nagłówek i stopka) – gdy
    /// nie ma danych z cięcia (np. G-code z kolejki). Bez miniatur i nazw obiektów.
    pub fn from_gcode(text: &str) -> PlateMeta {
        let mut m = PlateMeta::default();
        let mut cfg = std::collections::HashMap::new();
        for line in text.lines() {
            let Some(c) = line.strip_prefix("; ") else { continue };
            if let Some((k, v)) = c.split_once(" = ") {
                cfg.entry(k.trim().to_string()).or_insert_with(|| v.trim().to_string());
            }
        }
        let list = |k: &str| -> Vec<String> {
            cfg.get(k).map(|v| v.split([';', ',']).map(|s| s.trim().to_string()).collect()).unwrap_or_default()
        };
        let nums = |k: &str| -> Vec<f64> { list(k).iter().filter_map(|s| s.parse().ok()).collect() };
        let one = |k: &str| nums(k).first().copied().unwrap_or(0.0);
        m.flavor = cfg.get("gcode_flavor").cloned().unwrap_or_default();
        m.binary_gcode = cfg.get("binary_gcode").is_some_and(|v| v == "true" || v == "1");
        m.printer_model = cfg.get("printer_model").cloned().unwrap_or_default();
        m.printer_preset = cfg.get("printer_settings_id").cloned().unwrap_or_default();
        m.process_preset = cfg.get("print_settings_id").cloned().unwrap_or_default();
        m.nozzle_diameters = nums("nozzle_diameter");
        m.layer_height = one("layer_height");
        m.first_layer_height = one("first_layer_height");
        m.time_s = cfg.get("estimated printing time (normal mode)").map(|t| parse_time(t)).unwrap_or(0.0);
        m.layers = one("total layers count") as usize;
        m.max_z = max_z(text);
        m.filament_types = list("filament_type");
        m.filament_colors = list("filament_colour").iter().map(|c| normalize_color(c)).collect();
        m.filament_densities = nums("filament_density");
        m.filament_diameters = nums("filament_diameter");
        m.nozzle_temperatures = nums("temperature");
        m.nozzle_temperatures_initial = nums("first_layer_temperature");
        m.bed_temperature = one("bed_temperature");
        m.bed_temperature_initial = one("first_layer_bed_temperature");
        m.filament_count = m.filament_types.len().max(1);
        let mm = nums("filament used [mm]");
        let g = nums("filament used [g]");
        m.weight_g = g.iter().sum();
        m.filaments = if mm.len() > 1 {
            mm.iter()
                .enumerate()
                .filter(|(_, v)| **v > 0.0)
                .map(|(i, v)| m.filament_use(i, *v, g.get(i).copied().unwrap_or(0.0)))
                .collect()
        } else {
            let tool = used_tool(text).min(m.filament_count - 1);
            vec![m.filament_use(tool, mm.first().copied().unwrap_or(0.0), m.weight_g)]
        };
        m
    }

    fn filament_use(&self, i: usize, used_mm: f64, used_g: f64) -> FilamentUse {
        FilamentUse {
            index: i,
            kind: self.filament_types.get(i).cloned().unwrap_or_default(),
            color: self.filament_colors.get(i).cloned().unwrap_or_default(),
            vendor: String::new(),
            used_mm,
            used_g,
        }
    }
}

/// Zapisuje G-code w wybranym formacie (błąd tylko przy nieudanym pakowaniu ZIP).
pub fn write(format: OutputFormat, gcode: &[u8], meta: &PlateMeta) -> Result<Vec<u8>, String> {
    match format {
        OutputFormat::Gcode => Ok(gcode.to_vec()),
        OutputFormat::Bgcode => Ok(bgcode::from_ascii(&String::from_utf8_lossy(gcode))),
        OutputFormat::Gcode3mf => bambu::gcode_3mf(gcode, meta),
    }
}

/// `#rrggbb` / `rrggbb` / `#RRGGBBAA` → `#RRGGBB` (pusty, gdy nie da się odczytać).
pub(crate) fn normalize_color(c: &str) -> String {
    // `get` zamiast `[..6]`: znak wielobajtowy na granicy 6. bajtu nie może wywołać paniki.
    match c.trim().trim_start_matches('#').get(..6) {
        Some(h) if h.bytes().all(|b| b.is_ascii_hexdigit()) => format!("#{}", h.to_ascii_uppercase()),
        _ => String::new(),
    }
}

/// Pierwszy wybrany filament (`T<n>` przed pierwszą ekstruzją); 0, gdy brak zmian narzędzia.
fn used_tool(text: &str) -> usize {
    for line in text.lines() {
        let code = line.split(';').next().unwrap_or("").trim();
        if let Some(n) = code.strip_prefix('T').and_then(|r| r.parse::<usize>().ok()) {
            return n;
        }
        if code.starts_with("G1") && code.contains('E') && code.contains('X') {
            break;
        }
    }
    0
}

/// Wysokość ostatniej warstwy (`;Z:`).
fn max_z(text: &str) -> f64 {
    text.lines().rev().find_map(|l| l.strip_prefix(";Z:").and_then(|z| z.trim().parse().ok())).unwrap_or(0.0)
}

/// `1h 2m 3s` / `2m 3s` / `1d 2h 3m 4s` → sekundy.
pub(crate) fn parse_time(t: &str) -> f64 {
    t.split_whitespace()
        .filter_map(|p| {
            let (n, unit) = p.split_at(p.len().saturating_sub(1));
            let n: f64 = n.parse().ok()?;
            Some(match unit {
                "d" => n * 86400.0,
                "h" => n * 3600.0,
                "m" => n * 60.0,
                "s" => n,
                _ => return None,
            })
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_from_path() {
        assert_eq!(OutputFormat::from_path("C:/a/kostka.gcode.3mf"), OutputFormat::Gcode3mf);
        assert_eq!(OutputFormat::from_path("kostka.BGCODE"), OutputFormat::Bgcode);
        assert_eq!(OutputFormat::from_path("kostka.gcode"), OutputFormat::Gcode);
        assert_eq!(OutputFormat::Gcode3mf.extension(), "gcode.3mf");
    }

    #[test]
    fn helpers() {
        assert_eq!(normalize_color("#f2efe9"), "#F2EFE9");
        assert_eq!(normalize_color("0A2989FF"), "#0A2989");
        assert_eq!(normalize_color("red"), "");
        // Znak wielobajtowy na granicy 6. bajtu – bez paniki.
        assert_eq!(normalize_color("#ABCDEż"), "");
        assert_eq!(normalize_color("12345ąę"), "");
        assert_eq!(parse_time("1h 2m 3s"), 3723.0);
        assert_eq!(parse_time("19m 56s"), 1196.0);
        assert_eq!(used_tool("M104 S200\nT2\nG1 X1 E1\n"), 2);
    }

    #[test]
    fn meta_from_gcode_text() {
        let g = "; generated by Plyline\n; filament used [mm] = 100.5, 0, 20\n; filament used [g] = 3, 0, 0.6\n\
                 ; estimated printing time (normal mode) = 1h 0m 0s\n;Z:0.2\n;Z:10.4\n\
                 ; prusaslicer_config = begin\n; filament_type = PLA;PETG;PLA\n; filament_colour = #ff0000;#00FF00;#0000ff\n\
                 ; nozzle_diameter = 0.4\n; printer_model = MK4S\n; prusaslicer_config = end\n";
        let m = PlateMeta::from_gcode(g);
        assert_eq!(m.time_s, 3600.0);
        assert_eq!(m.max_z, 10.4);
        assert_eq!(m.printer_model, "MK4S");
        assert_eq!(m.filament_count, 3);
        assert_eq!(m.filaments.len(), 2);
        assert_eq!((m.filaments[1].index, m.filaments[1].kind.as_str()), (2, "PLA"));
        assert_eq!(m.filaments[0].color, "#FF0000");
        assert!((m.weight_g - 3.6).abs() < 1e-9);
    }
}
