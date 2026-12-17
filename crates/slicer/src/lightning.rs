// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wypełnienie błyskawicą (lightning): drzewka, które podpierają tylko górne powierzchnie.
//!
//! Port generatora z OrcaSlicera (`src/libslic3r/Fill/Lightning/{Generator,Layer,TreeNode,
//! DistanceField}.cpp`, pierwotnie CuraEngine, Ultimaker B.V., AGPLv3). Warstwy od góry:
//! - nawis wypełnienia = obszar wypełnienia zwężony o zasięg podparcia przez ściany
//!   (`h·tan(kąt nawisu)`) minus wypełnienie warstwy wyżej,
//! - punkty nawisu (siatka co ⅙ promienia podparcia, od brzegu) dostają gałąź do najbliższego
//!   drzewa albo brzegu; dodana gałąź podpiera punkty w promieniu `r = szerokość / gęstość`,
//! - drzewa schodzą na warstwę niżej: przycięte o `h·tan(kąt przycinania)`, wyprostowane
//!   o `h·tan(kąt prostowania)`, a części poza obszarem wypełnienia odcięte i ponownie
//!   zakotwiczone na brzegu albo w innym drzewie.
//!
//! Drzewa trzymane są w tablicy węzłów (indeksy zamiast wskaźników `shared_ptr`).

use core_geom::clip;
use core_geom::{BoundingBox2, Coord, ExPolygon, Point, Polyline};
use std::collections::HashMap;

/// Rozmiar komórki lokatorów (Orca `locator_cell_size()` = 4 mm).
const LOCATOR_CELL: Coord = 4_000_000;
/// Promień podparcia na rozmiar komórki pola odległości (Orca `radius_per_cell_size`).
const RADIUS_PER_CELL: Coord = 6;

#[derive(Debug, Clone)]
struct Node {
    p: Point,
    parent: Option<usize>,
    children: Vec<usize>,
    is_root: bool,
    /// Ostatnie miejsce zakotwiczenia na brzegu (Orca `m_last_grounding_location`).
    last_ground: Option<Point>,
}

/// Drzewa jednej warstwy.
#[derive(Debug, Clone, Default)]
pub struct Layer {
    nodes: Vec<Node>,
    roots: Vec<usize>,
}

fn dist(a: Point, b: Point) -> f64 {
    ((a.x - b.x) as f64).hypot((a.y - b.y) as f64)
}

/// Hash punktu jak `PointHash` w Slic3r: `(89·31 + x)·31 + y`.
fn point_hash(p: Point) -> u64 {
    ((89i64 * 31).wrapping_add(p.x).wrapping_mul(31).wrapping_add(p.y)) as u64
}

