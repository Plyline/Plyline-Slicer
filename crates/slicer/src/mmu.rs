// SPDX-License-Identifier: AGPL-3.0-or-later
//! Segmentacja wielomateriałowa: malowanie kolorów na modelu → regiony filamentów w warstwach
//! (jak „MMU painting” PrusaSlicera / malowanie kolorów OrcaSlicera, w uproszczeniu).
//!
//! Dla każdej warstwy:
//! - brzeg wyspy jest dzielony na krótkie odcinki; kolor odcinka to kolor najbliższego
//!   przecięcia pomalowanego trójkąta z płaszczyzną cięcia (brak w pobliżu = filament obiektu),
//! - pomalowany odcinek zabiera pas wnętrza do głębokości `max_width` (0 = bez ograniczenia),
//!   ograniczony dwusiecznymi kątów przy wierzchołkach (sąsiednie ściany dzielą narożnik
//!   po przekątnej, jak w diagramie Woronoja PrusaSlicera) i połową grubości ścianki,
//! - pomalowane powierzchnie górne / dolne barwią warstwy pod / nad sobą na grubość powłoki,
//! - przy ograniczonej głębokości rdzeń wyspy dostaje kolor dominujący na jej brzegu
//!   (PrusaSlicer `cut_segmented_layers`), a przy `interlocking_depth` co druga warstwa ma pas
//!   płytszy, więc kolory zazębiają się w pionie.

use crate::slice::LayerSpec;
use core_geom::clip::{self, Join};
use core_geom::{ExPolygon, Point, Polygon, Vec3, scaled};
use mesh::TriangleMesh;
use mesh::paint::{Channel, FacetPaint};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};

/// Ustawienia segmentacji (`mmu_segmented_region_max_width`,
/// `mmu_segmented_region_interlocking_depth`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MmuParams {
    /// Największa głębokość regionu koloru od pomalowanej powierzchni [mm]; 0 = bez ograniczenia.
    pub max_width: f64,
    /// Co druga warstwa pas płytszy o tyle [mm] (0 = wyłączone; ignorowane, gdy `max_width` = 0
    /// albo zazębienie nie jest mniejsze od `max_width`).
    pub interlocking_depth: f64,
}

/// Dane segmentacji jednego obiektu.
pub struct SegmentInput<'a> {
    /// Siatka we współrzędnych cięcia (indeksy trójkątów jak w malowaniu).
    pub mesh: &'a TriangleMesh,
    pub paint: &'a FacetPaint,
    pub specs: &'a [LayerSpec],
    /// Kontury obiektu w każdej warstwie.
    pub slices: &'a [Vec<ExPolygon>],
    pub params: MmuParams,
    /// Tolerancja dopasowania konturu do siatki [mm] (uproszczenie konturu, kompensacje XY).
    pub tolerance: f64,
    /// Głębokość koloru pod pomalowaną górą / nad pomalowanym dołem [mm].
    pub top_depth: f64,
    pub bottom_depth: f64,
    /// Regiony koloru węższe niż ta szerokość [mm] wracają do filamentu obiektu.
    pub min_width: f64,
}

/// Regiony warstwy: stan koloru (0 = filament obiektu, n = filament n) → obszar.
pub type LayerColors = BTreeMap<u8, Vec<ExPolygon>>;

/// Długość odcinka brzegu, dla którego wyznaczany jest kolor [mm].
const PIECE: f64 = 0.5;
/// Komórka siatki wyszukiwania [mm].
const CELL: f64 = 1.0;

struct PTri {
    v: [Vec3; 3],
    state: u8,
    zmin: f64,
    zmax: f64,
    /// Składowa Z normalnej (jednostkowej).
    nz: f64,
}

