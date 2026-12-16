// SPDX-License-Identifier: AGPL-3.0-or-later
//! Dodatkowy (boczny) wentylator części, temperatura komory i wentylator wyciągowy – jak
//! w OrcaSlicerze (`auxiliary_fan` → `M106 P2`, `support_chamber_temp_control` → `M141`/`M191`,
//! `support_air_filtration` → `M106 P3`), w Klipperze opcjonalnie polecenia natywne
//! (`SET_FAN_SPEED`, `SET_TEMPERATURE_FAN_TARGET`).

/// Polecenie wentylatora: `M106 P<n> S0-255` albo `SET_FAN_SPEED FAN=<nazwa> SPEED=0-1`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FanCmd {
    M106(u8),
    Klipper(String),
}

impl FanCmd {
    /// `kind` – wartość ustawienia (`set_fan_speed` = polecenie Klippera); polecenia Klippera
    /// tylko w odmianie `klipper`, w innych (i bez nazwy) – standardowe `M106 P<p>`.
    pub(crate) fn parse(kind: &str, name: &str, p: u8, klipper: bool) -> FanCmd {
        let name = name.trim();
        if klipper && kind == "set_fan_speed" && !name.is_empty() && !name.contains(char::is_whitespace) {
            FanCmd::Klipper(name.to_string())
        } else {
            FanCmd::M106(p)
        }
    }

    /// Poziom do porównań (bez powtarzania tych samych poleceń): `M106` 0–255, `SET_FAN_SPEED`
    /// w setnych (0–100).
    pub(crate) fn level(&self, percent: f64) -> i64 {
        let p = if percent.is_finite() { percent.clamp(0.0, 100.0) } else { 0.0 };
        match self {
            FanCmd::M106(_) => (p * 2.55).round() as i64,
            FanCmd::Klipper(_) => p.round() as i64,
        }
    }

    /// Wiersz G-code dla poziomu z [`FanCmd::level`].
    pub(crate) fn line(&self, level: i64) -> String {
        match self {
            FanCmd::M106(p) => format!("M106 P{p} S{level}"),
            FanCmd::Klipper(name) => format!("SET_FAN_SPEED FAN={name} SPEED={:.2}", level as f64 / 100.0),
        }
    }
}

/// Polecenie temperatury komory: `M141`/`M191` albo `SET_TEMPERATURE_FAN_TARGET` (Klipper,
/// `temperature_fan` wyciągający powietrze powyżej celu).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ChamberCmd {
    M141,
    Klipper(String),
}

impl ChamberCmd {
    /// Jak [`FanCmd::parse`]: wariant Klippera tylko w odmianie `klipper` i z nazwą.
    pub(crate) fn parse(kind: &str, name: &str, klipper: bool) -> ChamberCmd {
        let name = name.trim();
        if klipper && kind == "set_temperature_fan_target" && !name.is_empty() && !name.contains(char::is_whitespace) {
            ChamberCmd::Klipper(name.to_string())
        } else {
            ChamberCmd::M141
        }
    }

    /// Wiersze ustawiające temperaturę komory `t` (z czekaniem, gdy `wait`).
    pub(crate) fn lines(&self, t: i64, wait: bool) -> Vec<String> {
        match self {
            ChamberCmd::M141 if wait => vec![format!("M191 S{t} ; set chamber temperature and wait")],
            ChamberCmd::M141 => vec![format!("M141 S{t} ; set chamber temperature")],
            ChamberCmd::Klipper(name) => {
                let mut v = vec![format!("SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN={name} TARGET={t}")];
                if wait {
                    v.push(format!("TEMPERATURE_WAIT SENSOR=\"temperature_fan {name}\" MINIMUM={}", t - 1));
                }
                v
            }
        }
    }
}

/// Czy G-code (startowy, po podstawieniu zmiennych) sam ustawia temperaturę komory
/// (`M141`, `M191`, `SET_TEMPERATURE_FAN_TARGET`) – wtedy slicer jej nie dopisuje
/// (jak `custom_gcode_sets_temperature(…, 141, 191)` w Orca / PrusaSlicerze).
pub(crate) fn sets_chamber(gcode: &str) -> bool {
    gcode.lines().any(|l| {
        let code = l.split(';').next().unwrap_or("").trim().to_uppercase();
        let first = code.split_whitespace().next().unwrap_or("");
        first == "M141" || first == "M191" || code.contains("SET_TEMPERATURE_FAN_TARGET")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fan_commands() {
        let m = FanCmd::parse("m106_p2", "auxiliary", 2, true);
        assert_eq!(m, FanCmd::M106(2));
        assert_eq!(m.line(m.level(40.0)), "M106 P2 S102");
        assert_eq!(m.line(m.level(100.0)), "M106 P2 S255");
        let k = FanCmd::parse("set_fan_speed", " auxiliary ", 2, true);
        assert_eq!(k.line(k.level(40.0)), "SET_FAN_SPEED FAN=auxiliary SPEED=0.40");
        assert_eq!(k.line(k.level(0.0)), "SET_FAN_SPEED FAN=auxiliary SPEED=0.00");
        assert_eq!(k.line(k.level(100.0)), "SET_FAN_SPEED FAN=auxiliary SPEED=1.00");
        // Polecenia Klippera tylko w odmianie klipper i z poprawną nazwą.
        assert_eq!(FanCmd::parse("set_fan_speed", "auxiliary", 3, false), FanCmd::M106(3));
        assert_eq!(FanCmd::parse("set_fan_speed", "", 2, true), FanCmd::M106(2));
        assert_eq!(FanCmd::parse("set_fan_speed", "a b", 2, true), FanCmd::M106(2));
    }

    #[test]
    fn chamber_commands() {
        assert_eq!(ChamberCmd::M141.lines(45, false), ["M141 S45 ; set chamber temperature"]);
        assert_eq!(ChamberCmd::M141.lines(45, true), ["M191 S45 ; set chamber temperature and wait"]);
        let k = ChamberCmd::parse("set_temperature_fan_target", "chamber_fan", true);
        assert_eq!(k.lines(45, false), ["SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=chamber_fan TARGET=45"]);
        assert_eq!(
            k.lines(45, true),
            [
                "SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=chamber_fan TARGET=45",
                "TEMPERATURE_WAIT SENSOR=\"temperature_fan chamber_fan\" MINIMUM=44"
            ]
        );
        assert_eq!(ChamberCmd::parse("set_temperature_fan_target", "chamber_fan", false), ChamberCmd::M141);
    }

    #[test]
    fn start_gcode_chamber_detection() {
        assert!(sets_chamber("G28\nM191 S45\n"));
        assert!(sets_chamber("m141 s40 ; chamber"));
        assert!(sets_chamber("SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=chamber_fan TARGET=40"));
        assert!(!sets_chamber("START_PRINT\n; M141 S40 in a comment\nM1410\n"));
    }
}
