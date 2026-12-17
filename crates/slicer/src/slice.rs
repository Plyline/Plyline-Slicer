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
    layer_specs_with(first_layer_height, layer_height, object_height, |_| None)
}

/// Jak [`layer_specs`], ale grubość kolejnej warstwy może zależeć od wysokości jej dołu
/// (`height_at(z)`, np. zakresy wysokości z inną wysokością warstwy).
pub fn layer_specs_with(
    first_layer_height: f64,
    layer_height: f64,
    object_height: f64,
    height_at: impl Fn(f64) -> Option<f64>,
) -> Vec<LayerSpec> {
    let mut out = Vec::new();
    if object_height <= 0.0 || first_layer_height <= 0.0 || layer_height <= 0.0 {
        return out;
    }
    let first = first_layer_height.min(object_height);
    out.push(LayerSpec { z: first, height: first, slice_z: first / 2.0 });
    let mut z = first;
    loop {
        let h = height_at(z + 1e-6).filter(|h| *h > 0.01).unwrap_or(layer_height);
        // Ostatnią warstwę dodajemy, jeśli co najmniej połowa jej grubości leży w obiekcie.
        if z + h / 2.0 >= object_height - 1e-9 {
            break;
        }
        let top = z + h;
        out.push(LayerSpec { z: top, height: h, slice_z: z + h / 2.0 });
        z = top;
    }
    out
}

/// Dokładna wysokość modelu (Orca `precise_z_height`, `adjust_layer_series_to_align_object_height`):
/// różnica między górą ostatniej warstwy a wysokością obiektu rozłożona na pięć ostatnich warstw,
/// w granicach `min_h`…`max_h` (co się nie zmieści, dostają pozostałe). Potrzeba co najmniej
/// sześciu warstw; zwraca `false`, gdy nie dało się dopasować.
pub fn align_top(specs: &mut [LayerSpec], object_height: f64, min_h: f64, max_h: f64) -> bool {
    let n = specs.len();
    let Some(last) = specs.last() else { return false };
    let mut gap = object_height - last.z;
    if gap.abs() < 1e-6 {
        return true;
    }
    if n < 6 {
        return false;
    }
    let mut h: Vec<f64> = specs[n - 5..].iter().map(|s| s.height).collect();
    let mut free = [true; 5];
    let grow = gap > 0.0;
    while gap.abs() > 1e-9 {
        let k = free.iter().filter(|f| **f).count();
        if k == 0 {
            return false;
        }
        let delta = gap / k as f64;
        let mut rest = 0.0;
        for i in 0..5 {
            if !free[i] {
                continue;
            }
            let want = h[i] + delta;
            let limited = if grow { want.min(max_h) } else { want.max(min_h) };
            if (limited - want).abs() > 1e-12 {
                free[i] = false;
            }
            rest += want - limited;
            h[i] = limited;
        }
        gap = rest;
    }
    let mut z = specs[n - 6].z;
    for (s, hi) in specs[n - 5..].iter_mut().zip(h) {
        *s = LayerSpec { z: z + hi, height: hi, slice_z: z + hi / 2.0 };
        z += hi;
    }
    true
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
    // Wierzchołek samotny po swojej stronie płaszczyzny; przecięte są krawędzie (i, i+1) i (i-1, i).
    let lone = (0..3).find(|&i| above[i] != above[(i + 1) % 3] && above[i] != above[(i + 2) % 3]).unwrap();
    let next = (lone + 1) % 3;
    let prev = (lone + 2) % 3;
    let cross = |a: usize, b: usize| -> (EdgeKey, Point) {
        // Wierzchołek dokładnie na płaszczyźnie: przecięcie to sam wierzchołek –
        // klucz wierzchołka, wspólny dla wszystkich trójkątów wokół niego.
        let below = if above[a] { b } else { a };
        if v[below].z == z {
            let i = tri[below];
            return ((i, i), Point::new(scaled(v[below].x), scaled(v[below].y)));
        }
        // Interpolacja zawsze od wierzchołka o mniejszym indeksie – identyczny
        // wynik w obu trójkątach dzielących krawędź.
        let (ia, ib) = (tri[a], tri[b]);
        let (lo, hi) = if ia < ib { (a, b) } else { (b, a) };
        let (p, q) = (v[lo], v[hi]);
        let t = (z - p.z) / (q.z - p.z);
        let x = p.x + (q.x - p.x) * t;
        let y = p.y + (q.y - p.y) * t;
        ((ia.min(ib), ia.max(ib)), Point::new(scaled(x), scaled(y)))
    };
    let e1 = cross(lone, next);
    let e2 = cross(prev, lone);
    // Odcinek zerowy (oba końce w tym samym wierzchołku) pomijamy.
    if e1.0 == e2.0 {
        return None;
    }
    // Kierunek z topologii, nie z geometrii (odporny na odcinki zerowej długości):
    // dla trójkąta zorientowanego na zewnątrz i samotnego wierzchołka nad płaszczyzną
    // kontur (materiał po lewej) biegnie od krawędzi (i, i+1) do (i-1, i).
    let (s, e) = if above[lone] { (e1, e2) } else { (e2, e1) };
    Some(Segment { start_edge: s.0, end_edge: e.0, start: s.1 })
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
    slice_mesh_with(mesh, layers, resolution_mm, crate::params::SlicingMode::Regular)
}

