// SPDX-License-Identifier: AGPL-3.0-or-later
//! Dopasowanie łuków (G2/G3) do ciągów punktów ścieżki ekstruzji (`enable_arc_fitting`).
//!
//! Zachłannie: od każdego punktu łuk jest wydłużany, dopóki wszystkie punkty leżą na okręgu
//! (przez pierwszy, środkowy i ostatni punkt) w granicy `tol`, środki cięciw w granicy
//! `4·tol` (jak „resolution” ArcWeldera), a kąt rośnie monotonicznie w jednym kierunku.
//! Łuk obejmuje co najmniej 3 odcinki i najwyżej 270°.

use std::f64::consts::PI;

/// Najmniej odcinków zastępowanych jednym łukiem.
const MIN_SEGMENTS: usize = 3;
/// Najdłuższy łuk [rad] – pełne okręgi są niejednoznaczne po zaokrągleniu współrzędnych.
const MAX_SWEEP: f64 = 1.5 * PI;
const MIN_RADIUS: f64 = 0.5;
const MAX_RADIUS: f64 = 2000.0;
/// Najdłuższy pojedynczy krok kąta między punktami łuku [rad].
const MAX_STEP: f64 = PI / 4.0;

/// Łuk przez punkty `pts[start..=end]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arc {
    pub start: usize,
    pub end: usize,
    pub cx: f64,
    pub cy: f64,
    pub r: f64,
    /// Przeciwnie do ruchu wskazówek zegara (G3); inaczej G2.
    pub ccw: bool,
    /// Kąt łuku [rad], dodatni.
    pub sweep: f64,
}

impl Arc {
    /// Długość łuku [mm].
    pub fn length(&self) -> f64 {
        self.r * self.sweep
    }
}

/// Środek okręgu przez trzy punkty (None, gdy prawie współliniowe).
fn circumcenter(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> Option<(f64, f64)> {
    let (bx, by) = (b.0 - a.0, b.1 - a.1);
    let (cx, cy) = (c.0 - a.0, c.1 - a.1);
    let d = 2.0 * (bx * cy - by * cx);
    let scale = (bx * bx + by * by).max(cx * cx + cy * cy);
    if d.abs() < 1e-9 * scale.max(1e-12) {
        return None;
    }
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;
    let ux = (cy * b2 - by * c2) / d;
    let uy = (bx * c2 - cx * b2) / d;
    Some((a.0 + ux, a.1 + uy))
}

/// Łuk przez `pts[a..=b]`, jeśli wszystkie punkty pasują w tolerancji.
fn try_arc(pts: &[(f64, f64)], a: usize, b: usize, tol: f64) -> Option<Arc> {
    let m = (a + b) / 2;
    let (cx, cy) = circumcenter(pts[a], pts[m], pts[b])?;
    let r = (pts[a].0 - cx).hypot(pts[a].1 - cy);
    if !(MIN_RADIUS..=MAX_RADIUS).contains(&r) {
        return None;
    }
    let ang = |p: (f64, f64)| (p.1 - cy).atan2(p.0 - cx);
    let mut sweep = 0.0;
    let mut dir = 0.0f64;
    for k in a..b {
        let (p, q) = (pts[k], pts[k + 1]);
        if ((q.0 - cx).hypot(q.1 - cy) - r).abs() > tol {
            return None;
        }
        // Środek cięciwy: odchyłka łuku od pierwotnej linii.
        let mid = ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0);
        if ((mid.0 - cx).hypot(mid.1 - cy) - r).abs() > 4.0 * tol {
            return None;
        }
        let mut step = ang(q) - ang(p);
        if step > PI {
            step -= 2.0 * PI;
        } else if step < -PI {
            step += 2.0 * PI;
        }
        if step.abs() < 1e-12 || step.abs() > MAX_STEP {
            return None;
        }
        if dir == 0.0 {
            dir = step.signum();
        } else if step.signum() != dir {
            return None;
        }
        sweep += step.abs();
    }
    if sweep > MAX_SWEEP {
        return None;
    }
    Some(Arc { start: a, end: b, cx, cy, r, ccw: dir > 0.0, sweep })
}

/// Łuki w ciągu punktów (`pts[0]` = bieżąca pozycja), rozłączne, w kolejności; punkty poza
/// łukami zostają odcinkami prostymi.
pub fn fit_arcs(pts: &[(f64, f64)], tol: f64) -> Vec<Arc> {
    let mut out = Vec::new();
    let n = pts.len();
    let mut i = 0;
    while i + MIN_SEGMENTS < n {
        let Some(mut best) = try_arc(pts, i, i + MIN_SEGMENTS, tol) else {
            i += 1;
            continue;
        };
        let mut j = i + MIN_SEGMENTS + 1;
        while j < n {
            match try_arc(pts, i, j, tol) {
                Some(a) => best = a,
                None => break,
            }
            j += 1;
        }
        i = best.end;
        out.push(best);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circle(cx: f64, cy: f64, r: f64, n: usize, from: f64, to: f64) -> Vec<(f64, f64)> {
        (0..=n)
            .map(|k| {
                let a = from + (to - from) * k as f64 / n as f64;
                (cx + r * a.cos(), cy + r * a.sin())
            })
            .collect()
    }

    #[test]
    fn quarter_circle_is_one_arc() {
        let pts = circle(10.0, 20.0, 5.0, 16, 0.0, PI / 2.0);
        let arcs = fit_arcs(&pts, 0.0125);
        assert_eq!(arcs.len(), 1);
        let a = arcs[0];
        assert_eq!((a.start, a.end), (0, 16));
        assert!((a.cx - 10.0).abs() < 1e-9 && (a.cy - 20.0).abs() < 1e-9);
        assert!((a.r - 5.0).abs() < 1e-9);
        assert!(a.ccw);
        assert!((a.length() - 5.0 * PI / 2.0).abs() < 1e-9);
        // Odwrotny kierunek – G2.
        let rev: Vec<_> = pts.iter().rev().copied().collect();
        assert!(!fit_arcs(&rev, 0.0125)[0].ccw);
    }

    #[test]
    fn full_circle_splits_and_lines_stay() {
        let pts = circle(0.0, 0.0, 8.0, 64, 0.0, 2.0 * PI);
        let arcs = fit_arcs(&pts, 0.0125);
        assert!(arcs.len() >= 2);
        let covered: usize = arcs.iter().map(|a| a.end - a.start).sum();
        assert!(covered >= 60, "{covered}");
        // Prostokąt i grube wielokąty – bez łuków.
        let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0)];
        assert!(fit_arcs(&square, 0.0125).is_empty());
        let hexagon = circle(0.0, 0.0, 10.0, 6, 0.0, 2.0 * PI);
        assert!(fit_arcs(&hexagon, 0.0125).is_empty());
        let line: Vec<_> = (0..10).map(|k| (k as f64, 0.0)).collect();
        assert!(fit_arcs(&line, 0.0125).is_empty());
    }

    #[test]
    fn noisy_points_outside_tolerance_are_rejected() {
        let mut pts = circle(0.0, 0.0, 5.0, 12, 0.0, PI / 2.0);
        pts[6].0 += 0.05;
        let arcs = fit_arcs(&pts, 0.0125);
        assert!(arcs.iter().all(|a| !(a.start < 6 && a.end > 6)), "{arcs:?}");
    }
}
