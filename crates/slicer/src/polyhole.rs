// SPDX-License-Identifier: AGPL-3.0-or-later
//! Polyhole (`hole_to_polyhole`, jak w PrusaSlicerze): prawie okrągłe otwory pionowe
//! zastępowane wielokątem foremnym (Nophead), którego okrąg wpisany ma średnicę otworu.
//! Drukowany okrąg wychodzi za mały, bo linia ściany ścina cięciwy łuku; boki wielokąta
//! dotykają wpisanej średnicy, więc otwór ma dokładnie zadaną szerokość.
//!
//! Otwór musi być okręgiem (wszystkie wierzchołki w odległości `r ± margines` od środka, co
//! najmniej 8 wierzchołków, każdy bok obejmuje najwyżej 45°) i powtarzać się na sąsiedniej
//! warstwie. Otwory z kolejnych warstw o tym samym środku i średnicy tworzą grupę; cała grupa
//! dostaje wielokąt z największej średnicy. Liczba boków: `max(3, round(2·d·0.4/dysza))`
//! (wzór Nopheada dla dyszy 0.4). Wariant skręcony (`hole_to_polyhole_twisted`) obraca wielokąt
//! co warstwę o pół boku.

use core_geom::clip;
use core_geom::{ExPolygon, Point, Polygon, scaled, unscaled};
use std::f64::consts::PI;

#[derive(Debug, Clone, PartialEq)]
pub struct PolyholeParams {
    /// Margines wykrywania: mm albo (gdy `percent`) % promienia.
    pub threshold: f64,
    pub percent: bool,
    pub twisted: bool,
    pub nozzle: f64,
}

impl PolyholeParams {
    /// `hole_to_polyhole_threshold`: „0.01” (mm) albo „5%” (promienia).
    pub fn parse_threshold(text: &str) -> (f64, bool) {
        let t = text.trim();
        match t.strip_suffix('%') {
            Some(p) => (p.trim().parse::<f64>().unwrap_or(1.0).max(0.0), true),
            None => (t.parse::<f64>().unwrap_or(0.01).max(0.0), false),
        }
    }

    fn margin(&self, r: f64) -> f64 {
        if self.percent { r * self.threshold / 100.0 } else { self.threshold }
    }
}

/// Liczba boków polyhole dla otworu o średnicy `d` [mm].
pub fn sides(d: f64, nozzle: f64) -> usize {
    let k = if nozzle > 0.0 { 0.4 / nozzle } else { 1.0 };
    ((2.0 * d * k).round() as usize).max(3)
}

/// Wielokąt foremny o `n` bokach, okręgu wpisanym średnicy `d`, obrócony o `rot` [rad];
/// orientacja zgodna z ruchem wskazówek zegara (otwór).
pub fn polygon(cx: f64, cy: f64, d: f64, n: usize, rot: f64) -> Polygon {
    let big_r = d / 2.0 / (PI / n as f64).cos();
    let pts = (0..n)
        .rev()
        .map(|k| {
            let a = rot + 2.0 * PI * k as f64 / n as f64;
            Point::new(scaled(cx + big_r * a.cos()), scaled(cy + big_r * a.sin()))
        })
        .collect();
    Polygon::new(pts)
}