/// Jak [`slice_mesh`] z trybem tworzenia konturów (Orca `slicing_mode`): `EvenOdd` – reguła
/// parzysto-nieparzysta, `CloseHoles` – bez otworów.
pub fn slice_mesh_with(
    mesh: &TriangleMesh,
    layers: &[LayerSpec],
    resolution_mm: f64,
    mode: crate::params::SlicingMode,
) -> Vec<Vec<ExPolygon>> {
    use crate::params::SlicingMode;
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
            let islands = match mode {
                SlicingMode::Regular => clip::union_polygons(&polys),
                SlicingMode::EvenOdd => clip::union_polygons_even_odd(&polys),
                SlicingMode::CloseHoles => {
                    let solid: Vec<ExPolygon> = clip::union_polygons(&polys)
                        .into_iter()
                        .map(|e| ExPolygon { contour: e.contour, holes: Vec::new() })
                        .collect();
                    clip::union(&solid)
                }
            };
            clip::simplify(&islands, resolution)
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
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
    fn align_top_spreads_the_difference_over_the_last_layers() {
        let mut specs: Vec<LayerSpec> = (0..10)
            .map(|i| LayerSpec { z: 0.2 * (i + 1) as f64, height: 0.2, slice_z: 0.2 * i as f64 + 0.1 })
            .collect();
        assert!(align_top(&mut specs, 2.1, 0.08, 0.3));
        assert!((specs.last().unwrap().z - 2.1).abs() < 1e-9);
        assert!(specs[5..].iter().all(|s| (s.height - 0.22).abs() < 1e-9));
        assert!((specs[4].z - 1.0).abs() < 1e-9);
        // Mniej niż sześć warstw – bez zmiany.
        let mut few = specs[..3].to_vec();
        assert!(!align_top(&mut few, 0.65, 0.08, 0.3));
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
    fn vertex_ring_on_slice_plane() {
        // Prostopadłościan 10×10×2 z pierścieniem wierzchołków na z = 1 (ściany boczne
        // podzielone na dwa czworokąty) – cięcie dokładnie przez ten pierścień.
        let p = |x: f64, y: f64, z: f64| Vec3::new(x * 10.0, y * 10.0, z);
        let corners = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)];
        let mut soup = Vec::new();
        for i in 0..4 {
            let (x0, y0) = corners[i];
            let (x1, y1) = corners[(i + 1) % 4];
            for (za, zb) in [(0.0, 1.0), (1.0, 2.0)] {
                let (a, b, c, d) = (p(x0, y0, za), p(x1, y1, za), p(x1, y1, zb), p(x0, y0, zb));
                soup.push([a, b, c]);
                soup.push([a, c, d]);
            }
        }
        let (b0, b1, b2, b3) = (p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.));
        soup.push([b0, b2, b1]);
        soup.push([b0, b3, b2]);
        let (t0, t1, t2, t3) = (p(0., 0., 2.), p(1., 0., 2.), p(1., 1., 2.), p(0., 1., 2.));
        soup.push([t0, t1, t2]);
        soup.push([t0, t2, t3]);
        let mesh = TriangleMesh::from_triangle_soup(soup);
        // Dokładnie na pierścieniu i o włos pod nim (odcinki zerowej długości po zaokrągleniu).
        for z in [1.0, 1.0 - 3e-14, 1.0 + 3e-14] {
            let spec = LayerSpec { z: z + 0.1, height: 0.2, slice_z: z };
            let s = slice_mesh(&mesh, &[spec], 0.0125);
            assert!((clip::area_mm2(&s[0]) - 100.0).abs() < 1e-6, "z = {z}: pole {}", clip::area_mm2(&s[0]));
        }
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
