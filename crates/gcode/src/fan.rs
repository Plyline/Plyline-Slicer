// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wcześniejsze włączanie wentylatora na nawisy i mosty (`fan_speedup_time`, jak w OrcaSlicerze):
//! polecenie `M106` wstawiane w strumień ruchów tyle sekund przed początkiem nawisu (czas ruchów
//! bez przyspieszeń), z podziałem ruchu, w którym wypada – najwcześniej przy ostatniej barierze
//! (poprzednia zmiana wentylatora, zmiana filamentu, własny G-code, początek warstwy).

use super::{Emitter, num};
use std::fmt::Write as _;

/// Ruch zapamiętany do wcześniejszego włączenia wentylatora: wiersz `out[start..end]`, czas przy
/// nieskończonym przyspieszeniu (jak `fan_speedup_time` w Orce), punkt startu i ruch E.
pub(crate) struct FanMove {
    start: usize,
    end: usize,
    t: f64,
    from: (f64, f64),
    de: f64,
    /// Jeden blok na wiersz (łuk G2/G3 to kilka) – tylko taki da się podzielić.
    single: bool,
}

/// Dzieli wiersz ruchu `G0/G1 X Y [E] [F]` w ułamku `f` drogi od `from`; `de` – ruch E wiersza.
/// Zwraca dwa wiersze (bez `\n`); `None` dla innych ruchów (Z, łuki, sam E).
pub(crate) fn split_move(line: &str, f: f64, from: (f64, f64), de: f64, relative_e: bool) -> Option<(String, String)> {
    let mut words = line.split_whitespace();
    let g = words.next().filter(|g| *g == "G0" || *g == "G1")?;
    let (mut x, mut y, mut e, mut feed) = (None, None, None, None);
    for w in words {
        let (k, v) = w.split_at(1);
        match k {
            "X" => x = Some((v, v.parse::<f64>().ok()?)),
            "Y" => y = Some((v, v.parse::<f64>().ok()?)),
            "E" => e = Some((v, v.parse::<f64>().ok()?)),
            "F" => feed = Some(v),
            _ => return None,
        }
    }
    let ((xs, x1), (ys, y1)) = (x?, y?);
    let (xm, ym) = (from.0 + (x1 - from.0) * f, from.1 + (y1 - from.1) * f);
    let mut a = format!("{g} X{} Y{}", num(xm, 3), num(ym, 3));
    let mut b = format!("{g} X{xs} Y{ys}");
    if let Some((es, ev)) = e {
        let (e1, e2) = if relative_e {
            let e1 = num(ev * f, 5);
            let rest = ev - e1.parse::<f64>().unwrap_or(0.0);
            (e1, num(rest, 5))
        } else {
            (num(ev - de * (1.0 - f), 5), es.to_string())
        };
        let _ = write!(a, " E{e1}");
        let _ = write!(b, " E{e2}");
    }
    if let Some(fs) = feed {
        let _ = write!(a, " F{fs}");
    }
    Some((a, b))
}

