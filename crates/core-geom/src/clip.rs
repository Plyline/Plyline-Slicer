// SPDX-License-Identifier: AGPL-3.0-or-later
//! Operacje boolowskie i offsety na wielokątach (Clipper2, port do Rust).
//!
//! Konwencja: kontur wyspy jest CCW (pole dodatnie), dziury są CW.
//! Wszystkie odległości są w jednostkach całkowitych (`SCALE` na 1 mm).

use crate::{Coord, ExPolygon, Point, Polygon, Polyline};
use clipper2_rust as c;
use clipper2_rust::core::FillRule;

/// Sposób łączenia narożników przy offsecie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// Ostre narożniki (z limitem), typowe dla obwodów.
    Miter,
    /// Zaokrąglone narożniki, typowe dla skirtu i brimu.
    Round,
}

fn to_path(p: &Polygon) -> c::Path64 {
    p.points.iter().map(|q| c::Point64::new(q.x, q.y)).collect()
}

fn from_path(p: &c::Path64) -> Polygon {
    Polygon::new(p.iter().map(|q| Point::new(q.x, q.y)).collect())
}

/// Wszystkie kontury i dziury jako jedna lista ścieżek Clippera.
pub fn to_paths(ex: &[ExPolygon]) -> c::Paths64 {
    let mut out = c::Paths64::new();
    for e in ex {
        out.push(to_path(&e.contour));
        out.extend(e.holes.iter().map(to_path));
    }
    out
}

fn polygons_to_paths(polys: &[Polygon]) -> c::Paths64 {
    polys.iter().map(to_path).collect()
}

/// Buduje wyspy z dowolnego zbioru ścieżek (z rozpoznaniem dziur i zagnieżdżeń).
fn build(subjects: &c::Paths64, clips: &c::Paths64, op: c::ClipType, fill: FillRule) -> Vec<ExPolygon> {
    let mut tree = c::PolyTree64::new();
    c::boolean_op_tree_64(op, fill, subjects, clips, &mut tree);
    c::poly_tree_to_faces64(&tree)
        .into_iter()
        .filter(|f| f.outer.len() >= 3)
        .map(|f| {
            let mut contour = from_path(&f.outer);
            if !contour.is_ccw() {
                contour.reverse();
            }
            let holes = f
                .holes
                .iter()
                .filter(|h| h.len() >= 3)
                .map(|h| {
                    let mut hole = from_path(h);
                    if hole.is_ccw() {
                        hole.reverse();
                    }
                    hole
                })
                .collect();
            ExPolygon { contour, holes }
        })
        .collect()
}

/// Suma wielokątów (reguła non-zero: odporna na globalnie odwróconą orientację
/// i na nakładające się bryły).
pub fn union_polygons(polys: &[Polygon]) -> Vec<ExPolygon> {
    build(&polygons_to_paths(polys), &c::Paths64::new(), c::ClipType::Union, FillRule::NonZero)
}

/// Suma pętli z regułą parzysto-nieparzystą: obszar leżący wewnątrz parzystej liczby pętli jest
/// pusty niezależnie od ich orientacji.
pub fn union_polygons_even_odd(polys: &[Polygon]) -> Vec<ExPolygon> {
    build(&polygons_to_paths(polys), &c::Paths64::new(), c::ClipType::Union, FillRule::EvenOdd)
}

pub fn union(a: &[ExPolygon]) -> Vec<ExPolygon> {
    build(&to_paths(a), &c::Paths64::new(), c::ClipType::Union, FillRule::NonZero)
}

pub fn intersection(a: &[ExPolygon], b: &[ExPolygon]) -> Vec<ExPolygon> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    build(&to_paths(a), &to_paths(b), c::ClipType::Intersection, FillRule::NonZero)
}

pub fn difference(a: &[ExPolygon], b: &[ExPolygon]) -> Vec<ExPolygon> {
    if a.is_empty() {
        return Vec::new();
    }
    if b.is_empty() {
        return a.to_vec();
    }
    build(&to_paths(a), &to_paths(b), c::ClipType::Difference, FillRule::NonZero)
}