fn painted_tris(mesh: &TriangleMesh, paint: &FacetPaint) -> Vec<PTri> {
    let mut out = Vec::new();
    for state in paint.colors() {
        for v in paint.painted(Channel::Color, mesh, state) {
            let (a, b) = (
                Vec3::new(v[1].x - v[0].x, v[1].y - v[0].y, v[1].z - v[0].z),
                Vec3::new(v[2].x - v[0].x, v[2].y - v[0].y, v[2].z - v[0].z),
            );
            let n = a.cross(b);
            let len = n.length();
            let nz = if len > 1e-12 { n.z / len } else { 0.0 };
            let zmin = v.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
            let zmax = v.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
            out.push(PTri { v, state, zmin, zmax, nz });
        }
    }
    out.sort_by(|a, b| a.zmin.total_cmp(&b.zmin));
    out
}

fn pt(x: f64, y: f64) -> Point {
    Point::new(scaled(x), scaled(y))
}

/// Odcinek przecięcia trójkąta z płaszczyzną `z` [mm].
fn cut(t: &PTri, z: f64) -> Option<[(f64, f64); 2]> {
    if t.zmax - t.zmin < 1e-9 || z < t.zmin || z > t.zmax {
        return None;
    }
    let mut hits: Vec<(f64, f64)> = Vec::with_capacity(3);
    for k in 0..3 {
        let (a, b) = (t.v[k], t.v[(k + 1) % 3]);
        if a.z == z {
            hits.push((a.x, a.y));
        }
        if (a.z - z) * (b.z - z) < 0.0 {
            let s = (z - a.z) / (b.z - a.z);
            hits.push((a.x + (b.x - a.x) * s, a.y + (b.y - a.y) * s));
        }
    }
    match hits.len() {
        0 => None,
        1 => Some([hits[0], hits[0]]),
        _ => Some([hits[0], hits[1]]),
    }
}

fn dist2_seg(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) };
    let (ex, ey) = (p.0 - (a.0 + dx * t), p.1 - (a.1 + dy * t));
    ex * ex + ey * ey
}

/// Siatka odcinków (wyszukiwanie najbliższego w pobliżu punktu).
struct Grid<T> {
    cell: f64,
    cells: HashMap<(i64, i64), Vec<usize>>,
    items: Vec<([(f64, f64); 2], T)>,
}

impl<T: Copy> Grid<T> {
    fn new(cell: f64, items: Vec<([(f64, f64); 2], T)>, pad: f64) -> Self {
        let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for (i, (s, _)) in items.iter().enumerate() {
            let (x0, x1) = (s[0].0.min(s[1].0) - pad, s[0].0.max(s[1].0) + pad);
            let (y0, y1) = (s[0].1.min(s[1].1) - pad, s[0].1.max(s[1].1) + pad);
            for cx in (x0 / cell).floor() as i64..=(x1 / cell).floor() as i64 {
                for cy in (y0 / cell).floor() as i64..=(y1 / cell).floor() as i64 {
                    cells.entry((cx, cy)).or_default().push(i);
                }
            }
        }
        Grid { cell, cells, items }
    }

    fn near(&self, p: (f64, f64)) -> impl Iterator<Item = &([(f64, f64); 2], T)> {
        let key = ((p.0 / self.cell).floor() as i64, (p.1 / self.cell).floor() as i64);
        self.cells.get(&key).into_iter().flatten().map(|&i| &self.items[i])
    }
}

/// Wektor dwusiecznej przy wierzchołku między krawędziami o normalnych `n1`, `n2` (wewnętrznych):
/// rzut na każdą normalną = 1 (punkt `v + u·s` leży w odległości `s` od obu krawędzi).
fn bisector(n1: (f64, f64), n2: (f64, f64)) -> (f64, f64) {
    let c = 1.0 + n1.0 * n2.0 + n1.1 * n2.1;
    if c < 0.2 {
        // Bardzo ostry kąt: bez długiej szpicy – normalna krawędzi.
        return n2;
    }
    ((n1.0 + n2.0) / c, (n1.1 + n2.1) / c)
}

/// Przycięcie wielokąta wypukłego (współrzędne lokalne t, s) półpłaszczyzną `sign·(t − at) ≥ 0`.
fn clip_t(poly: &[(f64, f64)], at: f64, sign: f64) -> Vec<(f64, f64)> {
    let inside = |p: &(f64, f64)| sign * (p.0 - at) >= -1e-12;
    let mut out = Vec::with_capacity(poly.len() + 2);
    for k in 0..poly.len() {
        let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
        if inside(&a) {
            out.push(a);
        }
        if inside(&a) != inside(&b) {
            let s = (at - a.0) / (b.0 - a.0);
            out.push((at, a.1 + (b.1 - a.1) * s));
        }
    }
    out
}

