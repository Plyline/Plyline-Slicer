// SPDX-License-Identifier: AGPL-3.0-or-later
//! Segmentacja wielomateriałowa: malowanie kolorów na modelu → regiony filamentów w warstwach
//! (jak „MMU painting” PrusaSlicera / malowanie kolorów OrcaSlicera, w uproszczeniu).
//!
//! Dla każdej warstwy:
//! - brzeg wyspy jest dzielony na krótkie odcinki; kolor odcinka to kolor najbliższego
//!   przecięcia pomalowanego trójkąta z płaszczyzną cięcia (brak w pobliżu = filament obiektu),
//! - pomalowany odcinek zabiera pas wnętrza do głębokości `max_width` (0 = bez ograniczenia),
//!   ograniczony dwusiecznymi kątów przy wierzchołkach (sąsiednie ściany dzielą narożnik
//!   po przekątnej, jak w diagramie Woronoja PrusaSlicera) i grubością ścianki (połową, gdy
//!   przeciwna strona ma inny kolor),
//! - pomalowane powierzchnie górne / dolne barwią warstwy pod / nad sobą na grubość powłoki
//!   (powierzchnie pochyłe – tylko w zakresie wysokości tej warstwy),
//! - fragmenty regionów węższe niż linia (także reszty w kolorze obiektu) dołączają do sąsiada
//!   o najdłuższej wspólnej granicy,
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
    /// Liczba warstw (z powierzchnią) barwionych kolorem pomalowanej góry / spodu
    /// (Orca `top_color_penetration_layers`, `bottom_color_penetration_layers`); 0 = grubość
    /// powłoki górnej / dolnej.
    pub top_layers: usize,
    pub bottom_layers: usize,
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
/// Komórka siatki wyszukiwania pomalowanych odcinków [mm].
const CELL: f64 = 1.0;
/// Komórka siatki krawędzi wysp (promienie grubości ścianki) [mm].
const EDGE_CELL: f64 = 2.0;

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
    out
}

/// Pomalowane trójkąty przypisane raz do warstw: `side[li]` – przecinane płaszczyzną cięcia
/// warstwy, `caps[li]` – pochyłe powierzchnie górne / dolne barwiące warstwę, `flat_caps[li]` –
/// poziome powierzchnie (grupy z `flat`, zsumowane raz dla wszystkich warstw).
struct Buckets {
    side: Vec<Vec<u32>>,
    caps: Vec<Vec<u32>>,
    flat_caps: Vec<Vec<u32>>,
    /// Poziome pomalowane powierzchnie: (stan, z, składowa Z normalnej, suma rzutów trójkątów).
    flat: Vec<(u8, f64, f64, Vec<ExPolygon>)>,
}

fn buckets(tris: &[PTri], specs: &[LayerSpec], top_depth: f64, bottom_depth: f64) -> Buckets {
    let n = specs.len();
    let mut side = vec![Vec::new(); n];
    let mut caps = vec![Vec::new(); n];
    let mut flat_caps = vec![Vec::new(); n];
    // Warstwy [z0, z1], dla których jakaś część powierzchni [zmin, zmax] leży w [z0, z1 + góra]
    // (góra) albo [z0 − dół, z1] (dół) – patrz `cap_range`.
    let cap_layers = |nz: f64, zmin: f64, zmax: f64| {
        let (lo, hi) = if nz > 0.0 { (zmin - top_depth, zmax) } else { (zmin, zmax + bottom_depth) };
        let a = specs.partition_point(|s| s.z < lo);
        let b = specs.partition_point(|s| s.z - s.height <= hi);
        a..b.max(a)
    };
    let mut flat_groups: BTreeMap<(u8, i64, bool), Vec<Polygon>> = BTreeMap::new();
    for (i, t) in tris.iter().enumerate() {
        if t.zmax - t.zmin >= 1e-9 {
            let a = specs.partition_point(|s| s.slice_z < t.zmin);
            let b = specs.partition_point(|s| s.slice_z <= t.zmax);
            for l in &mut side[a..b.max(a)] {
                l.push(i as u32);
            }
        }
        if t.nz.abs() > 0.5 {
            if t.zmax - t.zmin < 1e-9 {
                let mut poly = Polygon::new(t.v.iter().map(|v| pt(v.x, v.y)).collect());
                if poly.area_mm2().abs() < 1e-6 {
                    continue;
                }
                if !poly.is_ccw() {
                    poly.reverse();
                }
                flat_groups.entry((t.state, (t.zmin * 1e5).round() as i64, t.nz > 0.0)).or_default().push(poly);
                continue;
            }
            for l in &mut caps[cap_layers(t.nz, t.zmin, t.zmax)] {
                l.push(i as u32);
            }
        }
    }
    let flat: Vec<(u8, f64, f64, Vec<ExPolygon>)> = flat_groups
        .into_par_iter()
        .map(|((state, z, up), polys)| {
            (state, z as f64 / 1e5, if up { 1.0 } else { -1.0 }, clip::union_polygons(&polys))
        })
        .collect();
    for (gi, &(_, z, nz, _)) in flat.iter().enumerate() {
        for l in &mut flat_caps[cap_layers(nz, z, z)] {
            l.push(gi as u32);
        }
    }
    Buckets { side, caps, flat_caps, flat }
}

