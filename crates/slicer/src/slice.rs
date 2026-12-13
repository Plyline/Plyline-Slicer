// SPDX-License-Identifier: AGPL-3.0-or-later
//! Cięcie siatki płaszczyznami poziomymi na kontury warstw.

use core_geom::clip;
use core_geom::{ExPolygon, Point, Polygon, scaled};
use mesh::TriangleMesh;
use rayon::prelude::*;
use std::collections::HashMap;

/// Warstwa: wysokość górnej krawędzi `z`, grubość `height`, płaszczyzna cięcia `slice_z`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerSpec {
    pub z: f64,
    pub height: f64,
    pub slice_z: f64,
}

/// Wysokości warstw dla obiektu o wysokości `object_height` (dół obiektu na z = 0).
pub fn layer_specs(first_layer_height: f64, layer_height: f64, object_height: f64) -> Vec<LayerSpec> {
    let mut out = Vec::new();
    if object_height <= 0.0 || first_layer_height <= 0.0 || layer_height <= 0.0 {
        return out;
    }
    let first = first_layer_height.min(object_height);
    out.push(LayerSpec { z: first, height: first, slice_z: first / 2.0 });
    let mut z = first;
    // Ostatnią warstwę dodajemy, jeśli co najmniej połowa jej grubości leży w obiekcie.
    while z + layer_height / 2.0 < object_height - 1e-9 {
        let top = z + layer_height;
        out.push(LayerSpec { z: top, height: layer_height, slice_z: z + layer_height / 2.0 });
        z = top;
    }
    out
}

type EdgeKey = (u32, u32);

struct Segment {
    start_edge: EdgeKey,
    end_edge: EdgeKey,
    start: Point,
}

/// Przecina jeden trójkąt płaszczyzną `z`. Wierzchołek dokładnie na płaszczyźnie
/// liczy się jako „pod” nią, więc sąsiednie trójkąty zawsze zgadzają się co do
/// tego, które krawędzie są przecięte – kontury się domykają.
fn cut_triangle(mesh: &TriangleMesh, tri: [u32; 3], z: f64) -> Option<Segment> {
    let v = tri.map(|i| mesh.vertices[i as usize]);
    let above = v.map(|p| p.z > z);
    if above[0] == above[1] && above[1] == above[2] {
        return None;
    }
    let mut pts: Vec<(EdgeKey, Point)> = Vec::with_capacity(2);
    for (a, b) in [(0usize, 1usize), (1, 2), (2, 0)] {
        if above[a] == above[b] {
            continue;
        }
        // Interpolacja zawsze od wierzchołka o mniejszym indeksie – identyczny
        // wynik w obu trójkątach dzielących krawędź.
        let (ia, ib) = (tri[a], tri[b]);
        let (lo, hi) = if ia < ib { (a, b) } else { (b, a) };
        let (p, q) = (v[lo], v[hi]);
        let t = (z - p.z) / (q.z - p.z);
        let x = p.x + (q.x - p.x) * t;
        let y = p.y + (q.y - p.y) * t;
        pts.push(((ia.min(ib), ia.max(ib)), Point::new(scaled(x), scaled(y))));
    }
    if pts.len() != 2 {
        return None;
    }
    // Kierunek: materiał po lewej (kontur zewnętrzny CCW), czyli zgodnie z z × n.
    let n = (v[1] - v[0]).cross(v[2] - v[0]);
    let dir = ((pts[1].1.x - pts[0].1.x) as f64, (pts[1].1.y - pts[0].1.y) as f64);
    let dot = dir.0 * -n.y + dir.1 * n.x;
    let (s, e) = if dot >= 0.0 { (0, 1) } else { (1, 0) };
    Some(Segment { start_edge: pts[s].0, end_edge: pts[e].0, start: pts[s].1 })
}