/// Okrąg (środek, promień) [mm], jeśli wielokąt jest prawie okrągły.
pub(crate) fn circle(poly: &Polygon, margin: impl FnOnce(f64) -> f64) -> Option<(f64, f64, f64)> {
    let pts: Vec<(f64, f64)> = poly.points.iter().map(|q| (unscaled(q.x), unscaled(q.y))).collect();
    let n = pts.len();
    if n < 8 {
        return None;
    }
    let cx = pts.iter().map(|q| q.0).sum::<f64>() / n as f64;
    let cy = pts.iter().map(|q| q.1).sum::<f64>() / n as f64;
    let dist: Vec<f64> = pts.iter().map(|q| (q.0 - cx).hypot(q.1 - cy)).collect();
    let r = dist.iter().sum::<f64>() / n as f64;
    if r < 0.1 {
        return None;
    }
    let m = margin(r);
    if dist.iter().any(|d| (d - r).abs() > m + 1e-9) {
        return None;
    }
    // Każdy bok obejmuje najwyżej 45° (odrzuca np. sześciokątne gniazda nakrętek).
    let ang = |q: (f64, f64)| (q.1 - cy).atan2(q.0 - cx);
    for k in 0..n {
        let mut step = (ang(pts[(k + 1) % n]) - ang(pts[k])).abs();
        if step > PI {
            step = 2.0 * PI - step;
        }
        if step > PI / 4.0 + 1e-9 {
            return None;
        }
    }
    Some((cx, cy, r))
}

/// Wykryty otwór: warstwa, wyspa, numer otworu, okrąg.
struct Found {
    layer: usize,
    island: usize,
    hole: usize,
    cx: f64,
    cy: f64,
    r: f64,
}

