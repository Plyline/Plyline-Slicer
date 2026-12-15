// SPDX-License-Identifier: AGPL-3.0-or-later
//! Malowanie na modelu przeniesione na warstwy.
//!
//! - szew: przecięcie pomalowanych trójkątów z płaszczyzną cięcia warstwy daje odcinki;
//!   start obwodu zewnętrznego wypada przy nich (wymuszenie) albo z dala od nich (blokada),
//! - podpory: rzut na XY części pomalowanych trójkątów leżącej w grubości warstwy
//!   (poszerzony o `grow`) – obszary wymuszenia i blokady podpór na tej warstwie.

use crate::slice::LayerSpec;
use core_geom::clip::{self, Join};
use core_geom::{ExPolygon, Point, Polygon, Vec3, scaled};
use mesh::TriangleMesh;
use mesh::paint::{BLOCKER, Channel, ENFORCER, FacetPaint};
use rayon::prelude::*;

/// Malowanie przeniesione na jedną warstwę.
#[derive(Debug, Clone, Default)]
pub struct LayerPaint {
    /// Odcinki, przy których ma wypaść szew.
    pub seam_enforce: Vec<(Point, Point)>,
    /// Odcinki, przy których szwu ma nie być.
    pub seam_block: Vec<(Point, Point)>,
    /// Obszar, w którym nawisy dostają podpory niezależnie od kąta.
    pub support_enforce: Vec<ExPolygon>,
    /// Obszar bez podpór.
    pub support_block: Vec<ExPolygon>,
}

impl LayerPaint {
    pub fn has_seam(&self) -> bool {
        !self.seam_enforce.is_empty() || !self.seam_block.is_empty()
    }
}

/// Pomalowany trójkąt: wierzchołki i zakres Z.
struct Tri {
    v: [Vec3; 3],
    zmin: f64,
    zmax: f64,
}

/// Pomalowane (pod)trójkąty – całe trójkąty i liście trójkątów podzielonych pędzlem.
fn painted(mesh: &TriangleMesh, paint: &FacetPaint, ch: Channel, state: u8) -> Vec<Tri> {
    let mut out: Vec<Tri> = paint
        .painted(ch, mesh, state)
        .into_iter()
        .map(|v| {
            let zmin = v.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
            let zmax = v.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
            Tri { v, zmin, zmax }
        })
        .collect();
    out.sort_by(|a, b| a.zmin.total_cmp(&b.zmin));
    out
}

/// Trójkąty, których zakres Z zachodzi na [z0, z1].
fn in_range(tris: &[Tri], z0: f64, z1: f64) -> impl Iterator<Item = &Tri> {
    let end = tris.partition_point(|t| t.zmin <= z1);
    tris[..end].iter().filter(move |t| t.zmax >= z0)
}

fn pt(v: Vec3) -> Point {
    Point::new(scaled(v.x), scaled(v.y))
}

/// Odcinek przecięcia trójkąta z płaszczyzną `z` (trójkąt leżący w płaszczyźnie – brak).
fn cut(t: &Tri, z: f64) -> Option<(Point, Point)> {
    if t.zmax - t.zmin < 1e-9 {
        return None;
    }
    let mut hits: Vec<Point> = Vec::with_capacity(3);
    for k in 0..3 {
        let (a, b) = (t.v[k], t.v[(k + 1) % 3]);
        if a.z == z {
            hits.push(pt(a));
        }
        if (a.z - z) * (b.z - z) < 0.0 {
            let s = (z - a.z) / (b.z - a.z);
            hits.push(pt(Vec3::new(a.x + (b.x - a.x) * s, a.y + (b.y - a.y) * s, z)));
        }
    }
    match hits.len() {
        0 => None,
        1 => Some((hits[0], hits[0])),
        _ => Some((hits[0], hits[1])),
    }
}

/// Część trójkąta między płaszczyznami z0 i z1 rzutowana na XY.
fn slab(t: &Tri, z0: f64, z1: f64) -> Option<Polygon> {
    slab_xy(&t.v, z0, z1)
}

/// Część trójkąta `v` między płaszczyznami z0 i z1 rzutowana na XY (CCW; None – pusta albo
/// o zerowym polu rzutu).
pub(crate) fn slab_xy(v: &[Vec3; 3], z0: f64, z1: f64) -> Option<Polygon> {
    let mut poly: Vec<Vec3> = v.to_vec();
    for (limit, keep_above) in [(z0, true), (z1, false)] {
        let inside = |p: &Vec3| if keep_above { p.z >= limit } else { p.z <= limit };
        let mut next = Vec::with_capacity(poly.len() + 2);
        for k in 0..poly.len() {
            let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
            if inside(&a) {
                next.push(a);
            }
            if inside(&a) != inside(&b) {
                let s = (limit - a.z) / (b.z - a.z);
                next.push(Vec3::new(a.x + (b.x - a.x) * s, a.y + (b.y - a.y) * s, limit));
            }
        }
        poly = next;
        if poly.len() < 3 {
            return None;
        }
    }
    let mut p = Polygon::new(poly.into_iter().map(pt).collect());
    // Prawie pionowe ścianki dają w rzucie zerowe pole – nawisu tam i tak nie ma.
    if p.area_mm2().abs() < 1e-6 {
        return None;
    }
    if !p.is_ccw() {
        p.reverse();
    }
    Some(p)
}