impl Emitter<'_> {
    /// Zapamiętuje ruch ostatniego wiersza (wywoływane z `push_block`).
    pub(crate) fn note_fan_move(&mut self, dx: f64, dy: f64, dz: f64, de: f64, feed: f64) {
        if self.s.fan_speedup <= 0.0 || feed <= 0.0 {
            return;
        }
        let d = (dx * dx + dy * dy + dz * dz).sqrt();
        let t = if d > 1e-9 { d / feed } else { de.abs() / feed };
        match self.fan_moves.last_mut() {
            Some(m) if m.start == self.line_at => {
                m.t += t;
                m.single = false;
            }
            _ if self.line_at >= self.fan_barrier => self.fan_moves.push(FanMove {
                start: self.line_at,
                end: self.out.len(),
                t,
                from: (self.st.x, self.st.y),
                de,
                single: true,
            }),
            _ => {}
        }
    }

    /// Wentylator nie może być przeniesiony wcześniej niż to miejsce (poprzednia zmiana
    /// wentylatora, zmiana filamentu, własny G-code, początek warstwy).
    pub(crate) fn fan_barrier_here(&mut self) {
        self.fan_moves.clear();
        self.fan_barrier = self.out.len();
    }

    /// Wentylator nawisu / mostu (`fan_speedup_time`): polecenie wstawiane tyle sekund przed
    /// bieżącym miejscem (czas ruchów bez przyspieszeń), z podziałem ruchu, w którym wypada;
    /// najwcześniej przy ostatniej barierze. `aux` – dodatkowy (boczny) wentylator [%] podnoszony
    /// razem z nim (w drukarkach bez niego pomijany).
    pub(crate) fn fan_up_early(&mut self, percent: f64, aux: f64) {
        let v = (percent.clamp(0.0, 100.0) * 2.55).round() as i64;
        let s = self.s;
        let aux_cmd = s.aux.as_ref().map(|c| (c.level(aux), c));
        let part_up = v > self.st.fan;
        let aux_up = aux_cmd.as_ref().is_some_and(|(l, _)| *l > self.st.aux);
        let lead = self.s.fan_speedup;
        if !(part_up || aux_up) || lead <= 0.0 || self.fan_moves.is_empty() {
            self.set_fan(percent);
            self.set_aux(aux);
            return;
        }
        let mut cmd = String::new();
        // Rozruch (`fan_kickstart`): wcześniej 100%, docelowa prędkość po czasie rozruchu.
        let kick = part_up && self.s.fan_kickstart > 0.0 && v < 255;
        if part_up {
            let _ = writeln!(cmd, "M106 S{}", if kick { 255 } else { v });
        }
        let mut aux_level = None;
        if let Some((l, c)) = aux_cmd.filter(|_| aux_up) {
            let _ = writeln!(cmd, "{}", c.line(l));
            aux_level = Some(l);
        }
        let mut left = lead;
        let mut at = self.fan_barrier;
        let mut replace: Option<(usize, usize, String)> = None;
        for m in self.fan_moves.iter().rev() {
            if m.t < left {
                left -= m.t;
                continue;
            }
            // Ruch, w trakcie którego wypada początek: podział (albo polecenie przed nim).
            let f = 1.0 - left / m.t;
            at = m.start;
            if f > 1e-3
                && m.single
                && let Some((a, b)) =
                    split_move(self.out[m.start..m.end].trim_end(), f, m.from, m.de, self.s.relative_e)
            {
                replace = Some((m.start, m.end, format!("{a}\n{cmd}{b}\n")));
            }
            break;
        }
        match replace {
            Some((a, b, text)) => self.out.replace_range(a..b, &text),
            None => self.out.insert_str(at, &cmd),
        }
        if part_up {
            self.st.fan = v;
            self.st.kick = None;
        }
        if let Some(l) = aux_level {
            self.st.aux = l;
        }
        self.fan_barrier_here();
        if kick {
            // Część rozruchu minęła w wyprzedzeniu; reszta – w kolejnych ruchach.
            self.st.kick = Some((v, (self.s.fan_kickstart - lead).max(0.0)));
            self.kick_progress(0.0);
        }
        // Drugi wentylator bez podniesienia (np. niższy) – zmiana w bieżącym miejscu.
        if !part_up {
            self.set_fan(percent);
        }
        if !aux_up {
            self.set_aux(aux);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::split_move;

    #[test]
    fn moves_split_with_extrusion() {
        let (a, b) = split_move("G1 X110 Y100 E0.5 F3600", 0.25, (100.0, 100.0), 0.5, true).unwrap();
        assert_eq!(a, "G1 X102.5 Y100 E0.125 F3600");
        assert_eq!(b, "G1 X110 Y100 E0.375");
        // Absolutne E: pierwszy kawałek kończy się wcześniej, drugi na tej samej wartości.
        let (a, b) = split_move("G1 X110 Y100 E10.5", 0.5, (100.0, 100.0), 0.5, false).unwrap();
        assert_eq!(a, "G1 X105 Y100 E10.25");
        assert_eq!(b, "G1 X110 Y100 E10.5");
        let (a, b) = split_move("G0 X100 Y120 F12000", 0.5, (100.0, 100.0), 0.0, true).unwrap();
        assert_eq!((a.as_str(), b.as_str()), ("G0 X100 Y110 F12000", "G0 X100 Y120"));
        // Ruchy z Z, łuki i sam E – bez podziału.
        assert!(split_move("G1 X1 Y1 Z0.4 E0.1", 0.5, (0.0, 0.0), 0.1, true).is_none());
        assert!(split_move("G2 X1 Y1 I1 J0 E0.1", 0.5, (0.0, 0.0), 0.1, true).is_none());
        assert!(split_move("G1 E-0.8 F2400", 0.5, (0.0, 0.0), -0.8, true).is_none());
    }
}
