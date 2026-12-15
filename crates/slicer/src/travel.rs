// SPDX-License-Identifier: AGPL-3.0-or-later
//! Przejazdy wewnątrz wyspy: sprawdzenie, czy prosty przejazd nie przecina ściany
//! zewnętrznej, i trasa omijająca ją (najkrótsza droga w wielokącie z dziurami).
//!
//! Obszar dozwolony to wnętrze wyspy aż do osi obwodu zewnętrznego – przejazd
//! w nim nie przecina zewnętrznej powierzchni modelu, więc nie zostawia nitek ani
//! śladów i nie wymaga retrakcji. Najkrótsza droga w wielokącie załamuje się tylko
//! w wierzchołkach wklęsłych, więc węzłami trasy są wklęsłe wierzchołki obszaru
//! cofniętego dodatkowo o pół szerokości linii (trasa nie ociera się o obwód).

use core_geom::clip::{self, Join};
use core_geom::{ExPolygon, Point, Polygon, scaled};
use std::cmp::Ordering;
use std::collections::BinaryHeap;

/// Najwięcej krawędzi obszaru i węzłów trasy (większe wyspy: zwykły przejazd z retrakcją).
const MAX_EDGES: usize = 4000;
const MAX_NODES: usize = 400;

#[derive(Debug, Clone)]
pub struct TravelArea {
    area: Vec<ExPolygon>,
    edges: Vec<(Point, Point)>,
    nodes: Vec<Point>,
}

/// Wynik planowania przejazdu.
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    /// Prosto, wewnątrz wyspy.
    Direct,
    /// Przez punkty pośrednie, wewnątrz wyspy.
    Via(Vec<Point>),
    /// Przejazd wychodzi poza wyspę.
    Outside,
}

fn rings(ex: &[ExPolygon]) -> impl Iterator<Item = &Polygon> {
    ex.iter().flat_map(|e| std::iter::once(&e.contour).chain(e.holes.iter()))
}

fn orient(a: Point, b: Point, c: Point) -> i128 {
    (b.x - a.x) as i128 * (c.y - a.y) as i128 - (b.y - a.y) as i128 * (c.x - a.x) as i128
}

/// Odcinki przecinają się we wnętrzach (bez stykania końcami i współliniowości).
fn proper_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    let (o1, o2) = (orient(a, b, c), orient(a, b, d));
    let (o3, o4) = (orient(c, d, a), orient(c, d, b));
    o1.signum() * o2.signum() < 0 && o3.signum() * o4.signum() < 0
}

impl TravelArea {
    /// Obszar przejazdów wyspy o obwodzie zewnętrznym szerokości `outer_w` [mm].
    pub fn new(island: &ExPolygon, outer_w: f64) -> Option<TravelArea> {
        let base = std::slice::from_ref(island);
        // Do osi obwodu zewnętrznego (z małym zapasem, żeby punkty na osi były w środku).
        let area = clip::simplify(&clip::offset(base, -scaled(outer_w / 2.0 - 0.02), Join::Miter), scaled(0.02));
        if area.is_empty() {
            return None;
        }
        let mut edges = Vec::new();
        for r in rings(&area) {
            let n = r.points.len();
            for i in 0..n {
                edges.push((r.points[i], r.points[(i + 1) % n]));
            }
        }
        if edges.len() > MAX_EDGES {
            return None;
        }
        // Węzły: wklęsłe wierzchołki obszaru cofniętego o kolejne pół linii.
        let inner = clip::simplify(&clip::offset(&area, -scaled(outer_w / 2.0), Join::Miter), scaled(0.1));
        let mut nodes = Vec::new();
        for e in &inner {
            for (k, r) in std::iter::once(&e.contour).chain(e.holes.iter()).enumerate() {
                let n = r.points.len();
                if n < 3 {
                    continue;
                }
                // Kontur: wklęsły = skręt przeciwny do orientacji pierścienia.
                // Dziura: wklęsłe dla obszaru są wypukłe narożniki dziury (skręt zgodny z orientacją).
                let ccw = r.is_ccw();
                for i in 0..n {
                    let (p, c, q) = (r.points[(i + n - 1) % n], r.points[i], r.points[(i + 1) % n]);
                    let turn = orient(p, c, q);
                    let along = if ccw { turn > 0 } else { turn < 0 };
                    let reflex = if k == 0 { !along && turn != 0 } else { along };
                    if reflex {
                        nodes.push(c);
                    }
                }
            }
        }
        if nodes.len() > MAX_NODES {
            return None;
        }
        Some(TravelArea { area, edges, nodes })
    }

    pub fn contains(&self, p: Point) -> bool {
        self.area.iter().any(|e| e.contains(p))
    }

