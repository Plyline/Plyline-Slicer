// SPDX-License-Identifier: AGPL-3.0-or-later
//! Blok sprawdzania drukarki Prusa (`M862.x`) na początku G-code – jak w profilach
//! PrusaSlicera (`resources/profiles/PrusaResearch.ini`, `start_gcode` każdego modelu):
//!
//! - `M862.1` – średnica dyszy (firmware Buddy: z flagami `A` – dysza odporna na ścieranie,
//!   `F` – dysza wysokoprzepływowa; XL z kilkoma głowicami: osobno dla każdej użytej `T<n>`),
//! - `M862.3 P "MK4S"` – model drukarki (MK4 IS sprawdza „MK4”, MINI IS „MINI”, wszystkie XL „XL”),
//! - `M862.5 P2` – poziom G-code (modele z input shaperem),
//! - `M862.6 P"Input shaper"` / `M862.6 P "MMU3"` – wymagane funkcje firmware.
//!
//! Starsze drukarki (MK3S, MK3, MK2.5…) z firmware 8-bitowym dostają tylko `M862.3` z pełnym
//! kodem modelu (np. `MK3SMMU3`) i `M862.1 P<średnica>`.

use crate::num;

/// Model drukarki w kodzie PrusaSlicera (`printer_model`), rozłożony na cechy firmware.
#[derive(Debug, Clone, PartialEq)]
struct Model {
    /// Nazwa sprawdzana przez `M862.3`.
    check: String,
    /// Firmware Buddy (MK4/MK3.9/MK3.5/MINI/XL/CORE One): flagi `A`/`F` w `M862.1`.
    buddy: bool,
    input_shaper: bool,
    mmu3: bool,
    /// XL z kilkoma głowicami: `M862.1 T<n>` dla każdej użytej.
    multi_tool: bool,
}

fn parse(code: &str) -> Option<Model> {
    let code = code.trim().trim_matches('"').to_ascii_uppercase();
    if code.is_empty() {
        return None;
    }
    let (base, mmu3) = match code.strip_suffix("MMU3") {
        // MK3S MMU3 ma firmware 8-bitowe – zostaje pełny kod.
        Some(b) if !b.starts_with("MK3S") && !b.starts_with("MK3M") && b != "MK3" => (b.to_string(), true),
        _ => (code.clone(), false),
    };
    let m = |check: &str, input_shaper: bool, multi_tool: bool| Model {
        check: check.into(),
        buddy: true,
        input_shaper,
        mmu3,
        multi_tool,
    };
    Some(match base.as_str() {
        "MK4S" | "MK3.9S" | "MK3.9" | "MK3.5" | "MK3.5S" | "COREONE" | "COREONEL" => m(&base, true, false),
        "MK4IS" => m("MK4", true, false),
        "MK4" => m("MK4", false, false),
        "MINIIS" => m("MINI", true, false),
        "MINI" => m("MINI", false, false),
        "XLIS" => m("XL", true, false),
        "XL2IS" | "XL5IS" => m("XL", true, true),
        "XL" => m("XL", false, false),
        "XL2" | "XL5" => m("XL", false, true),
        // MK3S, MK3, MK2.5S, MK2S… – firmware 8-bitowe.
        _ => Model { check: code, buddy: false, input_shaper: false, mmu3: false, multi_tool: false },
    })
}

/// Dysza jednego ekstrudera dla `M862.1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nozzle {
    pub diameter: f64,
    /// Dysza wysokoprzepływowa (`nozzle_high_flow`) – flaga `F`.
    pub high_flow: bool,
    /// Filament ścierny (`filament_abrasive`) – flaga `A` (wymaga utwardzonej dyszy).
    pub abrasive: bool,
}

impl Nozzle {
    pub fn plain(diameter: f64) -> Nozzle {
        Nozzle { diameter, high_flow: false, abrasive: false }
    }
}

