// SPDX-License-Identifier: AGPL-3.0-or-later
//! Akcje na wysokości (pauza, zmiana koloru, zmiana filamentu, własny G-code) zapisane w 3MF
//! przez suwak warstw PrusaSlicera i OrcaSlicera / Bambu Studio.
//!
//! - PrusaSlicer (`3mf.cpp`, `_add_custom_gcode_per_print_z_file_to_archive`):
//!   `Metadata/Prusa_Slicer_custom_gcode_per_print_z.xml` –
//!   `<custom_gcodes_per_print_z><code print_z="" type="" extruder="" color="" extra="" gcode=""/>…
//!   <mode value="SingleExtruder|MultiAsSingle|MultiExtruder"/></custom_gcodes_per_print_z>`.
//! - Orca / Bambu Studio (`bbs_3mf.cpp`): `Metadata/custom_gcode_per_layer.xml` –
//!   `<custom_gcodes_per_layer><plate><plate_info id="1"/><layer top_z="" type="" extruder=""
//!   color="" extra="" gcode=""/>…<mode value=""/></plate>…</custom_gcodes_per_layer>`
//!   (plik bez `<plate>` – elementy płyty 1).
//!
//! `type` to `CustomGCode::Type`: 0 zmiana koloru, 1 pauza, 2 zmiana narzędzia, 3 szablon,
//! 4 własny G-code. Pliki sprzed PrusaSlicera 2.3 nie mają `type` – rodzaj wynika z `gcode`
//! (`M600`, `M601`, `tool_change`, inny tekst = własny G-code). `extruder` liczony od 1.

use crate::threemf::{attrs, local, xml_escape};
use quick_xml::Reader;
use quick_xml::events::Event;

pub const PRUSA_FILE: &str = "Metadata/Prusa_Slicer_custom_gcode_per_print_z.xml";
pub const ORCA_FILE: &str = "Metadata/custom_gcode_per_layer.xml";

/// Rodzaj akcji (`CustomGCode::Type` PrusaSlicera / Orca – te same numery).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    ColorChange = 0,
    PausePrint = 1,
    ToolChange = 2,
    Template = 3,
    Custom = 4,
}

impl Kind {
    fn from_type(t: i64) -> Option<Kind> {
        Some(match t {
            0 => Kind::ColorChange,
            1 => Kind::PausePrint,
            2 => Kind::ToolChange,
            3 => Kind::Template,
            4 => Kind::Custom,
            _ => return None,
        })
    }
}

/// Tryb zapisu (`CustomGCode::Mode`): drukarka z jednym filamentem, kilka filamentów z jednym
/// filamentem obiektów (zmiany narzędzia na wysokości) albo wielomateriałowy wydruk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    SingleExtruder,
    MultiAsSingle,
    MultiExtruder,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::SingleExtruder => "SingleExtruder",
            Mode::MultiAsSingle => "MultiAsSingle",
            Mode::MultiExtruder => "MultiExtruder",
        }
    }

    fn parse(s: &str) -> Mode {
        match s {
            "SingleExtruder" => Mode::SingleExtruder,
            "MultiAsSingle" => Mode::MultiAsSingle,
            _ => Mode::MultiExtruder,
        }
    }
}

/// Jedna akcja (`CustomGCode::Item`).
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Wysokość górnej krawędzi warstwy [mm] (`print_z` / `top_z`).
    pub print_z: f64,
    pub kind: Kind,
    /// Filament od 1 (zmiana koloru / narzędzia); 0 = bieżący.
    pub extruder: i64,
    /// Kolor `#RRGGBB` po zmianie (zmiana koloru / narzędzia).
    pub color: String,
    /// Własny G-code albo komunikat pauzy.
    pub extra: String,
}

/// Akcje jednej płyty z trybem zapisu.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlateGcodes {
    pub items: Vec<Item>,
    pub mode: Mode,
}

