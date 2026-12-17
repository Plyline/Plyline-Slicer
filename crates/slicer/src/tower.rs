// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wieża czyszcząca: po każdej zmianie filamentu nowy filament przepłukuje dyszę
//! w pasie wieży (zygzak o objętości tej zmiany – z macierzy płukania, po odjęciu tego, co
//! wypłukano w wypełnienie / obiekty). Warstwy bez zmian drukują obwód
//! i rzadkie wypełnienie, żeby wieża rosła równo do ostatniej zmiany.
//!
//! Przy rammingu (jedna dysza dla wielu filamentów, MMU) pas zmiany zaczyna się od rzędów
//! rammingu: stary filament jest w nich wyciskany z rosnącą prędkością przed wyciągnięciem
//! (ścieżka z `ramming = true`; przebieg rammingu z ustawień filamentu tworzy generator G-code),
//! a dalej nowy filament przepłukuje dyszę jak zwykle.
//!
//! Kształt jak w OrcaSlicerze (`GCode/WipeTower2.cpp`, `WipeTower.cpp`):
//! - ściana (`wipe_tower_wall_type`): prostokąt, stożek stabilizujący (`generate_support_cone_wall`
//!   – łuki elipsy o promieniu `tan(kąt/2) × (wysokość wieży − z)`, na pierwszej warstwie
//!   wypełnione) albo żebra po przekątnych (`generate_rib_polygon`, malejące z wysokością, wieża
//!   kwadratowa, narożniki zaokrąglone `wipe_tower_fillet_wall`);
//! - przerwy w ścianie przy wejściu każdej zmiany (`prime_tower_skip_points`,
//!   `construct_gap_for_skip_points`, 2,5 szerokości linii);
//! - rzadka część: obwód i pionowe linie co najwyżej `wipe_tower_bridging` od siebie
//!   (`finish_layer`);
//! - obrót wokół lewego dolnego rogu (`wipe_tower_rotation_angle`).

use crate::params::{RamParams, TowerParams, TowerWall, spacing};
use crate::toolpath::{ExtrusionPath, PointAttr, Role};
use core_geom::clip::{self, Join};
use core_geom::{ExPolygon, Point, Polygon, scaled, unscaled};
use std::f64::consts::PI;

/// Prostokąt [x0, y0, x1, y1] w mm.
pub type Rect = [f64; 4];

/// Punkt w układzie wieży [mm] (lewy dolny róg wieży = (0, 0), przed obrotem).
type P2 = (f64, f64);

fn overlaps(a: &Rect, b: &Rect) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

#[derive(Debug, Clone)]
pub struct Tower {
    /// Lewy dolny róg i wymiary, mm.
    pub x0: f64,
    pub y0: f64,
    pub width: f64,
    pub depth: f64,
    /// Szerokość linii.
    lw: f64,
    brim: f64,
    /// Pas rammingu (None = bez rammingu).
    ram: Option<RamParams>,
    /// Mnożnik przepływu i odstępu linii płukania (Orca `wipe_tower_extra_flow`,
    /// `wipe_tower_extra_spacing`; 1 = bez zmian).
    flow: f64,
    spacing: f64,
    /// Ostatnia warstwa wieży (ostatnia zmiana filamentu).
    pub last_layer: usize,
    /// Wysokość wieży (Z jej ostatniej warstwy) – stożek i żebra maleją do zera na górze.
    pub height: f64,
    wall: TowerWall,
    cone_angle: f64,
    /// Rozciągnięcie podstawy stożka w X (Orca `get_wipe_tower_cone_base`).
    cone_scale: f64,
    rib_width: f64,
    rib_length: f64,
    fillet: bool,
    /// Obrót [rad] wokół (x0, y0).
    rot: f64,
    bridging: f64,
    gaps: bool,
    /// Zasięg wieży z brimem względem (x0, y0) po obrocie [mm].
    ext: Rect,
}

/// Jedna wizyta w wieży.
#[derive(Debug, Clone, Copy)]
pub struct Visit<'a> {
    /// Warstwa wydruku i Z warstwy wieży (bez rzadkich warstw wieża jest niżej niż wydruk).
    pub li: usize,
    pub z: f64,
    pub h: f64,
    /// Objętości płukania kolejnych zmian warstwy (pusta = warstwa bez zmian).
    pub volumes: &'a [f64],
    /// Numer wizyty na warstwie (0 = pierwsza).
    pub index: usize,
    /// Ta wizyta drukuje ścianę, brim i rzadką część warstwy wieży (Orca `finish_layer` –
    /// filamentem `wipe_tower_filament` albo nierozpuszczalnym, gdy jest).
    pub finish: bool,
    /// Pas tej zmiany to styk materiałów (Orca `enable_tower_interface_features`).
    pub interface: bool,
}

/// Pole przekroju linii (jak w generatorze G-code).
fn area(w: f64, h: f64) -> f64 {
    if w >= h { (w - h) * h + PI * h * h / 4.0 } else { PI * w * h / 4.0 }
}

/// Szerokość i rozstaw linii płukania [mm] jak w Orce (`WipeTower2`): linia grubsza o dodatkowy
/// przepływ, rozstaw = odstęp linii × przepływ × dodatkowy odstęp (na pierwszej warstwie bez
/// dodatkowego odstępu).
fn purge_line(lw: f64, h: f64, flow: f64, extra_spacing: f64, first: bool) -> (f64, f64) {
    let pitch = spacing(lw, h) * flow * if first { 1.0 } else { extra_spacing };
    (lw * flow, pitch)
}

/// Promień podstawy stożka i rozciągnięcie w X (Orca `WipeTower2::get_wipe_tower_cone_base`).
fn cone_base(width: f64, height: f64, depth: f64, angle: f64) -> (f64, f64) {
    let r = (angle.to_radians() / 2.0).tan() * height;
    let fake = 0.66 * width;
    let diag = (fake / 2.0).hypot(depth / 2.0);
    let mut scale = 1.0;
    if r > diag && fake > 0.0 && depth > 0.0 {
        let sin = 0.5 * depth / diag;
        let tan = depth / fake;
        let t = (r - diag) * sin;
        scale = (fake / 2.0 + t / tan + t * tan) / (fake / 2.0);
    }
    (r, scale)
}

fn to_ex(pts: &[P2]) -> ExPolygon {
    let mut contour = Polygon::new(pts.iter().map(|&(x, y)| Point::new(scaled(x), scaled(y))).collect());
    if !contour.is_ccw() {
        contour.reverse();
    }
    ExPolygon { contour, holes: Vec::new() }
}

fn from_poly(p: &Polygon) -> Vec<P2> {
    p.points.iter().map(|q| (unscaled(q.x), unscaled(q.y))).collect()
}