/// Zakres Z powierzchni, który barwi warstwę [z0, z1]: punkt pomalowanej góry na wysokości `zs`
/// barwi warstwy w [zs − top_depth, zs], dołu – w [zs, zs + bottom_depth].
fn cap_range(nz: f64, z0: f64, z1: f64, top_depth: f64, bottom_depth: f64) -> (f64, f64) {
    if nz > 0.0 { (z0 + 1e-6, z1 + top_depth - 1e-6) } else { (z0 - bottom_depth + 1e-6, z1 - 1e-6) }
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
    cells: HashMap<(i64, i64), Vec<u32>>,
    items: Vec<([(f64, f64); 2], T)>,
}

impl<T: Copy> Grid<T> {
    /// Odcinek trafia do komórek w odległości (Czebyszewa) najwyżej `pad` od niego: przejście
    /// wzdłuż odcinka co pół komórki (długi skośny odcinek nie wypełnia całego swojego obrysu).
    fn new(cell: f64, items: Vec<([(f64, f64); 2], T)>, pad: f64) -> Self {
        let mut cells: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        let step = cell / 2.0;
        let mut keys: Vec<(i64, i64)> = Vec::new();
        for (i, (s, _)) in items.iter().enumerate() {
            let (dx, dy) = (s[1].0 - s[0].0, s[1].1 - s[0].1);
            let n = ((dx.abs().max(dy.abs()) / step).ceil() as usize).max(1);
            let r = pad + step / 2.0;
            keys.clear();
            for j in 0..=n {
                let f = j as f64 / n as f64;
                let (x, y) = (s[0].0 + dx * f, s[0].1 + dy * f);
                for cx in ((x - r) / cell).floor() as i64..=((x + r) / cell).floor() as i64 {
                    for cy in ((y - r) / cell).floor() as i64..=((y + r) / cell).floor() as i64 {
                        keys.push((cx, cy));
                    }
                }
            }
            keys.sort_unstable();
            keys.dedup();
            for &k in &keys {
                cells.entry(k).or_default().push(i as u32);
            }
        }
        Grid { cell, cells, items }
    }

    fn near(&self, p: (f64, f64)) -> impl Iterator<Item = &([(f64, f64); 2], T)> {
        let key = ((p.0 / self.cell).floor() as i64, (p.1 / self.cell).floor() as i64);
        self.cells.get(&key).into_iter().flatten().map(|&i| &self.items[i as usize])
    }
}

