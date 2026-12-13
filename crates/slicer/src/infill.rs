// SPDX-License-Identifier: AGPL-3.0-or-later
//! Generatory wypełnienia.

use core_geom::clip::{self, Join};
use core_geom::{BoundingBox2, Coord, ExPolygon, Point, Polygon, Polyline, rotate, scaled, unscaled};

/// Linie równoległe pod kątem `angle` (radiany), co `spacing`, przycięte do regionu.
/// Siatka linii jest zakotwiczona w globalnym układzie (`shift` przesuwa ją
/// prostopadle), więc kolejne warstwy wypełnienia leżą dokładnie nad sobą.
/// Wynik jest w kolejności skanowania (kolejne linie od dołu w obróconym układzie).
pub fn lines(region: &[ExPolygon], spacing: Coord, angle: f64, shift: Coord) -> Vec<Polyline> {
    if region.is_empty() || spacing <= 0 {
        return Vec::new();
    }
    let rotated_pts = region
        .iter()
        .flat_map(|e| e.contour.points.iter().chain(e.holes.iter().flat_map(|h| h.points.iter())))
        .map(|p| rotate(*p, -angle));
    let Some(bb) = BoundingBox2::from_points(rotated_pts) else {
        return Vec::new();
    };
    let margin = spacing;
    let first = (bb.min.y - shift).div_euclid(spacing) * spacing + shift;
    let mut raw = Vec::new();
    let mut y = first;
    while y <= bb.max.y {
        let a = rotate(Point::new(bb.min.x - margin, y), angle);
        let b = rotate(Point::new(bb.max.x + margin, y), angle);
        raw.push(Polyline::new(vec![a, b]));
        y += spacing;
    }
    let mut out = clip::clip_polylines(&raw, region);
    // Kolejność skanowania: po współrzędnej prostopadłej, potem wzdłuż linii.
    out.sort_by_key(|l| {
        let m = rotate(l.points[0], -angle);
        let n = rotate(*l.points.last().unwrap(), -angle);
        ((m.y + n.y) / 2 / (spacing / 4).max(1), m.x.min(n.x))
    });
    out
}

/// Koncentryczne pętle (od zewnątrz do środka) co `spacing`, zaczynając pół odstępu od krawędzi.
pub fn concentric(region: &[ExPolygon], spacing: Coord) -> Vec<Polygon> {
    let mut out = Vec::new();
    if spacing <= 0 {
        return out;
    }
    let mut cur = clip::offset(region, -spacing / 2, Join::Miter);
    while !cur.is_empty() {
        for e in &cur {
            out.push(e.contour.clone());
            out.extend(e.holes.iter().cloned());
        }
        cur = clip::offset(&cur, -spacing, Join::Miter);
    }
    out
}

/// Okno regionu w mm (min x, min y, max x, max y).
fn bounds_mm(region: &[ExPolygon]) -> Option<(f64, f64, f64, f64)> {
    let pts = region.iter().flat_map(|e| e.contour.points.iter().chain(e.holes.iter().flat_map(|h| h.points.iter())));
    let bb = BoundingBox2::from_points(pts.copied())?;
    Some((unscaled(bb.min.x), unscaled(bb.min.y), unscaled(bb.max.x), unscaled(bb.max.y)))
}

fn polyline_mm(pts: impl IntoIterator<Item = (f64, f64)>) -> Polyline {
    Polyline::new(pts.into_iter().map(|(x, y)| Point::from_mm(x, y)).collect())
}

/// Cubic: trzy rodziny linii (0°, 60°, 120° od `angle`) co `spacing`, przesuwane z wysokością `z_mm`
/// (przekrój płaszczyzn nachylonych jak ściany sześcianu stojącego na wierzchołku).
pub fn cubic(region: &[ExPolygon], spacing: Coord, angle: f64, z_mm: f64) -> Vec<Vec<Polyline>> {
    let shift = scaled(z_mm / std::f64::consts::SQRT_2).rem_euclid(spacing.max(1));
    (0..3).map(|k| lines(region, spacing, angle + k as f64 * std::f64::consts::PI / 3.0, shift)).collect()
}

