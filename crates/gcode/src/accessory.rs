// SPDX-License-Identifier: AGPL-3.0-or-later
//! Dodatkowy (boczny) wentylator części, temperatura komory i wentylator wyciągowy – jak
//! w OrcaSlicerze (`auxiliary_fan` → `M106 P2`, `support_chamber_temp_control` → `M141`/`M191`,
//! `support_air_filtration` → `M106 P3`), w Klipperze opcjonalnie polecenia natywne
//! (`SET_FAN_SPEED`, `SET_TEMPERATURE_FAN_TARGET`).

/// Nazwa obiektu Klippera bezpieczna w wierszu G-code (tylko `[A-Za-z0-9_-]`, bez `;`, `"`,
/// spacji…); `None` – pusta albo z innymi znakami.
pub(crate) fn valid_name(name: &str) -> Option<&str> {
    let name = name.trim();
    let ok = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    ok.then_some(name)
}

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
        match valid_name(name) {
            Some(name) if klipper && kind == "set_fan_speed" => FanCmd::Klipper(name.to_string()),
            _ => FanCmd::M106(p),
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
        match valid_name(name) {
            Some(name) if klipper && kind == "set_temperature_fan_target" => ChamberCmd::Klipper(name.to_string()),
            _ => ChamberCmd::M141,
        }
    }

    /// Ustawienie celu `t` (bez czekania) – przed G-code startowym.
    pub(crate) fn target(&self, t: i64) -> String {
        match self {
            ChamberCmd::M141 => format!("M141 S{t} ; set chamber temperature"),
            ChamberCmd::Klipper(name) => format!("SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN={name} TARGET={t}"),
        }
    }

    /// Czekanie na temperaturę `t` – po G-code startowym (gdy stół już się grzeje; makro
    /// startowe mogło dopiero włączyć grzanie).
    pub(crate) fn wait(&self, t: i64) -> String {
        match self {
            ChamberCmd::M141 => format!("M191 S{t} ; wait for chamber temperature"),
            ChamberCmd::Klipper(name) => {
                format!("TEMPERATURE_WAIT SENSOR=\"temperature_fan {name}\" MINIMUM={}", t - 1)
            }
        }
    }
}

/// Czy G-code (startowy, po podstawieniu zmiennych) sam ustawia temperaturę komory – polecenie
/// na początku wiersza (bez komentarzy): `M141`, `M191` albo
/// `SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=<fan>` (wentylator komory `fan`, bez względu na
/// wielkość liter). Wtedy slicer jej nie dopisuje (jak `custom_gcode_sets_temperature(…, 141,
/// 191)` w Orca / PrusaSlicerze).
pub(crate) fn sets_chamber(gcode: &str, fan: &str) -> bool {
    let fan_word = format!("TEMPERATURE_FAN={}", fan.to_uppercase());
    gcode.lines().any(|l| {
        let code = l.split(';').next().unwrap_or("").trim().to_uppercase();
        let mut words = code.split_whitespace();
        match words.next() {
            Some("M141" | "M191") => true,
            Some("SET_TEMPERATURE_FAN_TARGET") => words.any(|w| w == fan_word),
            _ => false,
        }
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
        // Znaki, które psułyby wiersz (`;`, `"`, `=`), – polecenie standardowe.
        for bad in ["fan;M112", "fan\"x", "a=b", "x\ny"] {
            assert_eq!(FanCmd::parse("set_fan_speed", bad, 2, true), FanCmd::M106(2), "{bad}");
        }
        assert_eq!(FanCmd::parse("set_fan_speed", "side-fan_2", 2, true), FanCmd::Klipper("side-fan_2".into()));
    }

    #[test]
    fn chamber_commands() {
        assert_eq!(ChamberCmd::M141.target(45), "M141 S45 ; set chamber temperature");
        assert_eq!(ChamberCmd::M141.wait(45), "M191 S45 ; wait for chamber temperature");
        let k = ChamberCmd::parse("set_temperature_fan_target", "chamber_fan", true);
        assert_eq!(k.target(45), "SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=chamber_fan TARGET=45");
        assert_eq!(k.wait(45), "TEMPERATURE_WAIT SENSOR=\"temperature_fan chamber_fan\" MINIMUM=44");
        assert_eq!(ChamberCmd::parse("set_temperature_fan_target", "chamber_fan", false), ChamberCmd::M141);
        assert_eq!(ChamberCmd::parse("set_temperature_fan_target", "c\"x", true), ChamberCmd::M141);
    }

    #[test]
    fn start_gcode_chamber_detection() {
        assert!(sets_chamber("G28\nM191 S45\n", "chamber_fan"));
        assert!(sets_chamber("  m141 s40 ; chamber", "chamber_fan"));
        assert!(sets_chamber("set_temperature_fan_target temperature_fan=Chamber_Fan target=40", "chamber_fan"));
        // Inny wentylator, komentarz, polecenie nie na początku wiersza, podobne kody – nie.
        assert!(!sets_chamber("SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=mcu_fan TARGET=40", "chamber_fan"));
        assert!(!sets_chamber("START_PRINT\n; M141 S40 in a comment\nM1410\n", "chamber_fan"));
        assert!(!sets_chamber("RESPOND MSG=\"M141 later\"\nG1 X1 ; SET_TEMPERATURE_FAN_TARGET", "chamber_fan"));
    }
}
