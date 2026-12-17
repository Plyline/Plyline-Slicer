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
    // Komentarz (np. znacznik wygładzania przepływu) – przepisany na obie części ruchu.
    let (code, comment) = match line.find(';') {
        Some(i) => (&line[..i], Some(&line[i..])),
        None => (line, None),
    };
    let mut words = code.split_whitespace();
    let g = words.next().filter(|g| *g == "G0" || *g == "G1")?;
    let (mut x, mut y, mut e, mut feed) = (None, None, None, None);
    for w in words {
        if !w.is_char_boundary(1) {
            return None;
        }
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
    if let Some(c) = comment {
        let _ = write!(a, " {c}");
        let _ = write!(b, " {c}");
    }
    Some((a, b))
}

/// Punkt końcowy (X, Y) wiersza ruchu.
fn end_xy(line: &str) -> Option<(f64, f64)> {
    let (mut x, mut y) = (None, None);
    for w in line.split_whitespace().skip(1) {
        match w.split_at(1) {
            ("X", v) => x = v.parse::<f64>().ok(),
            ("Y", v) => y = v.parse::<f64>().ok(),
            _ => {}
        }
    }
    Some((x?, y?))
}

impl Emitter<'_> {
    /// Zapamiętuje ruch ostatniego wiersza (wywoływane z `push_block`).
    pub(crate) fn note_fan_move(&mut self, dx: f64, dy: f64, dz: f64, de: f64, feed: f64) {
        if self.s.fan_speedup <= 0.0 || feed <= 0.0 {
            return;
        }
        let d = (dx * dx + dy * dy + dz * dz).sqrt();
        let t = if d > 1e-9 { d / feed } else { de.abs() / feed };
        // Punkt startu we współrzędnych G-code (jak wiersz, który będzie dzielony).
        let from = self.gpos(self.st.x, self.st.y);
        match self.fan_moves.last_mut() {
            Some(m) if m.start == self.line_at => {
                m.t += t;
                m.single = false;
            }
            _ if self.line_at >= self.fan_barrier => {
                self.fan_moves.push(FanMove { start: self.line_at, end: self.out.len(), t, from, de, single: true })
            }
            _ => {}
        }
    }

    /// Wentylator nie może być przeniesiony wcześniej niż to miejsce (poprzednia zmiana
    /// wentylatora, zmiana filamentu, własny G-code, początek warstwy).
    pub(crate) fn fan_barrier_here(&mut self) {
        self.fan_moves.clear();
        self.st.kick_line = None;
        self.fan_barrier = self.out.len();
    }

    /// Miejsce `back` sekund ruchów przed bieżącym (najwcześniej przy barierze).
    fn early_spot(&self, back: f64) -> Spot {
        let mut left = back;
        for m in self.fan_moves.iter().rev() {
            if m.t < left {
                left -= m.t;
                continue;
            }
            // Ruch, w trakcie którego wypada to miejsce: podział (albo polecenie przed nim).
            let f = 1.0 - left / m.t;
            let line = self.out[m.start..m.end].trim_end();
            if f > 1e-3 && m.single && split_move(line, f, m.from, m.de, self.s.relative_e).is_some() {
                return Spot { at: m.start, end: m.end, split: Some((f, m.from, m.de)), achieved: back };
            }
            return Spot { at: m.start, end: m.end, split: None, achieved: back - left + m.t };
        }
        Spot { at: self.fan_barrier, end: self.fan_barrier, split: None, achieved: back - left }
    }

    /// Tekst zastępujący `out[sp.at..]`: polecenie `cmd` przed wierszem ruchu albo w jego podziale;
    /// `then` – drugie polecenie w tym samym ruchu (ułamek drogi), dalej niż pierwsze.
    fn spot_text(&self, sp: &Spot, cmd: &str, then: Option<(f64, &str)>) -> (usize, usize, String) {
        let Some((f, from, de)) = sp.split else { return (sp.at, sp.at, cmd.to_string()) };
        let rel = self.s.relative_e;
        let line = self.out[sp.at..sp.end].trim_end();
        let Some((a, b)) = split_move(line, f, from, de, rel) else { return (sp.at, sp.at, cmd.to_string()) };
        let mut tail = format!("{b}\n");
        if let Some((g, cmd2)) = then {
            // Drugi podział – w drugiej części ruchu, od punktu pierwszego.
            // Koniec pierwszej części = początek drugiej.
            let mid = end_xy(&a).unwrap_or(from);
            let g2 = ((g - f) / (1.0 - f)).clamp(0.0, 1.0);
            tail = match split_move(&b, g2, mid, de * (1.0 - f), rel) {
                Some((b1, b2)) if g2 > 1e-3 => format!("{b1}\n{cmd2}{b2}\n"),
                _ => format!("{cmd2}{b}\n"),
            };
        }
        (sp.at, sp.end, format!("{a}\n{cmd}{tail}"))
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
        // Rozruch (`fan_kickstart`, Orca FanMover z wyprzedzeniem: każde podniesienie): 100% przez
        // `fan_kickstart` × wzrost / 100%, licząc od wcześniej wstawionego polecenia.
        let kick = if part_up && v < 255 { self.kick_time(v, 0) } else { 0.0 };
        let mut cmd = String::new();
        if part_up {
            let _ = writeln!(cmd, "M106 S{}", if kick > 0.0 { 255 } else { v });
        }
        let mut aux_level = None;
        if let Some((l, c)) = aux_cmd.filter(|_| aux_up) {
            let _ = writeln!(cmd, "{}", c.line(l));
            aux_level = Some(l);
        }
        let spot = self.early_spot(lead);
        let target_cmd = format!("M106 S{v}\n");
        // Rozruch krótszy niż osiągnięte wyprzedzenie – docelowa prędkość też w wyprzedzeniu.
        let target = (kick > 0.0 && kick + 1e-9 < spot.achieved).then(|| self.early_spot(spot.achieved - kick));
        // Zmiany od końca, żeby wcześniejsze pozycje pozostały ważne; docelowy poziom poprzedniego
        // rozruchu za nowym poleceniem obniżyłby wentylator – usuwany (jak FanMover).
        let mut ops: Vec<(usize, usize, String)> = Vec::new();
        if let Some((a, b)) = self.st.kick_line.take()
            && a >= spot.at
        {
            ops.push((a, b, String::new()));
        }
        match &target {
            // Oba polecenia w tym samym ruchu – dwa podziały.
            Some(t) if t.at == spot.at => {
                let g = t.split.map_or(1.0, |x| x.0);
                if spot.split.is_some() {
                    ops.push(self.spot_text(&spot, &cmd, Some((g, &target_cmd))));
                } else {
                    let (_, _, text) = self.spot_text(t, &target_cmd, None);
                    ops.push((spot.at, spot.end, format!("{cmd}{text}")));
                }
            }
            Some(t) => {
                ops.push(self.spot_text(t, &target_cmd, None));
                ops.push(self.spot_text(&spot, &cmd, None));
            }
            None => ops.push(self.spot_text(&spot, &cmd, None)),
        }
        // Malejąco wg początku; przy równym – najpierw usunięcie, potem wstawienia.
        ops.sort_by(|x, y| y.0.cmp(&x.0).then((y.1 - y.0).cmp(&(x.1 - x.0))));
        for (a, b, text) in ops {
            self.out.replace_range(a..b, &text);
        }
        if part_up {
            self.st.fan = v;
            self.st.kick = None;
        }
        if let Some(l) = aux_level {
            self.st.aux = l;
        }
        self.fan_barrier_here();
        if kick > 0.0 && target.is_none() {
            // Część rozruchu minęła w wyprzedzeniu; reszta – w kolejnych ruchach.
            self.st.kick = Some((v, kick - spot.achieved));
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

/// Miejsce wstawienia polecenia: przed wierszem ruchu `out[at..end]` albo w jego podziale
/// (ułamek drogi, punkt startu i ruch E wiersza); `achieved` – czas ruchów od tego miejsca do
/// bieżącego [s].
struct Spot {
    at: usize,
    end: usize,
    split: Option<(f64, (f64, f64), f64)>,
    achieved: f64,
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
        // Znacznik wygładzania przepływu na obu częściach (ten sam blok).
        let (a, b) = split_move("G1 X110 Y100 E0.5 ;_PE 7 3 0 2 5", 0.5, (100.0, 100.0), 0.5, true).unwrap();
        assert!(a.ends_with(" ;_PE 7 3 0 2 5") && b.ends_with(" ;_PE 7 3 0 2 5"), "{a} | {b}");
        assert!(split_move("G1 Xé Y1", 0.5, (0.0, 0.0), 0.0, true).is_none());
        assert!(split_move("G2 X1 Y1 I1 J0 E0.1", 0.5, (0.0, 0.0), 0.1, true).is_none());
        assert!(split_move("G1 E-0.8 F2400", 0.5, (0.0, 0.0), -0.8, true).is_none());
    }
}