/// Offset wysp: `delta > 0` powiększa, `delta < 0` zmniejsza.
/// Wynik jest od razu poprawnymi wyspami (rozdzielone, z dziurami).
pub fn offset(a: &[ExPolygon], delta: Coord, join: Join) -> Vec<ExPolygon> {
    if a.is_empty() {
        return Vec::new();
    }
    if delta == 0 {
        return a.to_vec();
    }
    let (jt, miter) = match join {
        Join::Miter => (c::JoinType::Miter, 3.0),
        Join::Round => (c::JoinType::Round, 2.0),
    };
    // Tolerancja łuku: 1/4 przesunięcia, maks. 5 µm – gładkie, ale bez tysięcy wierzchołków.
    let arc_tol = ((delta.abs() as f64) * 0.25).min(5_000.0);
    let paths = c::inflate_paths_64(&to_paths(a), delta as f64, jt, c::EndType::Polygon, miter, arc_tol);
    build(&paths, &c::Paths64::new(), c::ClipType::Union, FillRule::NonZero)
}

/// Pas wokół linii otwartych: obszar w odległości `delta` od nich (zaokrąglone końce).
pub fn offset_polylines(lines: &[Polyline], delta: Coord) -> Vec<ExPolygon> {
    let open: c::Paths64 = lines
        .iter()
        .filter(|l| l.points.len() >= 2)
        .map(|l| l.points.iter().map(|q| c::Point64::new(q.x, q.y)).collect())
        .collect();
    if open.is_empty() || delta <= 0 {
        return Vec::new();
    }
    let arc_tol = ((delta as f64) * 0.25).min(5_000.0);
    let paths = c::inflate_paths_64(&open, delta as f64, c::JoinType::Round, c::EndType::Round, 2.0, arc_tol);
    build(&paths, &c::Paths64::new(), c::ClipType::Union, FillRule::NonZero)
}

/// Otwarcie morfologiczne (najpierw zmniejszenie, potem powiększenie):
/// usuwa fragmenty węższe niż `2 * delta`.
pub fn opening(a: &[ExPolygon], delta: Coord) -> Vec<ExPolygon> {
    offset(&offset(a, -delta, Join::Miter), delta, Join::Miter)
}

/// Przycina linie otwarte do wnętrza wysp.
pub fn clip_polylines(lines: &[Polyline], region: &[ExPolygon]) -> Vec<Polyline> {
    if lines.is_empty() || region.is_empty() {
        return Vec::new();
    }
    let open: c::Paths64 = lines.iter().map(|l| l.points.iter().map(|q| c::Point64::new(q.x, q.y)).collect()).collect();
    let mut clipper = c::Clipper64::new();
    clipper.add_open_subject(&open);
    clipper.add_clip(&to_paths(region));
    let mut closed = c::Paths64::new();
    let mut result = c::Paths64::new();
    clipper.execute(c::ClipType::Intersection, FillRule::NonZero, &mut closed, Some(&mut result));
    result
        .iter()
        .filter(|p| p.len() >= 2)
        .map(|p| Polyline { points: p.iter().map(|q| Point::new(q.x, q.y)).collect() })
        .collect()
}

/// Upraszcza kontury (usuwa wierzchołki odchylone o mniej niż `epsilon`).
pub fn simplify(a: &[ExPolygon], epsilon: Coord) -> Vec<ExPolygon> {
    if epsilon <= 0 {
        return a.to_vec();
    }
    let simple = |p: &Polygon| from_path(&c::simplify_path(&to_path(p), epsilon as f64, true));
    let out: Vec<ExPolygon> = a
        .iter()
        .map(|e| ExPolygon {
            contour: simple(&e.contour),
            holes: e.holes.iter().map(simple).filter(|h| h.points.len() >= 3).collect(),
        })
        .filter(|e| e.contour.points.len() >= 3)
        .collect();
    // Uproszczenie mogło wprowadzić samoprzecięcia – normalizujemy.
    union(&out)
}