/// Łączy odcinki w kontury. Zamknięte pętle wychodzą wprost; otwarte łańcuchy
/// (siatka z dziurą, zdublowane wierzchołki) są sklejane z najbliższym łańcuchem
/// w tolerancji `gap`, a resztę domyka się prostym odcinkiem.
fn chain(segments: Vec<Segment>, gap: i64) -> Vec<Polygon> {
    let mut by_start: HashMap<EdgeKey, Vec<usize>> = HashMap::with_capacity(segments.len());
    for (i, s) in segments.iter().enumerate() {
        by_start.entry(s.start_edge).or_default().push(i);
    }
    let has_pred: std::collections::HashSet<EdgeKey> = segments.iter().map(|s| s.end_edge).collect();
    // Najpierw początki otwartych łańcuchów, potem reszta (pętle).
    let order = (0..segments.len()).filter(|&i| !has_pred.contains(&segments[i].start_edge)).chain(0..segments.len());
    let mut used = vec![false; segments.len()];
    let mut closed = Vec::new();
    let mut open: Vec<Vec<Point>> = Vec::new();
    for first in order {
        if used[first] {
            continue;
        }
        let mut pts = Vec::new();
        let mut cur = first;
        let is_loop = loop {
            used[cur] = true;
            let p = segments[cur].start;
            if pts.last() != Some(&p) {
                pts.push(p);
            }
            let end = segments[cur].end_edge;
            if end == segments[first].start_edge {
                break true;
            }
            match by_start.get(&end).and_then(|v| v.iter().copied().find(|&i| !used[i])) {
                Some(i) => cur = i,
                None => break false,
            }
        };
        if is_loop {
            if pts.len() >= 3 {
                closed.push(Polygon::new(pts));
            }
        } else {
            open.push(pts);
        }
    }
    // Sklejanie otwartych łańcuchów: koniec → najbliższy początek (także własny).
    let dist2 = |a: Point, b: Point| ((a.x - b.x) as i128).pow(2) + ((a.y - b.y) as i128).pow(2);
    let limit = (gap as i128).pow(2);
    while let Some(mut cur) = open.pop() {
        loop {
            let tail = *cur.last().unwrap();
            let self_d = dist2(tail, cur[0]);
            let best = open
                .iter()
                .enumerate()
                .map(|(i, c)| (i, dist2(tail, c[0])))
                .filter(|&(_, d)| d <= limit && d < self_d)
                .min_by_key(|&(_, d)| d);
            match best {
                Some((i, _)) => {
                    let next = open.swap_remove(i);
                    cur.extend(next.into_iter().skip_while(|p| *p == tail));
                }
                None => break,
            }
        }
        if cur.len() >= 2 && cur.first() == cur.last() {
            cur.pop();
        }
        if cur.len() >= 3 {
            closed.push(Polygon::new(cur));
        }
    }
    closed
}