/// Gyroid: przekrój powierzchni sin x·cos y + sin y·cos z + sin z·cos x = 0 na wysokości `z_mm`,
/// o okresie `period_mm`. Krzywe są ciągłe: gdy |sin z| ≤ |cos z| liczymy y(x), w przeciwnym razie x(y).
pub fn gyroid(region: &[ExPolygon], period_mm: f64, z_mm: f64) -> Vec<Polyline> {
    let Some((x0, y0, x1, y1)) = bounds_mm(region) else {
        return Vec::new();
    };
    if period_mm <= 0.0 {
        return Vec::new();
    }
    let k = std::f64::consts::TAU / period_mm;
    let z = z_mm * k;
    let (sz, cz) = z.sin_cos();
    let step = period_mm / 32.0;
    let mut raw = Vec::new();
    let y_of_x = sz.abs() <= cz.abs();
    // Zakres zmiennej niezależnej (u) i zależnej (v) w mm.
    let (u0, u1, v0, v1) = if y_of_x { (x0, x1, y0, y1) } else { (y0, y1, x0, x1) };
    let m0 = (v0 * k / std::f64::consts::TAU).floor() as i64 - 1;
    let m1 = (v1 * k / std::f64::consts::TAU).ceil() as i64 + 1;
    let n = ((u1 - u0) / step).ceil() as usize + 2;
    for branch in [1.0, -1.0] {
        for m in m0..=m1 {
            let mut pts = Vec::with_capacity(n);
            for i in 0..n {
                let u = u0 - step + i as f64 * step;
                let a = u * k;
                let v = if y_of_x {
                    // sin x·cos y + cos z·sin y = −sin z·cos x  ⇒  R·cos(y − φ) = C
                    let (sa, ca) = a.sin_cos();
                    let (aa, bb, cc) = (sa, cz, -sz * ca);
                    let r = aa.hypot(bb).max(1e-12);
                    bb.atan2(aa) + branch * (cc / r).clamp(-1.0, 1.0).acos()
                } else {
                    // cos y·sin x + sin z·cos x = −sin y·cos z  ⇒  R·sin(x + φ) = C
                    let (sa, ca) = a.sin_cos();
                    let (aa, bb, cc) = (ca, sz, -sa * cz);
                    let r = aa.hypot(bb).max(1e-12);
                    let s = (cc / r).clamp(-1.0, 1.0).asin();
                    let phi = bb.atan2(aa);
                    if branch > 0.0 { s - phi } else { std::f64::consts::PI - s - phi }
                };
                let v = (v + m as f64 * std::f64::consts::TAU) / k;
                pts.push(if y_of_x { (u, v) } else { (v, u) });
            }
            // Krzywa całkiem poza oknem – pomiń.
            let inside = pts.iter().any(|&(x, y)| {
                x >= x0 - period_mm && x <= x1 + period_mm && y >= y0 - period_mm && y <= y1 + period_mm
            });
            if inside {
                raw.push(polyline_mm(pts));
            }
        }
    }
    clip::clip_polylines(&raw, region)
}