/// Pole w mm² wszystkich wysp.
pub fn area_mm2(a: &[ExPolygon]) -> f64 {
    a.iter().map(ExPolygon::area_mm2).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scaled;

    fn square(x: f64, y: f64, size: f64) -> ExPolygon {
        ExPolygon {
            contour: Polygon::new(vec![
                Point::from_mm(x, y),
                Point::from_mm(x + size, y),
                Point::from_mm(x + size, y + size),
                Point::from_mm(x, y + size),
            ]),
            holes: vec![],
        }
    }

    #[test]
    fn polyline_band() {
        let l = Polyline { points: vec![Point::from_mm(0.0, 0.0), Point::from_mm(10.0, 0.0)] };
        let band = offset_polylines(&[l], scaled(1.0));
        // Prostokąt 10 × 2 i dwa półkola.
        assert!((area_mm2(&band) - (20.0 + std::f64::consts::PI)).abs() < 0.05, "{}", area_mm2(&band));
        assert!(offset_polylines(&[], scaled(1.0)).is_empty());
    }

    #[test]
    fn offset_square() {
        let sq = [square(0.0, 0.0, 10.0)];
        let inner = offset(&sq, -scaled(1.0), Join::Miter);
        assert_eq!(inner.len(), 1);
        assert!((area_mm2(&inner) - 64.0).abs() < 1e-6);
        let outer = offset(&sq, scaled(1.0), Join::Miter);
        assert!((area_mm2(&outer) - 144.0).abs() < 1e-6);
        // Zaokrąglone narożniki: 100 + 4·10 + π.
        let round = offset(&sq, scaled(1.0), Join::Round);
        assert!((area_mm2(&round) - (140.0 + std::f64::consts::PI)).abs() < 0.05);
        // Zbyt duże zmniejszenie: nic nie zostaje.
        assert!(offset(&sq, -scaled(6.0), Join::Miter).is_empty());
    }

    #[test]
    fn offset_with_hole_grows_hole() {
        let mut ring = square(0.0, 0.0, 20.0);
        let mut hole = square(5.0, 5.0, 10.0).contour;
        hole.reverse();
        ring.holes.push(hole);
        let inner = offset(&[ring], -scaled(1.0), Join::Miter);
        // 18² − 12²
        assert!((area_mm2(&inner) - (324.0 - 144.0)).abs() < 1e-6);
        assert_eq!(inner[0].holes.len(), 1);
    }

    #[test]
    fn booleans() {
        let a = [square(0.0, 0.0, 10.0)];
        let b = [square(5.0, 0.0, 10.0)];
        assert!((area_mm2(&union(&[a[0].clone(), b[0].clone()])) - 150.0).abs() < 1e-6);
        assert!((area_mm2(&intersection(&a, &b)) - 50.0).abs() < 1e-6);
        assert!((area_mm2(&difference(&a, &b)) - 50.0).abs() < 1e-6);
    }

    #[test]
    fn union_detects_holes_from_nested_loops() {
        let outer = square(0.0, 0.0, 10.0).contour;
        let mut inner = square(2.0, 2.0, 6.0).contour;
        inner.reverse();
        let ex = union_polygons(&[outer, inner]);
        assert_eq!(ex.len(), 1);
        assert_eq!(ex[0].holes.len(), 1);
        assert!((area_mm2(&ex) - 64.0).abs() < 1e-6);
    }

    #[test]
    fn clip_lines() {
        let region = [square(0.0, 0.0, 10.0)];
        let line = Polyline { points: vec![Point::from_mm(-5.0, 5.0), Point::from_mm(15.0, 5.0)] };
        let out = clip_polylines(&[line], &region);
        assert_eq!(out.len(), 1);
        assert!((out[0].length_mm() - 10.0).abs() < 1e-6);
    }

    #[test]
    fn opening_removes_thin_parts() {
        let thin = [square(0.0, 0.0, 10.0), square(20.0, 0.0, 0.3)];
        let opened = opening(&union(&thin), scaled(0.2));
        assert_eq!(opened.len(), 1);
    }
}