/// Kontury wszystkich warstw. Zwraca wyspy (z dziurami) dla każdej warstwy.
pub fn slice_mesh(mesh: &TriangleMesh, layers: &[LayerSpec], resolution_mm: f64) -> Vec<Vec<ExPolygon>> {
    let zs: Vec<f64> = layers.iter().map(|l| l.slice_z).collect();
    // Przydział trójkątów do warstw, które przecinają (zamiast O(warstwy × trójkąty)).
    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); zs.len()];
    for (ti, tri) in mesh.triangles.iter().enumerate() {
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for &i in tri {
            let z = mesh.vertices[i as usize].z;
            lo = lo.min(z);
            hi = hi.max(z);
        }
        // Płaszczyzna z przecina trójkąt, gdy lo <= z < hi.
        let first = zs.partition_point(|&z| z < lo);
        let last = zs.partition_point(|&z| z < hi);
        for b in &mut buckets[first..last] {
            b.push(ti as u32);
        }
    }
    let resolution = scaled(resolution_mm);
    buckets
        .par_iter()
        .zip(zs.par_iter())
        .map(|(tris, &z)| {
            let segments: Vec<Segment> =
                tris.iter().filter_map(|&t| cut_triangle(mesh, mesh.triangles[t as usize], z)).collect();
            let polys = chain(segments, resolution.max(scaled(0.05)));
            let islands = clip::union_polygons(&polys);
            clip::simplify(&islands, resolution)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_geom::Vec3;

    pub fn cube(size: f64) -> TriangleMesh {
        let p = |x: f64, y: f64, z: f64| Vec3::new(x * size, y * size, z * size);
        let v = [
            p(0., 0., 0.),
            p(1., 0., 0.),
            p(1., 1., 0.),
            p(0., 1., 0.),
            p(0., 0., 1.),
            p(1., 0., 1.),
            p(1., 1., 1.),
            p(0., 1., 1.),
        ];
        let quads = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]];
        TriangleMesh::from_triangle_soup(
            quads.iter().flat_map(|q| [[v[q[0]], v[q[1]], v[q[2]]], [v[q[0]], v[q[2]], v[q[3]]]]),
        )
    }

    #[test]
    fn layer_heights() {
        let l = layer_specs(0.2, 0.2, 1.0);
        assert_eq!(l.len(), 5);
        assert!((l[4].z - 1.0).abs() < 1e-9);
        let l = layer_specs(0.3, 0.2, 1.0);
        assert!((l[0].slice_z - 0.15).abs() < 1e-9);
        // 0.3 + 3×0.2 = 0.9; warstwa 0.9–1.1 miałaby płaszczyznę cięcia na samej górze modelu.
        assert!((l.last().unwrap().z - 0.9).abs() < 1e-9);
    }

    #[test]
    fn slices_cube_into_squares() {
        let mesh = cube(20.0);
        let layers = layer_specs(0.2, 0.2, 20.0);
        let slices = slice_mesh(&mesh, &layers, 0.0125);
        assert_eq!(slices.len(), 100);
        for s in &slices {
            assert_eq!(s.len(), 1);
            assert!((clip::area_mm2(s) - 400.0).abs() < 1e-6);
            assert!(s[0].contour.is_ccw());
        }
    }

    #[test]
    fn inside_out_mesh_still_slices() {
        let mut mesh = cube(10.0);
        for t in &mut mesh.triangles {
            t.swap(1, 2);
        }
        let slices = slice_mesh(&mesh, &layer_specs(0.2, 0.2, 10.0), 0.0125);
        assert!((clip::area_mm2(&slices[10]) - 100.0).abs() < 1e-6);
    }

    #[test]
    fn open_chain_in_reverse_order_is_kept() {
        // Pierścień z „pękniętym” szwem (zdublowany wierzchołek): łańcuch otwarty,
        // odcinki w kolejności odwrotnej do kierunku łańcucha.
        let n = 32u32;
        let mut segs = Vec::new();
        for i in (0..n).rev() {
            let a = 2.0 * std::f64::consts::PI * i as f64 / n as f64;
            let start = Point::new(scaled(5.0 * a.cos()), scaled(5.0 * a.sin()));
            let end_edge = if i + 1 == n { (1000, 1001) } else { (i + 1, i + 1) };
            segs.push(Segment { start_edge: (i, i), end_edge, start });
        }
        let polys = chain(segs, scaled(0.05));
        assert_eq!(polys.len(), 1);
        assert_eq!(polys[0].points.len(), n as usize);
    }

    #[test]
    fn hollow_box_has_hole() {
        // Kostka 20 mm z otworem 10 mm przez środek: kontur zewnętrzny + wewnętrzny (odwrócony).
        let outer = cube(20.0);
        let mut inner = cube(10.0);
        inner.translate(Vec3::new(5.0, 5.0, 0.0));
        inner.scale(Vec3::new(1.0, 1.0, 2.0));
        for t in &mut inner.triangles {
            t.swap(1, 2);
        }
        let mut soup: Vec<[Vec3; 3]> = (0..outer.triangles.len()).map(|i| outer.triangle(i)).collect();
        soup.extend((0..inner.triangles.len()).map(|i| inner.triangle(i)));
        let mesh = TriangleMesh::from_triangle_soup(soup);
        let slices = slice_mesh(&mesh, &layer_specs(0.2, 0.2, 20.0), 0.0125);
        assert_eq!(slices[50].len(), 1);
        assert_eq!(slices[50][0].holes.len(), 1);
        assert!((clip::area_mm2(&slices[50]) - 300.0).abs() < 1e-6);
    }
}
