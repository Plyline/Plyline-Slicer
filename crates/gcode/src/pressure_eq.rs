// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wygładzanie zmian przepływu (Orca `max_volumetric_extrusion_rate_slope`, w PrusaSlicerze
//! „Pressure equalizer”): przepływ objętościowy [mm³/s] zmienia się najwyżej o zadaną wartość
//! na sekundę – przy przejściu z szybkiej linii na wolną (i odwrotnie) ruchy przed / po zmianie
//! są dzielone na odcinki `max_volumetric_extrusion_rate_slope_segment_length` z rosnącą albo
//! malejącą prędkością.
//!
//! Przeniesienie `GCode/PressureEqualizer.cpp` z OrcaSlicera: działa na tekście G-code warstwy.
//! Ruchy ekstruzji ścieżek (te wolno spowalniać – w Orce blok `;_EXTRUDE_SET_SPEED`) mają na
//! końcu znacznik [`TAG`] z numerem bloku estymacji czasu, typem linii, filamentem i odcinkiem
//! ścieżki; wynik nie zawiera znaczników, a podzielone ruchy wracają jako nowe bloki.

use super::num;
use slicer::Role;
use std::fmt::Write as _;

/// Znacznik ruchu ekstruzji ścieżki: `;_PE blok typ filament ścieżka odcinek`.
pub(crate) const TAG: &str = " ;_PE ";

/// Ile wierszy wstecz sięga wyrównanie (Orca `max_look_back_limit`).
const LOOK_BACK: usize = 128;
/// Najdłuższy przejazd [mm] między ekstruzjami traktowanymi jak jedna ciągła linia
/// (Orca `max_ignored_gap_between_extruding_segments`).
const MAX_GAP: f64 = 3.0;
/// Zmiana przepływu poniżej 10 mm³/min nie dzieli ruchu (Orca `NON_TRIVIAL_RATE_DELTA`).
const TRIVIAL_DELTA: f64 = 10.0;
/// Typy linii: 0 – brak (ruchy spoza ścieżek), 1…14 – [`Role`], 15 – ściana nad pustką
/// (Orca `erOverhangPerimeter`).
const ROLES: usize = 16;
const OVERHANG: u8 = 15;

/// Numer typu linii w znaczniku.
pub(crate) fn role_code(role: Role, hanging: bool) -> u8 {
    if hanging && matches!(role, Role::OuterWall | Role::InnerWall) {
        return OVERHANG;
    }
    1 + match role {
        Role::Skirt => 0,
        Role::Brim => 1,
        Role::OuterWall => 2,
        Role::InnerWall => 3,
        Role::GapFill => 4,
        Role::SparseInfill => 5,
        Role::SolidInfill => 6,
        Role::TopSolidInfill => 7,
        Role::BridgeInfill => 8,
        Role::InternalBridgeInfill => 9,
        Role::Support => 10,
        Role::SupportInterface => 11,
        Role::Ironing => 12,
        Role::WipeTower => 13,
    }
}

const EXTERNAL: u8 = 3;
const BRIDGE: u8 = 9;
const IRONING: u8 = 13;

#[derive(Debug, Clone)]
pub(crate) struct PeConfig {
    /// Największa zmiana przepływu [mm³/s²].
    pub slope: f64,
    /// Długość odcinków podziału [mm].
    pub segment: f64,
    /// Tylko ściany zewnętrzne i nawisy (`extrusion_rate_smoothing_external_perimeter_only`).
    pub external_only: bool,
    pub relative_e: bool,
    /// Pole przekroju filamentu każdego narzędzia [mm²].
    pub fil_area: Vec<f64>,
}

/// Odcinek podzielonego ruchu (do estymacji czasu): przesunięcie, ruch E i prędkość [mm/s].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Piece {
    pub d: [f64; 4],
    pub feed: f64,
}

#[derive(Debug, Default)]
pub(crate) struct PeOutput {
    pub text: String,
    /// Bloki zastąpione odcinkami (numer bloku → odcinki w kolejności).
    pub pieces: Vec<(usize, Vec<Piece>)>,
    /// Średnia prędkość [mm/s] zmienionych odcinków ścieżek: (ścieżka, odcinek, prędkość).
    pub seg_speeds: Vec<(usize, usize, f64)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Other,
    Extrude,
    Move,
    Retract,
    Unretract,
}