/// Element `<code>` / `<layer>` z atrybutami.
fn item_from(a: &std::collections::HashMap<String, String>, z_key: &str) -> Option<Item> {
    let print_z: f64 = a.get(z_key)?.trim().parse().ok()?;
    let extruder = a.get("extruder").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    let color = a.get("color").cloned().unwrap_or_default();
    let (kind, extra) = match a.get("type").and_then(|t| t.trim().parse::<i64>().ok()) {
        Some(t) => (Kind::from_type(t)?, a.get("extra").cloned().unwrap_or_default()),
        None => {
            // Zapis PrusaSlicera 2.2 i starszych: rodzaj z `gcode`, komunikat pauzy w `color`.
            let gcode = a.get("gcode").cloned().unwrap_or_default();
            match gcode.as_str() {
                "M600" => (Kind::ColorChange, String::new()),
                "M601" => (Kind::PausePrint, color.clone()),
                "tool_change" => (Kind::ToolChange, String::new()),
                _ => (Kind::Custom, gcode),
            }
        }
    };
    // Wysokość ≤ 0 – pomijana (jak w PrusaSlicerze: akcja pod pierwszą warstwą nie ma miejsca).
    (print_z.is_finite() && print_z > 0.0).then_some(Item { print_z, kind, extruder, color, extra })
}

/// Zdarzenia elementów XML: (głębokość elementu, nazwa, atrybuty) w kolejności pliku.
/// `None` – uszkodzony plik.
type Element = (usize, String, std::collections::HashMap<String, String>);

fn elements(xml: &str) -> Option<Vec<Element>> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut depth = 0usize;
    loop {
        match reader.read_event().ok()? {
            Event::Start(ref e) => {
                out.push((depth, local(e.name().into_inner()).to_string(), attrs(e)));
                depth += 1;
            }
            Event::Empty(ref e) => out.push((depth, local(e.name().into_inner()).to_string(), attrs(e))),
            Event::End(_) => depth = depth.saturating_sub(1),
            Event::Eof => break,
            _ => {}
        }
    }
    Some(out)
}

/// Plik PrusaSlicera; `None` – inny element główny albo uszkodzony plik.
pub fn parse_prusa(xml: &str) -> Option<PlateGcodes> {
    let els = elements(xml)?;
    if els.first().map(|(_, n, _)| n.as_str()) != Some("custom_gcodes_per_print_z") {
        return None;
    }
    let mut out = PlateGcodes::default();
    for (depth, name, a) in els.iter().skip(1) {
        if *depth != 1 {
            continue;
        }
        match name.as_str() {
            "code" => out.items.extend(item_from(a, "print_z")),
            "mode" => out.mode = Mode::parse(a.get("value").map_or("", |v| v.as_str())),
            _ => {}
        }
    }
    Some(out)
}

/// Plik Orca / Bambu Studio: (płyta od 0, akcje) w kolejności pliku; plik bez `<plate>` – płyta 0.
/// `None` – inny element główny albo uszkodzony plik.
pub fn parse_orca(xml: &str) -> Option<Vec<(usize, PlateGcodes)>> {
    let els = elements(xml)?;
    if els.first().map(|(_, n, _)| n.as_str()) != Some("custom_gcodes_per_layer") {
        return None;
    }
    let mut plates: Vec<(Option<usize>, PlateGcodes)> = Vec::new();
    let mut plated = false;
    let mut loose = PlateGcodes::default();
    for (depth, name, a) in els.iter().skip(1) {
        let target = match (depth, name.as_str()) {
            (1, "plate") => {
                plated = true;
                plates.push((None, PlateGcodes::default()));
                continue;
            }
            (1, _) => &mut loose,
            (2, "plate_info") => {
                if let Some(p) = plates.last_mut() {
                    // `plate_info id` od 1.
                    p.0 = a.get("id").and_then(|v| v.trim().parse::<usize>().ok()).filter(|&i| i >= 1).map(|i| i - 1);
                }
                continue;
            }
            (2, _) => match plates.last_mut() {
                Some(p) => &mut p.1,
                None => continue,
            },
            _ => continue,
        };
        match name.as_str() {
            "layer" => target.items.extend(item_from(a, "top_z")),
            "mode" => target.mode = Mode::parse(a.get("value").map_or("", |v| v.as_str())),
            _ => {}
        }
    }
    if !plated {
        return Some(vec![(0, loose)]);
    }
    // Płyty bez `plate_info` są pomijane (jak w Orca).
    Some(plates.into_iter().filter_map(|(id, g)| Some((id?, g))).collect())
}

/// Tekst `gcode` dla starszych wersji PrusaSlicera (rodzaj odczytywany z tego atrybutu).
fn legacy_gcode(it: &Item) -> &str {
    match it.kind {
        Kind::ColorChange => "M600",
        Kind::PausePrint => "M601",
        Kind::ToolChange => "tool_change",
        Kind::Template | Kind::Custom => &it.extra,
    }
}