/// Plaster miodu (2D, ten sam na każdej warstwie – ściany komórek leżą nad sobą).
/// Pionowe faliste linie; sąsiednie są lustrzane i dzielą pionowe ścianki, drukowane obok siebie.
pub fn honeycomb(region: &[ExPolygon], side_mm: f64, width_mm: f64) -> Vec<Polyline> {
    let Some((x0, y0, x1, y1)) = bounds_mm(region) else {
        return Vec::new();
    };
    if side_mm <= 0.0 {
        return Vec::new();
    }
    let a = side_mm;
    let w = 3f64.sqrt() * a;
    let half = (width_mm / 2.0).min(w / 8.0);
    let j0 = ((y0 - a) / (1.5 * a)).floor() as i64;
    let j1 = ((y1 + a) / (1.5 * a)).ceil() as i64;
    let m0 = (x0 / (w / 2.0)).floor() as i64 - 1;
    let m1 = (x1 / (w / 2.0)).ceil() as i64 + 1;
    let mut raw = Vec::new();
    for m in m0..=m1 {
        let left = m as f64 * w / 2.0 + half;
        let right = (m + 1) as f64 * w / 2.0 - half;
        let mut pts = Vec::new();
        for j in j0..=j1 {
            let x = if (m + j).rem_euclid(2) == 1 { left } else { right };
            let yc = j as f64 * 1.5 * a;
            pts.push((x, yc - a / 2.0));
            pts.push((x, yc + a / 2.0));
        }
        raw.push(polyline_mm(pts));
    }
    clip::clip_polylines(&raw, region)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_geom::scaled;

    fn square(size: f64) -> Vec<ExPolygon> {
        vec![ExPolygon {
            contour: Polygon::new(vec![
                Point::from_mm(0.0, 0.0),
                Point::from_mm(size, 0.0),
                Point::from_mm(size, size),
                Point::from_mm(0.0, size),
            ]),
            holes: vec![],
        }]
    }

    #[test]
    fn horizontal_lines() {
        let l = lines(&square(10.0), scaled(1.0), 0.0, 0);
        // y = 0, 1, …, 10 → linie na krawędziach mogą zostać obcięte do zera.
        assert!((9..=11).contains(&l.len()), "{}", l.len());
        for w in l.windows(2) {
            assert!(w[0].points[0].y <= w[1].points[0].y);
        }
        let total: f64 = l.iter().map(Polyline::length_mm).sum();
        assert!((total - 10.0 * l.len() as f64).abs() < 1e-3);
    }

    #[test]
    fn diagonal_lines_cover_area() {
        let s = 0.5;
        let l = lines(&square(20.0), scaled(s), 45f64.to_radians(), 0);
        let total: f64 = l.iter().map(Polyline::length_mm).sum();
        // Długość linii × odstęp ≈ pole.
        assert!((total * s - 400.0).abs() < 15.0, "{total}");
    }

    #[test]
    fn concentric_loops() {
        let loops = concentric(&square(10.0), scaled(1.0));
        assert_eq!(loops.len(), 5);
    }

    fn length_mm(lines: &[Polyline]) -> f64 {
        lines.iter().map(|l| l.points.windows(2).map(|w| w[0].distance_to(w[1])).sum::<f64>()).sum::<f64>()
            / core_geom::SCALE
    }

    #[test]
    fn gyroid_covers_region_and_changes_with_z() {
        let r = square(20.0);
        let a = gyroid(&r, 6.0, 0.2);
        let b = gyroid(&r, 6.0, 1.7);
        assert!(!a.is_empty() && !b.is_empty());
        // Dwie krzywe na okres, każda dłuższa od prostej: ok. 2·1.2·20/6 linii po 20 mm.
        let len = length_mm(&a);
        assert!(len > 2.0 * 20.0 * 20.0 / 6.0 && len < 3.5 * 20.0 * 20.0 / 6.0, "{len}");
        assert_ne!(a, b);
        // Wszystko w kwadracie.
        for l in a.iter().chain(&b) {
            for p in &l.points {
                assert!(p.x >= -10 && p.y >= -10 && p.x <= scaled(20.0) + 10 && p.y <= scaled(20.0) + 10);
            }
        }
        // Krzywe ciągłe: brak skoków dłuższych niż okres.
        for l in &a {
            for w in l.points.windows(2) {
                assert!(w[0].distance_to(w[1]) / core_geom::SCALE < 3.0);
            }
        }
    }

    #[test]
    fn honeycomb_has_expected_density() {
        let r = square(30.0);
        let a = 3.0;
        let hc = honeycomb(&r, a, 0.45);
        // Długość na pole ≈ 4a / (3√3/2·a²) (pionowe ścianki podwójne).
        let expect = 4.0 * a / (1.5 * 3f64.sqrt() * a * a) * 900.0;
        let len = length_mm(&hc);
        assert!((len / expect - 1.0).abs() < 0.12, "{len} vs {expect}");
    }

    #[test]
    fn cubic_shifts_with_height() {
        let r = square(20.0);
        let a = cubic(&r, scaled(3.0), 0.0, 0.2);
        let b = cubic(&r, scaled(3.0), 0.0, 1.2);
        assert_eq!(a.len(), 3);
        assert!(a.iter().all(|f| !f.is_empty()));
        assert_ne!(a[0], b[0]);
    }
}