/// Prosty deterministyczny generator (zamiast `std::mt19937_64` – kolejność gałęzi linii).
struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// Najbliższy punkt odcinka `a`–`b` do `p` i kwadrat odległości.
fn closest_on_segment(a: Point, b: Point, p: Point) -> (Point, f64) {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((p.x - a.x) as f64 * dx + (p.y - a.y) as f64 * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let q = Point::new(a.x + (t * dx).round() as Coord, a.y + (t * dy).round() as Coord);
    let d = dist(q, p);
    (q, d * d)
}

/// Przecięcie odcinków (z końcami); punkt przecięcia, gdy nie są równoległe.
fn segment_intersection(a: Point, b: Point, c: Point, d: Point) -> Option<(f64, f64)> {
    let (r, s) = (((b.x - a.x) as f64, (b.y - a.y) as f64), ((d.x - c.x) as f64, (d.y - c.y) as f64));
    let den = r.0 * s.1 - r.1 * s.0;
    if den == 0.0 {
        return None;
    }
    let (qx, qy) = ((c.x - a.x) as f64, (c.y - a.y) as f64);
    let t = (qx * s.1 - qy * s.0) / den;
    let u = (qx * r.1 - qy * r.0) / den;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then_some((a.x as f64 + t * r.0, a.y as f64 + t * r.1))
}

/// Czy odcinki się przecinają albo stykają (Orca `Geometry::segments_intersect`).
fn segments_intersect(a: Point, b: Point, c: Point, d: Point) -> bool {
    let o = |p: Point, q: Point, r: Point| ((q - p).cross(r - p)).signum();
    let on = |p: Point, q: Point, r: Point| {
        r.x >= p.x.min(q.x) && r.x <= p.x.max(q.x) && r.y >= p.y.min(q.y) && r.y <= p.y.max(q.y)
    };
    let (o1, o2, o3, o4) = (o(a, b, c), o(a, b, d), o(c, d, a), o(c, d, b));
    if o1 != o2 && o3 != o4 {
        return true;
    }
    (o1 == 0 && on(a, b, c)) || (o2 == 0 && on(a, b, d)) || (o3 == 0 && on(c, d, a)) || (o4 == 0 && on(c, d, b))
}

/// Krawędzie konturów w siatce komórek (Orca `EdgeGrid::Grid`).
struct SegGrid {
    segs: Vec<(Point, Point)>,
    cells: HashMap<(i64, i64), Vec<u32>>,
}

impl SegGrid {
    fn new(outlines: &[ExPolygon]) -> SegGrid {
        let mut g = SegGrid { segs: Vec::new(), cells: HashMap::new() };
        for e in outlines {
            for poly in std::iter::once(&e.contour).chain(&e.holes) {
                let n = poly.points.len();
                for i in 0..n {
                    let (a, b) = (poly.points[i], poly.points[(i + 1) % n]);
                    let id = g.segs.len() as u32;
                    g.segs.push((a, b));
                    let (c0, c1) = (
                        Self::cell(Point::new(a.x.min(b.x), a.y.min(b.y))),
                        Self::cell(Point::new(a.x.max(b.x), a.y.max(b.y))),
                    );
                    for y in c0.1..=c1.1 {
                        for x in c0.0..=c1.0 {
                            g.cells.entry((x, y)).or_default().push(id);
                        }
                    }
                }
            }
        }
        g
    }

    fn cell(p: Point) -> (i64, i64) {
        (p.x.div_euclid(LOCATOR_CELL), p.y.div_euclid(LOCATOR_CELL))
    }

    /// Krawędzie z komórek, przez które może przechodzić odcinek `a`–`b` (bez powtórzeń).
    fn near(&self, a: Point, b: Point) -> Vec<u32> {
        let (c0, c1) =
            (Self::cell(Point::new(a.x.min(b.x), a.y.min(b.y))), Self::cell(Point::new(a.x.max(b.x), a.y.max(b.y))));
        let mut out = Vec::new();
        for y in c0.1..=c1.1 {
            for x in c0.0..=c1.0 {
                if let Some(v) = self.cells.get(&(x, y)) {
                    out.extend_from_slice(v);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    fn collides(&self, a: Point, b: Point) -> bool {
        self.near(a, b).into_iter().any(|i| {
            let (c, d) = self.segs[i as usize];
            segments_intersect(c, d, a, b)
        })
    }

    /// Przecięcie odcinka `a`–`b` z konturem najbliższe `b`, jeśli bliżej niż `within`
    /// (Orca / Cura `lineSegmentPolygonsIntersection`). Styk końcem odcinka z konturem (węzeł
    /// leżący na brzegu, np. korzeń) nie jest przecięciem – inaczej każda gałąź korzenia na
    /// brzegu byłaby co warstwę odcinana (w Orce test i tak prawie nigdy nie zachodzi: porównuje
    /// odległość poprzedniego punktu przecięcia zamiast bieżącego).
    fn intersection_near_b(&self, a: Point, b: Point, within: Coord) -> Option<Point> {
        const END_TOL: f64 = 1000.0;
        let mut best: Option<((f64, f64), f64)> = None;
        for i in self.near(a, b) {
            let (c, d) = self.segs[i as usize];
            if let Some(ip) = segment_intersection(c, d, a, b) {
                let d2 = (ip.0 - b.x as f64).powi(2) + (ip.1 - b.y as f64).powi(2);
                let da2 = (ip.0 - a.x as f64).powi(2) + (ip.1 - a.y as f64).powi(2);
                if d2 < END_TOL * END_TOL || da2 < END_TOL * END_TOL {
                    continue;
                }
                if best.is_none_or(|x| d2 < x.1) {
                    best = Some((ip, d2));
                }
            }
        }
        let w = within as f64;
        best.filter(|x| x.1 < w * w).map(|x| Point::new(x.0.0.round() as Coord, x.0.1.round() as Coord))
    }
}

/// Pole punktów nawisu jeszcze bez podparcia (Orca `DistanceField`).
struct DistanceField {
    cell: Coord,
    r: Coord,
    pts: Vec<Point>,
    erased: Vec<bool>,
    grid: HashMap<(i64, i64), usize>,
    min: Point,
}

impl DistanceField {
    fn new(r: Coord, outlines_bb: Option<BoundingBox2>, overhang: &[ExPolygon]) -> DistanceField {
        let cell = (r / RADIUS_PER_CELL).max(1);
        let mut df =
            DistanceField { cell, r, pts: Vec::new(), erased: Vec::new(), grid: HashMap::new(), min: Point::new(0, 0) };
        let all: Vec<Point> = overhang.iter().flat_map(|e| e.contour.points.iter().copied()).collect();
        let Some(obb) = BoundingBox2::from_points(all) else {
            return df;
        };
        // Bez wąskich wypustek (Orca: `offset2_ex(-cell/2, +cell/2)`).
        let expolys = clip::opening(&clip::union(overhang), cell / 2);
        let mut cells: Vec<(Point, Coord)> = Vec::new();
        for e in &expolys {
            for (x, a, b) in vertical_spans(e, obb.min.x, obb.max.x, cell) {
                let mut y = a - a % cell - cell;
                while y < b {
                    if y > a {
                        let p = Point::new(x, y);
                        let mut d2 = f64::MAX;
                        for poly in std::iter::once(&e.contour).chain(&e.holes) {
                            let n = poly.points.len();
                            for i in 0..n {
                                d2 = d2.min(closest_on_segment(poly.points[i], poly.points[(i + 1) % n], p).1);
                            }
                        }
                        cells.push((p, d2.sqrt() as Coord));
                    }
                    y += cell;
                }
            }
        }
        // Najpierw punkty przy brzegu; wśród punktów o podobnej odległości (w jednym promieniu)
        // kolejność pseudolosowa jak w Orce (`PointHash % 191`). Orca porównuje pary bez
        // przechodniości – tu klucz z przedziału odległości, żeby porządek był poprawny.
        cells.sort_by_key(|(p, d)| (d / r.max(1), point_hash(*p) % 191));
        let pts_bb = BoundingBox2::from_points(cells.iter().map(|c| c.0));
        df.min = match (outlines_bb, pts_bb) {
            (Some(a), Some(b)) => Point::new(a.min.x.min(b.min.x), a.min.y.min(b.min.y)),
            (Some(a), None) => a.min,
            (None, Some(b)) => b.min,
            (None, None) => Point::new(0, 0),
        };
        df.pts = cells.into_iter().map(|c| c.0).collect();
        df.erased = vec![false; df.pts.len()];
        for (i, p) in df.pts.iter().enumerate() {
            let k = df.to_grid(*p);
            df.grid.entry(k).or_insert(i);
        }
        df
    }

    fn to_grid(&self, p: Point) -> (i64, i64) {
        ((p.x - self.min.x) / self.cell, (p.y - self.min.y) / self.cell)
    }

    fn next(&self, start: usize) -> Option<(usize, Point)> {
        (start..self.pts.len()).find(|&i| !self.erased[i]).map(|i| (i, self.pts[i]))
    }

    /// Punkty w promieniu podparcia nowego liścia są podparte (Orca `DistanceField::update`).
    fn update(&mut self, leaf: Point) {
        let r = self.r;
        let (lo, hi) =
            (self.to_grid(Point::new(leaf.x - r, leaf.y - r)), self.to_grid(Point::new(leaf.x + r, leaf.y + r)));
        let r2 = (r as f64) * (r as f64);
        for y in lo.1..=hi.1 {
            for x in lo.0..=hi.0 {
                if let Some(&i) = self.grid.get(&(x, y))
                    && !self.erased[i]
                    && dist(self.pts[i], leaf).powi(2) <= r2
                {
                    self.erased[i] = true;
                }
            }
        }
    }
}

/// Pionowe odcinki wyspy na liniach `x = x0 + k·step` (Orca `sample_grid_pattern`).
fn vertical_spans(e: &ExPolygon, x0: Coord, x1: Coord, step: Coord) -> Vec<(Coord, Coord, Coord)> {
    let ys: Vec<Coord> =
        std::iter::once(&e.contour).chain(&e.holes).flat_map(|p| p.points.iter().map(|q| q.y)).collect();
    let (Some(&y0), Some(&y1)) = (ys.iter().min(), ys.iter().max()) else {
        return Vec::new();
    };
    let n = ((x1 - x0 + step - 1) / step).max(0);
    let raw: Vec<Polyline> = (0..n)
        .map(|k| {
            let x = x0 + k * step;
            Polyline::new(vec![Point::new(x, y0 - step), Point::new(x, y1 + step)])
        })
        .collect();
    clip::clip_polylines(&raw, std::slice::from_ref(e))
        .into_iter()
        .filter_map(|l| {
            let (a, b) = (l.points.first()?.y, l.points.last()?.y);
            Some((l.points[0].x, a.min(b), a.max(b)))
        })
        .collect()
}

/// Miejsce zakotwiczenia nowej gałęzi: węzeł drzewa albo punkt na brzegu.
#[derive(Clone, Copy)]
enum Ground {
    Tree(usize),
    Boundary(Point),
}

/// Lokator węzłów drzew (Orca `SparseNodeGrid`): komórka → węzły w kolejności dodania.
type NodeGrid = HashMap<(i64, i64), Vec<usize>>;

fn grid_of(p: Point, min: Point) -> (i64, i64) {
    ((p.x - min.x) / LOCATOR_CELL, (p.y - min.y) / LOCATOR_CELL)
}

/// Najbliższy punkt brzegu (wszystkie kontury i otwory).
fn closest_on_outlines(outlines: &[ExPolygon], p: Point) -> Option<Point> {
    let mut best: Option<(Point, f64)> = None;
    for e in outlines {
        for poly in std::iter::once(&e.contour).chain(&e.holes) {
            let n = poly.points.len();
            if n <= 2 {
                continue;
            }
            for i in 0..n {
                let prev = poly.points[(i + n - 1) % n];
                let (q, d2) = closest_on_segment(prev, poly.points[i], p);
                if best.is_none_or(|b| d2 < b.1) {
                    best = Some((q, d2));
                }
            }
        }
    }
    best.map(|b| b.0)
}

impl Layer {
    fn create(&mut self, p: Point, last_ground: Option<Point>) -> usize {
        self.nodes.push(Node { p, parent: None, children: Vec::new(), is_root: true, last_ground });
        self.nodes.len() - 1
    }

    fn add_child(&mut self, parent: usize, child: usize) {
        self.nodes[parent].children.push(child);
        self.nodes[child].parent = Some(parent);
        self.nodes[child].is_root = false;
    }

    fn add_child_at(&mut self, parent: usize, p: Point) -> usize {
        let c = self.create(p, None);
        self.add_child(parent, c);
        c
    }

    /// Odległość ważona: węzły z 1–3 połączeniami przyciągają mocniej (Orca `getWeightedDistance`).
    fn weighted(&self, n: usize, loc: Point, r: Coord) -> Coord {
        let node = &self.nodes[n];
        let valence = usize::from(!node.is_root) + node.children.len();
        let boost = if valence > 0 && valence < 4 { 4 * r } else { 0 };
        dist(node.p, loc) as Coord - boost
    }

    fn has_offspring(&self, n: usize, other: usize) -> bool {
        n == other || self.nodes[n].children.iter().any(|&c| self.has_offspring(c, other))
    }

    fn reroot(&mut self, n: usize, new_parent: Option<usize>) {
        if !self.nodes[n].is_root
            && let Some(old) = self.nodes[n].parent
        {
            self.reroot(old, Some(n));
            self.nodes[n].children.push(old);
        }
        match new_parent {
            Some(np) => {
                self.nodes[n].children.retain(|&c| c != np);
                self.nodes[n].is_root = false;
                self.nodes[n].parent = Some(np);
            }
            None => {
                self.nodes[n].is_root = true;
                self.nodes[n].parent = None;
            }
        }
    }

    fn closest_node(&self, n: usize, loc: Point) -> usize {
        let mut best = (n, dist(self.nodes[n].p, loc) as Coord);
        for &c in &self.nodes[n].children {
            let cand = self.closest_node(c, loc);
            let d = dist(self.nodes[cand].p, loc) as Coord;
            if d < best.1 {
                best = (cand, d);
            }
        }
        best.0
    }

    fn visit(&self, n: usize, out: &mut Vec<usize>) {
        out.push(n);
        for &c in &self.nodes[n].children {
            self.visit(c, out);
        }
    }

    fn fill_locator(&self, min: Point) -> NodeGrid {
        let mut g = NodeGrid::new();
        let mut all = Vec::new();
        for &r in &self.roots {
            self.visit(r, &mut all);
        }
        for n in all {
            g.entry(grid_of(self.nodes[n].p, min)).or_default().push(n);
        }
        g
    }

    #[allow(clippy::too_many_arguments)]
    fn best_grounding(
        &self,
        loc: Point,
        outlines: &[ExPolygon],
        min: Point,
        grid: &SegGrid,
        r: Coord,
        wall_r: Coord,
        locator: &NodeGrid,
        exclude: Option<usize>,
    ) -> Option<Ground> {
        let node_loc = closest_on_outlines(outlines, loc)?;
        let within = dist(node_loc, loc) as Coord;
        let mut current = within;
        let mut sub_tree = None;
        if current >= wall_r {
            let sr = within;
            let lo = grid_of(Point::new(loc.x - sr, loc.y - sr), min);
            let hi = grid_of(Point::new(loc.x + sr + LOCATOR_CELL, loc.y + sr + LOCATOR_CELL), min);
            for y in lo.1..hi.1 {
                for x in lo.0..hi.0 {
                    let Some(cands) = locator.get(&(x, y)) else { continue };
                    for &c in cands {
                        if Some(c) == exclude || exclude.is_some_and(|e| self.has_offspring(e, c)) {
                            continue;
                        }
                        if grid.collides(loc, self.nodes[c].p) {
                            continue;
                        }
                        let d = self.weighted(c, loc, r);
                        if d < current {
                            current = d;
                            sub_tree = Some(c);
                        }
                    }
                }
            }
        }
        Some(match sub_tree {
            Some(t) => Ground::Tree(t),
            None => Ground::Boundary(node_loc),
        })
    }

    fn ground_point(&self, g: Ground) -> Point {
        match g {
            Ground::Tree(t) => self.nodes[t].p,
            Ground::Boundary(p) => p,
        }
    }

    /// Nowe gałęzie do niepodpartych punktów nawisu (Orca `Layer::generateNewTrees`).
    fn generate_new_trees(
        &mut self,
        overhang: &[ExPolygon],
        outlines: &[ExPolygon],
        min: Point,
        grid: &SegGrid,
        r: Coord,
        wall_r: Coord,
    ) {
        let bb = BoundingBox2::from_points(outlines.iter().flat_map(|e| e.contour.points.iter().copied()));
        let mut df = DistanceField::new(r, bb, overhang);
        let mut locator = self.fill_locator(min);
        let mut idx = 0;
        while let Some((i, loc)) = df.next(idx) {
            idx = i;
            let Some(g) = self.best_grounding(loc, outlines, min, grid, r, wall_r, &locator, None) else {
                break;
            };
            let gp = self.ground_point(g);
            if gp == loc {
                df.erased[i] = true;
                continue;
            }
            match g {
                Ground::Boundary(p) => {
                    let root = self.create(p, Some(p));
                    let child = self.add_child_at(root, loc);
                    self.roots.push(root);
                    locator.entry(grid_of(loc, min)).or_default().push(child);
                    locator.entry(grid_of(p, min)).or_default().push(root);
                }
                Ground::Tree(t) => {
                    let child = self.add_child_at(t, loc);
                    locator.entry(grid_of(loc, min)).or_default().push(child);
                }
            }
            df.update(loc);
            df.erased[i] = true;
        }
    }

    /// Korzenie drzew z warstwy wyżej: na brzeg albo do innego drzewa (Orca `reconnectRoots`).
    #[allow(clippy::too_many_arguments)]
    fn reconnect_roots(
        &mut self,
        to_reconnect: &[usize],
        outlines: &[ExPolygon],
        min: Point,
        grid: &SegGrid,
        r: Coord,
        wall_r: Coord,
    ) {
        const IGNORE_OFFSET: Coord = 100;
        let mut locator = self.fill_locator(min);
        let within_max = LOCATOR_CELL * 2;
        for &root in to_reconnect {
            let Some(pos) = self.roots.iter().position(|&x| x == root) else { continue };
            let p = self.nodes[root].p;
            if let Some(g) = self.nodes[root].last_ground
                && g != p
                && let Some(np) = grid.intersection_near_b(p, g, within_max)
            {
                let new_root = self.create(np, Some(np));
                self.add_child(root, new_root);
                self.reroot(new_root, None);
                locator.entry(grid_of(np, min)).or_default().push(new_root);
                self.roots[pos] = new_root;
                continue;
            }
            let Some(ground) =
                self.best_grounding(p, outlines, min, grid, r, wall_r - IGNORE_OFFSET, &locator, Some(root))
            else {
                continue;
            };
            match ground {
                Ground::Boundary(b) => {
                    if b == p {
                        continue;
                    }
                    let new_root = self.create(b, Some(b));
                    let attach = self.closest_node(root, b);
                    self.reroot(attach, None);
                    self.add_child(new_root, attach);
                    locator.entry(grid_of(b, min)).or_default().push(new_root);
                    self.roots[pos] = new_root;
                }
                Ground::Tree(t) => {
                    let attach = self.closest_node(root, self.nodes[t].p);
                    self.reroot(attach, None);
                    self.add_child(t, attach);
                    self.roots.swap_remove(pos);
                }
            }
        }
    }

    /// Kopia drzewa `n` (z `src`) w tej warstwie.
    fn deep_copy(&mut self, src: &Layer, n: usize) -> usize {
        let s = &src.nodes[n];
        let me = self.create(s.p, None);
        self.nodes[me].is_root = s.is_root;
        if s.is_root {
            self.nodes[me].last_ground = Some(s.last_ground.unwrap_or(s.p));
        }
        for &c in &s.children {
            let cc = self.deep_copy(src, c);
            self.nodes[cc].parent = Some(me);
            self.nodes[me].children.push(cc);
        }
        me
    }

    /// Przycina końce gałęzi o `distance` (Orca `Node::prune`).
    fn prune(&mut self, n: usize, distance: Coord) -> Coord {
        if distance <= 0 {
            return 0;
        }
        let mut max_pruned = 0;
        let mut k = 0;
        while k < self.nodes[n].children.len() {
            let c = self.nodes[n].children[k];
            let pc = self.prune(c, distance);
            if pc >= distance {
                max_pruned = max_pruned.max(pc);
                k += 1;
                continue;
            }
            let (a, b) = (self.nodes[n].p, self.nodes[c].p);
            let ab = dist(a, b) as Coord;
            if pc + ab <= distance {
                max_pruned = max_pruned.max(pc + ab);
                self.nodes[n].children.remove(k);
            } else {
                let t = (distance - pc) as f64 / dist(a, b).max(1.0);
                let np = Point::new(
                    b.x + ((a.x - b.x) as f64 * t).round() as Coord,
                    b.y + ((a.y - b.y) as f64 * t).round() as Coord,
                );
                max_pruned = max_pruned.max(distance);
                self.nodes[c].p = np;
                k += 1;
            }
        }
        max_pruned
    }

    /// Prostowanie gałęzi (Orca `Node::straighten`); zwraca (odległość wzdłuż drzewa do węzła
    /// rozgałęzienia niżej, położenie tego węzła).
    fn straighten_rec(
        &mut self,
        n: usize,
        magnitude: Coord,
        above: Point,
        acc: Coord,
        max_colinear2: f64,
    ) -> (Coord, Point) {
        let junction_mag = magnitude * 3 / 4;
        if self.nodes[n].children.len() == 1 {
            let child = self.nodes[n].children[0];
            let child_dist = dist(self.nodes[n].p, self.nodes[child].p) as Coord;
            let below = self.straighten_rec(child, magnitude, above, acc + child_dist, max_colinear2);
            let (a, b) = (above, below.1);
            if a != b {
                let total = below.0.max(1) as f64;
                let dest = Point::new(
                    a.x + ((b.x - a.x) as f64 * acc as f64 / total) as Coord,
                    a.y + ((b.y - a.y) as f64 * acc as f64 / total) as Coord,
                );
                let p = self.nodes[n].p;
                let d = dist(dest, p);
                self.nodes[n].p = if d <= magnitude as f64 {
                    dest
                } else {
                    let f = magnitude as f64 / d;
                    Point::new(p.x + ((dest.x - p.x) as f64 * f) as Coord, p.y + ((dest.y - p.y) as f64 * f) as Coord)
                };
            }
            // Węzeł na prostym odcinku – usunięty (dziecko podpięte do rodzica).
            const CLOSE_ENOUGH: f64 = 10.0;
            let child = self.nodes[n].children[0];
            if let Some(parent) = self.nodes[n].parent.filter(|_| !self.nodes[n].is_root) {
                let (cp, pp, me) = (self.nodes[child].p, self.nodes[parent].p, self.nodes[n].p);
                if dist(cp, pp).powi(2) < max_colinear2
                    && closest_on_segment(pp, cp, me).1 < CLOSE_ENOUGH * CLOSE_ENOUGH
                {
                    self.nodes[child].parent = Some(parent);
                    if let Some(s) = self.nodes[parent].children.iter_mut().find(|s| **s == n) {
                        *s = child;
                    }
                }
            }
            below
        } else {
            const WEIGHT: f64 = 1000.0;
            let p = self.nodes[n].p;
            let unit = |v: (f64, f64)| {
                let l = v.0.hypot(v.1);
                if l > 0.0 { ((v.0 / l * WEIGHT) as Coord, (v.1 / l * WEIGHT) as Coord) } else { (0, 0) }
            };
            let mut dir = unit(((above.x - p.x) as f64, (above.y - p.y) as f64));
            let mut prevent = false;
            let mut k = 0;
            while k < self.nodes[n].children.len() {
                let c = self.nodes[n].children[k];
                let cd = dist(p, self.nodes[c].p) as Coord;
                let below = self.straighten_rec(c, magnitude, p, cd, max_colinear2);
                let u = unit(((below.1.x - p.x) as f64, (below.1.y - p.y) as f64));
                dir = (dir.0 + u.0, dir.1 + u.1);
                if below.0 < magnitude {
                    prevent = true;
                }
                k += 1;
            }
            if dir != (0, 0) && !self.nodes[n].children.is_empty() && !self.nodes[n].is_root && !prevent {
                let len = (dir.0 as f64).hypot(dir.1 as f64) as Coord;
                if len > junction_mag && len > 0 {
                    dir = (dir.0 * junction_mag / len, dir.1 * junction_mag / len);
                }
                self.nodes[n].p = Point::new(p.x + dir.0, p.y + dir.1);
            }
            (acc, self.nodes[n].p)
        }
    }

    /// Odcina części drzewa poza obszarem wypełnienia (Orca `Node::realign`); odcięte części
    /// w obszarze stają się korzeniami w `rerooted`.
    fn realign(&mut self, n: usize, outlines: &[ExPolygon], grid: &SegGrid, rerooted: &mut Vec<usize>) -> bool {
        if outlines.is_empty() {
            return false;
        }
        let p = self.nodes[n].p;
        if outlines.iter().any(|e| e.contains(p)) {
            let children = std::mem::take(&mut self.nodes[n].children);
            let mut keep = Vec::new();
            let mut reground_me = false;
            for c in children {
                let mut connect = self.realign(c, outlines, grid, rerooted);
                if connect && grid.intersection_near_b(self.nodes[c].p, p, LOCATOR_CELL * 2).is_some() {
                    let node = &mut self.nodes[c];
                    node.last_ground = None;
                    node.parent = None;
                    node.is_root = true;
                    rerooted.push(c);
                    reground_me = true;
                    connect = false;
                }
                if connect {
                    keep.push(c);
                }
            }
            self.nodes[n].children = keep;
            if reground_me {
                self.nodes[n].last_ground = None;
            }
            return true;
        }
        let children = std::mem::take(&mut self.nodes[n].children);
        for c in children {
            if self.realign(c, outlines, grid, rerooted) {
                let node = &mut self.nodes[c];
                node.last_ground = Some(p);
                node.parent = None;
                node.is_root = true;
                rerooted.push(c);
            }
        }
        false
    }

    /// Drzewo jako łamane: najdłuższe ciągi przez rozgałęzienia (Orca `convertToPolylines`).
    fn to_polylines(&self, n: usize, idx: usize, out: &mut Vec<Vec<Point>>, rng: &mut SplitMix) {
        let node = &self.nodes[n];
        if node.children.is_empty() {
            out[idx].push(node.p);
            return;
        }
        let m = node.children.len();
        let first = (rng.next() % m as u64) as usize;
        self.to_polylines(node.children[first], idx, out, rng);
        out[idx].push(node.p);
        for k in 1..m {
            let c = node.children[(first + k) % m];
            out.push(Vec::new());
            let j = out.len() - 1;
            self.to_polylines(c, j, out, rng);
            out[j].push(node.p);
        }
    }

    /// Linie drzew warstwy; końce przy rozgałęzieniach skrócone o `overlap` (Orca
    /// `removeJunctionOverlap`).
    pub fn lines(&self, overlap: Coord) -> Vec<Polyline> {
        let mut result = Vec::new();
        for &root in &self.roots {
            let mut out = vec![Vec::new()];
            let mut rng = SplitMix(point_hash(self.nodes[root].p));
            self.to_polylines(root, 0, &mut out, &mut rng);
            for mut pl in out {
                let mut left = overlap as f64;
                while pl.len() >= 2 && left > 0.0 {
                    let (a, b) = (pl[pl.len() - 1], pl[pl.len() - 2]);
                    let ab = dist(a, b);
                    if ab >= left {
                        let t = left / ab;
                        let n = pl.len();
                        pl[n - 1] = Point::new(
                            a.x + ((b.x - a.x) as f64 * t) as Coord,
                            a.y + ((b.y - a.y) as f64 * t) as Coord,
                        );
                        break;
                    }
                    left -= ab;
                    pl.pop();
                }
                pl.dedup();
                if pl.len() >= 2 {
                    result.push(Polyline::new(pl));
                }
            }
        }
        result
    }
}

/// Ustawienia generatora (wartości w mm, kąty w stopniach).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightningParams {
    /// Promień podparcia: szerokość linii · liczba linii / gęstość (Orca `m_supporting_radius`).
    pub supporting_radius: f64,
    /// Nominalna wysokość warstwy.
    pub layer_height: f64,
    /// Kąty: nawisu podpartego przez ściany, przycinania i prostowania gałęzi.
    pub overhang_angle: f64,
    pub prune_angle: f64,
    pub straightening_angle: f64,
    /// Zwężenie obszaru przy wykrywaniu nawisów [mm]; `None` = `h·tan(kąt nawisu)` (wypełnienie).
    /// Podpory (Orca `TreeSupport`): dwie szerokości linii podpory.
    pub overhang_inset: Option<f64>,
}

/// Drzewa wszystkich warstw obiektu z obszarów rzadkiego wypełnienia `infill[li]` (od dołu).
pub fn generate(infill: &[Vec<ExPolygon>], p: &LightningParams) -> Vec<Layer> {
    let n = infill.len();
    let mut layers = vec![Layer::default(); n];
    if n == 0 || p.supporting_radius <= 0.0 {
        return layers;
    }
    let h = p.layer_height.max(0.01);
    let r = core_geom::scaled(p.supporting_radius).max(1000);
    let wall_r = core_geom::scaled(h * p.overhang_angle.to_radians().tan());
    let prune = core_geom::scaled(h * p.prune_angle.to_radians().tan());
    let straight = core_geom::scaled(h * p.straightening_angle.to_radians().tan());
    // Nawisy wypełnienia: wnętrze bez pasa podpartego przez ściany, bez wypełnienia warstwy wyżej.
    let mut overhang = vec![Vec::new(); n];
    for li in (0..n).rev() {
        let inset = p.overhang_inset.map_or(wall_r, core_geom::scaled);
        let shrunk = clip::offset(&infill[li], -inset, clip::Join::Miter);
        overhang[li] = if li + 1 < n { clip::difference(&shrunk, &infill[li + 1]) } else { shrunk };
    }
    // Wspólny początek siatek lokatorów (Orca: róg obwiedni warstwy).
    let all = infill.iter().flatten().flat_map(|e| e.contour.points.iter().copied());
    let Some(bb) = BoundingBox2::from_points(all) else {
        return layers;
    };
    let min = Point::new(bb.min.x - LOCATOR_CELL, bb.min.y - LOCATOR_CELL);
    let mut grid = SegGrid::new(&infill[n - 1]);
    for li in (0..n).rev() {
        let outlines = &infill[li];
        let to_reconnect = layers[li].roots.clone();
        layers[li].generate_new_trees(&overhang[li], outlines, min, &grid, r, wall_r);
        layers[li].reconnect_roots(&to_reconnect, outlines, min, &grid, r, wall_r);
        if li == 0 {
            break;
        }
        let below = &infill[li - 1];
        grid = SegGrid::new(below);
        let (upper, lower) = layers.split_at_mut(li);
        let (cur, below_layer) = (&lower[0], &mut upper[li - 1]);
        for &root in &cur.roots {
            let copy = below_layer.deep_copy(cur, root);
            below_layer.prune(copy, prune);
            let p0 = below_layer.nodes[copy].p;
            below_layer.straighten_rec(copy, straight, p0, 0, (LOCATOR_CELL as f64 / 2.0).powi(2));
            let mut rerooted = Vec::new();
            let keep = below_layer.realign(copy, below, &grid, &mut rerooted);
            // Korzeń bez gałęzi nie daje linii i nigdy nie jest lepszym zakotwiczeniem niż brzeg,
            // na którym leży – pomijany (Orca przenosi go dalej w dół bez skutku).
            below_layer.roots.extend(rerooted);
            if keep && !below_layer.nodes[copy].children.is_empty() {
                below_layer.roots.push(copy);
            }
        }
    }
    layers
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_geom::Polygon;

    fn square(x0: f64, y0: f64, size: f64) -> ExPolygon {
        ExPolygon {
            contour: Polygon::new(vec![
                Point::from_mm(x0, y0),
                Point::from_mm(x0 + size, y0),
                Point::from_mm(x0 + size, y0 + size),
                Point::from_mm(x0, y0 + size),
            ]),
            holes: vec![],
        }
    }

    fn params() -> LightningParams {
        LightningParams {
            supporting_radius: 3.0,
            layer_height: 0.2,
            overhang_angle: 45.0,
            prune_angle: 45.0,
            straightening_angle: 45.0,
            overhang_inset: None,
        }
    }

    #[test]
    fn trees_support_the_top_and_thin_out_below() {
        // Kostka 30×30 mm, 20 warstw wypełnienia; nad ostatnią pełna góra.
        let infill: Vec<Vec<ExPolygon>> = (0..20).map(|_| vec![square(0.0, 0.0, 30.0)]).collect();
        let layers = generate(&infill, &params());
        let len = |l: &Layer| l.lines(0).iter().map(Polyline::length_mm).sum::<f64>();
        let top = len(&layers[19]);
        let bottom = len(&layers[0]);
        assert!(top > 50.0, "top {top}");
        // Gałęzie zbiegają się w dół – mniej linii niż pod górą.
        assert!(bottom < 0.8 * top, "bottom {bottom} top {top}");
        // Wszystko w obszarze wypełnienia (z tolerancją 1 µm).
        for l in &layers {
            for pl in l.lines(0) {
                for q in &pl.points {
                    assert!(q.x >= -1000 && q.y >= -1000 && q.x <= 30_001_000 && q.y <= 30_001_000, "{q:?}");
                }
            }
        }
    }

    #[test]
    fn top_points_are_within_supporting_radius() {
        let infill: Vec<Vec<ExPolygon>> = (0..5).map(|_| vec![square(0.0, 0.0, 20.0)]).collect();
        let p = params();
        let layers = generate(&infill, &p);
        let lines = layers[4].lines(0);
        // Każdy punkt górnej powierzchni (poza pasem przy ścianach) blisko jakiejś gałęzi.
        let wall = 0.2 * 45f64.to_radians().tan();
        let r = p.supporting_radius;
        let mut worst: f64 = 0.0;
        let mut y = wall + 0.5;
        while y < 20.0 - wall - 0.5 {
            let mut x = wall + 0.5;
            while x < 20.0 - wall - 0.5 {
                let q = Point::from_mm(x, y);
                let d = lines
                    .iter()
                    .flat_map(|l| l.points.windows(2).map(move |w| closest_on_segment(w[0], w[1], q).1.sqrt()))
                    .fold(f64::MAX, f64::min)
                    / core_geom::SCALE;
                worst = worst.max(d);
                x += 0.5;
            }
            y += 0.5;
        }
        assert!(worst <= r + 0.6, "worst {worst}");
    }

    #[test]
    fn deterministic() {
        let infill: Vec<Vec<ExPolygon>> = (0..8).map(|i| vec![square(i as f64 * 0.3, 0.0, 25.0)]).collect();
        let a = generate(&infill, &params());
        let b = generate(&infill, &params());
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.lines(100), y.lines(100));
        }
    }

    #[test]
    fn segment_helpers() {
        let a = Point::from_mm(0.0, 0.0);
        let b = Point::from_mm(10.0, 0.0);
        assert!(segments_intersect(a, b, Point::from_mm(5.0, -1.0), Point::from_mm(5.0, 1.0)));
        assert!(!segments_intersect(a, b, Point::from_mm(5.0, 1.0), Point::from_mm(5.0, 2.0)));
        let g = SegGrid::new(&[square(0.0, 0.0, 10.0)]);
        let hit = g.intersection_near_b(Point::from_mm(5.0, 5.0), Point::from_mm(5.0, 12.0), 4_000_000 * 2).unwrap();
        assert!((hit.y - 10_000_000).abs() < 10);
    }
}