/// Linie sprawdzania drukarki dla modelu `printer_model` (kod PrusaSlicera, np. `MK4S`),
/// dysz kolejnych ekstruderów i użytych ekstruderów. Pusty model – brak linii.
///
/// Flagi `A`/`F` jak w `start_gcode` PrusaResearch.ini:
/// `M862.1 P[nozzle_diameter] A{(filament_abrasive[0] ? 1 : 0)} F{(nozzle_high_flow[0] ? 1 : 0)}`.
pub fn printer_check(printer_model: &str, nozzles: &[Nozzle], used: &[usize]) -> Vec<String> {
    let Some(m) = parse(printer_model) else { return Vec::new() };
    let get = |i: usize| nozzles.get(i).or(nozzles.first()).copied().unwrap_or(Nozzle::plain(0.4));
    let nozzle = |i: usize| num(get(i).diameter, 2);
    let flags = |i: usize| format!("A{} F{}", get(i).abrasive as u8, get(i).high_flow as u8);
    let mut out = Vec::new();
    if !m.buddy {
        out.push(format!("M862.3 P \"{}\" ; printer model check", m.check));
        out.push(format!("M862.1 P{} ; nozzle diameter check", nozzle(0)));
        return out;
    }
    if m.multi_tool {
        let tools: Vec<usize> = if used.is_empty() { vec![0] } else { used.to_vec() };
        for t in tools {
            out.push(format!("M862.1 T{t} P{} {} ; nozzle check", nozzle(t), flags(t)));
        }
    } else {
        out.push(format!("M862.1 P{} {} ; nozzle check", nozzle(0), flags(0)));
    }
    out.push(format!("M862.3 P \"{}\" ; printer model check", m.check));
    if m.input_shaper {
        out.push("M862.5 P2 ; g-code level check".into());
        out.push("M862.6 P\"Input shaper\" ; FW feature check".into());
    }
    if m.mmu3 {
        out.push("M862.6 P\"MMU3\" ; FW feature check".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(model: &str) -> Vec<String> {
        printer_check(model, &[Nozzle::plain(0.4)], &[0])
            .into_iter()
            .map(|l| l.split(" ;").next().unwrap().to_string())
            .collect()
    }

    #[test]
    fn checks_per_model() {
        // Jak w start_gcode PrusaResearch.ini (PrusaSlicer 2.9.2).
        assert_eq!(lines("MK4S"), ["M862.1 P0.4 A0 F0", "M862.3 P \"MK4S\"", "M862.5 P2", "M862.6 P\"Input shaper\""]);
        assert_eq!(lines("MK4IS"), ["M862.1 P0.4 A0 F0", "M862.3 P \"MK4\"", "M862.5 P2", "M862.6 P\"Input shaper\""]);
        assert_eq!(lines("MK4"), ["M862.1 P0.4 A0 F0", "M862.3 P \"MK4\""]);
        assert_eq!(lines("MK3.9")[1], "M862.3 P \"MK3.9\"");
        assert_eq!(lines("MK3.5").len(), 4);
        assert_eq!(lines("COREONE")[1], "M862.3 P \"COREONE\"");
        assert_eq!(lines("MINIIS")[1], "M862.3 P \"MINI\"");
        assert_eq!(lines("MINI"), ["M862.1 P0.4 A0 F0", "M862.3 P \"MINI\""]);
        assert_eq!(lines("XLIS")[1], "M862.3 P \"XL\"");
        assert_eq!(lines("MK4SMMU3").last().unwrap(), "M862.6 P\"MMU3\"");
        assert_eq!(lines("MK4SMMU3")[1], "M862.3 P \"MK4S\"");
        // Firmware 8-bitowe: pełny kod modelu, bez flag A/F.
        assert_eq!(lines("MK3S"), ["M862.3 P \"MK3S\"", "M862.1 P0.4"]);
        assert_eq!(lines("MK3SMMU3"), ["M862.3 P \"MK3SMMU3\"", "M862.1 P0.4"]);
        assert!(lines("").is_empty());
    }

    #[test]
    fn abrasive_and_high_flow_flags() {
        // Jak PrusaSlicer: A z `filament_abrasive`, F z `nozzle_high_flow` (dawniej zawsze A0 F0).
        let hf = |high_flow, abrasive| Nozzle { diameter: 0.4, high_flow, abrasive };
        assert_eq!(printer_check("MK4S", &[hf(true, false)], &[0])[0], "M862.1 P0.4 A0 F1 ; nozzle check");
        assert_eq!(printer_check("COREONE", &[hf(false, true)], &[0])[0], "M862.1 P0.4 A1 F0 ; nozzle check");
        assert_eq!(printer_check("MINI", &[hf(true, true)], &[0])[0], "M862.1 P0.4 A1 F1 ; nozzle check");
        // Firmware 8-bitowe nie zna flag.
        assert_eq!(printer_check("MK3S", &[hf(true, true)], &[0])[1], "M862.1 P0.4 ; nozzle diameter check");
    }

    #[test]
    fn xl_checks_every_used_tool() {
        let n = |d: f64| Nozzle::plain(d);
        let hf = Nozzle { diameter: 0.6, high_flow: true, abrasive: true };
        let l = printer_check("XL5IS", &[n(0.4), hf, n(0.4), n(0.4), n(0.4)], &[0, 1]);
        assert_eq!(l[0], "M862.1 T0 P0.4 A0 F0 ; nozzle check");
        assert_eq!(l[1], "M862.1 T1 P0.6 A1 F1 ; nozzle check");
        assert_eq!(l[2], "M862.3 P \"XL\" ; printer model check");
    }
}