#[derive(Debug, Clone)]
struct Line {
    raw: String,
    kind: Kind,
    /// X, Y, Z, E (bezwzględne, narastająco), F [mm/min] przed i po ruchu.
    start: [f64; 5],
    end: [f64; 5],
    has: [bool; 3],
    role: u8,
    adjustable: bool,
    tool: usize,
    block: Option<usize>,
    seg: Option<(usize, usize)>,
    /// Przepływ [mm³/min]: nominalny, na początku i na końcu.
    rate: f64,
    rate_start: f64,
    rate_end: f64,
    slope_pos: f64,
    slope_neg: f64,
    modified: bool,
}

impl Line {
    fn extruding(&self) -> bool {
        self.kind == Kind::Extrude
    }
    fn dist_xy(&self) -> f64 {
        (self.end[0] - self.start[0]).hypot(self.end[1] - self.start[1])
    }
    fn dist_xyz(&self) -> f64 {
        let d: Vec<f64> = (0..3).map(|i| self.end[i] - self.start[i]).collect();
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
    }
    fn feedrate(&self) -> f64 {
        self.end[4]
    }
    fn correction_avg(&self) -> f64 {
        (0.5 * (self.rate_start + self.rate_end) / self.rate).max(0.05)
    }
}

/// Wygładza warstwę `text`; `pos` – pozycja (X, Y, Z, E, F [mm/min]) przed nią, `tool` – filament.
pub(crate) fn process(text: &str, cfg: &PeConfig, pos: [f64; 5], tool: usize) -> PeOutput {
    let mut st = Parser { pos, tool, relative: cfg.relative_e };
    let mut lines: Vec<Line> = text.lines().map(|l| st.parse(l, cfg)).collect();
    let slope = cfg.slope * 3600.0;
    let mut slopes = [(slope, slope); ROLES];
    // Bez wyrównywania przed i po prasowaniu.
    slopes[IRONING as usize] = (0.0, 0.0);
    // Ciągłe odcinki ekstruzji (z krótkimi przejazdami) – wyrównanie oknem przesuwanym.
    let n = lines.len();
    let mut end = 0usize;
    while end < n {
        let Some(begin) = (end..n).find(|&i| lines[i].extruding()) else { break };
        end = begin;
        loop {
            let after = (end..n).find(|&i| !lines[i].extruding()).unwrap_or(n);
            end = after.saturating_sub(1).max(begin);
            let cont = beyond_gap(&lines, end);
            if cont > end {
                end = cont;
            } else {
                break;
            }
        }
        for i in begin..end {
            adjust(&mut lines, begin.max(i.saturating_sub(LOOK_BACK)), i, &slopes, cfg.external_only);
        }
        end += 1;
    }
    let mut out = PeOutput { text: String::with_capacity(text.len() + text.len() / 8), ..Default::default() };
    let mut w = Writer { f: pos[4], relative: cfg.relative_e, seg: cfg.segment.max(0.1) };
    for line in &mut lines {
        w.output(line, &mut out);
    }
    out
}

struct Parser {
    pos: [f64; 5],
    tool: usize,
    relative: bool,
}