    /// Odcinek leży w obszarze (końce w środku, bez przecięć brzegu).
    pub fn segment_inside(&self, a: Point, b: Point) -> bool {
        if !self.contains(a) || !self.contains(b) {
            return false;
        }
        if self.edges.iter().any(|&(c, d)| proper_cross(a, b, c, d)) {
            return false;
        }
        // Odcinek przez wierzchołek brzegu może wyjść na zewnątrz bez właściwego przecięcia.
        let m = Point::new((a.x + b.x) / 2, (a.y + b.y) / 2);
        self.contains(m)
    }

    /// Trasa przejazdu z `a` do `b`. `max_detour` – największy dopuszczalny stosunek długości
    /// trasy do prostej (dłuższe objazdy: [`Route::Outside`], czyli zwykły przejazd z retrakcją).
    pub fn route(&self, a: Point, b: Point, max_detour: f64) -> Route {
        self.route_within(a, b, a.distance_to(b) * max_detour + scaled(5.0) as f64)
    }

    /// Trasa przejazdu z `a` do `b` nie dłuższa niż `limit` (jednostki skalowane); dłuższa:
    /// [`Route::Outside`].
    pub fn route_within(&self, a: Point, b: Point, limit: f64) -> Route {
        if !self.contains(a) || !self.contains(b) {
            return Route::Outside;
        }
        if self.segment_inside(a, b) {
            return Route::Direct;
        }
        // A* po węzłach; sąsiedztwo (widoczność) liczone na bieżąco.
        let n = self.nodes.len();
        let goal = n;
        let start = n + 1;
        let pt = |i: usize| {
            if i == goal {
                b
            } else if i == start {
                a
            } else {
                self.nodes[i]
            }
        };
        let h = |i: usize| pt(i).distance_to(b);
        let mut g = vec![f64::INFINITY; n + 2];
        let mut prev = vec![usize::MAX; n + 2];
        let mut closed = vec![false; n + 2];
        let mut heap = BinaryHeap::new();
        g[start] = 0.0;
        heap.push(Item(h(start), start));
        while let Some(Item(f, u)) = heap.pop() {
            if closed[u] {
                continue;
            }
            if f > limit {
                break;
            }
            closed[u] = true;
            if u == goal {
                let mut via = Vec::new();
                let mut k = prev[goal];
                while k != start && k != usize::MAX {
                    via.push(self.nodes[k]);
                    k = prev[k];
                }
                via.reverse();
                return Route::Via(via);
            }
            let pu = pt(u);
            for v in (0..n).chain([goal]) {
                if closed[v] || v == u {
                    continue;
                }
                let pv = pt(v);
                let cand = g[u] + pu.distance_to(pv);
                if cand >= g[v] || cand + h(v) > limit {
                    continue;
                }
                if !self.segment_inside(pu, pv) {
                    continue;
                }
                g[v] = cand;
                prev[v] = u;
                heap.push(Item(cand + h(v), v));
            }
        }
        Route::Outside
    }
}

/// Ustawienia przejazdów.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TravelOpts {
    /// Bez retrakcji, gdy przejazd nie wychodzi poza wyspę.
    pub reduce_retraction: bool,
    /// Objazd wewnątrz wyspy zamiast przejazdu przez ścianę zewnętrzną.
    pub avoid_walls: bool,
    /// Największe wydłużenie objazdu względem prostej [mm] (0 = bez limitu).
    pub max_detour_mm: f64,
    /// Największe wydłużenie objazdu w % długości prostej (0 = bez limitu).
    pub max_detour_percent: f64,
}

/// Wbudowany limit objazdu (stosunek do prostej + stały zapas) – chroni przed absurdalnymi
/// trasami i ogranicza czas wyszukiwania.
const MAX_DETOUR_RATIO: f64 = 3.0;
const MAX_DETOUR_SLACK_MM: f64 = 5.0;

impl TravelOpts {
    /// Najdłuższa dopuszczalna trasa objazdu (skalowana) dla prostej długości `direct` (skalowana).
    pub fn detour_limit(&self, direct: f64) -> f64 {
        let mut limit = direct * MAX_DETOUR_RATIO + scaled(MAX_DETOUR_SLACK_MM) as f64;
        if self.max_detour_mm > 0.0 {
            limit = limit.min(direct + scaled(self.max_detour_mm) as f64);
        }
        if self.max_detour_percent > 0.0 {
            limit = limit.min(direct * (1.0 + self.max_detour_percent / 100.0));
        }
        limit
    }
}