/// Wektor dwusiecznej przy wierzchołku między krawędziami o normalnych `n1`, `n2` (wewnętrznych):
/// rzut na każdą normalną = 1 (punkt `v + u·s` leży w odległości `s` od obu krawędzi).
/// Przy bardzo ostrym kącie – bez długiej szpicy – normalna `own` krawędzi, dla której liczony
/// jest pas (po obu jej końcach tak samo).
fn bisector(n1: (f64, f64), n2: (f64, f64), own: (f64, f64)) -> (f64, f64) {
    let c = 1.0 + n1.0 * n2.0 + n1.1 * n2.1;
    if c < 0.2 {
        return own;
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

/// Obrys [x0, y0, x1, y1] wyspy [mm].
fn ex_box(e: &ExPolygon) -> Option<[f64; 4]> {
    e.contour.bounding_box().map(|b| [mm(b.min.x), mm(b.min.y), mm(b.max.x), mm(b.max.y)])
}

/// Czy obrysy [x0, y0, x1, y1] (z zapasem `pad`) zachodzą na siebie.
fn bbox_overlap(a: &[f64; 4], b: &[f64; 4], pad: f64) -> bool {
    a[0] <= b[2] + pad && b[0] <= a[2] + pad && a[1] <= b[3] + pad && b[1] <= a[3] + pad
}

/// Regiony kolorów wszystkich warstw obiektu. Każda warstwa ma wpis 0 (filament obiektu);
/// suma regionów to kontur warstwy.
pub fn segment(inp: &SegmentInput) -> Vec<LayerColors> {
    let tris = painted_tris(inp.mesh, inp.paint);
    let bk = buckets(&tris, inp.specs, inp.top_depth, inp.bottom_depth);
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
            let segs: Vec<([(f64, f64); 2], u8)> = bk.side[li]
                .iter()
                .map(|&i| &tris[i as usize])
                .filter_map(|t| cut(t, z).map(|s| (s, t.state)))
                .collect();
            let seg_box = segs.iter().fold(None, |acc: Option<[f64; 4]>, (s, _)| {
                let b = acc.unwrap_or([f64::MAX, f64::MAX, f64::MIN, f64::MIN]);
                Some([
                    b[0].min(s[0].0.min(s[1].0)),
                    b[1].min(s[0].1.min(s[1].1)),
                    b[2].max(s[0].0.max(s[1].0)),
                    b[3].max(s[0].1.max(s[1].1)),
                ])
            });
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
            if let Some(seg_box) = seg_box {
                // Krawędzie wszystkich wysp warstwy w jednej siatce (promień z wnętrza wyspy
                // trafia najpierw w jej własny brzeg).
                let mut edges = Vec::new();
                for r in islands.iter().flat_map(|e| std::iter::once(&e.contour).chain(&e.holes)) {
                    let n = r.points.len();
                    for k in 0..n {
                        let (a, b) = (r.points[k], r.points[(k + 1) % n]);
                        edges.push(([(mm(a.x), mm(a.y)), (mm(b.x), mm(b.y))], ()));
                    }
                }
                let edge_grid = Grid::new(EDGE_CELL, edges, EDGE_CELL / 4.0);
                let ctx = RingCtx { depth, min_width: inp.min_width, color_at: &color_at, edges: &edge_grid };
                for island in islands {
                    let mut length: BTreeMap<u8, f64> = BTreeMap::new();
                    for r in std::iter::once(&island.contour).chain(&island.holes) {
                        // Pętla daleko od pomalowanych odcinków – cała w kolorze obiektu.
                        let near = r.bounding_box().is_some_and(|b| {
                            bbox_overlap(&[mm(b.min.x), mm(b.min.y), mm(b.max.x), mm(b.max.y)], &seg_box, tol)
                        });
                        if near {
                            island_ring(r, &ctx, &mut strips, &mut length);
                        } else {
                            let n = r.points.len();
                            let len: f64 = (0..n).map(|k| r.points[k].distance_to(r.points[(k + 1) % n])).sum();
                            *length.entry(0).or_default() += len / core_geom::SCALE;
                        }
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
            // Pomalowana góra / dół: kolor na grubość powłoki pod / nad powierzchnią – tylko część
            // trójkąta, której wysokość barwi tę warstwę (powierzchnie pochyłe).
            let (z0, z1) = (spec.z - spec.height, spec.z);
            let mut cap: BTreeMap<u8, Vec<ExPolygon>> = BTreeMap::new();
            for t in bk.caps[li].iter().map(|&i| &tris[i as usize]) {
                let (lo, hi) = cap_range(t.nz, z0, z1, inp.top_depth, inp.bottom_depth);
                if let Some(poly) = crate::paint::slab_xy(&t.v, lo, hi) {
                    cap.entry(t.state).or_default().push(ExPolygon { contour: poly, holes: Vec::new() });
                }
            }
            for &(state, z, nz, ref area) in bk.flat_caps[li].iter().map(|&g| &bk.flat[g as usize]) {
                let (lo, hi) = cap_range(nz, z0, z1, inp.top_depth, inp.bottom_depth);
                if (lo..=hi).contains(&z) {
                    cap.entry(state).or_default().extend(area.iter().cloned());
                }
            }
            for (state, polys) in cap {
                let region = clip::intersection(&clip::union(&polys), islands);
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
            out.retain(|_, r| !r.is_empty());
            if out.is_empty() {
                out.insert(0, islands.clone());
                return out;
            }
            let painted: Vec<ExPolygon> = out.values().flatten().cloned().collect();
            out.insert(0, clip::difference(islands, &clip::union(&painted)));
            clean_regions(&mut out, islands, inp.min_width);
            out.retain(|s, r| *s == 0 || !r.is_empty());
            out
        })
        .collect()
}

/// Regiony węższe niż linia (`min_width`) – także reszta w kolorze obiektu – dołączane do
/// sąsiedniego regionu o najdłuższej wspólnej granicy (bez dziur i bez fragmentów za wąskich
/// na druk). Części wysp, które same są węższe niż linia, zostają w swoim kolorze.
fn clean_regions(out: &mut LayerColors, islands: &[ExPolygon], min_width: f64) {
    let open = scaled(min_width / 2.0);
    if open <= 0 {
        for r in out.values_mut() {
            *r = clip::intersection(r, islands);
        }
        return;
    }
    // Odłamki (stan, część) po otwarciu każdego regionu. Części reszty (stan 0) daleko od
    // pomalowanych regionów zostają bez zmian (ich wąskie miejsca to kształt samej wyspy).
    let pad = 2.0 * min_width;
    let painted_boxes: Vec<[f64; 4]> =
        out.iter().filter(|(s, _)| **s != 0).flat_map(|(_, r)| r.iter().filter_map(ex_box)).collect();
    let mut lost: Vec<(u8, Vec<ExPolygon>)> = Vec::new();
    for (s, r) in out.iter_mut() {
        if r.is_empty() {
            continue;
        }
        let (work, rest): (Vec<ExPolygon>, Vec<ExPolygon>) = if *s == 0 {
            std::mem::take(r)
                .into_iter()
                .partition(|e| ex_box(e).is_some_and(|b| painted_boxes.iter().any(|p| bbox_overlap(&b, p, pad))))
        } else {
            (std::mem::take(r), Vec::new())
        };
        if work.is_empty() {
            *r = rest;
            continue;
        }
        let kept = clip::opening(&work, open);
        let l = clip::difference(&work, &kept);
        *r = if rest.is_empty() { kept } else { [kept, rest].concat() };
        if !l.is_empty() {
            lost.push((*s, l));
        }
    }
    if lost.is_empty() {
        return;
    }
    // Części wysp węższe niż linia zostają w swoim kolorze (otwarcie tylko wysp z odłamkami).
    let lost_boxes: Vec<[f64; 4]> = lost.iter().flat_map(|(_, l)| l.iter().filter_map(ex_box)).collect();
    let near_islands: Vec<ExPolygon> = islands
        .iter()
        .filter(|e| ex_box(e).is_some_and(|b| lost_boxes.iter().any(|p| bbox_overlap(&b, p, 0.0))))
        .cloned()
        .collect();
    let wide = clip::opening(&near_islands, open);
    let mut slivers: Vec<(u8, ExPolygon)> = Vec::new();
    for (s, l) in lost {
        let thin = clip::difference(&l, &wide);
        if !thin.is_empty() {
            let r = out.entry(s).or_default();
            *r = clip::union(&[std::mem::take(r), thin].concat());
        }
        slivers.extend(clip::intersection(&l, &wide).into_iter().map(|e| (s, e)));
    }
    if slivers.is_empty() {
        return;
    }
    // Wspólna granica z sąsiadem: krawędzie odłamka, wzdłuż których (w odległości `eps`)
    // biegnie brzeg regionu – długość sumowana dla każdego stanu.
    let eps = 0.02;
    let sliver_boxes: Vec<[f64; 4]> = slivers.iter().filter_map(|(_, e)| ex_box(e)).collect();
    let mut edges: Vec<([(f64, f64); 2], u8)> = Vec::new();
    for (s, r) in out.iter() {
        let near =
            r.iter().filter(|e| ex_box(e).is_some_and(|b| sliver_boxes.iter().any(|p| bbox_overlap(&b, p, eps))));
        for ring in near.flat_map(|e| std::iter::once(&e.contour).chain(&e.holes)) {
            let n = ring.points.len();
            for k in 0..n {
                let (a, b) = (ring.points[k], ring.points[(k + 1) % n]);
                edges.push(([(mm(a.x), mm(a.y)), (mm(b.x), mm(b.y))], *s));
            }
        }
    }
    let grid = Grid::new(CELL, edges, eps);
    let mut add: BTreeMap<u8, Vec<ExPolygon>> = BTreeMap::new();
    for (orig, sl) in slivers {
        let mut shared: BTreeMap<u8, f64> = BTreeMap::new();
        for ring in std::iter::once(&sl.contour).chain(&sl.holes) {
            let n = ring.points.len();
            for k in 0..n {
                let (a, b) = (ring.points[k], ring.points[(k + 1) % n]);
                let (a, b) = ((mm(a.x), mm(a.y)), (mm(b.x), mm(b.y)));
                let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
                // Próbki co ~0,1 mm wzdłuż krawędzi: najbliższy brzeg regionu.
                let steps = ((len / 0.1).ceil() as usize).max(1);
                for j in 0..steps {
                    let f = (j as f64 + 0.5) / steps as f64;
                    let q = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
                    let mut best = (eps * eps, None);
                    for (e, st) in grid.near(q) {
                        let d = dist2_seg(q, e[0], e[1]);
                        if d <= best.0 {
                            best = (d, Some(*st));
                        }
                    }
                    if let Some(st) = best.1 {
                        *shared.entry(st).or_default() += len / steps as f64;
                    }
                }
            }
        }
        let target = shared.iter().max_by(|a, b| a.1.total_cmp(b.1)).map_or(orig, |(s, _)| *s);
        add.entry(target).or_default().push(sl);
    }
    for (s, extra) in add {
        let r = out.entry(s).or_default();
        *r = clip::intersection(&clip::union(&[std::mem::take(r), extra].concat()), islands);
    }
}

fn mm(c: i64) -> f64 {
    c as f64 / core_geom::SCALE
}

/// Wspólne dane pętli brzegu jednej warstwy.
struct RingCtx<'a, F: Fn((f64, f64)) -> u8> {
    depth: f64,
    min_width: f64,
    color_at: &'a F,
    edges: &'a Grid<()>,
}

/// Pasy pomalowanych odcinków jednej pętli brzegu (kontur albo otwór; materiał po lewej).
/// Kolor i głębokość są próbkowane co `PIECE` wzdłuż pętli (niezależnie od długości krawędzi).
fn island_ring<F: Fn((f64, f64)) -> u8>(
    ring: &Polygon,
    ctx: &RingCtx<F>,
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
    let lens: Vec<f64> = (0..n)
        .map(|k| ((pts[(k + 1) % n].0 - pts[k].0).powi(2) + (pts[(k + 1) % n].1 - pts[k].1).powi(2)).sqrt())
        .collect();
    // Dwusieczne końców i największa głębokość pasa każdej krawędzi (dwusieczne zbiegają się
    // na głębokości `len / (ua_t − ub_t)`).
    struct Edge {
        ua_t: f64,
        ub_t: f64,
        s_edge: f64,
    }
    let geo: Vec<Option<Edge>> = (0..n)
        .map(|k| {
            let nrm = norms[k]?;
            let dir = (nrm.1, -nrm.0);
            let ua = bisector(prev_normal(k), nrm, nrm);
            let ub = bisector(nrm, next_normal(k), nrm);
            let (ua_t, ub_t) = (ua.0 * dir.0 + ua.1 * dir.1, ub.0 * dir.0 + ub.1 * dir.1);
            let mut s_edge = ctx.depth;
            if ua_t - ub_t > 1e-9 {
                s_edge = s_edge.min(lens[k] / (ua_t - ub_t));
            }
            Some(Edge { ua_t, ub_t, s_edge })
        })
        .collect();
    let total: f64 = lens.iter().sum();
    if total < 1e-9 {
        return;
    }
    // Próbki co `PIECE` wzdłuż pętli: (stan, głębokość).
    let m = ((total / PIECE).ceil() as usize).max(1);
    let h = total / m as f64;
    let mut samples: Vec<(u8, f64)> = Vec::with_capacity(m);
    let (mut k, mut start) = (0usize, 0.0);
    for j in 0..m {
        let at = (j as f64 + 0.5) * h;
        while k + 1 < n && (start + lens[k] < at || geo[k].is_none()) {
            start += lens[k];
            k += 1;
        }
        let Some(nrm) = norms[k] else {
            samples.push((0, 0.0));
            continue;
        };
        let t = (at - start).clamp(0.0, lens[k]);
        let dir = (nrm.1, -nrm.0);
        let q = (pts[k].0 + dir.0 * t, pts[k].1 + dir.1 * t);
        let state = (ctx.color_at)(q);
        *length.entry(state).or_default() += h;
        if state == 0 {
            samples.push((0, 0.0));
            continue;
        }
        let s_edge = geo[k].as_ref().map_or(0.0, |g| g.s_edge);
        // Pełna grubość ścianki; połowa (ale co najmniej linia), gdy przeciwna strona ma inny
        // kolor – wtedy zachodzące pasy rozstrzyga kolejność stanów, a węższy od linii wraca
        // do sąsiada.
        let limit = if s_edge.is_finite() { 2.0 * s_edge } else { 1e4 };
        let hit = ray_hit(ctx.edges, q, nrm, limit);
        let s = if hit < limit {
            let other = (ctx.color_at)((q.0 + nrm.0 * hit, q.1 + nrm.1 * hit));
            if other != 0 && other != state { (hit / 2.0).max(ctx.min_width.min(hit)) } else { hit }
        } else {
            s_edge
        };
        samples.push((state, s.min(s_edge)));
    }
    let mut start = 0.0;
    for k in 0..n {
        let len = lens[k];
        let (Some(nrm), Some(g)) = (norms[k], geo[k].as_ref()) else {
            start += len;
            continue;
        };
        let a = pts[k];
        let dir = (nrm.1, -nrm.0);
        // Odcinki krawędzi w zasięgu kolejnych próbek; tego samego koloru i głębokości łączone
        // w jeden pas: (t0, t1, s, stan).
        let mut runs: Vec<(f64, f64, f64, u8)> = Vec::new();
        let j0 = ((start / h).floor() as usize).min(m - 1);
        let j1 = (((start + len) / h).ceil() as usize).clamp(j0 + 1, m);
        for (j, &(state, s)) in samples.iter().enumerate().take(j1).skip(j0) {
            let t0 = (j as f64 * h - start).max(0.0);
            let t1 = ((j + 1) as f64 * h - start).min(len);
            if t1 - t0 < 1e-9 || state == 0 {
                continue;
            }
            let s = s.min(g.s_edge);
            match runs.last_mut() {
                Some(r) if r.3 == state && (r.1 - t0).abs() < 1e-9 && (r.2 - s).abs() < 1e-3 => r.1 = t1,
                _ => runs.push((t0, t1, s, state)),
            }
        }
        start += len;
        for (t0, t1, s, state) in runs {
            if s <= 1e-6 {
                continue;
            }
            let quad = vec![(0.0, 0.0), (len, 0.0), (len + g.ub_t * s, s), (g.ua_t * s, s)];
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
            params: MmuParams { max_width, interlocking_depth: 0.0, ..Default::default() },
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
            params: MmuParams { max_width: 3.0, interlocking_depth: 1.0, ..Default::default() },
            tolerance: 0.05,
            top_depth: 0.8,
            bottom_depth: 0.8,
            min_width: 0.4,
        };
        let l = segment(&inp);
        let (even, odd) = (clip::area_mm2(&l[20][&2]), clip::area_mm2(&l[21][&2]));
        assert!(odd > even + 5.0, "{even} {odd}");
    }

    /// Prostopadłościan [0, w] × [0, d] z górą z = top0 (przy x = 0) … top1 (przy x = w).
    fn block(w: f64, d: f64, top0: f64, top1: f64) -> TriangleMesh {
        let p = |x: f64, y: f64, z: f64| Vec3::new(x * w, y * d, if z > 0.0 { top0 + (top1 - top0) * x } else { 0.0 });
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

    /// Malowanie trójkątów, których wszystkie wierzchołki spełniają `on`.
    fn paint_where(mesh: &TriangleMesh, paint: &mut FacetPaint, state: u8, on: impl Fn(&Vec3) -> bool) {
        for i in 0..mesh.triangles.len() {
            if mesh.triangle(i).iter().all(&on) {
                FacetPaint::set(&mut paint.color, i, state);
            }
        }
    }

    fn segment_block(mesh: &TriangleMesh, paint: &FacetPaint, height: f64, max_width: f64) -> Vec<LayerColors> {
        let specs = layer_specs(0.2, 0.2, height);
        let slices = slice_mesh(mesh, &specs, 0.0125);
        segment(&SegmentInput {
            mesh,
            paint,
            specs: &specs,
            slices: &slices,
            params: MmuParams { max_width, interlocking_depth: 0.0, ..Default::default() },
            tolerance: 0.05,
            top_depth: 0.8,
            bottom_depth: 0.8,
            min_width: 0.4,
        })
    }

    fn area_of(l: &LayerColors, state: u8) -> f64 {
        l.get(&state).map_or(0.0, |r| clip::area_mm2(r))
    }

    #[test]
    fn thin_wall_painted_on_one_side_is_coloured_through() {
        // Ścianka 1 mm pomalowana z jednej strony: kolor na całą grubość (przeciwna strona
        // niepomalowana), w narożnikach ścięty po przekątnej: 10 − 2 · 0,5.
        let m = block(1.0, 10.0, 10.0, 10.0);
        let mut paint = FacetPaint::default();
        paint_where(&m, &mut paint, 2, |v| (v.x - 1.0).abs() < 1e-9);
        let l = &segment_block(&m, &paint, 10.0, 3.0)[25];
        let a = area_of(l, 2);
        assert!((a - 9.0).abs() < 0.3, "pole koloru {a}");
        // Ścianka cieńsza niż linia (0,3 mm < 0,4 mm): kolor zostaje (nie znika przy otwarciu).
        let m = block(0.3, 10.0, 10.0, 10.0);
        let mut paint = FacetPaint::default();
        paint_where(&m, &mut paint, 2, |v| (v.x - 0.3).abs() < 1e-9);
        let l = &segment_block(&m, &paint, 10.0, 3.0)[25];
        let a = area_of(l, 2);
        assert!(a > 2.5, "pole koloru cienkiej ścianki {a}");
        assert!((a + area_of(l, 0) - 3.0).abs() < 0.05);
        // Obie strony w różnych kolorach – każda połowa.
        let m = block(1.0, 10.0, 10.0, 10.0);
        let mut paint = FacetPaint::default();
        paint_where(&m, &mut paint, 2, |v| (v.x - 1.0).abs() < 1e-9);
        paint_where(&m, &mut paint, 3, |v| v.x.abs() < 1e-9);
        let l = &segment_block(&m, &paint, 10.0, 3.0)[25];
        let (a2, a3) = (area_of(l, 2), area_of(l, 3));
        assert!((a2 - a3).abs() < 0.3 && a2 > 4.0, "{a2} {a3}");
    }

    #[test]
    fn sloped_painted_top_colours_only_its_height_band() {
        // Góra pochyła z = 2 + 0,5·x pomalowana: warstwa [2,8; 3,0] (wyspa x > 1,8) dostaje kolor
        // tylko tam, gdzie powierzchnia leży w [2,8; 3,0 + 0,8] → x ∈ [1,8; 3,6].
        let m = block(10.0, 10.0, 2.0, 7.0);
        let mut paint = FacetPaint::default();
        paint_where(&m, &mut paint, 2, |v| v.z > 1.0);
        let l = &segment_block(&m, &paint, 7.0, 0.5)[14];
        let band = &l[&2];
        let xmax = band.iter().flat_map(|e| &e.contour.points).fold(f64::MIN, |a, p| a.max(mm(p.x)));
        assert!(xmax < 3.65, "kolor do x = {xmax}");
        let a = clip::area_mm2(band);
        assert!((a - 18.0).abs() < 0.6, "pole {a}");
    }

    #[test]
    fn narrow_remainder_merges_into_neighbour() {
        // Ściany x = 0 (kolor 2) i x = 10,2 (kolor 3) pomalowane do połowy długości (po jednym
        // trójkącie), pasy po 5 mm: między nimi zostaje pasek reszty 0,2 mm (węższy niż linia) –
        // dołącza do sąsiedniego regionu, bez dziur. Kolor dominujący brzegu to kolor obiektu
        // (bez rdzenia).
        let m = block(10.2, 30.0, 10.0, 10.0);
        let mut paint = FacetPaint::default();
        for i in 0..m.triangles.len() {
            let t = m.triangle(i);
            let at_y0 = t.iter().filter(|v| v.y.abs() < 1e-9).count() == 2;
            if at_y0 && t.iter().all(|v| v.x.abs() < 1e-9) {
                FacetPaint::set(&mut paint.color, i, 2);
            }
            if at_y0 && t.iter().all(|v| (v.x - 10.2).abs() < 1e-9) {
                FacetPaint::set(&mut paint.color, i, 3);
            }
        }
        let l = &segment_block(&m, &paint, 10.0, 5.0)[25];
        assert!(area_of(l, 2) > 40.0 && area_of(l, 3) > 40.0, "{l:?}");
        let total: f64 = l.values().map(|r| clip::area_mm2(r)).sum();
        assert!((total - 306.0).abs() < 0.1, "suma {total}");
        for (s, r) in l {
            let a = clip::area_mm2(r);
            let opened = clip::area_mm2(&clip::opening(r, scaled(0.2)));
            assert!(a - opened < 0.05, "stan {s}: węższe niż linia {} mm²", a - opened);
        }
    }

    #[test]
    fn sharp_corner_strips_are_symmetric() {
        // Wąskie wcięcie o kącie ~11° (przy ostrym kącie dwusieczne zastąpione normalną własnej
        // krawędzi na obu jej końcach): pasy obu ramion wcięcia lustrzane – takie samo pole.
        // Pętla zaczyna się na osi symetrii, a liczba próbek jest parzysta (żadna nie wypada
        // dokładnie w wierzchołku wcięcia).
        let ring = Polygon::new(
            [(0.0, 10.0), (0.0, 0.0), (20.0, 0.0), (20.0, 9.0), (9.6, 10.0), (20.0, 11.0), (20.0, 20.0), (0.0, 20.0)]
                .iter()
                .map(|&(x, y)| pt(x, y))
                .collect(),
        );
        let n = ring.points.len();
        let edges: Vec<([(f64, f64); 2], ())> = (0..n)
            .map(|k| {
                let (a, b) = (ring.points[k], ring.points[(k + 1) % n]);
                ([(mm(a.x), mm(a.y)), (mm(b.x), mm(b.y))], ())
            })
            .collect();
        let grid = Grid::new(EDGE_CELL, edges, EDGE_CELL / 4.0);
        let color = |q: (f64, f64)| -> u8 {
            if q.0 < 9.59 || q.0 > 19.9 || (q.1 - 10.0).abs() > 1.01 {
                0
            } else if q.1 < 10.0 {
                2
            } else {
                3
            }
        };
        let ctx = RingCtx { depth: 1.0, min_width: 0.4, color_at: &color, edges: &grid };
        let mut strips = BTreeMap::new();
        island_ring(&ring, &ctx, &mut strips, &mut BTreeMap::new());
        let area = |s: u8| strips[&s].iter().map(|p: &Polygon| p.area_mm2().abs()).sum::<f64>();
        assert!((area(2) - area(3)).abs() < 1e-3, "{} {}", area(2), area(3));
    }

    /// Pomiar czasu segmentacji dużego modelu z pomalowaną połową trójkątów
    /// (`PLYLINE_MMU_BENCH=ścieżka.stl cargo test -p slicer --release mmu_bench -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn mmu_bench() {
        let Ok(path) = std::env::var("PLYLINE_MMU_BENCH") else { return };
        let (_, mesh) = mesh::load(std::path::Path::new(&path)).unwrap().remove(0);
        // Podział każdego trójkąta na 4^k (gęsta siatka jak z modelu organicznego).
        let k: u32 = std::env::var("PLYLINE_MMU_BENCH_SUBDIV").ok().and_then(|v| v.parse().ok()).unwrap_or(3);
        let mut tris: Vec<[Vec3; 3]> = (0..mesh.triangles.len()).map(|i| mesh.triangle(i)).collect();
        for _ in 0..k {
            let m = |a: Vec3, b: Vec3| Vec3::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0, (a.z + b.z) / 2.0);
            tris = tris
                .into_iter()
                .flat_map(|[a, b, c]| {
                    let (ab, bc, ca) = (m(a, b), m(b, c), m(c, a));
                    [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]
                })
                .collect();
        }
        let mut mesh = TriangleMesh::from_triangle_soup(tris);
        let bb = mesh.bounding_box().unwrap();
        mesh.translate(Vec3::new(-bb.min.x, -bb.min.y, -bb.min.z));
        let mid = (bb.max.x - bb.min.x) / 2.0;
        let mut paint = FacetPaint::default();
        for i in 0..mesh.triangles.len() {
            let t = mesh.triangle(i);
            if (t[0].x + t[1].x + t[2].x) / 3.0 < mid {
                FacetPaint::set(&mut paint.color, i, 2);
            }
        }
        let specs = layer_specs(0.2, 0.2, bb.max.z - bb.min.z);
        let slices = slice_mesh(&mesh, &specs, 0.0125);
        let inp = SegmentInput {
            mesh: &mesh,
            paint: &paint,
            specs: &specs,
            slices: &slices,
            params: MmuParams { max_width: 3.0, interlocking_depth: 0.0, ..Default::default() },
            tolerance: 0.075,
            top_depth: 0.8,
            bottom_depth: 0.8,
            min_width: 0.42,
        };
        let _ = segment(&inp);
        let runs = 5;
        let t = std::time::Instant::now();
        let mut area = 0.0;
        for _ in 0..runs {
            area = segment(&inp).iter().filter_map(|l| l.get(&2)).map(|r| clip::area_mm2(r)).sum::<f64>();
        }
        println!(
            "mmu_bench: {} triangles, {} layers, {:.1} ms per segmentation, painted area {area:.1} mm2",
            mesh.triangles.len(),
            specs.len(),
            t.elapsed().as_secs_f64() * 1000.0 / runs as f64
        );
    }
}