/// Malowanie wszystkich obiektów (siatka we współrzędnych cięcia + malowanie) na warstwach.
/// `grow` – poszerzenie obszarów podpór [mm].
pub fn layers(objects: &[(&TriangleMesh, &FacetPaint)], specs: &[LayerSpec], grow: f64) -> Vec<LayerPaint> {
    let collect = |ch: Channel, state: u8| -> Vec<Tri> {
        let mut all: Vec<Tri> = objects.iter().flat_map(|(m, p)| painted(m, p, ch, state)).collect();
        all.sort_by(|a, b| a.zmin.total_cmp(&b.zmin));
        all
    };
    let seam_on = collect(Channel::Seam, ENFORCER);
    let seam_off = collect(Channel::Seam, BLOCKER);
    let sup_on = collect(Channel::Support, ENFORCER);
    let sup_off = collect(Channel::Support, BLOCKER);
    let seams =
        |tris: &[Tri], z: f64| -> Vec<(Point, Point)> { in_range(tris, z, z).filter_map(|t| cut(t, z)).collect() };
    let area = |tris: &[Tri], z0: f64, z1: f64| -> Vec<ExPolygon> {
        let polys: Vec<Polygon> = in_range(tris, z0, z1).filter_map(|t| slab(t, z0, z1)).collect();
        if polys.is_empty() {
            return Vec::new();
        }
        clip::offset(&clip::union_polygons(&polys), scaled(grow), Join::Miter)
    };
    specs
        .par_iter()
        .map(|s| {
            let (z0, z1) = (s.z - s.height, s.z);
            LayerPaint {
                seam_enforce: seams(&seam_on, s.slice_z),
                seam_block: seams(&seam_off, s.slice_z),
                support_enforce: area(&sup_on, z0, z1),
                support_block: area(&sup_off, z0, z1),
            }
        })
        .collect()
}

/// Odległość² punktu `p` od odcinka `a`–`b` i najbliższy punkt odcinka.
pub(crate) fn closest_on_segment(p: Point, a: Point, b: Point) -> (f64, Point) {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let len2 = dx * dx + dy * dy;
    let t =
        if len2 <= 0.0 { 0.0 } else { (((p.x - a.x) as f64 * dx + (p.y - a.y) as f64 * dy) / len2).clamp(0.0, 1.0) };
    let q = Point::new(a.x + (dx * t).round() as i64, a.y + (dy * t).round() as i64);
    let (ex, ey) = ((p.x - q.x) as f64, (p.y - q.y) as f64);
    (ex * ex + ey * ey, q)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slice::layer_specs;

    #[test]
    fn seam_segments_and_support_slabs() {
        // Kostka 10 mm; pomalowane: trójkąty ściany x = 10 (szew) i spodu (podpory).
        let cube = crate::slice::tests::cube(10.0);
        let mut paint = FacetPaint::default();
        for i in 0..cube.triangles.len() {
            let v = cube.triangle(i);
            if v.iter().all(|p| (p.x - 10.0).abs() < 1e-9) {
                FacetPaint::set(&mut paint.seam, i, ENFORCER);
            }
            if v.iter().all(|p| p.z.abs() < 1e-9) {
                FacetPaint::set(&mut paint.support, i, BLOCKER);
            }
        }
        let specs = layer_specs(0.2, 0.2, 10.0);
        let l = layers(&[(&cube, &paint)], &specs, 0.2);
        assert_eq!(l.len(), specs.len());
        for lp in &l {
            assert!(!lp.seam_enforce.is_empty());
            assert!(lp.seam_enforce.iter().all(|(a, b)| a.x == scaled(10.0) && b.x == scaled(10.0)));
        }
        // Spód leży w pierwszej warstwie (z = 0) – rzut 10×10 poszerzony o 0.2 mm.
        let a = clip::area_mm2(&l[0].support_block);
        assert!((a - 10.4 * 10.4).abs() < 0.2, "{a}");
        assert!(l[5].support_block.is_empty());
    }

    #[test]
    fn split_triangles_paint_only_their_part() {
        use mesh::paint::Tree;
        // Kostka 10 mm: na trójkątach spodu wymuszenie tylko w jednej ćwiartce (dziecko 0 –
        // przy pierwszym wierzchołku), na ścianie x = 10 szew tylko w dolnej połowie trójkątów.
        let cube = crate::slice::tests::cube(10.0);
        let mut paint = FacetPaint::default();
        let quarter = Tree::Split {
            sides: 3,
            special: 0,
            children: vec![Tree::Leaf(ENFORCER), Tree::Leaf(0), Tree::Leaf(0), Tree::Leaf(0)],
        };
        let mut bottom = 0.0;
        for i in 0..cube.triangles.len() {
            let v = cube.triangle(i);
            if v.iter().all(|p| p.z.abs() < 1e-9) {
                paint.set_tree(Channel::Support, i, quarter.clone());
                bottom += 1.0;
            }
        }
        let specs = layer_specs(0.2, 0.2, 10.0);
        let l = layers(&[(&cube, &paint)], &specs, 0.0);
        // Spód 10×10 z dwóch trójkątów po 50 mm² – pomalowana ćwiartka każdego.
        let a = clip::area_mm2(&l[0].support_enforce);
        assert!(bottom >= 2.0 && (a - 100.0 / 4.0).abs() < 0.5, "{a}");
        assert_eq!(paint.painted(Channel::Support, &cube, ENFORCER).len(), bottom as usize);
        assert!(l[1].support_enforce.is_empty());
    }
}