/// Odległość wzdłuż promienia `o + t·dir` do najbliższej krawędzi (t > 0), najdalej `limit`.
fn ray_hit(edges: &Grid<()>, o: (f64, f64), dir: (f64, f64), limit: f64) -> f64 {
    let mut best = limit;
    let mut seen: Vec<(i64, i64)> = Vec::new();
    let step = edges.cell / 2.0;
    let mut d = 0.0;
    while d <= best + edges.cell {
        let p = (o.0 + dir.0 * d, o.1 + dir.1 * d);
        let key = ((p.0 / edges.cell).floor() as i64, (p.1 / edges.cell).floor() as i64);
        if !seen.contains(&key) {
            seen.push(key);
            for (s, _) in edges.near(p) {
                let (a, b) = (s[0], s[1]);
                let e = (b.0 - a.0, b.1 - a.1);
                let den = dir.0 * e.1 - dir.1 * e.0;
                if den.abs() < 1e-12 {
                    continue;
                }
                let w = (a.0 - o.0, a.1 - o.1);
                let t = (w.0 * e.1 - w.1 * e.0) / den;
                let u = (w.0 * dir.1 - w.1 * dir.0) / den;
                if t > 0.02 && (-1e-9..=1.0 + 1e-9).contains(&u) && t < best {
                    best = t;
                }
            }
        }
        d += step;
        if d > limit {
            break;
        }
    }
    best
}