impl Parser {
    fn parse(&mut self, raw: &str, cfg: &PeConfig) -> Line {
        let (code, tag) = match raw.find(TAG) {
            Some(i) => (&raw[..i], Some(&raw[i + TAG.len()..])),
            None => (raw, None),
        };
        let nums: Vec<usize> =
            tag.map(|t| t.split_whitespace().filter_map(|w| w.parse().ok()).collect()).unwrap_or_default();
        let tagged = nums.len() == 5;
        if tagged {
            self.tool = nums[2];
        }
        let mut line = Line {
            raw: code.to_string(),
            kind: Kind::Other,
            start: self.pos,
            end: self.pos,
            has: [false; 3],
            role: if tagged { nums[1] as u8 } else { 0 },
            adjustable: tagged,
            tool: self.tool,
            block: tagged.then(|| nums[0]),
            seg: tagged.then(|| (nums[3], nums[4])),
            rate: 0.0,
            rate_start: 0.0,
            rate_end: 0.0,
            slope_pos: 0.0,
            slope_neg: 0.0,
            modified: false,
        };
        let body = code.split(';').next().unwrap_or("").trim();
        let mut words = body.split_whitespace();
        let Some(cmd) = words.next() else { return line };
        let cmd = cmd.to_ascii_uppercase();
        match cmd.as_str() {
            "G0" | "G1" => {
                let mut new = self.pos;
                let mut changed = [false; 5];
                for w in words {
                    let (k, v) = w.split_at(1);
                    let i = match k.to_ascii_uppercase().as_str() {
                        "X" => 0,
                        "Y" => 1,
                        "Z" => 2,
                        "E" => 3,
                        "F" => 4,
                        _ => continue,
                    };
                    let Ok(mut x) = v.parse::<f64>() else { continue };
                    if i < 3 {
                        line.has[i] = true;
                    }
                    if i == 3 && self.relative {
                        x += self.pos[3];
                    }
                    new[i] = x;
                    changed[i] = new[i] != self.pos[i];
                }
                if changed[3] {
                    let de = new[3] - self.pos[3];
                    if de < 0.0 {
                        line.kind = Kind::Retract;
                    } else if !changed[0] && !changed[1] && !changed[2] {
                        line.kind = Kind::Unretract;
                    } else {
                        line.kind = Kind::Extrude;
                        let d: Vec<f64> = (0..3).map(|i| new[i] - self.pos[i]).collect();
                        let len2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                        let area = cfg.fil_area.get(self.tool).or(cfg.fil_area.last()).copied().unwrap_or(2.405);
                        let rate = area * new[4] * (de * de / len2.max(1e-18)).sqrt();
                        (line.rate, line.rate_start, line.rate_end) = (rate, rate, rate);
                    }
                } else if changed[0] || changed[1] || changed[2] {
                    line.kind = Kind::Move;
                }
                self.pos = new;
            }
            "G92" => {
                for w in words {
                    let (k, v) = w.split_at(1);
                    let i = match k.to_ascii_uppercase().as_str() {
                        "X" => 0,
                        "Y" => 1,
                        "Z" => 2,
                        "E" => 3,
                        _ => continue,
                    };
                    self.pos[i] = v.parse().unwrap_or(0.0);
                }
            }
            "G10" | "G22" => line.kind = Kind::Retract,
            "G11" | "G23" => line.kind = Kind::Unretract,
            c if c.starts_with('T') => {
                if let Ok(t) = c[1..].parse::<usize>() {
                    self.tool = t;
                }
            }
            _ => {}
        }
        line.end = self.pos;
        line.tool = self.tool;
        line
    }
}

/// Pierwszy wiersz ekstruzji za krótkim przejazdem po `idx` (Orca
/// `advance_segment_beyond_small_gap`); `idx`, gdy przerwa jest za długa.
fn beyond_gap(lines: &[Line], idx: usize) -> usize {
    let mut dist = 0.0;
    for (k, l) in lines.iter().enumerate().skip(idx + 1) {
        if l.extruding() {
            return k;
        }
        dist += l.dist_xy();
        if dist > MAX_GAP {
            return idx;
        }
    }
    idx
}

/// Czy typ linii jest wyłączony ze zmian (mosty, prasowanie, a przy „tylko zewnętrzne” wszystko
/// poza ścianą zewnętrzną i nawisami).
fn fixed(line: &Line, external_only: bool) -> bool {
    !line.adjustable
        || line.role == BRIDGE
        || line.role == IRONING
        || (external_only && line.role != EXTERNAL && line.role != OVERHANG)
}

