// SPDX-License-Identifier: AGPL-3.0-or-later
//! Fuzzy skin: ściana zewnętrzna dostaje gęste punkty przesunięte losowo w bok
//! (chropowata, matowa powierzchnia). Losowość deterministyczna – ziarno z numeru warstwy
//! i pętli, więc ten sam model daje ten sam G-code.

use crate::params::FuzzyParams;
use core_geom::{Point, Polygon, scaled};

/// Generator SplitMix64 – liczby z [0, 1).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Ziarno pętli: warstwa i numer pętli w warstwie.
pub fn seed(layer: usize, loop_no: usize) -> u64 {
    (layer as u64).wrapping_mul(0x2545_F491_4F6C_DD1D) ^ (loop_no as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5EED
}

/// Pętla z punktami co ¾…1¼ `point_distance`, każdy przesunięty prostopadle do krawędzi
/// o losową wartość z [−`thickness`, +`thickness`] (jak w PrusaSlicerze/Orca).
pub fn fuzz(poly: &Polygon, f: &FuzzyParams, seed: u64) -> Polygon {
    let n = poly.points.len();
    if n < 3 || f.thickness <= 0.0 {
        return poly.clone();
    }
    let mut rng = Rng(seed);
    let min_dist = scaled(f.point_distance * 0.75) as f64;
    let range = scaled(f.point_distance * 0.5) as f64;
    let thick = scaled(f.thickness) as f64;
    let mut out = Vec::new();
    let mut left = rng.next() * min_dist / 2.0;
    for i in 0..n {
        let (a, b) = (poly.points[i], poly.points[(i + 1) % n]);
        let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
        let len = dx.hypot(dy);
        if len <= 0.0 {
            continue;
        }
        let (nx, ny) = (-dy / len, dx / len);
        let mut d = left;
        while d < len {
            let r = (rng.next() * 2.0 - 1.0) * thick;
            let t = d / len;
            out.push(Point::new(
                (a.x as f64 + dx * t + nx * r).round() as i64,
                (a.y as f64 + dy * t + ny * r).round() as i64,
            ));
            d += min_dist + rng.next() * range;
        }
        left = d - len;
    }
    if out.len() < 3 { poly.clone() } else { Polygon::new(out) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::FuzzyKind;

    fn square() -> Polygon {
        Polygon::new(vec![
            Point::from_mm(0.0, 0.0),
            Point::from_mm(10.0, 0.0),
            Point::from_mm(10.0, 10.0),
            Point::from_mm(0.0, 10.0),
        ])
    }

    #[test]
    fn deterministic_dense_and_bounded() {
        let f = FuzzyParams { kind: FuzzyKind::External, thickness: 0.3, point_distance: 0.8 };
        let a = fuzz(&square(), &f, seed(3, 1));
        assert_eq!(a, fuzz(&square(), &f, seed(3, 1)));
        assert_ne!(a, fuzz(&square(), &f, seed(4, 1)));
        // ~40 mm obwodu, punkty co 0,6–1,0 mm.
        assert!((40..=70).contains(&a.points.len()), "{}", a.points.len());
        // Każdy punkt najwyżej `thickness` od krawędzi kwadratu, orientacja zachowana.
        for p in &a.points {
            let (x, y) = (core_geom::unscaled(p.x), core_geom::unscaled(p.y));
            let d = x.min(10.0 - x).abs().min(y.min(10.0 - y).abs());
            assert!(d <= 0.3 + 1e-6, "{x},{y}");
        }
        assert!(a.is_ccw());
        // Niektóre punkty wychodzą na zewnątrz, inne do środka.
        let out = a.points.iter().filter(|p| p.y < 0 || p.x < 0).count();
        assert!(out > 0);
    }

    #[test]
    fn zero_thickness_keeps_polygon() {
        let f = FuzzyParams { kind: FuzzyKind::All, thickness: 0.0, point_distance: 0.8 };
        assert_eq!(fuzz(&square(), &f, 1), square());
    }
}