/// Zamienia okrągłe otwory wszystkich warstw na polyhole.
pub fn apply(layers: &mut [Vec<ExPolygon>], p: &PolyholeParams) {
    let mut found: Vec<Found> = Vec::new();
    for (li, layer) in layers.iter().enumerate() {
        for (ii, ex) in layer.iter().enumerate() {
            for (hi, h) in ex.holes.iter().enumerate() {
                if let Some((cx, cy, r)) = circle(h, |r| p.margin(r)) {
                    found.push(Found { layer: li, island: ii, hole: hi, cx, cy, r });
                }
            }
        }
    }
    if found.is_empty() {
        return;
    }
    // Grupy: ten sam środek i średnica na kolejnych warstwach.
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for i in 0..found.len() {
        let f = &found[i];
        let tol = p.margin(f.r).max(0.01) * 2.0;
        let prev = groups.iter().position(|g| {
            let last = &found[*g.last().unwrap()];
            let first = &found[g[0]];
            last.layer + 1 == f.layer && (last.cx - f.cx).hypot(last.cy - f.cy) <= tol && (first.r - f.r).abs() <= tol
        });
        match prev {
            Some(g) => groups[g].push(i),
            None => groups.push(vec![i]),
        }
    }
    let mut changed = vec![false; layers.len()];
    for g in groups.iter().filter(|g| g.len() >= 2) {
        let d = 2.0 * g.iter().map(|&i| found[i].r).fold(0.0, f64::max);
        let (cx, cy) = {
            let k = g.len() as f64;
            (g.iter().map(|&i| found[i].cx).sum::<f64>() / k, g.iter().map(|&i| found[i].cy).sum::<f64>() / k)
        };
        let n = sides(d, p.nozzle);
        for &i in g {
            let f = &found[i];
            let rot = if p.twisted && f.layer % 2 == 1 { PI / n as f64 } else { 0.0 };
            layers[f.layer][f.island].holes[f.hole] = polygon(cx, cy, d, n, rot);
            changed[f.layer] = true;
        }
    }
    // Wierzchołki wielokąta wystają poza okrąg – przycięcie do konturu wyspy i sąsiednich otworów.
    for (layer, _) in layers.iter_mut().zip(&changed).filter(|(_, c)| **c) {
        let outer: Vec<ExPolygon> =
            layer.iter().map(|e| ExPolygon { contour: e.contour.clone(), holes: Vec::new() }).collect();
        let holes: Vec<ExPolygon> = layer
            .iter()
            .flat_map(|e| e.holes.iter())
            .map(|h| {
                let mut c = h.clone();
                if !c.is_ccw() {
                    c.reverse();
                }
                ExPolygon { contour: c, holes: Vec::new() }
            })
            .collect();
        *layer = clip::difference(&outer, &holes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(cx: f64, cy: f64, r: f64, n: usize, ccw: bool) -> Polygon {
        let mut pts: Vec<Point> = (0..n)
            .map(|k| {
                let a = 2.0 * PI * k as f64 / n as f64;
                Point::new(scaled(cx + r * a.cos()), scaled(cy + r * a.sin()))
            })
            .collect();
        if !ccw {
            pts.reverse();
        }
        Polygon::new(pts)
    }

    fn square(x0: f64, y0: f64, s: f64) -> Polygon {
        Polygon::new(
            [(x0, y0), (x0 + s, y0), (x0 + s, y0 + s), (x0, y0 + s)]
                .iter()
                .map(|&(x, y)| Point::new(scaled(x), scaled(y)))
                .collect(),
        )
    }

    fn params() -> PolyholeParams {
        PolyholeParams { threshold: 0.01, percent: false, twisted: false, nozzle: 0.4 }
    }

    #[test]
    fn threshold_parsing() {
        assert_eq!(PolyholeParams::parse_threshold("0.02"), (0.02, false));
        assert_eq!(PolyholeParams::parse_threshold(" 5 %"), (5.0, true));
    }

    #[test]
    fn side_count_follows_nophead() {
        assert_eq!(sides(1.0, 0.4), 3);
        assert_eq!(sides(3.0, 0.4), 6);
        assert_eq!(sides(5.0, 0.4), 10);
        assert_eq!(sides(5.0, 0.6), 7);
    }

    #[test]
    fn polygon_inscribed_diameter() {
        let p = polygon(0.0, 0.0, 5.0, 10, 0.0);
        assert!(!p.is_ccw());
        // Odległość środka od każdego boku = d/2.
        let pts: Vec<(f64, f64)> = p.points.iter().map(|q| (unscaled(q.x), unscaled(q.y))).collect();
        for k in 0..pts.len() {
            let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
            let mid = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            assert!((mid.0.hypot(mid.1) - 2.5).abs() < 1e-5);
        }
    }

    #[test]
    fn circular_hole_becomes_polyhole_and_hexagon_stays() {
        let island = |hole: Polygon| ExPolygon { contour: square(0.0, 0.0, 20.0), holes: vec![hole] };
        let mut layers: Vec<Vec<ExPolygon>> = (0..3).map(|_| vec![island(ring(10.0, 10.0, 2.5, 64, false))]).collect();
        let hex: Vec<Vec<ExPolygon>> = (0..3).map(|_| vec![island(ring(10.0, 10.0, 2.5, 6, false))]).collect();
        let mut hex2 = hex.clone();
        apply(&mut layers, &params());
        apply(&mut hex2, &params());
        assert_eq!(hex, hex2);
        for layer in &layers {
            assert_eq!(layer.len(), 1);
            assert_eq!(layer[0].holes.len(), 1);
            assert_eq!(layer[0].holes[0].points.len(), 10);
        }
        // Pojedyncza warstwa (bez sąsiada) – bez zmian.
        let mut single = vec![vec![island(ring(10.0, 10.0, 2.5, 64, false))]];
        let before = single.clone();
        apply(&mut single, &params());
        assert_eq!(single, before);
    }

    #[test]
    fn twisted_rotates_every_other_layer() {
        let island = ExPolygon { contour: square(0.0, 0.0, 20.0), holes: vec![ring(10.0, 10.0, 2.5, 64, false)] };
        let mut layers = vec![vec![island.clone()], vec![island.clone()], vec![island]];
        apply(&mut layers, &PolyholeParams { twisted: true, ..params() });
        let first = |l: &Vec<ExPolygon>| l[0].holes[0].points.clone();
        assert_ne!(first(&layers[0]), first(&layers[1]));
        let mut a = first(&layers[0]);
        let mut c = first(&layers[2]);
        a.sort_by_key(|p| (p.x, p.y));
        c.sort_by_key(|p| (p.x, p.y));
        assert_eq!(a, c);
    }
}