/// Orca `PressureEqualizer::adjust_volumetric_rate`: ogranicza przepływ wierszy `first..=last`
/// wstecz (zwalnianie przed wolniejszym) i w przód (przyspieszanie po wolniejszym).
fn adjust(lines: &mut [Line], first: usize, last: usize, slopes: &[(f64, f64); ROLES], external_only: bool) {
    if last - first < 2 || !lines[last].extruding() {
        return;
    }
    let mut idx = last;
    let mut per_role = [f64::MAX; ROLES];
    per_role[lines[idx].role as usize] = lines[idx].rate_start;
    while idx != first {
        let mut prev = idx - 1;
        while !lines[prev].extruding() && prev != first {
            prev -= 1;
        }
        if !lines[prev].extruding() {
            break;
        }
        if lines[idx].role == IRONING {
            idx = prev;
            continue;
        }
        let rate_succ = lines[idx].rate_start;
        idx = prev;
        let line = &mut lines[idx];
        for (r, slot) in per_role.iter_mut().enumerate().skip(1) {
            let slope = slopes[r].1;
            if slope == 0.0 || *slot == f64::MAX {
                continue;
            }
            let mut rate_end = *slot;
            if r == line.role as usize && rate_succ < rate_end {
                rate_end = rate_succ;
            }
            if fixed(line, external_only) {
                rate_end = line.rate_end;
            } else if line.rate_end > rate_end {
                line.rate_end = rate_end;
                line.slope_neg = slope;
                line.modified = true;
            } else if r == line.role as usize {
                rate_end = line.rate_end;
            }
            if line.adjustable {
                let rate_start =
                    (rate_end * rate_end + 2.0 * line.rate * line.dist_xyz() * slope / line.feedrate()).sqrt();
                if rate_start < line.rate_start {
                    line.rate_start = rate_start;
                    line.slope_neg = slope;
                    line.modified = true;
                }
            }
            if line.role != IRONING {
                *slot = line.rate_start;
            }
        }
    }
    let mut per_role = [f64::MAX; ROLES];
    per_role[lines[idx].role as usize] = lines[idx].rate_end;
    while idx != last {
        let mut next = idx + 1;
        while !lines[next].extruding() && next != last {
            next += 1;
        }
        if !lines[next].extruding() {
            break;
        }
        if lines[idx].role == IRONING {
            idx = next;
            continue;
        }
        let rate_prec = lines[idx].rate_end;
        idx = next;
        let line = &mut lines[idx];
        for (r, slot) in per_role.iter_mut().enumerate().skip(1) {
            let slope = slopes[r].0;
            if slope == 0.0 || *slot == f64::MAX {
                continue;
            }
            let mut rate_start = *slot;
            if fixed(line, external_only) {
                rate_start = line.rate_start;
            } else if r == line.role as usize && rate_prec < rate_start {
                rate_start = rate_prec;
            }
            if line.rate_start > rate_start {
                line.rate_start = rate_start;
                line.slope_pos = slope;
                line.modified = true;
            } else if r == line.role as usize {
                rate_start = line.rate_start;
            }
            if line.adjustable {
                let rate_end =
                    (rate_start * rate_start + 2.0 * line.rate * line.dist_xyz() * slope / line.feedrate()).sqrt();
                if rate_end < line.rate_end {
                    line.rate_end = rate_end;
                    line.slope_pos = slope;
                    line.modified = true;
                }
            }
            if line.role != IRONING {
                *slot = line.rate_end;
            }
        }
    }
}

struct Writer {
    /// Prędkość ustawiona w drukarce [mm/min].
    f: f64,
    relative: bool,
    seg: f64,
}

impl Writer {
    /// Wiersz bez zmian (znacznik usunięty); prędkość dopisana, gdy poprzedni podzielony ruch
    /// zostawił inną.
    fn plain(&mut self, line: &Line, out: &mut PeOutput) {
        let mut raw = line.raw.trim_end().to_string();
        let is_move = matches!(line.kind, Kind::Extrude | Kind::Move | Kind::Retract | Kind::Unretract)
            && raw.split_whitespace().next().is_some_and(|c| c == "G1" || c == "G0");
        if is_move {
            let has_f = raw.split(';').next().unwrap_or("").split_whitespace().any(|w| w.starts_with('F'));
            if has_f {
                self.f = line.end[4];
            } else if (line.end[4] - self.f).abs() > 1e-6 {
                let (code, comment) = match raw.find(';') {
                    Some(i) => (raw[..i].trim_end().to_string(), Some(raw[i..].to_string())),
                    None => (raw.clone(), None),
                };
                raw = format!("{code} F{}", num(line.end[4], 0));
                if let Some(c) = comment {
                    let _ = write!(raw, " {c}");
                }
                self.f = line.end[4];
            }
        }
        out.text.push_str(&raw);
        out.text.push('\n');
    }

