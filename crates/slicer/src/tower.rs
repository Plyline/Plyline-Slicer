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

use crate::params::{RamParams, TowerParams, spacing};
use crate::toolpath::{ExtrusionPath, Role};
use core_geom::{Point, scaled};
use std::f64::consts::PI;

/// Prostokąt [x0, y0, x1, y1] w mm.
pub type Rect = [f64; 4];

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

    /// Umieszcza wieżę: w położeniu z ustawień, a gdy nachodzi na obiekty albo wystaje
    /// poza stół – w najbliższym wolnym miejscu przy obiektach. `None`: brak miejsca.
    #[allow(clippy::too_many_arguments)]
    pub fn place(
        p: &TowerParams,
        lw: f64,
        depth: f64,
        bed: Rect,
        obstacles: &[Rect],
        margin: f64,
        last_layer: usize,
    ) -> (Option<Tower>, bool) {
        let (w, d) = (p.width, depth);
        let pad = p.brim + margin;
        let fits = |x: f64, y: f64| {
            let r = [x - p.brim, y - p.brim, x + w + p.brim, y + d + p.brim];
            let grown = [x - pad, y - pad, x + w + pad, y + d + pad];
            r[0] >= bed[0]
                && r[1] >= bed[1]
                && r[2] <= bed[2]
                && r[3] <= bed[3]
                && !obstacles.iter().any(|o| overlaps(&grown, o))
        };
        let make = |x0: f64, y0: f64| Tower {
            x0,
            y0,
            width: w,
            depth: d,
            lw,
            brim: p.brim,
            ram: p.ram,
            flow: p.extra_flow,
            spacing: p.extra_spacing,
            last_layer,
        };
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
        let mut y = bed[1] + p.brim;
        while y + d + p.brim <= bed[3] + 1e-9 {
            let mut x = bed[0] + p.brim;
            while x + w + p.brim <= bed[2] + 1e-9 {
                if fits(x, y) {
                    let dist = (x + w / 2.0 - cx).powi(2) + (y + d / 2.0 - cy).powi(2);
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
        [self.x0 - self.brim, self.y0 - self.brim, self.x0 + self.width + self.brim, self.y0 + self.depth + self.brim]
    }

    fn pt(x: f64, y: f64) -> Point {
        Point::new(scaled(x), scaled(y))
    }

    fn rect_loop(&self, inset: f64, h: f64, role: Role) -> ExtrusionPath {
        let (x0, y0) = (self.x0 + inset, self.y0 + inset);
        let (x1, y1) = (self.x0 + self.width - inset, self.y0 + self.depth - inset);
        let pts = vec![Self::pt(x0, y0), Self::pt(x1, y0), Self::pt(x1, y1), Self::pt(x0, y1)];
        ExtrusionPath::new(role, pts, true, self.lw, h)
    }

    /// Zygzak linii wzdłuż X o indeksach `rows` (co `every` linia).
    fn zigzag(&self, rows: std::ops::Range<usize>, every: usize, h: f64) -> Option<ExtrusionPath> {
        let sp = spacing(self.lw, h);
        let (xa, xb) = (self.x0 + sp, self.x0 + self.width - sp);
        let mut pts = Vec::new();
        let mut flip = false;
        for j in rows.step_by(every.max(1)) {
            let y = self.y0 + sp + sp / 2.0 + j as f64 * sp;
            let (a, b) = if flip { (xb, xa) } else { (xa, xb) };
            pts.push(Self::pt(a, y));
            pts.push(Self::pt(b, y));
            flip = !flip;
        }
        (pts.len() >= 2).then(|| ExtrusionPath::new(Role::WipeTower, pts, false, self.lw, h))
    }

    /// Zygzak `n` linii płukania od rzędu `from` o szerokości i rozstawie z dodatkowego
    /// przepływu i odstępu (Orca `wipe_tower_extra_flow`, `wipe_tower_extra_spacing`). Wszystkie
    /// `n` linii – głębokość wieży i pasy liczone są z ich rzeczywistego zasięgu
    /// ([`Tower::band_rows`]), więc płukanie nigdy nie jest krótsze niż zadane.
    fn purge_zigzag(&self, from: usize, n: usize, h: f64, first: bool) -> Option<ExtrusionPath> {
        let sp = spacing(self.lw, h);
        let (w, pitch) = purge_line(self.lw, h, self.flow, self.spacing, first);
        let (xa, xb) = (self.x0 + sp, self.x0 + self.width - sp);
        let y_first = self.y0 + sp + sp / 2.0 + from as f64 * sp + (w - self.lw) / 2.0;
        let mut pts = Vec::new();
        for j in 0..n {
            let y = y_first + j as f64 * pitch;
            let (a, b) = if j % 2 == 1 { (xb, xa) } else { (xa, xb) };
            pts.push(Self::pt(a, y));
            pts.push(Self::pt(b, y));
        }
        (pts.len() >= 2).then(|| ExtrusionPath::new(Role::WipeTower, pts, false, w, h))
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
        let (xa, xb) = (self.x0 + sp, self.x0 + self.width - sp);
        let y_start = self.y0 + sp + start as f64 * sp;
        let mut pts = Vec::with_capacity(lines * 2);
        for j in 0..lines {
            let y = y_start + ram.step * (j as f64 + 0.5);
            let (a, b) = if j % 2 == 1 { (xb, xa) } else { (xa, xb) };
            pts.push(Self::pt(a, y));
            pts.push(Self::pt(b, y));
        }
        let mut p = ExtrusionPath::new(Role::WipeTower, pts, false, ram.width, h);
        p.extruder = extruder;
        p.ramming = true;
        Some(p)
    }

    /// Ścieżki jednej wizyty w wieży na warstwie `li` (wysokość `h`); `volumes` – objętości
    /// płukania kolejnych zmian filamentu tej warstwy (pusta = warstwa bez zmian), `visit` –
    /// numer wizyty (0 = pierwsza).
    pub fn visit(&self, li: usize, h: f64, volumes: &[f64], visit: usize, extruder: usize) -> Vec<ExtrusionPath> {
        let sp = spacing(self.lw, h);
        let rows = (((self.depth - 2.0 * sp) / sp).floor().max(0.0)) as usize;
        // Pas zmiany: rzędy rammingu, potem rzędy czyszczenia.
        let bands = self.bands(h, volumes, li == 0);
        let mut out = Vec::new();
        if visit == 0 {
            if li == 0 && self.brim > 0.0 {
                let count = (self.brim / sp).floor() as usize;
                for k in (1..=count).rev() {
                    let mut l = self.rect_loop(sp / 2.0 - k as f64 * sp, h, Role::Brim);
                    l.extruder = extruder;
                    out.push(l);
                }
            }
            out.push(self.rect_loop(sp / 2.0, h, Role::WipeTower));
        }
        if let Some(&(_, a, b)) = bands.get(visit) {
            if self.flow == 1.0 && (self.spacing == 1.0 || li == 0) {
                out.extend(self.zigzag(a.min(rows)..b.min(rows), 1, h));
            } else {
                let w = purge_line(self.lw, h, self.flow, self.spacing, li == 0).0;
                let n = Self::band_lines(self.width, self.lw, w, volumes[visit], h);
                out.extend(self.purge_zigzag(a, n, h, li == 0));
            }
        }
        if visit == 0 {
            // Reszta wieży: na pierwszej warstwie pełna, wyżej rzadka (podpiera pasy wyżej).
            let used = bands.last().map_or(0, |b| b.2).min(rows);
            let every = if li == 0 { 1 } else { 4 };
            out.extend(self.zigzag(used..rows, every, h));
        }
        for p in &mut out {
            p.extruder = extruder;
        }
        out
    }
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
        }
    }

    #[test]
    fn ramming_lane_precedes_purge_band() {
        let ram = RamParams { width: 0.54, step: 0.54, volume: 20.0 };
        let p = TowerParams { ram: Some(ram), ..params() };
        let vols = [vec![45.0, 45.0]];
        let depth = Tower::depth_for(&p, 0.45, &vols, &[0.2]);
        assert!(depth > Tower::depth_for(&params(), 0.45, &vols, &[0.2]));
        let t = Tower::place(&p, 0.45, depth, [0.0, 0.0, 200.0, 200.0], &[], 3.0, 5).0.unwrap();
        let lane = t.ram_lane(1, 0.2, &vols[0], 1, 0).unwrap();
        assert!(lane.ramming && lane.extruder == 0 && lane.role == Role::WipeTower);
        // Długość pasa mieści objętość rammingu.
        assert!(lane.length_mm() * area(0.54, 0.2) >= 20.0);
        // Rzędy czyszczenia tej wizyty leżą za pasem rammingu, przed pasem następnej wizyty.
        let purge = t.visit(3, 0.2, &vols[0], 1, 1);
        let max_lane = lane.points.iter().map(|q| q.y).max().unwrap();
        let min_purge = purge.iter().flat_map(|q| &q.points).map(|q| q.y).min().unwrap();
        assert!(min_purge > max_lane, "{min_purge} {max_lane}");
        let next = t.ram_lane(1, 0.2, &vols[0], 2, 1);
        assert!(next.is_none_or(|l| l.points.iter().map(|q| q.y).min().unwrap() > max_lane));
    }

    #[test]
    fn purge_volume_matches() {
        let t = Tower::place(&params(), 0.45, 20.0, [0.0, 0.0, 200.0, 200.0], &[], 3.0, 5).0.unwrap();
        let paths = t.visit(3, 0.2, &[45.0, 45.0], 1, 1);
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
        let t = Tower::place(&params(), 0.45, depth, [0.0, 0.0, 200.0, 200.0], &[], 3.0, 5).0.unwrap();
        let vol = |k: usize| t.visit(3, 0.2, &vols, k, 1).iter().map(|p| p.length_mm()).sum::<f64>() * area(0.45, 0.2);
        // Druga wizyta (bez obwodu i reszty wieży) – pas o objętości drugiej zmiany.
        assert!((120.0..120.0 * 1.3).contains(&vol(1)), "{}", vol(1));
        assert!(depth < Tower::depth_for(&params(), 0.45, &[vec![120.0, 120.0]], &[0.2]));
    }

    #[test]
    fn avoids_objects() {
        let obj = [[0.0, 0.0, 60.0, 60.0]];
        let (t, moved) = Tower::place(&params(), 0.45, 20.0, [0.0, 0.0, 200.0, 200.0], &obj, 3.0, 5);
        let t = t.unwrap();
        assert!(moved);
        assert!(!overlaps(&t.footprint(), &obj[0]));
        let (none, _) = Tower::place(&params(), 0.45, 20.0, [0.0, 0.0, 40.0, 40.0], &obj, 3.0, 5);
        assert!(none.is_none());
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
        let t = Tower::place(&wide, 0.45, depth, [0.0, 0.0, 200.0, 200.0], &[], 3.0, 5).0.unwrap();
        let purge = t.visit(3, 0.2, &vols[1], 1, 1);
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
                    let t = Tower::place(&p, 0.45, depth, [0.0, 0.0, 250.0, 250.0], &[], 3.0, 5).0.unwrap();
                    for li in [0, 1] {
                        for visit in [0, 1] {
                            let paths = t.visit(li, 0.2, &vols[li], visit, 0);
                            // Zygzak płukania: szerokość z przepływu (pierwsza wizyta ma też obwód i resztę wieży).
                            let w = 0.45 * flow;
                            let purge: f64 = paths
                                .iter()
                                .filter(|q| !q.closed && (q.width - w).abs() < 1e-9)
                                .map(|q| q.length_mm() * area(q.width, 0.2))
                                .sum();
                            let want = vols[li][visit];
                            let purge = if flow == 1.0 {
                                // Bez dodatkowego przepływu zygzak płukania i reszta wieży mają tę
                                // samą szerokość – liczymy tylko pas zmiany.
                                let (_, a, b) = t.bands(0.2, &vols[li], li == 0)[visit];
                                let sp = spacing(0.45, 0.2);
                                (b - a) as f64 * (t.width - 2.0 * sp) * area(0.45, 0.2)
                            } else {
                                purge
                            };
                            assert!(
                                purge >= want - 1e-6,
                                "flow {flow} extra {extra} vol {vol} li {li} visit {visit}: {purge} < {want}"
                            );
                            // Linie zygzaków nie wychodzą poza wieżę (obwód nachodzi na brzeg
                            // o tyle, o ile linia jest szersza od odstępu linii).
                            let slack = (0.45 - spacing(0.45, 0.2)) / 2.0;
                            for q in paths.iter().filter(|q| !q.closed) {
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
}