/// Największy kontur sumy wielokątów.
fn union_outline(polys: &[Vec<P2>]) -> Vec<P2> {
    let ex: Vec<ExPolygon> = polys.iter().map(|p| to_ex(p)).collect();
    clip::union(&ex)
        .into_iter()
        .max_by(|a, b| a.area_mm2().total_cmp(&b.area_mm2()))
        .map(|e| from_poly(&e.contour))
        .unwrap_or_else(|| polys[0].clone())
}

/// Prostokąt wokół odcinka a–b o połowie szerokości `hw` (Orca `generate_rectange`).
fn bar(a: P2, b: P2, hw: f64) -> Vec<P2> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy).max(1e-9);
    let (nx, ny) = (-dy / len * hw, dx / len * hw);
    vec![(a.0 + nx, a.1 + ny), (a.0 - nx, a.1 - ny), (b.0 - nx, b.1 - ny), (b.0 + nx, b.1 + ny)]
}

/// Zaokrąglenie narożników o zakręcie większym niż `tol` łukiem stycznym o promieniu
/// `rounding` (Orca `rounding_polygon`, promień 2 mm, tolerancja 30°).
fn round_corners(poly: &[P2], rounding: f64, tol: f64) -> Vec<P2> {
    let n = poly.len();
    if n < 3 {
        return poly.to_vec();
    }
    let cos_tol = tol.cos().abs();
    let mut out = Vec::with_capacity(n * 4);
    for i in 0..n {
        let a = poly[(i + n - 1) % n];
        let b = poly[i];
        let c = poly[(i + 1) % n];
        let (abl, bcl) = ((b.0 - a.0).hypot(b.1 - a.1), (c.0 - b.0).hypot(c.1 - b.1));
        if abl < 1e-9 || bcl < 1e-9 {
            continue;
        }
        let u = ((b.0 - a.0) / abl, (b.1 - a.1) / abl);
        let v = ((c.0 - b.0) / bcl, (c.1 - b.1) / bcl);
        let cos = (u.0 * v.0 + u.1 * v.1).clamp(-1.0, 1.0);
        if cos.abs() >= cos_tol {
            out.push(b);
            continue;
        }
        let t = rounding.min(abl / 2.1).min(bcl / 2.1);
        let turn = cos.acos();
        let left = (b.0 - u.0 * t, b.1 - u.1 * t);
        // Środek łuku na dwusiecznej kąta wewnętrznego w odległości t / sin(zakręt/2).
        let (bx, by) = (v.0 - u.0, v.1 - u.1);
        let bl = bx.hypot(by).max(1e-12);
        let dist = t / (turn / 2.0).sin().max(1e-9);
        let center = (b.0 + bx / bl * dist, b.1 + by / bl * dist);
        let ccw = u.0 * v.1 - u.1 * v.0 > 0.0;
        let steps = 8;
        let (sx, sy) = (left.0 - center.0, left.1 - center.1);
        for j in 0..=steps {
            let ang = turn * j as f64 / steps as f64 * if ccw { 1.0 } else { -1.0 };
            let (s, c) = ang.sin_cos();
            out.push((center.0 + sx * c - sy * s, center.1 + sx * s + sy * c));
        }
    }
    out
}

/// Długości łuku wierzchołków zamkniętego wielokąta i obwód.
fn arc_lengths(poly: &[P2]) -> (Vec<f64>, f64) {
    let mut s = Vec::with_capacity(poly.len());
    let mut acc = 0.0;
    for i in 0..poly.len() {
        s.push(acc);
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        acc += (b.0 - a.0).hypot(b.1 - a.1);
    }
    (s, acc)
}

fn point_at(poly: &[P2], s: &[f64], total: f64, at: f64) -> P2 {
    let at = at.rem_euclid(total);
    let i = s.partition_point(|&v| v <= at).saturating_sub(1);
    let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
    let len = (b.0 - a.0).hypot(b.1 - a.1).max(1e-12);
    let k = ((at - s[i]) / len).clamp(0.0, 1.0);
    (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k)
}

