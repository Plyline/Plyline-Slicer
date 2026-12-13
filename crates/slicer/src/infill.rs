// SPDX-License-Identifier: AGPL-3.0-or-later
//! Generatory wypełnienia.

use core_geom::clip::{self, Join};
use core_geom::{BoundingBox2, Coord, ExPolygon, Point, Polygon, Polyline, rotate};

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
}