/// Liczba jak `boost::property_tree` (najkrótszy zapis bez utraty dokładności).
fn fmt_z(z: f64) -> String {
    format!("{z}")
}

/// Wartość atrybutu XML: jak `xml_escape`, a znaki końca linii i tabulacji jako odwołania
/// znakowe – inaczej normalizacja atrybutów (XML 1.0 §3.3.3) zamienia je przy odczycie
/// na spacje i wieloliniowy G-code staje się jedną linią (u nas, w PrusaSlicerze i Orca).
fn attr_escape(s: &str) -> String {
    xml_escape(s).replace('\r', "&#13;").replace('\n', "&#10;").replace('\t', "&#9;")
}

fn item_attrs(it: &Item, z_key: &str) -> String {
    format!(
        "{z_key}=\"{}\" type=\"{}\" extruder=\"{}\" color=\"{}\" extra=\"{}\" gcode=\"{}\"",
        fmt_z(it.print_z),
        it.kind as i32,
        it.extruder,
        attr_escape(&it.color),
        attr_escape(&it.extra),
        attr_escape(legacy_gcode(it))
    )
}

/// Plik PrusaSlicera (pusty tekst – brak akcji, pliku nie zapisuje się).
pub fn format_prusa(g: &PlateGcodes) -> String {
    if g.items.is_empty() {
        return String::new();
    }
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<custom_gcodes_per_print_z>\n");
    for it in &g.items {
        out.push_str(&format!("<code {}/>\n", item_attrs(it, "print_z")));
    }
    out.push_str(&format!("<mode value=\"{}\"/>\n</custom_gcodes_per_print_z>\n", g.mode.name()));
    out
}