/// Regiony kolorów wszystkich warstw obiektu. Każda warstwa ma wpis 0 (filament obiektu);
/// suma regionów to kontur warstwy.
pub fn segment(inp: &SegmentInput) -> Vec<LayerColors> {
    let tris = painted_tris(inp.mesh, inp.paint);
    let caps: Vec<&PTri> = tris.iter().filter(|t| t.nz.abs() > 0.5).collect();
    let p = inp.params;
    let tol = inp.tolerance.max(0.01);
    inp.specs
        .par_iter()
        .zip(inp.slices.par_iter())
        .enumerate()
        .map(|(li, (spec, islands))| {
            let mut out = LayerColors::new();
            if islands.is_empty() {
                out.insert(0, Vec::new());
                return out;
            }
            let depth = if p.max_width > 0.0 {
                let ok = p.interlocking_depth > 0.0 && p.interlocking_depth < p.max_width;
                if ok && li % 2 == 0 { p.max_width - p.interlocking_depth } else { p.max_width }
            } else {
                f64::INFINITY
            };
            // Kolory boków: przecięcia pomalowanych trójkątów z płaszczyzną cięcia.
            let z = spec.slice_z;
            let end = tris.partition_point(|t| t.zmin <= z);
            let segs: Vec<([(f64, f64); 2], u8)> =
                tris[..end].iter().filter(|t| t.zmax >= z).filter_map(|t| cut(t, z).map(|s| (s, t.state))).collect();
            let seg_grid = Grid::new(CELL, segs, tol);
            let color_at = |q: (f64, f64)| -> u8 {
                let mut best = (tol * tol, 0u8);
                for (s, st) in seg_grid.near(q) {
                    let d = dist2_seg(q, s[0], s[1]);
                    if d <= best.0 {
                        best = (d, *st);
                    }
                }
                best.1
            };
            let mut strips: BTreeMap<u8, Vec<Polygon>> = BTreeMap::new();
            let mut cores: Vec<(ExPolygon, u8)> = Vec::new();
            if !seg_grid.items.is_empty() {
                for island in islands {
                    let rings: Vec<&Polygon> = std::iter::once(&island.contour).chain(&island.holes).collect();
                    let mut edges = Vec::new();
                    for r in &rings {
                        let n = r.points.len();
                        for k in 0..n {
                            let (a, b) = (r.points[k], r.points[(k + 1) % n]);
                            edges.push(([(mm(a.x), mm(a.y)), (mm(b.x), mm(b.y))], ()));
                        }
                    }
                    let edge_grid = Grid::new(2.0, edges, 0.0);
                    let mut length: BTreeMap<u8, f64> = BTreeMap::new();
                    for r in &rings {
                        island_ring(r, depth, &color_at, &edge_grid, &mut strips, &mut length);
                    }
                    let dominant = length.iter().max_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(s, _)| *s);
                    if dominant != 0 && depth.is_finite() {
                        cores.push((island.clone(), dominant));
                    }
                }
            }
            // Pasy boków: kolejne stany bez części już przydzielonych.
            let mut taken: Vec<ExPolygon> = Vec::new();
            for (state, polys) in strips {
                let region = clip::difference(&clip::intersection(&clip::union_polygons(&polys), islands), &taken);
                taken = clip::union(&[taken, region.clone()].concat());
                out.insert(state, region);
            }
            // Rdzeń wysp (poza zasięgiem pasów) – kolor dominujący na brzegu.
            for (island, state) in cores {
                let core = clip::offset(std::slice::from_ref(&island), -scaled(depth), Join::Miter);
                let core = clip::difference(&core, &taken);
                if !core.is_empty() {
                    taken = clip::union(&[taken, core.clone()].concat());
                    let e = out.entry(state).or_default();
                    *e = clip::union(&[std::mem::take(e), core].concat());
                }
            }
            // Pomalowana góra / dół: kolor na grubość powłoki pod / nad powierzchnią.
            let (z0, z1) = (spec.z - spec.height, spec.z);
            let mut cap: BTreeMap<u8, Vec<Polygon>> = BTreeMap::new();
            for t in &caps {
                let hit = if t.nz > 0.0 {
                    z1 > t.zmin - inp.top_depth + 1e-6 && z0 < t.zmax - 1e-6
                } else {
                    z0 < t.zmax + inp.bottom_depth - 1e-6 && z1 > t.zmin + 1e-6
                };
                if hit {
                    let mut poly = Polygon::new(t.v.iter().map(|v| pt(v.x, v.y)).collect());
                    if poly.area_mm2().abs() < 1e-6 {
                        continue;
                    }
                    if !poly.is_ccw() {
                        poly.reverse();
                    }
                    cap.entry(t.state).or_default().push(poly);
                }
            }
            for (state, polys) in cap {
                let region = clip::intersection(&clip::union_polygons(&polys), islands);
                if region.is_empty() {
                    continue;
                }
                for (s, r) in out.iter_mut() {
                    if *s != state {
                        *r = clip::difference(r, &region);
                    }
                }
                let e = out.entry(state).or_default();
                *e = clip::union(&[std::mem::take(e), region].concat());
            }
            // Paski węższe niż linia wracają do filamentu obiektu.
            let open = scaled(inp.min_width / 2.0);
            let mut painted: Vec<ExPolygon> = Vec::new();
            out.retain(|_, r| {
                if open > 0 {
                    *r = clip::opening(r, open);
                }
                *r = clip::intersection(r, islands);
                painted.extend(r.iter().cloned());
                !r.is_empty()
            });
            out.insert(0, clip::difference(islands, &painted));
            out
        })
        .collect()
}

fn mm(c: i64) -> f64 {
    c as f64 / core_geom::SCALE
}

