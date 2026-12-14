// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wieża czyszcząca: po każdej zmianie filamentu nowy filament przepłukuje dyszę
//! w pasie wieży (zygzak o zadanej objętości). Warstwy bez zmian drukują obwód
//! i rzadkie wypełnienie, żeby wieża rosła równo do ostatniej zmiany.

use crate::params::{TowerParams, spacing};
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
    volume: f64,
    /// Ostatnia warstwa wieży (ostatnia zmiana filamentu).
    pub last_layer: usize,
}

/// Pole przekroju linii (jak w generatorze G-code).
fn area(w: f64, h: f64) -> f64 {
    if w >= h { (w - h) * h + PI * h * h / 4.0 } else { PI * w * h / 4.0 }
}

impl Tower {
    /// Liczba linii pasa czyszczenia przy warstwie wysokości `h`.
    fn band_lines(width: f64, lw: f64, volume: f64, h: f64) -> usize {
        let len = (width - 2.0 * spacing(lw, h)).max(1.0);
        (volume / (area(lw, h) * len)).ceil().max(1.0) as usize
    }

    /// Wymiary wieży dla zmian w warstwach (`changes[li]` przy wysokości `heights[li]`).
    pub fn depth_for(p: &TowerParams, lw: f64, changes: &[usize], heights: &[f64]) -> f64 {
        let need = changes
            .iter()
            .zip(heights)
            .map(|(&c, &h)| {
                let sp = spacing(lw, h);
                c as f64 * Self::band_lines(p.width, lw, p.volume, h) as f64 * sp + 2.0 * sp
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
        let make =
            |x0: f64, y0: f64| Tower { x0, y0, width: w, depth: d, lw, brim: p.brim, volume: p.volume, last_layer };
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

    /// Ścieżki jednej wizyty w wieży na warstwie `li` (wysokość `h`), przy `changes`
    /// zmianach filamentu w tej warstwie; `visit` – numer wizyty (0 = pierwsza).
    pub fn visit(&self, li: usize, h: f64, changes: usize, visit: usize, extruder: usize) -> Vec<ExtrusionPath> {
        let sp = spacing(self.lw, h);
        let rows = (((self.depth - 2.0 * sp) / sp).floor().max(0.0)) as usize;
        let n = Self::band_lines(self.width, self.lw, self.volume, h);
        let band = |k: usize| (k * n).min(rows)..((k + 1) * n).min(rows);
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
        if changes > 0 {
            out.extend(self.zigzag(band(visit), 1, h));
        }
        if visit == 0 {
            // Reszta wieży: na pierwszej warstwie pełna, wyżej rzadka (podpiera pasy wyżej).
            let used = (changes * n).min(rows);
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
        TowerParams { width: 30.0, brim: 2.0, x: Some(10.0), y: Some(10.0), volume: 45.0 }
    }

    #[test]
    fn purge_volume_matches() {
        let t = Tower::place(&params(), 0.45, 20.0, [0.0, 0.0, 200.0, 200.0], &[], 3.0, 5).0.unwrap();
        let paths = t.visit(3, 0.2, 1, 1, 1);
        let len: f64 = paths.iter().map(|p| p.length_mm()).sum();
        // Objętość pasa ≈ zadanej (plus łączniki zygzaka).
        let vol = len * area(0.45, 0.2);
        assert!((45.0..45.0 * 1.4).contains(&vol), "objętość {vol}");
        assert!(paths.iter().all(|p| p.extruder == 1 && p.role == Role::WipeTower));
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
}