    /// Odcinek od `a` do `b` (X, Y, Z, E) z prędkością `feed` [mm/min] (Orca `push_line_to_output`).
    fn piece(&mut self, line: &Line, a: &[f64; 5], b: &[f64; 5], feed: f64, acc: &mut Vec<Piece>) -> String {
        let feed = (feed.max(60.0) / 60.0).round() * 60.0;
        let mut l = String::from("G1");
        for (i, axis) in ['X', 'Y', 'Z'].into_iter().enumerate() {
            if line.has[i] {
                let _ = write!(l, " {axis}{}", num(b[i], 3));
            }
        }
        let e = if self.relative { b[3] - a[3] } else { b[3] };
        let _ = write!(l, " E{}", num(e, 5));
        if (feed - self.f).abs() > 1e-6 {
            let _ = write!(l, " F{}", num(feed, 0));
            self.f = feed;
        }
        l.push('\n');
        acc.push(Piece { d: [b[0] - a[0], b[1] - a[1], b[2] - a[2], b[3] - a[3]], feed: feed / 60.0 });
        l
    }

    /// Orca `PressureEqualizer::output_gcode_line`.
    fn output(&mut self, line: &mut Line, out: &mut PeOutput) {
        if !line.modified {
            self.plain(line, out);
            return;
        }
        let l = line.dist_xyz();
        let mut n = (l / self.seg).ceil().max(1.0) as usize;
        let delta = (line.rate_end - line.rate_start)
            .abs()
            .max((line.rate - line.rate_start).abs())
            .max((line.rate - line.rate_end).abs());
        let mut acc = Vec::new();
        let mut text = String::new();
        let lerp = |a: &[f64; 5], b: &[f64; 5], t: f64| -> [f64; 5] {
            let mut p = *a;
            for i in 0..4 {
                p[i] = a[i] + (b[i] - a[i]) * t;
            }
            p
        };
        if n == 1 || delta.round() < TRIVIAL_DELTA {
            let feed = line.feedrate() * line.correction_avg();
            let (a, b) = (line.start, line.end);
            text += &self.piece(line, &a, &b, feed, &mut acc);
        } else {
            let original = line.feedrate();
            let start_f = line.rate_start * line.end[4] / line.rate;
            let end_f = line.rate_end * line.end[4] / line.rate;
            let (s0, e0) = (line.start, line.end);
            let mut done = false;
            // Przyspieszenie, stały odcinek i hamowanie, gdy oba końce są wolniejsze od środka.
            if line.rate > line.rate_start && line.rate > line.rate_end {
                let extrusion = l * line.rate / original;
                let max_sloped = extrusion - extrusion * self.seg / l;
                let (e2, e02, e12) =
                    (line.rate * line.rate, line.rate_start * line.rate_start, line.rate_end * line.rate_end);
                let (sp, sn) = (line.slope_pos, line.slope_neg);
                let mut peak = line.rate;
                let mut ok = sp > 0.0 && sn > 0.0 && max_sloped > 0.0;
                if ok && (e2 - e02) / 2.0 / sp + (e2 - e12) / 2.0 / sn > max_sloped {
                    peak = ((2.0 * max_sloped * sp * sn + sn * e02 + sp * e12) / (sp + sn)).sqrt();
                    ok = peak > line.rate_start && peak > line.rate_end;
                }
                if ok && (peak - line.rate_start).abs().min((peak - line.rate_end).abs()).round() >= TRIVIAL_DELTA {
                    let peak_f = original * peak / line.rate;
                    let l_acc = (peak - line.rate_start) / sp * (peak_f + start_f) / 2.0;
                    let l_dec = (peak - line.rate_end) / sn * (peak_f + end_f) / 2.0;
                    let acc_end = lerp(&s0, &e0, l_acc / l);
                    let k = (l_acc / self.seg).ceil().max(1.0) as usize;
                    let mut a = s0;
                    for i in 1..=k {
                        let b = lerp(&s0, &acc_end, i as f64 / k as f64);
                        let f = start_f + (peak_f - start_f) * (i as f64 - 0.5) / k as f64;
                        text += &self.piece(line, &a, &b, f, &mut acc);
                        a = b;
                    }
                    let dec_start = lerp(&s0, &e0, (l - l_dec) / l);
                    text += &self.piece(line, &a, &dec_start, peak_f, &mut acc);
                    a = dec_start;
                    let k = (l_dec / self.seg).ceil().max(1.0) as usize;
                    for i in 1..=k {
                        let b = lerp(&dec_start, &e0, i as f64 / k as f64);
                        let f = peak_f + (end_f - peak_f) * (i as f64 - 0.5) / k as f64;
                        text += &self.piece(line, &a, &b, f, &mut acc);
                        a = b;
                    }
                    done = true;
                }
            }
            if !done {
                // Jedno nachylenie (Orca `single_slope_fallback`).
                let accelerating = line.rate_start < line.rate_end;
                let feed_avg = 0.5 * (start_f + end_f);
                let slope = if accelerating { line.slope_pos } else { line.slope_neg };
                let t_total = l / feed_avg.max(1e-9);
                let t_acc = if slope > 0.0 { (line.rate_start - line.rate_end).abs() / slope } else { t_total };
                let (mut l_acc, mut l_steady) = (l, 0.0);
                if t_acc < t_total {
                    l_acc = t_acc * feed_avg;
                    l_steady = l - l_acc;
                    if l_steady < 0.5 * self.seg {
                        l_acc = l;
                        l_steady = 0.0;
                    } else {
                        n = (l_acc / self.seg).ceil().max(1.0) as usize;
                    }
                }
                let (mut ps, mut pe) = (s0, e0);
                ps[4] = start_f;
                pe[4] = end_f;
                let mut a = s0;
                let mut tail = None;
                if l_steady > 0.0 {
                    if accelerating {
                        tail = Some(e0);
                        let t = l_acc / l;
                        pe = lerp(&ps, &e0, t);
                        pe[4] = end_f;
                    } else {
                        let b = lerp(&ps, &e0, l_steady / l);
                        text += &self.piece(line, &a, &b, start_f, &mut acc);
                        a = b;
                        let f = ps[4];
                        ps = b;
                        ps[4] = f;
                    }
                }
                for i in 1..n {
                    let b = lerp(&ps, &pe, i as f64 / n as f64);
                    let f = ps[4] + (pe[4] - ps[4]) * (i as f64 - 0.5) / n as f64;
                    text += &self.piece(line, &a, &b, f, &mut acc);
                    a = b;
                }
                match tail {
                    Some(end) => {
                        text += &self.piece(line, &a, &pe, pe[4], &mut acc);
                        a = pe;
                        text += &self.piece(line, &a, &end, pe[4], &mut acc);
                    }
                    None => text += &self.piece(line, &a, &pe, pe[4], &mut acc),
                }
            }
        }
        // Prędkość drukarki po ruchu (następne wiersze bez `F` dostają ją z powrotem).
        out.text.push_str(&text);
        if let (Some(b), false) = (line.block, acc.is_empty()) {
            let len: f64 = acc.iter().map(|p| (p.d[0] * p.d[0] + p.d[1] * p.d[1] + p.d[2] * p.d[2]).sqrt()).sum();
            let time: f64 =
                acc.iter().map(|p| (p.d[0] * p.d[0] + p.d[1] * p.d[1] + p.d[2] * p.d[2]).sqrt() / p.feed).sum();
            if let Some((path, seg)) = line.seg
                && time > 0.0
            {
                out.seg_speeds.push((path, seg, len / time));
            }
            out.pieces.push((b, acc));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(slope: f64) -> PeConfig {
        PeConfig { slope, segment: 1.0, external_only: false, relative_e: true, fil_area: vec![2.405] }
    }

    /// Ruchy ze znacznikami: `n` ruchów po 5 mm od `x0` z prędkością `f` [mm/min] (0,05 mm E/mm).
    fn moves(text: &mut String, block: &mut usize, x0: f64, n: usize, f: f64, role: u8) -> f64 {
        let mut x = x0;
        for k in 0..n {
            x += 5.0;
            let feed = if k == 0 { format!(" F{f}") } else { String::new() };
            text.push_str(&format!("G1 X{x} Y0 E0.25{feed}{TAG}{block} {role} 0 0 {block}\n"));
            *block += 1;
        }
        x
    }

    fn total_e(text: &str) -> f64 {
        text.lines()
            .filter_map(|l| l.split_whitespace().find(|w| w.starts_with('E')).map(|w| w[1..].parse::<f64>().unwrap()))
            .sum()
    }

    /// Wolno (20 mm/s ≈ 2,4 mm³/s), szybko (200 mm/s ≈ 24 mm³/s) i znów wolno.
    fn slow_fast_slow(role: u8) -> String {
        let mut text = String::from("G1 X0 Y0 F1200\n");
        let mut b = 0;
        let x = moves(&mut text, &mut b, 0.0, 4, 1200.0, role);
        let x = moves(&mut text, &mut b, x, 20, 12000.0, role);
        moves(&mut text, &mut b, x, 4, 1200.0, role);
        text
    }

    #[test]
    fn ramps_flow_between_slow_and_fast_lines_and_keeps_extrusion() {
        let text = slow_fast_slow(4);
        let out = process(&text, &cfg(5.0), [0.0; 5], 0);
        assert!((total_e(&out.text) - 28.0 * 0.25).abs() < 1e-3, "{}", out.text);
        assert!(!out.text.contains(";_PE"));
        // Pierwszy szybki ruch zaczyna się wolno i przyspiesza.
        let pieces = &out.pieces.iter().find(|(b, _)| *b == 4).expect("first fast move split").1;
        assert!(pieces.len() > 1, "{}", out.text);
        assert!(pieces.windows(2).all(|w| w[1].feed >= w[0].feed - 1e-9));
        assert!(pieces[0].feed < 60.0, "{pieces:?}");
        // Ostatni szybki ruch hamuje przed wolnymi.
        let pieces = &out.pieces.iter().find(|(b, _)| *b == 23).expect("last fast move split").1;
        assert!(pieces.windows(2).all(|w| w[1].feed <= w[0].feed + 1e-9), "{pieces:?}");
        // Prędkości odcinków ścieżki do podglądu.
        assert!(out.seg_speeds.iter().any(|&(p, k, v)| p == 0 && k == 4 && v < 200.0));
        // Przy 5 mm³/s² na 100 mm drogi przepływ nie zdąży wzrosnąć do 24 mm³/s.
        let top = out.pieces.iter().flat_map(|(_, ps)| ps.iter().map(|p| p.feed)).fold(0.0, f64::max);
        assert!(top > 25.0 && top < 100.0, "{top}");
    }

    #[test]
    fn external_only_leaves_infill_unchanged() {
        let mut c = cfg(5.0);
        c.external_only = true;
        let text = slow_fast_slow(6);
        let out = process(&text, &c, [0.0; 5], 0);
        assert!(out.pieces.is_empty());
        assert_eq!(out.text, text.lines().map(|l| l.split(TAG).next().unwrap().to_string() + "\n").collect::<String>());
        assert!(!process(&slow_fast_slow(EXTERNAL), &c, [0.0; 5], 0).pieces.is_empty());
        assert!(!process(&slow_fast_slow(OVERHANG), &c, [0.0; 5], 0).pieces.is_empty());
    }

    #[test]
    fn bridges_and_untagged_lines_are_not_changed() {
        assert!(process(&slow_fast_slow(BRIDGE), &cfg(5.0), [0.0; 5], 0).pieces.is_empty());
        let plain: String =
            slow_fast_slow(4).lines().map(|l| l.split(TAG).next().unwrap().to_string() + "\n").collect();
        assert_eq!(process(&plain, &cfg(5.0), [0.0; 5], 0).text, plain);
    }

    #[test]
    fn restores_feed_on_unchanged_lines_after_split_move() {
        let out = process(&slow_fast_slow(4), &cfg(300.0), [0.0; 5], 0);
        // Szybkie ruchy w środku bez zmian dostają z powrotem prędkość 12000.
        let mut f = 0.0_f64;
        for l in out.text.lines() {
            if let Some(w) = l.split_whitespace().find(|w| w.starts_with('F')) {
                f = w[1..].parse().unwrap();
            }
            if l.starts_with("G1 X60 Y0") {
                assert!((f - 12000.0).abs() < 1e-6, "{}", out.text);
            }
        }
    }

    #[test]
    fn high_slope_changes_only_the_boundary_moves() {
        let out = process(&slow_fast_slow(4), &cfg(10_000.0), [0.0; 5], 0);
        let mut blocks: Vec<usize> = out.pieces.iter().map(|(b, _)| *b).collect();
        blocks.sort();
        assert!(blocks.iter().all(|b| [4, 23].contains(b)), "{blocks:?}");
    }
}