/// Ściana z przerwami długości `gap` przy punktach `skip` (Orca `construct_gap_for_skip_points`):
/// otwarte odcinki wielokąta; bez punktów – None (ściana zamknięta).
fn cut_gaps(poly: &[P2], skip: &[P2], gap: f64) -> Option<Vec<Vec<P2>>> {
    if skip.is_empty() || poly.len() < 3 {
        return None;
    }
    let (s, total) = arc_lengths(poly);
    if total <= gap * skip.len() as f64 {
        return None;
    }
    // Przerwy [od, do] na obwodzie (do < od + obwód).
    let mut cuts: Vec<(f64, f64)> = skip
        .iter()
        .map(|&q| {
            let mut best = (f64::MAX, 0.0);
            for i in 0..poly.len() {
                let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len2 = (dx * dx + dy * dy).max(1e-12);
                let k = (((q.0 - a.0) * dx + (q.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
                let (px, py) = (a.0 + dx * k, a.1 + dy * k);
                let d = (q.0 - px).hypot(q.1 - py);
                if d < best.0 {
                    best = (d, s[i] + k * len2.sqrt());
                }
            }
            ((best.1 - gap / 2.0).rem_euclid(total), 0.0)
        })
        .map(|(a, _)| (a, a + gap))
        .collect();
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Sklejenie nachodzących przerw (także przez koniec obwodu).
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for c in cuts {
        match merged.last_mut() {
            Some(m) if c.0 <= m.1 => m.1 = m.1.max(c.1),
            _ => merged.push(c),
        }
    }
    if merged.len() > 1 {
        let first = merged[0];
        let last = merged.last_mut().unwrap();
        if last.1 >= first.0 + total {
            last.1 = last.1.max(first.1 + total);
            merged.remove(0);
        }
    }
    let mut out = Vec::new();
    for k in 0..merged.len() {
        let from = merged[k].1;
        let to = if k + 1 < merged.len() { merged[k + 1].0 } else { merged[0].0 + total };
        if to - from < 1e-6 {
            continue;
        }
        let mut pts = vec![point_at(poly, &s, total, from)];
        for lap in [0.0, total, 2.0 * total] {
            for (i, &si) in s.iter().enumerate() {
                let v = si + lap;
                if v > from + 1e-9 && v < to - 1e-9 {
                    pts.push(poly[i]);
                }
            }
        }
        pts.push(point_at(poly, &s, total, to));
        out.push(pts);
    }
    Some(out)
}

impl Tower {
    /// Liczba linii pasa czyszczenia przy warstwie wysokości `h` (linie szerokości `w`).
    fn band_lines(width: f64, lw: f64, w: f64, volume: f64, h: f64) -> usize {
        let len = (width - 2.0 * spacing(lw, h)).max(1.0);
        (volume / (area(w, h) * len)).ceil().max(1.0) as usize
    }

    /// Rzędy wieży (odstęp `spacing`) zajęte przez pas `volume` [mm³]. Przy dodatkowym
    /// przepływie / odstępie – z rzeczywistego zasięgu linii (od dolnej krawędzi pierwszej do
    /// górnej krawędzi ostatniej), żeby żadna linia płukania nie wypadła poza pas.
    fn band_rows(width: f64, lw: f64, volume: f64, h: f64, (flow, extra): (f64, f64), first: bool) -> usize {
        let (w, pitch) = purge_line(lw, h, flow, extra, first);
        let n = Self::band_lines(width, lw, w, volume, h);
        if flow == 1.0 && (extra == 1.0 || first) {
            return n;
        }
        let sp = spacing(lw, h);
        // Pierwsza linia zaczyna się `(sp - lw) / 2` nad dolną krawędzią rzędu (jak zwykłe linie).
        let extent = (sp - lw) / 2.0 + (n - 1) as f64 * pitch + w;
        ((extent / sp) - 1e-9).ceil().max(1.0) as usize
    }

    /// Liczba linii rammingu i liczba rzędów czyszczenia (odstęp `spacing`), które zajmują.
    fn ram_lines(ram: Option<&RamParams>, width: f64, lw: f64, h: f64) -> (usize, usize) {
        let Some(r) = ram else { return (0, 0) };
        let sp = spacing(lw, h);
        let len = (width - 2.0 * sp).max(1.0);
        let lines = (r.volume / (area(r.width, h) * len)).ceil().max(1.0) as usize;
        let rows = ((lines as f64 * r.step) / sp - 1e-9).ceil().max(0.0) as usize;
        (lines, rows)
    }

    /// Rzędy pasów kolejnych zmian warstwy (objętości `volumes` przy wysokości `h`):
    /// (początek pasa z rammingiem, początek czyszczenia, koniec) w rzędach od krawędzi wieży.
    fn bands(&self, h: f64, volumes: &[f64], first: bool) -> Vec<(usize, usize, usize)> {
        let r = Self::ram_lines(self.ram.as_ref(), self.width, self.lw, h).1;
        let mut at = 0;
        volumes
            .iter()
            .map(|&v| {
                let n = Self::band_rows(self.width, self.lw, v, h, (self.flow, self.spacing), first);
                let band = (at, at + r, at + r + n);
                at += r + n;
                band
            })
            .collect()
    }

    /// Wymiary wieży dla zmian w warstwach (`volumes[li]` – objętości płukania kolejnych zmian
    /// warstwy przy wysokości `heights[li]`).
    pub fn depth_for(p: &TowerParams, lw: f64, volumes: &[Vec<f64>], heights: &[f64]) -> f64 {
        let need = volumes
            .iter()
            .zip(heights)
            .enumerate()
            .map(|(li, (vs, &h))| {
                let sp = spacing(lw, h);
                let ram = Self::ram_lines(p.ram.as_ref(), p.width, lw, h).1;
                let fs = (p.extra_flow, p.extra_spacing);
                let lines: usize = vs.iter().map(|&v| Self::band_rows(p.width, lw, v, h, fs, li == 0) + ram).sum();
                lines as f64 * sp + 2.0 * sp
            })
            .fold(0.0, f64::max);
        need.max(10.0)
    }

    /// Szerokość i głębokość wieży. Ściana z żebrami robi wieżę kwadratową o tym samym polu
    /// (Orca `WipeTower2::generate`: `width = align_ceil(sqrt(max_depth × width), linia)`,
    /// potem głębokość od nowa dla tej szerokości).
    pub fn size(p: &TowerParams, lw: f64, volumes: &[Vec<f64>], heights: &[f64]) -> (f64, f64) {
        let depth = Self::depth_for(p, lw, volumes, heights);
        if p.wall != TowerWall::Rib {
            return (p.width, depth);
        }
        let width = (((depth * p.width).sqrt() / lw).ceil() * lw).max(5.0);
        let q = TowerParams { width, ..*p };
        (width, Self::depth_for(&q, lw, volumes, heights))
    }

    #[allow(clippy::too_many_arguments)]
    fn make(p: &TowerParams, lw: f64, depth: f64, height: f64, last_layer: usize, x0: f64, y0: f64) -> Tower {
        let w = p.width;
        let diag = w.hypot(depth);
        let mut t = Tower {
            x0,
            y0,
            width: w,
            depth,
            lw,
            brim: p.brim,
            ram: p.ram,
            flow: p.extra_flow,
            spacing: p.extra_spacing,
            last_layer,
            height: height.max(0.0),
            wall: p.wall,
            cone_angle: p.cone_angle,
            cone_scale: cone_base(w, height, depth, p.cone_angle).1,
            // Orca: żebro nie szersze niż połowa krótszego boku, nie krótsze niż przekątna.
            rib_width: p.rib_width.min(w.min(depth) / 2.0),
            rib_length: (diag + p.extra_rib).max(diag),
            fillet: p.fillet,
            rot: p.rotation.to_radians(),
            bridging: p.bridging.max(1.0),
            // Orca `use_gap_wall`: przerwy także w wieży typu 1, ale nie w ścianie stożka.
            gaps: p.skip_points && p.wall != TowerWall::Cone,
            ext: [0.0; 4],
        };
        // Zasięg: obrys pierwszej warstwy z brimem (i połową linii), po obrocie.
        let h0 = lw.clamp(0.05, 0.2);
        let grow = spacing(lw, h0) / 2.0 + t.brim;
        let ex = clip::offset(&[to_ex(&t.outline(0.0, h0))], scaled(grow), Join::Miter);
        let pts: Vec<P2> = ex.iter().flat_map(|e| from_poly(&e.contour)).map(|q| t.rotate(q)).collect();
        let lo = |f: fn(&P2) -> f64| pts.iter().map(f).fold(f64::MAX, f64::min);
        let hi = |f: fn(&P2) -> f64| pts.iter().map(f).fold(f64::MIN, f64::max);
        t.ext = if pts.is_empty() {
            // Pusty obrys (zdegenerowana wieża) – prostokąt z brimem, żeby wyszukiwanie miejsca
            // zawsze się kończyło.
            [-grow, -grow, w + grow, depth + grow]
        } else {
            [lo(|q| q.0), lo(|q| q.1), hi(|q| q.0), hi(|q| q.1)]
        };
        t
    }

    /// Umieszcza wieżę: w położeniu z ustawień, a gdy nachodzi na obiekty albo wystaje
    /// poza stół – w najbliższym wolnym miejscu przy obiektach. `None`: brak miejsca.
    #[allow(clippy::too_many_arguments)]
    pub fn place(
        p: &TowerParams,
        lw: f64,
        depth: f64,
        height: f64,
        bed: Rect,
        obstacles: &[Rect],
        margin: f64,
        last_layer: usize,
    ) -> (Option<Tower>, bool) {
        let probe = Self::make(p, lw, depth, height, last_layer, 0.0, 0.0);
        let e = probe.ext;
        let fits = |x: f64, y: f64| {
            let r = [x + e[0], y + e[1], x + e[2], y + e[3]];
            let grown = [r[0] - margin, r[1] - margin, r[2] + margin, r[3] + margin];
            r[0] >= bed[0]
                && r[1] >= bed[1]
                && r[2] <= bed[2]
                && r[3] <= bed[3]
                && !obstacles.iter().any(|o| overlaps(&grown, o))
        };
        let make = |x0: f64, y0: f64| Tower { x0, y0, ..probe.clone() };
        if let (Some(x), Some(y)) = (p.x, p.y)
            && fits(x, y)
        {
            return (Some(make(x, y)), false);
        }
        // Najbliżej środka obiektów (krótkie przejazdy), siatka co 2 mm.
        let (cx, cy) = if obstacles.is_empty() {
            ((bed[0] + bed[2]) / 2.0, (bed[1] + bed[3]) / 2.0)
        } else {
            let x0 = obstacles.iter().map(|o| o[0]).fold(f64::MAX, f64::min);
            let y0 = obstacles.iter().map(|o| o[1]).fold(f64::MAX, f64::min);
            let x1 = obstacles.iter().map(|o| o[2]).fold(f64::MIN, f64::max);
            let y1 = obstacles.iter().map(|o| o[3]).fold(f64::MIN, f64::max);
            ((x0 + x1) / 2.0, (y0 + y1) / 2.0)
        };
        let step = 2.0;
        let mut best: Option<(f64, f64, f64)> = None;
        let mut y = bed[1] - e[1];
        while y + e[3] <= bed[3] + 1e-9 {
            let mut x = bed[0] - e[0];
            while x + e[2] <= bed[2] + 1e-9 {
                if fits(x, y) {
                    let dist = (x + (e[0] + e[2]) / 2.0 - cx).powi(2) + (y + (e[1] + e[3]) / 2.0 - cy).powi(2);
                    if best.is_none_or(|b| dist < b.2) {
                        best = Some((x, y, dist));
                    }
                }
                x += step;
            }
            y += step;
        }
        (best.map(|(x, y, _)| make(x, y)), p.x.is_some() && p.y.is_some())
    }

    /// Obrys wieży z brimem (do skirtu i przeszkód), mm.
    pub fn footprint(&self) -> Rect {
        [self.x0 + self.ext[0], self.y0 + self.ext[1], self.x0 + self.ext[2], self.y0 + self.ext[3]]
    }

    /// Obrót punktu układu wieży (bez przesunięcia).
    fn rotate(&self, (x, y): P2) -> P2 {
        let (s, c) = self.rot.sin_cos();
        (x * c - y * s, x * s + y * c)
    }

    fn pt(&self, q: P2) -> Point {
        let (x, y) = self.rotate(q);
        Point::new(scaled(self.x0 + x), scaled(self.y0 + y))
    }

    fn path(&self, role: Role, pts: &[P2], closed: bool, width: f64, h: f64) -> ExtrusionPath {
        ExtrusionPath::new(role, pts.iter().map(|&q| self.pt(q)).collect(), closed, width, h)
    }

    /// Prostokąt ściany wieży (oś linii pół odstępu od krawędzi).
    fn wall_box(&self, h: f64) -> [f64; 4] {
        let sp = spacing(self.lw, h);
        [sp / 2.0, sp / 2.0, self.width - sp / 2.0, self.depth - sp / 2.0]
    }

    /// Obrys ściany wieży na wysokości `z` (oś linii, układ wieży, przeciwnie do wskazówek).
    fn outline(&self, z: f64, h: f64) -> Vec<P2> {
        let [x0, y0, x1, y1] = self.wall_box(h);
        let rect = vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
        let rest = if self.height > 0.0 { ((self.height - z) / self.height).clamp(0.0, 1.0) } else { 0.0 };
        match self.wall {
            TowerWall::Rectangle => rect,
            TowerWall::Cone => {
                // Orca `generate_support_cone_wall`: łuki nad i pod prostokątem.
                let r = (self.cone_angle.to_radians() / 2.0).tan() * (self.height - z).max(0.0);
                let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
                let bh = y1 - y0;
                let mut pts = vec![(x1, y1)];
                if r > 0.5 * bh + 0.01 {
                    let a0 = (0.5 * bh / r).asin();
                    let n = 40;
                    for i in 0..=n {
                        let a = a0 + (PI - 2.0 * a0) * i as f64 / n as f64;
                        pts.push((cx + r * a.cos() / self.cone_scale, cy + r * a.sin()));
                    }
                }
                pts.push((x0, y1));
                pts.push((x0, y0));
                for i in (1..pts.len() - 2).rev() {
                    pts.push((pts[i].0, 2.0 * cy - pts[i].1));
                }
                pts.push((x1, y0));
                pts
            }
            TowerWall::Rib => {
                // Orca `generate_rib_polygon`: żebra po przekątnych, wydłużone o (długość −
                // przekątna) / 2 z każdej strony, malejąco do zera na górze wieży.
                let diag = (x1 - x0).hypot(y1 - y0);
                let extra = (self.rib_length - diag).max(0.0) / 2.0 * rest;
                let ext = |a: P2, b: P2| {
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let l = dx.hypot(dy).max(1e-9);
                    let (ux, uy) = (dx / l * extra, dy / l * extra);
                    ((a.0 - ux, a.1 - uy), (b.0 + ux, b.1 + uy))
                };
                let hw = self.rib_width / 2.0;
                let (a1, b1) = ext((x0, y0), (x1, y1));
                let (a2, b2) = ext((x1, y0), (x0, y1));
                let mut poly = union_outline(&[rect.clone(), bar(a1, b1, hw), bar(a2, b2, hw)]);
                if self.fillet {
                    poly = union_outline(&[round_corners(&poly, 2.0, 30f64.to_radians()), rect]);
                }
                poly
            }
        }
    }

    /// Zygzak linii wzdłuż X o indeksach `rows` (co `every` linia), w układzie wieży.
    fn zigzag(&self, rows: std::ops::Range<usize>, every: usize, h: f64) -> Option<ExtrusionPath> {
        let sp = spacing(self.lw, h);
        let (xa, xb) = (sp, self.width - sp);
        let mut pts = Vec::new();
        let mut flip = false;
        for j in rows.step_by(every.max(1)) {
            let y = sp + sp / 2.0 + j as f64 * sp;
            let (a, b) = if flip { (xb, xa) } else { (xa, xb) };
            pts.push((a, y));
            pts.push((b, y));
            flip = !flip;
        }
        (pts.len() >= 2).then(|| self.path(Role::WipeTower, &pts, false, self.lw, h))
    }

    /// Zygzak `n` linii płukania od rzędu `from` o szerokości i rozstawie z dodatkowego
    /// przepływu i odstępu (Orca `wipe_tower_extra_flow`, `wipe_tower_extra_spacing`). Wszystkie
    /// `n` linii – głębokość wieży i pasy liczone są z ich rzeczywistego zasięgu
    /// ([`Tower::band_rows`]), więc płukanie nigdy nie jest krótsze niż zadane.
    fn purge_zigzag(&self, from: usize, n: usize, h: f64, first: bool) -> Option<ExtrusionPath> {
        let sp = spacing(self.lw, h);
        let (w, pitch) = purge_line(self.lw, h, self.flow, self.spacing, first);
        let (xa, xb) = (sp, self.width - sp);
        let y_first = sp + sp / 2.0 + from as f64 * sp + (w - self.lw) / 2.0;
        let mut pts = Vec::new();
        for j in 0..n {
            let y = y_first + j as f64 * pitch;
            let (a, b) = if j % 2 == 1 { (xb, xa) } else { (xa, xb) };
            pts.push((a, y));
            pts.push((b, y));
        }
        (pts.len() >= 2).then(|| self.path(Role::WipeTower, &pts, false, w, h))
    }

    /// Rzadka część warstwy (rzędy `used..rows`): obwód tej części i pionowe linie co
    /// najwyżej `wipe_tower_bridging` od siebie (Orca `WipeTower2::finish_layer`).
    fn sparse(&self, used: usize, rows: usize, h: f64) -> Vec<ExtrusionPath> {
        let sp = spacing(self.lw, h);
        let (xl, xr) = (sp, self.width - sp);
        let (yb, yt) = (sp + used as f64 * sp, sp + rows as f64 * sp);
        if yt - yb <= self.lw || xr - xl <= 2.0 * self.lw {
            return Vec::new();
        }
        let mut out = vec![self.path(Role::WipeTower, &[(xl, yb), (xr, yb), (xr, yt), (xl, yt)], true, self.lw, h)];
        let (left, right) = (xl + 2.0 * self.lw, xr - 2.0 * self.lw);
        if right > left && yt - yb > 2.0 * self.lw {
            let n = 1 + ((right - left) / self.bridging) as usize;
            let dx = (right - left) / n as f64;
            for i in 0..=n {
                let x = left + dx * i as f64;
                let (a, b) = if i % 2 == 0 { (yb, yt) } else { (yt, yb) };
                let mut p = self.path(Role::WipeTower, &[(x, a), (x, b)], false, self.lw, h);
                p.retract = false;
                out.push(p);
            }
        }
        out
    }

    /// Brim pierwszej warstwy wokół obrysu ściany (od zewnątrz).
    fn brim(&self, h: f64) -> Vec<ExtrusionPath> {
        let sp = spacing(self.lw, h);
        let base = [to_ex(&self.outline(0.0, h))];
        let count = (self.brim / sp).floor() as usize;
        let mut out = Vec::new();
        for k in (1..=count).rev() {
            for e in clip::offset(&base, scaled(k as f64 * sp), Join::Miter) {
                out.push(self.path(Role::Brim, &from_poly(&e.contour), true, self.lw, h));
            }
        }
        out
    }

    /// Ściana warstwy i wypełnienie stożka (pierwsza warstwa).
    fn walls(&self, li: usize, z: f64, h: f64, skip: &[P2]) -> Vec<ExtrusionPath> {
        let sp = spacing(self.lw, h);
        let outline = self.outline(z, h);
        let mut out = Vec::new();
        let gaps = if self.gaps { cut_gaps(&outline, skip, 2.5 * self.lw) } else { None };
        match gaps {
            Some(parts) => {
                for part in parts.iter().filter(|p| p.len() >= 2) {
                    out.push(self.path(Role::WipeTower, part, false, self.lw, h));
                }
            }
            None => out.push(self.path(Role::WipeTower, &outline, true, self.lw, h)),
        }
        // Orca: stożek wypełniony na pierwszej warstwie (`infill_cone`) – tu pętlami do środka.
        if li == 0 && self.wall == TowerWall::Cone {
            let cone = [to_ex(&outline)];
            let [x0, y0, x1, y1] = self.wall_box(h);
            let rect = [to_ex(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)])];
            for k in 1..400 {
                let ring = clip::offset(&cone, -scaled(k as f64 * sp), Join::Miter);
                let part = clip::difference(&ring, &clip::offset(&rect, scaled(sp / 2.0), Join::Miter));
                if part.is_empty() {
                    break;
                }
                for e in part.iter().filter(|e| e.area_mm2() > self.lw * self.lw) {
                    out.push(self.path(Role::WipeTower, &from_poly(&e.contour), true, self.lw, h));
                }
            }
        }
        out
    }

    /// Pas rammingu poprzedniego filamentu (`extruder`) przed zmianą przy wizycie `visit`
    /// w warstwie wysokości `h` (objętości płukania zmian warstwy `volumes`): zygzak wzdłuż X
    /// o odstępie rzędów z ustawień rammingu. `None` bez rammingu.
    pub fn ram_lane(&self, li: usize, h: f64, volumes: &[f64], visit: usize, extruder: usize) -> Option<ExtrusionPath> {
        let ram = self.ram.as_ref()?;
        let sp = spacing(self.lw, h);
        let rows = (((self.depth - 2.0 * sp) / sp).floor().max(0.0)) as usize;
        let lines = Self::ram_lines(Some(ram), self.width, self.lw, h).0;
        // Te same pasy co w `visit` (pierwsza warstwa bez dodatkowego odstępu).
        let (start, purge, _) = *self.bands(h, volumes, li == 0).get(visit)?;
        if purge > rows {
            return None;
        }
        let (xa, xb) = (sp, self.width - sp);
        let y_start = sp + start as f64 * sp;
        let mut pts = Vec::with_capacity(lines * 2);
        for j in 0..lines {
            let y = y_start + ram.step * (j as f64 + 0.5);
            let (a, b) = if j % 2 == 1 { (xb, xa) } else { (xa, xb) };
            pts.push((a, y));
            pts.push((b, y));
        }
        let mut p = self.path(Role::WipeTower, &pts, false, ram.width, h);
        p.extruder = extruder;
        p.ramming = true;
        Some(p)
    }

    /// Miejsca wejścia zmian warstwy na wieżę – tu ściana ma przerwy (Orca
    /// `toolchange_entry_pos`): lewy brzeg na wysokości pierwszej linii pasa.
    fn entries(&self, h: f64, volumes: &[f64], first: bool) -> Vec<P2> {
        let sp = spacing(self.lw, h);
        let x = self.wall_box(h)[0];
        self.bands(h, volumes, first)
            .into_iter()
            .map(|(start, purge, _)| match self.ram {
                Some(r) if purge > start => (x, sp + start as f64 * sp + r.step / 2.0),
                _ => (x, sp + sp / 2.0 + purge as f64 * sp),
            })
            .collect()
    }

    /// Ścieżki jednej wizyty w wieży.
    pub fn visit(&self, v: &Visit, extruder: usize) -> Vec<ExtrusionPath> {
        let (li, h, volumes) = (v.li, v.h, v.volumes);
        let sp = spacing(self.lw, h);
        let rows = (((self.depth - 2.0 * sp) / sp).floor().max(0.0)) as usize;
        // Pas zmiany: rzędy rammingu, potem rzędy czyszczenia.
        let bands = self.bands(h, volumes, li == 0);
        let mut out = Vec::new();
        // Kolejność jak w Orce: brim, płukanie zmiany (`tool_change`), na końcu ściana i rzadka
        // część (`finish_layer`).
        if v.finish && li == 0 && self.brim > 0.0 {
            out.extend(self.brim(h));
        }
        if let Some(&(_, a, b)) = bands.get(v.index) {
            let band = if self.flow == 1.0 && (self.spacing == 1.0 || li == 0) {
                self.zigzag(a.min(rows)..b.min(rows), 1, h)
            } else {
                let w = purge_line(self.lw, h, self.flow, self.spacing, li == 0).0;
                let n = Self::band_lines(self.width, self.lw, w, volumes[v.index], h);
                self.purge_zigzag(a, n, h, li == 0)
            };
            out.extend(band.map(|mut p| {
                p.tower_interface = v.interface;
                p
            }));
        }
        if v.finish {
            out.extend(self.walls(li, v.z, h, &self.entries(h, volumes, li == 0)));
            // Reszta wieży: na pierwszej warstwie pełna, wyżej rzadka (podpiera pasy wyżej).
            let used = bands.last().map_or(0, |b| b.2).min(rows);
            if li == 0 {
                out.extend(self.zigzag(used..rows, 1, h));
            } else {
                out.extend(self.sparse(used, rows, h));
            }
        }
        for (k, p) in out.iter_mut().enumerate() {
            p.extruder = extruder;
            // Przejazdy wewnątrz wieży bez retrakcji (jak ciągły G-code wieży w Orce); tylko
            // dojazd do pierwszej ścieżki wizyty z retrakcją.
            if k > 0 {
                p.retract = false;
            }
        }
        out
    }
}

/// Wieża niżej niż warstwa wydruku (`dz` < 0, bez rzadkich warstw) albo wolniej (`speed` > 0
/// mm/s, warstwa nad stykiem materiałów): atrybuty wszystkich punktów ścieżek.
pub fn adjust(paths: &mut [ExtrusionPath], dz: f64, speed: f64) {
    if dz.abs() < 1e-9 && speed <= 0.0 {
        return;
    }
    for p in paths {
        let a = PointAttr { dz, speed: speed.max(0.0), ..Default::default() };
        p.attrs = vec![a; p.points.len()];
    }
}

/// Pas napełniania filamentów na przedniej krawędzi stołu przed wydrukiem (Orca / PrusaSlicer
/// `WipeTower2::prime`, `single_extruder_multi_material_priming`): pola szerokości
/// min(0,9 × szerokość stołu / liczba filamentów, 60 mm) od 2 % szerokości stołu, każde
/// zygzakiem linii wzdłuż X o objętości `volumes[k]` filamentu `tools[k]`.
pub fn priming(bed: Rect, tools: &[usize], volumes: &[f64], lw: f64, h: f64) -> Vec<ExtrusionPath> {
    let n = tools.len().max(1);
    let bw = bed[2] - bed[0];
    let section = (0.9 * bw / n as f64).min(60.0);
    let sp = spacing(lw, h);
    let mut out = Vec::new();
    for (k, (&tool, &vol)) in tools.iter().zip(volumes).enumerate() {
        let x0 = bed[0] + 0.02 * bw + k as f64 * section;
        let (xa, xb) = (x0 + lw, x0 + section - lw);
        let len = (xb - xa).max(1.0);
        let lines = (vol / (area(lw, h) * len)).ceil().max(1.0) as usize;
        let mut pts = Vec::with_capacity(lines * 2);
        for j in 0..lines {
            let y = bed[1] + 0.01 + lw / 2.0 + j as f64 * sp;
            let (a, b) = if j % 2 == 1 { (xb, xa) } else { (xa, xb) };
            pts.push(Point::new(scaled(a), scaled(y)));
            pts.push(Point::new(scaled(b), scaled(y)));
        }
        let mut p = ExtrusionPath::new(Role::WipeTower, pts, false, lw, h);
        p.extruder = tool;
        out.push(p);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> TowerParams {
        TowerParams {
            width: 30.0,
            brim: 2.0,
            x: Some(10.0),
            y: Some(10.0),
            ram: None,
            extra_flow: 1.0,
            extra_spacing: 1.0,
            wall: TowerWall::Rectangle,
            cone_angle: 30.0,
            rib_width: 8.0,
            extra_rib: 0.0,
            fillet: true,
            rotation: 0.0,
            bridging: 10.0,
            skip_points: false,
            no_sparse: false,
            filament: None,
            interface: false,
            priming: false,
        }
    }

    fn place(p: &TowerParams, depth: f64) -> Tower {
        Tower::place(p, 0.45, depth, 20.0, [0.0, 0.0, 250.0, 250.0], &[], 3.0, 5).0.unwrap()
    }

    fn visit(t: &Tower, li: usize, vols: &[f64], index: usize, extruder: usize) -> Vec<ExtrusionPath> {
        t.visit(
            &Visit { li, z: 0.2 * (li + 1) as f64, h: 0.2, volumes: vols, index, finish: index == 0, interface: false },
            extruder,
        )
    }

    #[test]
    fn ramming_lane_precedes_purge_band() {
        let ram = RamParams { width: 0.54, step: 0.54, volume: 20.0 };
        let p = TowerParams { ram: Some(ram), ..params() };
        let vols = [vec![45.0, 45.0]];
        let depth = Tower::depth_for(&p, 0.45, &vols, &[0.2]);
        assert!(depth > Tower::depth_for(&params(), 0.45, &vols, &[0.2]));
        let t = place(&p, depth);
        let lane = t.ram_lane(1, 0.2, &vols[0], 1, 0).unwrap();
        assert!(lane.ramming && lane.extruder == 0 && lane.role == Role::WipeTower);
        // Długość pasa mieści objętość rammingu.
        assert!(lane.length_mm() * area(0.54, 0.2) >= 20.0);
        // Rzędy czyszczenia tej wizyty leżą za pasem rammingu, przed pasem następnej wizyty.
        let purge = visit(&t, 3, &vols[0], 1, 1);
        let max_lane = lane.points.iter().map(|q| q.y).max().unwrap();
        let min_purge = purge.iter().flat_map(|q| &q.points).map(|q| q.y).min().unwrap();
        assert!(min_purge > max_lane, "{min_purge} {max_lane}");
        let next = t.ram_lane(1, 0.2, &vols[0], 2, 1);
        assert!(next.is_none_or(|l| l.points.iter().map(|q| q.y).min().unwrap() > max_lane));
    }

    #[test]
    fn purge_volume_matches() {
        let t = place(&params(), 20.0);
        let paths = visit(&t, 3, &[45.0, 45.0], 1, 1);
        let len: f64 = paths.iter().map(|p| p.length_mm()).sum();
        // Objętość pasa ≈ zadanej (plus łączniki zygzaka).
        let vol = len * area(0.45, 0.2);
        assert!((45.0..45.0 * 1.4).contains(&vol), "objętość {vol}");
        assert!(paths.iter().all(|p| p.extruder == 1 && p.role == Role::WipeTower));
    }

    #[test]
    fn bands_follow_volume_of_each_change() {
        let vols = [10.0, 120.0];
        let depth = Tower::depth_for(&params(), 0.45, &[vols.to_vec()], &[0.2]);
        let t = place(&params(), depth);
        let vol = |k: usize| visit(&t, 3, &vols, k, 1).iter().map(|p| p.length_mm()).sum::<f64>() * area(0.45, 0.2);
        // Druga wizyta (bez obwodu i reszty wieży) – pas o objętości drugiej zmiany.
        assert!((120.0..120.0 * 1.3).contains(&vol(1)), "{}", vol(1));
        assert!(depth < Tower::depth_for(&params(), 0.45, &[vec![120.0, 120.0]], &[0.2]));
    }

    #[test]
    fn avoids_objects() {
        let obj = [[0.0, 0.0, 60.0, 60.0]];
        let (t, moved) = Tower::place(&params(), 0.45, 20.0, 20.0, [0.0, 0.0, 200.0, 200.0], &obj, 3.0, 5);
        let t = t.unwrap();
        assert!(moved);
        assert!(!overlaps(&t.footprint(), &obj[0]));
        let (none, _) = Tower::place(&params(), 0.45, 20.0, 20.0, [0.0, 0.0, 40.0, 40.0], &obj, 3.0, 5);
        assert!(none.is_none());
        // Prostokąt bez obrotu: obrys = wieża + brim.
        let fp = t.footprint();
        assert!((fp[2] - fp[0] - 34.0).abs() < 1e-6 && (fp[3] - fp[1] - 24.0).abs() < 1e-6, "{fp:?}");
    }

    #[test]
    fn extra_flow_and_spacing_keep_purge_volume() {
        // Orca `wipe_tower_extra_flow` 150 %, `wipe_tower_extra_spacing` 150 %: linie grubsze
        // i rzadsze, objętość płukania ta sama, wieża głębsza (rozstaw 2,25× przy 1,5× grubszej linii).
        let wide = TowerParams { extra_flow: 1.5, extra_spacing: 1.5, ..params() };
        let vols = [vec![60.0, 60.0], vec![60.0, 60.0]];
        let h = [0.2, 0.2];
        let depth = Tower::depth_for(&wide, 0.45, &vols, &h);
        assert!(depth > Tower::depth_for(&params(), 0.45, &vols, &h));
        let t = place(&wide, depth);
        let purge = visit(&t, 3, &vols[1], 1, 1);
        assert_eq!(purge.len(), 1);
        let p = &purge[0];
        assert!((p.width - 0.675).abs() < 1e-9);
        let vol = p.length_mm() * area(p.width, 0.2);
        assert!((60.0..60.0 * 1.4).contains(&vol), "objętość {vol}");
        // Rozstaw rzędów: 1,5 × 1,5 × odstęp linii.
        let ys: Vec<i64> = p.points.iter().map(|q| q.y).collect();
        let pitch = core_geom::unscaled(ys[2] - ys[0]);
        assert!((pitch - spacing(0.45, 0.2) * 2.25).abs() < 1e-3, "{pitch}");
        // Linie płukania mieszczą się w wieży.
        let ymax = ys.iter().copied().max().unwrap();
        assert!(core_geom::unscaled(ymax) < t.y0 + t.depth);
    }

    #[test]
    fn extra_flow_never_drops_purge_lines() {
        // Każde połączenie przepływu, odstępu i objętości: wypłukane ≥ zadane, linie w wieży.
        for flow in [1.0, 1.1, 1.25, 1.5, 2.0, 3.0] {
            for extra in [1.0, 1.2, 1.5, 2.0] {
                for vol in [5.0, 15.0, 45.0, 120.0, 333.0] {
                    let p = TowerParams { extra_flow: flow, extra_spacing: extra, ..params() };
                    let vols = [vec![vol, vol * 0.7], vec![vol, vol * 0.7]];
                    let h = [0.2, 0.2];
                    let depth = Tower::depth_for(&p, 0.45, &vols, &h);
                    let t = place(&p, depth);
                    for li in [0, 1] {
                        for index in [0, 1] {
                            // Sam pas zmiany (bez ściany i rzadkiej części).
                            let v = Visit {
                                li,
                                z: 0.2,
                                h: 0.2,
                                volumes: &vols[li],
                                index,
                                finish: false,
                                interface: false,
                            };
                            let paths = t.visit(&v, 0);
                            let want = vols[li][index];
                            let purge: f64 = paths.iter().map(|q| q.length_mm() * area(q.width, 0.2)).sum();
                            let purge = if flow == 1.0 {
                                // Bez dodatkowego przepływu liczymy rzędy pasa (łączniki zygzaka
                                // nie wliczone).
                                let (_, a, b) = t.bands(0.2, &vols[li], li == 0)[index];
                                let sp = spacing(0.45, 0.2);
                                (b - a) as f64 * (t.width - 2.0 * sp) * area(0.45, 0.2)
                            } else {
                                purge
                            };
                            assert!(
                                purge >= want - 1e-6,
                                "flow {flow} extra {extra} vol {vol} li {li} visit {index}: {purge} < {want}"
                            );
                            // Linie zygzaków nie wychodzą poza wieżę.
                            let slack = (0.45 - spacing(0.45, 0.2)) / 2.0;
                            for q in &paths {
                                for pt in &q.points {
                                    let y = core_geom::unscaled(pt.y);
                                    let top = t.y0 + t.depth + slack + 1e-6;
                                    assert!(y + q.width / 2.0 <= top, "flow {flow} extra {extra} vol {vol}: {y}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sparse_lines_follow_bridging() {
        // Orca `wipe_tower_bridging`: pionowe linie rzadkiej części nie dalej niż ten odstęp.
        for bridging in [3.0, 10.0] {
            let t = place(&TowerParams { bridging, ..params() }, 30.0);
            let paths = visit(&t, 4, &[], 0, 0);
            let mut xs: Vec<i64> = paths
                .iter()
                .filter(|p| !p.closed && p.points.len() == 2 && p.points[0].x == p.points[1].x)
                .map(|p| p.points[0].x)
                .collect();
            xs.sort();
            assert!(xs.len() >= 2);
            let gap = xs.windows(2).map(|w| unscaled(w[1] - w[0])).fold(0.0, f64::max);
            assert!(gap <= bridging + 1e-6, "{bridging}: {gap}");
            assert!(gap > bridging / 2.0 - 1e-6, "{bridging}: {gap}");
        }
    }

    #[test]
    fn rib_wall_is_square_and_shrinks_with_height() {
        let p = TowerParams { wall: TowerWall::Rib, extra_rib: 10.0, ..params() };
        let vols = vec![vec![150.0]; 3];
        let (w, d) = Tower::size(&p, 0.45, &vols, &[0.2; 3]);
        assert!(w < 30.0 && (w - d).abs() < 3.0, "{w} {d}");
        let t = Tower::place(&TowerParams { width: w, ..p }, 0.45, d, 20.0, [0.0, 0.0, 250.0, 250.0], &[], 3.0, 99)
            .0
            .unwrap();
        let span = |z: f64| {
            let o = t.outline(z, 0.2);
            o.iter().map(|q| q.0).fold(f64::MIN, f64::max) - o.iter().map(|q| q.0).fold(f64::MAX, f64::min)
        };
        // Żebra wystają poza wieżę u dołu, wyżej mniej.
        assert!(span(0.0) > w + 5.0, "{} {w}", span(0.0));
        assert!(span(0.0) > span(15.0));
        // Zasięg na stole uwzględnia żebra.
        let fp = t.footprint();
        assert!(fp[2] - fp[0] > span(0.0));
    }

    #[test]
    fn cone_widens_the_base() {
        let p = TowerParams { wall: TowerWall::Cone, cone_angle: 60.0, ..params() };
        let t = Tower::place(&p, 0.45, 10.0, 30.0, [0.0, 0.0, 250.0, 250.0], &[], 3.0, 99).0.unwrap();
        let ext = |z: f64| {
            let o = t.outline(z, 0.2);
            o.iter().map(|q| q.1).fold(f64::MIN, f64::max) - o.iter().map(|q| q.1).fold(f64::MAX, f64::min)
        };
        // Promień u podstawy tan(30°) × 30 ≈ 17 mm > połowa głębokości.
        assert!(ext(0.0) > 30.0, "{}", ext(0.0));
        assert!(ext(29.0) < 10.0 + 1e-6);
        // Pierwsza warstwa: stożek wypełniony.
        let first = visit(&t, 0, &[], 0, 0);
        let wall_len: f64 = first.iter().filter(|p| p.role == Role::WipeTower).map(|p| p.length_mm()).sum();
        let upper: f64 = visit(&t, 5, &[], 0, 0).iter().map(|p| p.length_mm()).sum();
        assert!(wall_len > upper * 2.0, "{wall_len} {upper}");
    }

    #[test]
    fn skip_points_open_the_wall_at_each_entry() {
        let p = TowerParams { skip_points: true, ..params() };
        let vols = [10.0, 10.0];
        let t = place(&p, 20.0);
        let paths = t.walls(3, 0.8, 0.2, &t.entries(0.2, &vols, false));
        // Ściana z dwiema przerwami = dwa odcinki otwarte, krótsze o 2 × 2,5 linii.
        let wall: Vec<&ExtrusionPath> = paths.iter().filter(|q| !q.closed).collect();
        assert_eq!(wall.len(), paths.len());
        assert_eq!(wall.len(), 2, "{}", wall.len());
        let full = 2.0 * (30.0 + 20.0) - 4.0 * spacing(0.45, 0.2);
        let len: f64 = wall.iter().map(|q| q.length_mm()).sum();
        assert!((full - len - 2.0 * 2.5 * 0.45).abs() < 0.05, "{full} {len}");
        // Bez zmian – ściana zamknięta.
        let closed = visit(&t, 3, &[], 0, 0);
        assert!(closed.iter().any(|q| q.closed && q.points.len() == 4));
    }

    #[test]
    fn rotation_turns_the_tower_around_its_corner() {
        let p = TowerParams { rotation: 90.0, x: Some(40.0), ..params() };
        let t = place(&p, 20.0);
        assert_eq!((t.x0, t.y0), (40.0, 10.0));
        let fp = t.footprint();
        // 30 × 20 obrócone o 90° wokół (40, 10): X od 20 do 40, Y od 10 do 40 (brim ±2).
        assert!((fp[0] - 18.0).abs() < 1e-6 && (fp[3] - 42.0).abs() < 1e-6, "{fp:?}");
        let paths = visit(&t, 3, &[], 0, 0);
        for q in paths.iter().flat_map(|q| &q.points) {
            assert!(unscaled(q.x) <= 40.0 + 1e-6, "{}", unscaled(q.x));
        }
    }

    #[test]
    fn adjust_lowers_and_slows_paths() {
        let t = place(&params(), 20.0);
        let mut paths = visit(&t, 3, &[], 0, 0);
        adjust(&mut paths, -0.6, 20.0);
        assert!(
            paths
                .iter()
                .all(|p| p.attrs.len() == p.points.len() && p.attrs.iter().all(|a| a.dz == -0.6 && a.speed == 20.0))
        );
    }

    #[test]
    fn priming_areas_on_the_front_edge() {
        let paths = priming([0.0, 0.0, 200.0, 200.0], &[1, 0], &[20.0, 20.0], 0.45, 0.2);
        assert_eq!(paths.len(), 2);
        assert_eq!((paths[0].extruder, paths[1].extruder), (1, 0));
        for p in &paths {
            assert!((20.0..20.0 * 1.6).contains(&(p.length_mm() * area(0.45, 0.2))));
            assert!(p.points.iter().all(|q| unscaled(q.y) < 5.0));
        }
        // Drugie pole za pierwszym (60 mm szerokości).
        assert!(unscaled(paths[1].points[0].x) >= 60.0);
    }
}