/// Ustala przejazdy do kolejnych ścieżek wyspy (`paths`), zaczynając z punktu `from`.
pub fn plan_travels(paths: &mut [crate::toolpath::ExtrusionPath], from: Point, area: &TravelArea, opts: TravelOpts) {
    let mut prev = from;
    for path in paths.iter_mut() {
        let a = prev;
        let b = path.first();
        prev = path.end();
        if a == b {
            continue;
        }
        // Objazd dłuższy niż limit = zwykły przejazd na wprost (z retrakcją i podniesieniem);
        // bez omijania ścian liczy się tylko, czy prosta zostaje w wyspie.
        let limit = if opts.avoid_walls { opts.detour_limit(a.distance_to(b)) } else { 0.0 };
        match area.route_within(a, b, limit) {
            Route::Direct => {
                path.retract = !opts.reduce_retraction;
                path.travel_inside = opts.avoid_walls;
            }
            Route::Via(v) if opts.avoid_walls => {
                path.travel_via = v;
                path.travel_inside = true;
                path.retract = !opts.reduce_retraction;
            }
            _ => {}
        }
    }
}

#[derive(PartialEq)]
struct Item(f64, usize);
impl Eq for Item {}
impl PartialOrd for Item {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Item {
    fn cmp(&self, o: &Self) -> Ordering {
        // Kopiec maksymalny → odwrócone porównanie daje najmniejsze f.
        o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poly(pts: &[(f64, f64)]) -> Polygon {
        Polygon::new(pts.iter().map(|&(x, y)| Point::from_mm(x, y)).collect())
    }

    /// Litera U: 30×30 z wycięciem 10×20 od góry.
    fn u_shape() -> ExPolygon {
        ExPolygon {
            contour: poly(&[
                (0., 0.),
                (30., 0.),
                (30., 30.),
                (20., 30.),
                (20., 10.),
                (10., 10.),
                (10., 30.),
                (0., 30.),
            ]),
            holes: vec![],
        }
    }

    #[test]
    fn direct_inside_and_detour_around_notch() {
        let t = TravelArea::new(&u_shape(), 0.42).unwrap();
        // W lewym ramieniu – prosto.
        assert_eq!(t.route(Point::from_mm(5.0, 5.0), Point::from_mm(5.0, 25.0), 3.0), Route::Direct);
        // Z lewego ramienia do prawego – wokół wycięcia, przez dwa wklęsłe narożniki.
        match t.route(Point::from_mm(5.0, 25.0), Point::from_mm(25.0, 25.0), 3.0) {
            Route::Via(v) => {
                assert_eq!(v.len(), 2, "{v:?}");
                assert!(v.iter().all(|p| p.y < Point::from_mm(0.0, 10.0).y));
            }
            r => panic!("{r:?}"),
        }
        // Za duży objazd – zwykły przejazd.
        assert_eq!(t.route(Point::from_mm(5.0, 29.0), Point::from_mm(25.0, 29.0), 1.2), Route::Outside);
        // Poza wyspą.
        assert_eq!(t.route(Point::from_mm(15.0, 20.0), Point::from_mm(5.0, 5.0), 3.0), Route::Outside);
    }

    #[test]
    fn detour_limit_in_mm_and_percent() {
        let t = TravelArea::new(&u_shape(), 0.42).unwrap();
        // Objazd wycięcia ≈ 42 mm przy 20 mm na wprost (+110%).
        let (a, b) = (Point::from_mm(5.0, 25.0), Point::from_mm(25.0, 25.0));
        let direct = a.distance_to(b);
        let route = |opts: TravelOpts| t.route_within(a, b, opts.detour_limit(direct));
        let base = TravelOpts { avoid_walls: true, ..Default::default() };
        assert!(matches!(route(base), Route::Via(_)));
        assert_eq!(route(TravelOpts { max_detour_mm: 10.0, ..base }), Route::Outside);
        assert_eq!(route(TravelOpts { max_detour_percent: 50.0, ..base }), Route::Outside);
        assert!(matches!(route(TravelOpts { max_detour_mm: 30.0, max_detour_percent: 150.0, ..base }), Route::Via(_)));
        // Krótszy z dwóch limitów wygrywa.
        assert_eq!(route(TravelOpts { max_detour_mm: 30.0, max_detour_percent: 50.0, ..base }), Route::Outside);
    }

    #[test]
    fn detour_around_hole() {
        let ex = ExPolygon {
            contour: poly(&[(0., 0.), (40., 0.), (40., 20.), (0., 20.)]),
            holes: vec![poly(&[(15., 5.), (15., 15.), (25., 15.), (25., 5.)])],
        };
        let t = TravelArea::new(&ex, 0.42).unwrap();
        match t.route(Point::from_mm(5.0, 10.0), Point::from_mm(35.0, 10.0), 3.0) {
            Route::Via(v) => assert_eq!(v.len(), 2, "{v:?}"),
            r => panic!("{r:?}"),
        }
    }
}