/// Pasy pomalowanych odcinków jednej pętli brzegu (kontur albo otwór; materiał po lewej).
fn island_ring(
    ring: &Polygon,
    depth: f64,
    color_at: &impl Fn((f64, f64)) -> u8,
    edges: &Grid<()>,
    strips: &mut BTreeMap<u8, Vec<Polygon>>,
    length: &mut BTreeMap<u8, f64>,
) {
    let pts: Vec<(f64, f64)> = ring.points.iter().map(|p| (mm(p.x), mm(p.y))).collect();
    let n = pts.len();
    if n < 3 {
        return;
    }
    // Normalne wewnętrzne krawędzi (materiał po lewej stronie kierunku).
    let normal = |k: usize| -> Option<(f64, f64)> {
        let (a, b) = (pts[k % n], pts[(k + 1) % n]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = (dx * dx + dy * dy).sqrt();
        (l > 1e-9).then(|| (-dy / l, dx / l))
    };
    let norms: Vec<Option<(f64, f64)>> = (0..n).map(normal).collect();
    let prev_normal =
        |k: usize| -> (f64, f64) { (1..n).map(|j| norms[(k + n - j) % n]).find_map(|x| x).unwrap_or((0.0, 0.0)) };
    let next_normal =
        |k: usize| -> (f64, f64) { (1..n).map(|j| norms[(k + j) % n]).find_map(|x| x).unwrap_or((0.0, 0.0)) };
    for k in 0..n {
        let Some(nrm) = norms[k] else { continue };
        let (a, b) = (pts[k], pts[(k + 1) % n]);
        let dir = (nrm.1, -nrm.0);
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let ua = bisector(prev_normal(k), nrm);
        let ub = bisector(nrm, next_normal(k));
        let (ua_t, ub_t) = (ua.0 * dir.0 + ua.1 * dir.1, ub.0 * dir.0 + ub.1 * dir.1);
        // Dwusieczne zbiegają się na głębokości `len / (ua_t − ub_t)`.
        let mut s_edge = depth;
        if ua_t - ub_t > 1e-9 {
            s_edge = s_edge.min(len / (ua_t - ub_t));
        }
        let pieces = ((len / PIECE).ceil() as usize).max(1);
        // Odcinki tego samego koloru i głębokości łączone w jeden pas: (t0, t1, s, stan).
        let mut runs: Vec<(f64, f64, f64, u8)> = Vec::new();
        for j in 0..pieces {
            let (t0, t1) = (len * j as f64 / pieces as f64, len * (j + 1) as f64 / pieces as f64);
            let tm = (t0 + t1) / 2.0;
            let mid = (a.0 + dir.0 * tm, a.1 + dir.1 * tm);
            let state = color_at(mid);
            *length.entry(state).or_default() += t1 - t0;
            if state == 0 {
                continue;
            }
            // Cienka ścianka: najwyżej do połowy grubości (drugą połowę bierze przeciwna strona).
            let limit = if s_edge.is_finite() { 2.0 * s_edge } else { 1e4 };
            let s = s_edge.min(ray_hit(edges, mid, nrm, limit) / 2.0);
            match runs.last_mut() {
                Some(r) if r.3 == state && (r.1 - t0).abs() < 1e-9 && (r.2 - s).abs() < 1e-3 => r.1 = t1,
                _ => runs.push((t0, t1, s, state)),
            }
        }
        for (t0, t1, s, state) in runs {
            if s <= 1e-6 {
                continue;
            }
            let quad = vec![(0.0, 0.0), (len, 0.0), (len + ub_t * s, s), (ua_t * s, s)];
            // Pierwszy i ostatni odcinek krawędzi sięgają do dwusiecznych (przy kącie wklęsłym
            // pokrywają klin między prostopadłymi).
            let mut poly = quad;
            if t0 > 1e-9 {
                poly = clip_t(&poly, t0, 1.0);
            }
            if t1 < len - 1e-9 {
                poly = clip_t(&poly, t1, -1.0);
            }
            if poly.len() < 3 {
                continue;
            }
            let world: Vec<Point> =
                poly.iter().map(|&(t, sv)| pt(a.0 + dir.0 * t + nrm.0 * sv, a.1 + dir.1 * t + nrm.1 * sv)).collect();
            let mut pg = Polygon::new(world);
            if pg.area_mm2().abs() < 1e-8 {
                continue;
            }
            if !pg.is_ccw() {
                pg.reverse();
            }
            strips.entry(state).or_default().push(pg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slice::{layer_specs, slice_mesh};

    /// Kostka 10 mm z pomalowaną (stan `state`) ścianą x = 10.
    fn painted_cube(state: u8) -> (TriangleMesh, FacetPaint) {
        let cube = crate::slice::tests::cube(10.0);
        let mut paint = FacetPaint::default();
        for i in 0..cube.triangles.len() {
            if cube.triangle(i).iter().all(|p| (p.x - 10.0).abs() < 1e-9) {
                FacetPaint::set(&mut paint.color, i, state);
            }
        }
        (cube, paint)
    }

    fn run(mesh: &TriangleMesh, paint: &FacetPaint, max_width: f64) -> (Vec<LayerSpec>, Vec<LayerColors>) {
        let specs = layer_specs(0.2, 0.2, 10.0);
        let slices = slice_mesh(mesh, &specs, 0.0125);
        let inp = SegmentInput {
            mesh,
            paint,
            specs: &specs,
            slices: &slices,
            params: MmuParams { max_width, interlocking_depth: 0.0 },
            tolerance: 0.05,
            top_depth: 0.8,
            bottom_depth: 0.8,
            min_width: 0.4,
        };
        let out = segment(&inp);
        (specs, out)
    }

    #[test]
    fn painted_face_gets_band_of_given_depth() {
        let (cube, paint) = painted_cube(2);
        let (_, layers) = run(&cube, &paint, 3.0);
        let mid = &layers[25];
        let band = &mid[&2];
        // Pas 3 mm przy ścianie x = 10, w narożnikach ścięty po przekątnej: 3 × 10 − 2 · 4.5.
        let a = clip::area_mm2(band);
        assert!((a - (30.0 - 9.0)).abs() < 0.5, "pole pasa {a}");
        let bb = band.iter().flat_map(|e| &e.contour.points).fold(f64::MAX, |m, p| m.min(mm(p.x)));
        assert!((bb - 7.0).abs() < 0.05, "pas od x = {bb}");
        // Reszta warstwy – filament obiektu; suma = cała warstwa.
        let rest = clip::area_mm2(&mid[&0]);
        assert!((rest + a - 100.0).abs() < 0.2, "{rest}");
        // Bez ograniczenia głębokości: trójkąt do środka kostki (1/4 kwadratu).
        let (_, full) = run(&cube, &paint, 0.0);
        let a = clip::area_mm2(&full[25][&2]);
        assert!((a - 25.0).abs() < 0.5, "pole klina {a}");
    }

    #[test]
    fn painted_top_colours_layers_below_and_dominant_core() {
        let cube = crate::slice::tests::cube(10.0);
        let mut paint = FacetPaint::default();
        for i in 0..cube.triangles.len() {
            if cube.triangle(i).iter().all(|p| (p.z - 10.0).abs() < 1e-9) {
                FacetPaint::set(&mut paint.color, i, 3);
            }
        }
        let (_, layers) = run(&cube, &paint, 3.0);
        let top = layers.last().unwrap();
        assert!((clip::area_mm2(&top[&3]) - 100.0).abs() < 0.2);
        // Powłoka 0,8 mm = 4 warstwy pod górą.
        assert!(layers[46].contains_key(&3) && !layers[45].contains_key(&3));
        // Cała kostka pomalowana: rdzeń też dostaje ten kolor (kolor dominujący brzegu).
        let mut all = FacetPaint::default();
        for i in 0..cube.triangles.len() {
            FacetPaint::set(&mut all.color, i, 2);
        }
        let (_, layers) = run(&cube, &all, 3.0);
        assert!((clip::area_mm2(&layers[20][&2]) - 100.0).abs() < 0.2);
        assert!(layers[20][&0].is_empty());
    }

    #[test]
    fn interlocking_alternates_depth() {
        let (cube, paint) = painted_cube(2);
        let specs = layer_specs(0.2, 0.2, 10.0);
        let slices = slice_mesh(&cube, &specs, 0.0125);
        let inp = SegmentInput {
            mesh: &cube,
            paint: &paint,
            specs: &specs,
            slices: &slices,
            params: MmuParams { max_width: 3.0, interlocking_depth: 1.0 },
            tolerance: 0.05,
            top_depth: 0.8,
            bottom_depth: 0.8,
            min_width: 0.4,
        };
        let l = segment(&inp);
        let (even, odd) = (clip::area_mm2(&l[20][&2]), clip::area_mm2(&l[21][&2]));
        assert!(odd > even + 5.0, "{even} {odd}");
    }
}