/// Plik Orca / Bambu Studio z płytami (płyta od 0); płyty bez akcji są pomijane, pusty tekst –
/// żadna płyta nie ma akcji.
pub fn format_orca(plates: &[(usize, PlateGcodes)]) -> String {
    let used: Vec<&(usize, PlateGcodes)> = plates.iter().filter(|(_, g)| !g.items.is_empty()).collect();
    if used.is_empty() {
        return String::new();
    }
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<custom_gcodes_per_layer>\n");
    for (plate, g) in used {
        out.push_str(&format!("<plate>\n<plate_info id=\"{}\"/>\n", plate + 1));
        for it in &g.items {
            out.push_str(&format!("<layer {}/>\n", item_attrs(it, "top_z")));
        }
        out.push_str(&format!("<mode value=\"{}\"/>\n</plate>\n", g.mode.name()));
    }
    out.push_str("</custom_gcodes_per_layer>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fragment pliku zapisanego przez PrusaSlicer 2.7 (pauza z komunikatem, zmiana koloru,
    /// własny G-code z cudzysłowem i nową linią).
    const PRUSA: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<custom_gcodes_per_print_z>
<code print_z="0.60000000000000009" type="1" extruder="1" color="" extra="Insert magnets" gcode="M601"/>
<code print_z="2.2000000000000002" type="0" extruder="1" color="#FF0000" extra="" gcode="M600"/>
<code print_z="3" type="4" extruder="1" color="" extra="M117 &quot;hi&quot;&#10;G4 S1" gcode="M117 &quot;hi&quot;&#10;G4 S1"/>
<mode value="SingleExtruder"/>
</custom_gcodes_per_print_z>
"##;

    #[test]
    fn reads_prusa_file() {
        let g = parse_prusa(PRUSA).unwrap();
        assert_eq!(g.mode, Mode::SingleExtruder);
        assert_eq!(g.items.len(), 3);
        assert_eq!(g.items[0].kind, Kind::PausePrint);
        assert!((g.items[0].print_z - 0.6).abs() < 1e-9);
        assert_eq!(g.items[0].extra, "Insert magnets");
        assert_eq!(g.items[1].kind, Kind::ColorChange);
        assert_eq!(g.items[1].color, "#FF0000");
        assert_eq!(g.items[1].extruder, 1);
        assert_eq!(g.items[2].kind, Kind::Custom);
        assert_eq!(g.items[2].extra, "M117 \"hi\"\nG4 S1");
    }

    #[test]
    fn reads_legacy_prusa_without_type() {
        let xml = r##"<custom_gcodes_per_print_z><code print_z="1" extruder="0" color="Pause here" gcode="M601"/><code print_z="2" extruder="2" color="#00FF00" gcode="tool_change"/><code print_z="3" extruder="0" color="" gcode="G4 S5"/></custom_gcodes_per_print_z>"##;
        let g = parse_prusa(xml).unwrap();
        let kinds: Vec<Kind> = g.items.iter().map(|i| i.kind).collect();
        assert_eq!(kinds, [Kind::PausePrint, Kind::ToolChange, Kind::Custom]);
        assert_eq!(g.items[0].extra, "Pause here");
        assert_eq!(g.items[2].extra, "G4 S5");
        assert_eq!(g.mode, Mode::SingleExtruder);
    }

    #[test]
    fn rejects_other_root() {
        assert!(parse_prusa("<custom_gcodes_per_layer/>").is_none());
        assert!(parse_orca("<custom_gcodes_per_print_z/>").is_none());
    }

    /// Plik zapisany przez OrcaSlicer 2.x z dwiema płytami.
    const ORCA: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<custom_gcodes_per_layer>
<plate>
<plate_info id="1"/>
<layer top_z="1.3999999999999999" type="1" extruder="1" color="" extra="" gcode="M400 U1"/>
<mode value="SingleExtruder"/>
</plate>
<plate>
<plate_info id="3"/>
<layer top_z="5" type="2" extruder="2" color="#0000FF" extra="" gcode="tool_change"/>
<layer top_z="6" type="3" extruder="1" color="" extra="" gcode=";FILAMENT_CHANGE"/>
<mode value="MultiAsSingle"/>
</plate>
</custom_gcodes_per_layer>
"##;

    #[test]
    fn reads_orca_plates() {
        let p = parse_orca(ORCA).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].0, 0);
        assert_eq!(p[0].1.items[0].kind, Kind::PausePrint);
        assert_eq!(p[1].0, 2);
        assert_eq!(p[1].1.mode, Mode::MultiAsSingle);
        assert_eq!(p[1].1.items[0].kind, Kind::ToolChange);
        assert_eq!(p[1].1.items[0].extruder, 2);
        assert_eq!(p[1].1.items[1].kind, Kind::Template);
    }

    #[test]
    fn orca_file_without_plates_is_plate_one() {
        let xml = r#"<custom_gcodes_per_layer><layer top_z="2" type="1" extruder="1" color="" extra=""/><mode value="SingleExtruder"/></custom_gcodes_per_layer>"#;
        let p = parse_orca(xml).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].0, 0);
        assert_eq!(p[0].1.items.len(), 1);
    }

    #[test]
    fn round_trip_both_formats() {
        let g = PlateGcodes {
            items: vec![
                Item {
                    print_z: 0.6,
                    kind: Kind::PausePrint,
                    extruder: 1,
                    color: String::new(),
                    extra: "Magnets".into(),
                },
                Item {
                    print_z: 1.2,
                    kind: Kind::ColorChange,
                    extruder: 1,
                    color: "#00FF00".into(),
                    extra: String::new(),
                },
                Item {
                    print_z: 2.0,
                    kind: Kind::Custom,
                    extruder: 1,
                    color: String::new(),
                    extra: "M117 <a & \"b\">".into(),
                },
                Item {
                    print_z: 2.4,
                    kind: Kind::Custom,
                    extruder: 1,
                    color: String::new(),
                    extra: "G91\r\nG1 Z5\n\tG90\nM117 done".into(),
                },
            ],
            mode: Mode::SingleExtruder,
        };
        let prusa = format_prusa(&g);
        // Wieloliniowy G-code w jednym atrybucie, końce linii jako odwołania znakowe.
        assert!(prusa.contains("extra=\"G91&#13;&#10;G1 Z5&#10;&#9;G90&#10;M117 done\""), "{prusa}");
        assert_eq!(parse_prusa(&prusa).unwrap(), g);
        let plates = vec![(0, PlateGcodes::default()), (1, g.clone())];
        assert_eq!(parse_orca(&format_orca(&plates)).unwrap(), vec![(1, g)]);
        assert!(format_prusa(&PlateGcodes::default()).is_empty());
        assert!(format_orca(&[(0, PlateGcodes::default())]).is_empty());
    }
}
