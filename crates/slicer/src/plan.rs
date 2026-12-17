// SPDX-License-Identifier: AGPL-3.0-or-later
//! Kolejność druku w warstwie i wybór szwu.

use crate::medial::{self, VarLine};
use crate::params::Seam;
use crate::toolpath::{ExtrusionPath, Role};
use core_geom::{ExPolygon, Point, Polygon, Polyline, scaled};
use std::collections::HashMap;

/// Ścieżki jednej wyspy przed ustaleniem kolejności.
#[derive(Debug, Default)]
pub struct IslandPlan {
    /// Obwody generatora Arachne w kolejności druku (grupy według głębokości), drukowane
    /// przed `loops`.
    pub wall_groups: Vec<WallGroup>,
    /// Grupy pętli w kolejności druku (np. obwody od wewnętrznego).
    pub loops: Vec<(Role, f64, Vec<Polygon>)>,
    /// Linie w kolejności skanowania, drukowane zygzakiem.
    pub ordered_lines: Vec<LineGroup>,
    /// Linie bez wymaganej kolejności (najbliższy sąsiad).
    pub free_lines: Vec<(Role, f64, Vec<Polyline>)>,
    /// Linie o zmiennej szerokości (cienkie ściany, szczeliny), drukowane po obwodach.
    pub var_lines: Vec<(Role, Vec<VarLine>)>,
    /// Linie drukowane po obwodach w podanej kolejności (każda od bliższego końca),
    /// np. dodatkowe obwody nad nawisem od krawędzi podparcia na zewnątrz.
    pub chains: Vec<(Role, f64, Vec<Polyline>)>,
    /// Punkt odniesienia wyspy (do kolejności wysp).
    pub anchor: Point,
    /// Obszar przejazdów bez przecinania ściany zewnętrznej.
    pub travel: Option<crate::travel::TravelArea>,
    /// Mnożnik przepływu ścieżek wyspy (`None` = 1).
    pub flow: Option<f64>,
    /// Filament wyspy (`None` = dowolny, drukowana bieżącym bez zmiany narzędzia).
    pub extruder: Option<usize>,
    /// Wysokość ścieżek inna niż warstwy (łączone wypełnienie kilku warstw).
    pub height: Option<f64>,
    /// Grupa obiektów (ustawienia), z której pochodzi wyspa.
    pub group: usize,
    /// Kontury warstwy poniżej przy wyspie (puste = bez tego): linie pojedyncze (cienkie ściany,
    /// szczeliny, otwarte linie Arachne) z jednym końcem nad nimi i drugim w powietrzu drukowane
    /// od podpartego końca (`short_overhang_bridge`): nawis układany od zaczepienia, nigdy od
    /// końca w powietrzu.
    pub anchor_below: Vec<ExPolygon>,
    /// Dodatkowy mnożnik przepływu linii prasowania wyspy (prasowanie styku podpór ma własny
    /// przepływ, `support_ironing_flow`).
    pub ironing_flow: Option<f64>,
    /// Wypełnienie przed ścianami (Orca `is_infill_first`); prasowanie zawsze na końcu.
    pub infill_first: bool,
    /// Szwy i dojazdy pętli ścian.
    pub loop_opts: LoopOpts,
    /// Mosty grube (`thick_bridges`, `thick_internal_bridges`): wysokość linii mostu = średnica
    /// dyszy [mm].
    pub thick_bridge: Option<f64>,
    pub thick_internal_bridge: Option<f64>,
}

/// Opcje pętli ścian wyspy (Orca: `staggered_inner_seams`, `wipe_before_external_loop`,
/// `wipe_on_loops`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LoopOpts {
    /// Szew ściany wewnętrznej przesunięty wzdłuż pętli o jej odległość od ściany zewnętrznej.
    pub stagger: bool,
    /// Długość dojazdu do szwu ściany zewnętrznej od środka [mm] (`None` – bez dojazdu).
    pub approach: Option<f64>,
    /// Średnica dyszy dla ruchu do środka po ścianie zewnętrznej [mm] (`None` – bez ruchu).
    pub exit: Option<f64>,
    /// Materiał po lewej stronie kierunku druku pętli (kontury CCW, otwory CW).
    pub material_left: bool,
}

impl IslandPlan {
    /// Dzieli wyspę na części drukowane różnymi filamentami (`tool` – filament typu linii);
    /// kolejność typów w każdej części zostaje zachowana.
    pub fn split_by(self, tool: impl Fn(Role) -> Option<usize>) -> Vec<IslandPlan> {
        let mut parts: Vec<IslandPlan> = Vec::new();
        let (anchor, flow, travel, height, group) = (self.anchor, self.flow, self.travel, self.height, self.group);
        let ironing_flow = self.ironing_flow;
        let anchor_below = self.anchor_below;
        let (infill_first, loop_opts) = (self.infill_first, self.loop_opts);
        let (thick_bridge, thick_internal_bridge) = (self.thick_bridge, self.thick_internal_bridge);
        let part = |parts: &mut Vec<IslandPlan>, e: Option<usize>| -> usize {
            if let Some(i) = parts.iter().position(|p| p.extruder == e) {
                return i;
            }
            parts.push(IslandPlan {
                anchor,
                flow,
                travel: travel.clone(),
                extruder: e,
                height,
                group,
                anchor_below: anchor_below.clone(),
                ironing_flow,
                infill_first,
                loop_opts,
                thick_bridge,
                thick_internal_bridge,
                ..Default::default()
            });
            parts.len() - 1
        };
        for g in self.wall_groups {
            let i = part(&mut parts, tool(g.role));
            parts[i].wall_groups.push(g);
        }
        for l in self.loops {
            let i = part(&mut parts, tool(l.0));
            parts[i].loops.push(l);
        }
        for l in self.chains {
            let i = part(&mut parts, tool(l.0));
            parts[i].chains.push(l);
        }
        for l in self.var_lines {
            let i = part(&mut parts, tool(l.0));
            parts[i].var_lines.push(l);
        }
        for l in self.ordered_lines {
            let i = part(&mut parts, tool(l.role));
            parts[i].ordered_lines.push(l);
        }
        for l in self.free_lines {
            let i = part(&mut parts, tool(l.0));
            parts[i].free_lines.push(l);
        }
        parts
    }
}

/// Obwody jednej głębokości z generatora Arachne: pętle stałej szerokości `width` i linie
/// o zmiennej szerokości (zamknięte albo otwarte), drukowane od najbliższej.
#[derive(Debug)]
pub struct WallGroup {
    pub role: Role,
    pub width: f64,
    pub loops: Vec<Polygon>,
    /// (linia, czy zamknięta)
    pub lines: Vec<(VarLine, bool)>,
}

/// Grupa równoległych linii wypełnienia.
#[derive(Debug)]
pub struct LineGroup {
    pub role: Role,
    pub width: f64,
    pub lines: Vec<Polyline>,
    /// Obszar, w którym musi leżeć łącznik dwóch sąsiednich linii.
    pub link_area: Vec<ExPolygon>,
    /// Najdłuższy łącznik [mm]; dłuższe przerwy to przejazdy jałowe (0 – linie bez łączników).
    pub max_link_mm: f64,
    /// Kolejność monotoniczna (rząd po rzędzie); inaczej – najbliższy koniec.
    pub monotonic: bool,
    /// Brzeg obszaru, do którego przycięto linie (ich końce leżą na nim). Gdy prosty łącznik
    /// wychodzi poza `link_area` (np. narożnik), sąsiednie linie łączy odcinek biegnący wzdłuż
    /// brzegu (jak kotwice wypełnienia w Orce / PrusaSlicerze). Pusty – tylko proste łączniki.
    pub edges: Vec<Polygon>,
}

/// Rozmiar komórki siatek wyszukiwania (brzeg, końce linii) [mm].
pub(crate) const GRID_CELL_MM: f64 = 1.0;

/// Odległość punktu od odcinka (jednostki całkowite).
pub(crate) fn seg_dist(q: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let (qx, qy) = ((q.x - a.x) as f64, (q.y - a.y) as f64);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { ((qx * dx + qy * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (qx - t * dx).hypot(qy - t * dy)
}

pub(crate) fn cell_of(p: Point, cell: i64) -> (i64, i64) {
    (p.x.div_euclid(cell), p.y.div_euclid(cell))
}

/// Brzeg obszaru linii z siatką odcinków: wyszukiwanie punktu na brzegu nie przegląda
/// wszystkich odcinków.
pub(crate) struct EdgeIndex<'a> {
    edges: &'a [Polygon],
    cell: i64,
    /// Komórka → (wielokąt, odcinek) przechodzące przez nią lub obok (sąsiednie komórki).
    cells: HashMap<(i64, i64), Vec<(u32, u32)>>,
}

impl<'a> EdgeIndex<'a> {
    pub(crate) fn new(edges: &'a [Polygon]) -> Self {
        let cell = scaled(GRID_CELL_MM).max(1);
        let mut cells: HashMap<(i64, i64), Vec<(u32, u32)>> = HashMap::new();
        let mut keys = Vec::new();
        for (pi, poly) in edges.iter().enumerate() {
            let pts = &poly.points;
            let n = pts.len();
            for i in 0..n {
                let (a, b) = (pts[i], pts[(i + 1) % n]);
                // Próbki co komórkę z sąsiadami: punkt w odległości < pół komórki od odcinka
                // leży w komórce sąsiedniej do komórki którejś próbki.
                let k = ((a.distance_to(b) / cell as f64).ceil() as i64).max(1);
                keys.clear();
                for t in 0..=k {
                    let q = Point::new(a.x + (b.x - a.x) * t / k, a.y + (b.y - a.y) * t / k);
                    let (cx, cy) = cell_of(q, cell);
                    for dx in -1..=1 {
                        for dy in -1..=1 {
                            keys.push((cx + dx, cy + dy));
                        }
                    }
                }
                keys.sort_unstable();
                keys.dedup();
                for &key in &keys {
                    cells.entry(key).or_default().push((pi as u32, i as u32));
                }
            }
        }
        EdgeIndex { edges, cell, cells }
    }

    /// Położenie punktu na brzegu: (wielokąt, odcinek), gdy punkt leży na nim (z dokładnością
    /// `tol`, mniejszą niż pół komórki); przy kilku – najbliższy, potem pierwszy.
    pub(crate) fn on_edge(&self, q: Point, tol: f64) -> Option<(usize, usize)> {
        let mut best: Option<(f64, u32, u32)> = None;
        for &(pi, i) in self.cells.get(&cell_of(q, self.cell)).map_or(&[][..], |v| v.as_slice()) {
            let pts = &self.edges[pi as usize].points;
            let (a, b) = (pts[i as usize], pts[(i as usize + 1) % pts.len()]);
            let d = seg_dist(q, a, b);
            if d <= tol && best.is_none_or(|bb| (d, pi, i) < bb) {
                best = Some((d, pi, i));
            }
        }
        best.map(|b| (b.1 as usize, b.2 as usize))
    }
}

/// Łącznik z `a` do `b` wzdłuż brzegu (krótszą stroną), nie dłuższy niż `max_len`;
/// zwraca wierzchołki pośrednie.
#[cfg(test)]
fn edge_link(a: Point, b: Point, edges: &[Polygon], max_len: f64) -> Option<Vec<Point>> {
    edge_path(a, b, &EdgeIndex::new(edges), max_len).map(|c| simplify_link(&c))
}

/// Łącznik uproszczony: brzeg z przekroju siatki ma wierzchołek co ułamek milimetra – łącznik
/// upraszczamy (odchyłka do 0,05 mm), żeby nie składał się z mikroodcinków. Zwraca wierzchołki
/// pośrednie.
fn simplify_link(chain: &[Point]) -> Vec<Point> {
    let keep = douglas_peucker(chain, scaled(0.05) as f64);
    keep[1..keep.len() - 1].to_vec()
}

/// Droga z `a` do `b` wzdłuż brzegu (krótszą stroną), nie dłuższa niż `max_len`: cała łamana
/// od `a` do `b`.
fn edge_path(a: Point, b: Point, index: &EdgeIndex, max_len: f64) -> Option<Vec<Point>> {
    let tol = scaled(0.005) as f64 + 2.0;
    let (pa, ia) = index.on_edge(a, tol)?;
    let (pb, ib) = index.on_edge(b, tol)?;
    if pa != pb {
        return None;
    }
    let pts = &index.edges[pa].points;
    let n = pts.len();
    let walk = |forward: bool| -> Option<(f64, Vec<Point>)> {
        let mut verts = Vec::new();
        let mut len = 0.0;
        let mut cur = a;
        let same = ia == ib && {
            // Ten sam odcinek: czy b leży dalej w kierunku przejścia.
            let (s, e) = (pts[ia], pts[(ia + 1) % n]);
            let along = |q: Point| (q.x - s.x) as f64 * (e.x - s.x) as f64 + (q.y - s.y) as f64 * (e.y - s.y) as f64;
            (along(b) >= along(a)) == forward
        };
        if !same {
            let mut i = if forward { (ia + 1) % n } else { ia };
            for _ in 0..n {
                let v = pts[i];
                len += cur.distance_to(v);
                if len > max_len {
                    return None;
                }
                verts.push(v);
                cur = v;
                let reached = if forward { i == ib } else { (i + n - 1) % n == ib };
                if reached {
                    break;
                }
                i = if forward { (i + 1) % n } else { (i + n - 1) % n };
            }
        }
        len += cur.distance_to(b);
        (len <= max_len).then_some((len, verts))
    };
    let via = match (walk(true), walk(false)) {
        (Some(f), Some(r)) => {
            if f.0 <= r.0 {
                f.1
            } else {
                r.1
            }
        }
        (Some(f), None) => f.1,
        (None, Some(r)) => r.1,
        (None, None) => return None,
    };
    let mut chain = Vec::with_capacity(via.len() + 2);
    chain.push(a);
    chain.extend(via);
    chain.push(b);
    Some(chain)
}

/// Końce linii grupy w siatce: czy łącznik przechodzi obok końca innej linii.
struct EndIndex {
    cell: i64,
    cells: HashMap<(i64, i64), Vec<(Point, u32)>>,
}

impl EndIndex {
    fn new(lines: &[Polyline]) -> Self {
        let cell = scaled(GRID_CELL_MM).max(1);
        let mut cells: HashMap<(i64, i64), Vec<(Point, u32)>> = HashMap::new();
        for (j, l) in lines.iter().enumerate() {
            for p in [l.points[0], *l.points.last().unwrap()] {
                cells.entry(cell_of(p, cell)).or_default().push((p, j as u32));
            }
        }
        EndIndex { cell, cells }
    }

    /// Łamana `chain` przechodzi (w odległości `tol`) przez koniec linii innej niż `skip`.
    fn passes_end(&self, chain: &[Point], skip: [usize; 2], tol: f64) -> bool {
        let t = tol.ceil() as i64;
        chain.windows(2).any(|s| {
            let (lo, hi) = (
                cell_of(Point::new(s[0].x.min(s[1].x) - t, s[0].y.min(s[1].y) - t), self.cell),
                cell_of(Point::new(s[0].x.max(s[1].x) + t, s[0].y.max(s[1].y) + t), self.cell),
            );
            (lo.0..=hi.0).any(|cx| {
                (lo.1..=hi.1).any(|cy| {
                    self.cells.get(&(cx, cy)).is_some_and(|v| {
                        v.iter().any(|&(p, j)| !skip.contains(&(j as usize)) && seg_dist(p, s[0], s[1]) <= tol)
                    })
                })
            })
        })
    }
}

/// Upraszczanie łamanej (Douglas–Peucker) z tolerancją `tol` (jednostki całkowite); końce zostają.
pub(crate) fn douglas_peucker(pts: &[Point], tol: f64) -> Vec<Point> {
    let n = pts.len();
    if n <= 2 {
        return pts.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (pa, pb) = (pts[a], pts[b]);
        let (dx, dy) = ((pb.x - pa.x) as f64, (pb.y - pa.y) as f64);
        let len = dx.hypot(dy);
        let (i, d) = (a + 1..b)
            .map(|i| {
                let (qx, qy) = ((pts[i].x - pa.x) as f64, (pts[i].y - pa.y) as f64);
                let d = if len > 0.0 { (dx * qy - dy * qx).abs() / len } else { qx.hypot(qy) };
                (i, d)
            })
            .max_by(|x, y| x.1.total_cmp(&y.1))
            .unwrap();
        if d > tol {
            keep[i] = true;
            stack.push((a, i));
            stack.push((i, b));
        }
    }
    (0..n).filter(|&i| keep[i]).map(|i| pts[i]).collect()
}

/// Łącznik leży w obszarze (sprawdzane w kilku punktach na całej długości).
fn link_inside(a: Point, b: Point, area: &[ExPolygon], width: f64) -> bool {
    let len = (dist2(a, b) as f64).sqrt();
    let n = ((len / scaled(width) as f64).ceil() as usize).clamp(1, 32);
    (1..=n).all(|k| {
        let t = k as f64 / (n + 1) as f64;
        let p = Point::new(a.x + ((b.x - a.x) as f64 * t) as i64, a.y + ((b.y - a.y) as f64 * t) as i64);
        area.iter().any(|e| e.contains(p))
    })
}

#[derive(Default)]
pub struct SeamState {
    pub mode: Seam,
    /// Szew poprzedniej warstwy (dla trybu `aligned`).
    pub previous: Option<Point>,
    pub current: Option<Point>,
    pub layer: usize,
    /// Malowanie szwu na bieżącej warstwie: odcinki, przy których szew ma wypaść
    /// (`enforce`) albo których ma unikać (`block`) – tylko obwód zewnętrzny.
    pub enforce: Vec<(Point, Point)>,
    pub block: Vec<(Point, Point)>,
    /// Obszar, nad którym szew ściany jest podparty (warstwa poniżej z marginesem), z obrysami
    /// wysp; pusty = bez ograniczeń. Szew poza nim (na nawisie) przenoszony jest na najbliższe
    /// podparte miejsce ([`SeamState::set_support`]).
    pub(crate) support: Vec<(ExPolygon, core_geom::BoundingBox2)>,
}

impl SeamState {
    /// Obszar podparcia szwów bieżącej warstwy (pusty = szew bez ograniczeń).
    pub fn set_support(&mut self, support: Vec<ExPolygon>) {
        self.support = support.into_iter().filter_map(|e| e.contour.bounding_box().map(|b| (e, b))).collect();
    }
}

fn in_box(b: &core_geom::BoundingBox2, p: Point) -> bool {
    p.x >= b.min.x && p.x <= b.max.x && p.y >= b.min.y && p.y <= b.max.y
}

/// Jak daleko poza konturami warstwy poniżej musi leżeć koniec linii, żeby wisiał w powietrzu
/// (a nie tylko kończył się przy krawędzi warstwy poniżej) [mm].
const HANGING_END_MM: f64 = 0.5;

/// Kierunek linii pojedynczej (otwartej), której jeden koniec leży nad warstwą poniżej (`below`),
/// a drugi w powietrzu (co najmniej [`HANGING_END_MM`] od jej konturów): `Some(true)` – podparty
/// jest koniec (linię trzeba odwrócić), `Some(false)` – podparty jest początek, `None` – kierunek
/// dowolny.
fn anchored_direction(points: &[Point], below: &[ExPolygon]) -> Option<bool> {
    if below.is_empty() || points.len() < 2 {
        return None;
    }
    let on = |p: Point| below.iter().any(|e| e.contains(p));
    let margin = scaled(HANGING_END_MM) as f64;
    // Czy punkt leży poza warstwą poniżej dalej niż `margin` od każdej jej krawędzi.
    let in_air = |p: Point| {
        !on(p)
            && below.iter().flat_map(|e| std::iter::once(&e.contour).chain(&e.holes)).all(|poly| {
                let n = poly.points.len();
                (0..n).all(|i| seg_dist(p, poly.points[i], poly.points[(i + 1) % n]) > margin)
            })
    };
    let (a, b) = (points[0], *points.last().unwrap());
    if on(a) && in_air(b) {
        Some(false)
    } else if on(b) && in_air(a) {
        Some(true)
    } else {
        None
    }
}

/// Najbliższa linia do wydrukowania: (indeks, czy odwrócić). Linia z ustalonym kierunkiem
/// (`fixed[j]`) może zacząć się tylko w podpartym końcu.
fn nearest_line<'a>(
    lines: impl Iterator<Item = &'a [Point]>,
    fixed: &[Option<bool>],
    pos: Point,
) -> Option<(usize, bool)> {
    lines
        .enumerate()
        .map(|(j, pts)| {
            let a = dist2(pts[0], pos);
            let b = dist2(*pts.last().unwrap(), pos);
            match fixed.get(j).copied().flatten() {
                Some(rev) => (j, rev, if rev { b } else { a }),
                None if b < a => (j, true, b),
                None => (j, false, a),
            }
        })
        .min_by_key(|t| t.2)
        .map(|t| (t.0, t.1))
}

/// Jak daleko w głąb podpartego kawałka pętli przesuwany jest szew zabrany z nawisu [mm].
const SEAM_INTO_SUPPORT_MM: f64 = 2.0;

/// Szew nie na nawisie: gdy wybrany punkt `start` pętli leży poza `seam.support`, wybiera
/// najbliższy mu punkt podpartego kawałka pętli (wierzchołek albo punkt do 2 mm w głąb kawałka od
/// jego końców, wstawiany jako nowy wierzchołek). Kawałki krótsze niż szerokość linii `width` [mm]
/// są pomijane. Pętla całkiem nad nawisem zostaje bez zmian.
fn supported_seam(poly: &mut Polygon, start: usize, seam: &SeamState, width: f64) -> usize {
    let n = poly.points.len();
    if seam.support.is_empty() || n < 3 {
        return start;
    }
    let p = poly.points[start];
    if seam.support.iter().any(|(e, b)| in_box(b, p) && e.contains(p)) {
        return start;
    }
    // Tylko wyspy podparcia, których obrys zachodzi na obrys pętli.
    let Some(lb) = poly.bounding_box() else { return start };
    let mut ring = poly.points.clone();
    ring.push(ring[0]);
    let ring = [Polyline::new(ring)];
    // Wyspy podparcia są rozłączne – przycinanie do każdej osobno (bez kopiowania wysp).
    let pieces: Vec<Polyline> = seam
        .support
        .iter()
        .filter(|(_, b)| b.min.x <= lb.max.x && b.max.x >= lb.min.x && b.min.y <= lb.max.y && b.max.y >= lb.min.y)
        .flat_map(|(e, _)| core_geom::clip::clip_polylines(&ring, std::slice::from_ref(e)))
        .collect();
    let min_len = scaled(width) as f64;
    let step = scaled(SEAM_INTO_SUPPORT_MM) as f64;
    let mut best: Option<(i128, Point)> = None;
    for piece in &pieces {
        let pts = &piece.points;
        let len: f64 = pts.windows(2).map(|w| w[0].distance_to(w[1])).sum();
        if len < min_len.max(1.0) {
            continue;
        }
        let d = step.min(len / 2.0);
        // Punkt na długości `s` kawałka.
        let at = |s: f64| {
            let mut acc = 0.0;
            for w in pts.windows(2) {
                let l = w[0].distance_to(w[1]);
                if acc + l >= s && l > 0.0 {
                    let t = (s - acc) / l;
                    return Point::new(
                        w[0].x + ((w[1].x - w[0].x) as f64 * t).round() as i64,
                        w[0].y + ((w[1].y - w[0].y) as f64 * t).round() as i64,
                    );
                }
                acc += l;
            }
            *pts.last().unwrap()
        };
        let mut cands = vec![at(d), at(len - d)];
        // Wierzchołki pętli wewnątrz kawałka (z dala od jego końców).
        cands.extend(pts[1..pts.len() - 1].iter().copied());
        for q in cands {
            let r = dist2(q, p);
            if best.is_none_or(|b| r < b.0) {
                best = Some((r, q));
            }
        }
    }
    let Some((_, q)) = best else { return start };
    if let Some(k) = poly.points.iter().position(|v| *v == q) {
        return k;
    }
    // Punkt w środku odcinka – wstawiany jako wierzchołek.
    let k = (0..n)
        .min_by(|&a, &b| {
            let da = crate::paint::closest_on_segment(q, poly.points[a], poly.points[(a + 1) % n]).0;
            let db = crate::paint::closest_on_segment(q, poly.points[b], poly.points[(b + 1) % n]).0;
            da.total_cmp(&db)
        })
        .unwrap_or(0);
    poly.points.insert(k + 1, q);
    k + 1
}

/// Jak daleko od pomalowanego odcinka może leżeć szew obwodu zewnętrznego [mm]
/// (oś obwodu leży pół linii w głąb od powierzchni modelu).
const PAINT_TOL_MM: f64 = 1.0;

/// Szew obwodu zewnętrznego z malowania: punkt obwodu najbliższy pomalowanemu miejscu
/// (wstawiany jako nowy wierzchołek), spośród kilku – najbliższy szwowi wybranemu
/// zwykłym trybem. Bez wymuszenia: zwykły szew, ale poza miejscami zablokowanymi.
fn painted_seam(poly: &mut Polygon, pos: Point, seam: &mut SeamState, loop_no: usize) -> usize {
    use crate::paint::closest_on_segment;
    let tol2 = (scaled(PAINT_TOL_MM) as f64).powi(2);
    let n = poly.points.len();
    let default = seam_index(poly, pos, seam, loop_no);
    let reference = poly.points[default];
    let mut best: Option<(i128, usize, Point)> = None;
    // Punkty pomalowanych odcinków co ~1 mm (długie odcinki dużych trójkątów).
    let step = scaled(1.0) as f64;
    let samples = seam.enforce.iter().flat_map(|&(a, b)| {
        let k = ((a.distance_to(b) / step).ceil() as usize).clamp(1, 64);
        (0..=k).map(move |i| {
            let t = i as f64 / k as f64;
            Point::new(a.x + ((b.x - a.x) as f64 * t) as i64, a.y + ((b.y - a.y) as f64 * t) as i64)
        })
    });
    for m in samples {
        let near = (0..n)
            .map(|k| {
                let (d, q) = closest_on_segment(m, poly.points[k], poly.points[(k + 1) % n]);
                (d, k, q)
            })
            .min_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((_, k, q)) = near.filter(|x| x.0 <= tol2) {
            let r = dist2(q, reference);
            if best.is_none_or(|b| r < b.0) {
                best = Some((r, k, q));
            }
        }
    }
    if let Some((_, k, q)) = best {
        let next = (k + 1) % n;
        if q == poly.points[k] {
            return k;
        }
        if q == poly.points[next] {
            return next;
        }
        poly.points.insert(k + 1, q);
        return k + 1;
    }
    if seam.block.is_empty() {
        return default;
    }
    let blocked = |p: Point| seam.block.iter().any(|&(a, b)| closest_on_segment(p, a, b).0 <= tol2);
    if !blocked(poly.points[default]) {
        return default;
    }
    (0..n).filter(|&i| !blocked(poly.points[i])).min_by_key(|&i| dist2(poly.points[i], reference)).unwrap_or(default)
}

fn dist2(a: Point, b: Point) -> i128 {
    let dx = (a.x - b.x) as i128;
    let dy = (a.y - b.y) as i128;
    dx * dx + dy * dy
}

fn nearest_index(points: &[Point], to: Point) -> usize {
    (0..points.len()).min_by_key(|&i| dist2(points[i], to)).unwrap_or(0)
}

fn seam_index(poly: &Polygon, pos: Point, seam: &mut SeamState, loop_no: usize) -> usize {
    let pts = &poly.points;
    let rear = || (0..pts.len()).max_by_key(|&i| (pts[i].y, -pts[i].x)).unwrap_or(0);
    match seam.mode {
        Seam::Nearest => nearest_index(pts, pos),
        Seam::Rear => rear(),
        Seam::Random => {
            // Deterministyczny „losowy” wybór – ten sam plik daje ten sam G-code.
            let mut h =
                (seam.layer as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (loop_no as u64).wrapping_mul(0xC2B2_AE3D);
            h ^= h >> 29;
            (h as usize) % pts.len().max(1)
        }
        Seam::Aligned => match seam.previous {
            Some(prev) => nearest_index(pts, prev),
            None => rear(),
        },
    }
}

fn push_loop(out: &mut Vec<ExtrusionPath>, role: Role, width: f64, height: f64, poly: &Polygon, start: usize) {
    let mut pts = poly.points.clone();
    pts.rotate_left(start);
    out.push(ExtrusionPath::new(role, pts, true, width, height));
}

/// Numer rzędu (linii skanowania) każdego odcinka, gdy wszystkie są prostymi równoległymi
/// odcinkami; `None` dla krzywych (gyroid, plaster miodu).
fn scan_rows(lines: &[Polyline], width: f64) -> Option<Vec<usize>> {
    if lines.is_empty() || lines.iter().any(|l| l.points.len() != 2) {
        return None;
    }
    let longest = lines.iter().max_by_key(|l| dist2(l.points[0], l.points[1]))?;
    let (dx, dy) =
        ((longest.points[1].x - longest.points[0].x) as f64, (longest.points[1].y - longest.points[0].y) as f64);
    let len = dx.hypot(dy);
    if len == 0.0 {
        return None;
    }
    let (nx, ny) = (-dy / len, dx / len);
    // Wszystkie odcinki równoległe (inaczej to nie jest jedna rodzina linii).
    if lines.iter().any(|l| {
        let (ex, ey) = ((l.points[1].x - l.points[0].x) as f64, (l.points[1].y - l.points[0].y) as f64);
        (ex * nx + ey * ny).abs() > 0.05 * ex.hypot(ey) + 10.0
    }) {
        return None;
    }
    let key: Vec<f64> = lines
        .iter()
        .map(|l| ((l.points[0].x + l.points[1].x) as f64 * nx + (l.points[0].y + l.points[1].y) as f64 * ny) / 2.0)
        .collect();
    let mut idx: Vec<usize> = (0..lines.len()).collect();
    idx.sort_by(|&a, &b| key[a].total_cmp(&key[b]));
    let tol = scaled(width) as f64 * 0.3;
    let mut rows = vec![0; lines.len()];
    let mut row = 0;
    for w in 0..idx.len() {
        if w > 0 && key[idx[w]] - key[idx[w - 1]] > tol {
            row += 1;
        }
        rows[idx[w]] = row;
    }
    Some(rows)
}

/// Kolejność monotoniczna: od skrajnego rzędu przy bieżącej pozycji rząd po rzędzie do końca.
/// Gdy kolejny rząd jest rozcięty (dziura), idziemy dalej jedną stroną, a pozostałe kawałki
/// drukujemy potem tak samo – zawsze od najniższego niedrukowanego rzędu.
fn monotonic_order(lines: &[Polyline], rows: &[usize], from: Point) -> Vec<(usize, bool)> {
    let n_rows = rows.iter().max().map_or(0, |m| m + 1);
    let end_dist = |j: usize, p: Point| {
        let a = dist2(lines[j].points[0], p);
        let b = dist2(lines[j].points[1], p);
        if b < a { (true, b) } else { (false, a) }
    };
    // Kierunek: od tego skrajnego rzędu, którego koniec jest bliżej.
    let nearest_in = |r: usize| (0..lines.len()).filter(|&j| rows[j] == r).map(|j| end_dist(j, from).1).min();
    let reverse = match (nearest_in(0), nearest_in(n_rows - 1)) {
        (Some(a), Some(b)) => b < a,
        _ => false,
    };
    let row_of = |j: usize| if reverse { n_rows - 1 - rows[j] } else { rows[j] };
    let mut by_row: Vec<Vec<usize>> = vec![Vec::new(); n_rows];
    for j in 0..lines.len() {
        by_row[row_of(j)].push(j);
    }
    let mut done = vec![false; lines.len()];
    // Kawałek gotowy do druku: wszystkie nachodzące na niego kawałki rzędu niżej są już wydrukowane
    // (każda linia kładzie się obok gotowej sąsiadki z tej samej strony – równa powierzchnia).
    let ready = |j: usize, r: usize, done: &[bool]| {
        r == 0 || by_row[r - 1].iter().all(|&k| done[k] || !overlaps(&lines[k], &lines[j]))
    };
    let mut order = Vec::with_capacity(lines.len());
    let mut pos = from;
    while order.len() < lines.len() {
        // Początek pasa: najniższy rząd z gotowym kawałkiem, w nim najbliższy.
        let (mut r, mut cur) = (0..n_rows)
            .find_map(|r| {
                by_row[r]
                    .iter()
                    .copied()
                    .filter(|&j| !done[j] && ready(j, r, &done))
                    .min_by_key(|&j| end_dist(j, pos).1)
                    .map(|j| (r, j))
            })
            .unwrap();
        loop {
            let (rev, _) = end_dist(cur, pos);
            done[cur] = true;
            order.push((cur, rev));
            pos = if rev { lines[cur].points[0] } else { lines[cur].points[1] };
            // Następny rząd: kawałek nachodzący na bieżący (najbliższy koniec).
            if r + 1 >= n_rows {
                break;
            }
            let next = by_row[r + 1]
                .iter()
                .copied()
                .filter(|&j| !done[j] && overlaps(&lines[j], &lines[cur]) && ready(j, r + 1, &done))
                .min_by_key(|&j| end_dist(j, pos).1);
            match next {
                Some(j) => {
                    cur = j;
                    r += 1;
                }
                None => break,
            }
        }
    }
    order
}

/// Rzuty dwóch równoległych odcinków na ich kierunek zachodzą na siebie.
fn overlaps(a: &Polyline, b: &Polyline) -> bool {
    let (dx, dy) = ((b.points[1].x - b.points[0].x) as f64, (b.points[1].y - b.points[0].y) as f64);
    let proj = |p: Point| p.x as f64 * dx + p.y as f64 * dy;
    let (a0, a1) = (proj(a.points[0]), proj(a.points[1]));
    let (b0, b1) = (proj(b.points[0]), proj(b.points[1]));
    a0.min(a1) <= b0.max(b1) && b0.min(b1) <= a0.max(a1)
}

/// Kolejność zachłanna (najbliższy koniec): rzadkie wypełnienie i linie krzywe. Końce linii
/// w siatce kubełkowej – szukanie najbliższego przegląda tylko komórki wokół pozycji
/// (pierścieniami, aż dalsze nie mogą być bliżej). Wynik jak przy przeglądaniu wszystkich:
/// najbliższy koniec, przy równych odległościach linia o mniejszym numerze, początek przed końcem.
fn greedy_order(lines: &[Polyline], from: Point) -> Vec<(usize, bool)> {
    let n = lines.len();
    if n == 0 {
        return Vec::new();
    }
    let end = |id: usize| if id % 2 == 0 { lines[id / 2].points[0] } else { *lines[id / 2].points.last().unwrap() };
    let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for id in 0..2 * n {
        let p = end(id);
        (x0, y0, x1, y1) = (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y));
    }
    // Około jeden koniec na komórkę.
    let side = ((2 * n) as f64).sqrt().ceil() as i64;
    let cell = ((x1 - x0).max(y1 - y0) / side + 1).max(1);
    let (nx, ny) = ((x1 - x0) / cell + 1, (y1 - y0) / cell + 1);
    let key = |p: Point| ((p.x - x0).div_euclid(cell), (p.y - y0).div_euclid(cell));
    let mut cells: Vec<Vec<u32>> = vec![Vec::new(); (nx * ny) as usize];
    for id in 0..2 * n {
        let (cx, cy) = key(end(id));
        cells[(cy * nx + cx) as usize].push(id as u32);
    }
    let mut order = Vec::with_capacity(n);
    let mut pos = from;
    for _ in 0..n {
        let (qx, qy) = key(pos);
        // Odległość (w komórkach) od komórki pozycji do siatki – wcześniejsze pierścienie są puste.
        let out = |q: i64, m: i64| if q < 0 { -q } else { (q - m + 1).max(0) };
        let mut r = out(qx, nx).max(out(qy, ny));
        let mut best: Option<(i128, u32)> = None;
        loop {
            // Komórki pierścienia r leżą co najmniej (r − 1) komórek od pozycji.
            if let Some((d, _)) = best
                && r >= 1
                && d < ((r - 1) as i128 * cell as i128).pow(2)
            {
                break;
            }
            let mut visit = |cx: i64, cy: i64| {
                if cx < 0 || cy < 0 || cx >= nx || cy >= ny {
                    return;
                }
                for &id in &cells[(cy * nx + cx) as usize] {
                    let d = dist2(end(id as usize), pos);
                    if best.is_none_or(|b| (d, id) < b) {
                        best = Some((d, id));
                    }
                }
            };
            if r == 0 {
                visit(qx, qy);
            } else {
                for cx in qx - r..=qx + r {
                    visit(cx, qy - r);
                    visit(cx, qy + r);
                }
                for cy in qy - r + 1..qy + r {
                    visit(qx - r, cy);
                    visit(qx + r, cy);
                }
            }
            if qx - r <= 0 && qy - r <= 0 && qx + r >= nx - 1 && qy + r >= ny - 1 {
                break;
            }
            r += 1;
        }
        let id = best.expect("niedrukowana linia").1 as usize;
        let j = id / 2;
        for e in [2 * j, 2 * j + 1] {
            let (cx, cy) = key(end(e));
            cells[(cy * nx + cx) as usize].retain(|&k| k as usize / 2 != j);
        }
        let rev = id % 2 == 1;
        order.push((j, rev));
        pos = if rev { lines[j].points[0] } else { *lines[j].points.last().unwrap() };
    }
    order
}

/// Pętle ściany zewnętrznej wyspy (stałej i zmiennej szerokości) – do przesuwania szwów ścian
/// wewnętrznych.
fn outer_loops(wall_groups: &[WallGroup], loops: &[(Role, f64, Vec<Polygon>)]) -> Vec<Polygon> {
    let mut out: Vec<Polygon> =
        loops.iter().filter(|l| l.0 == Role::OuterWall).flat_map(|l| l.2.iter().cloned()).collect();
    for g in wall_groups.iter().filter(|g| g.role == Role::OuterWall) {
        out.extend(g.loops.iter().cloned());
        out.extend(g.lines.iter().filter(|l| l.1).map(|l| Polygon::new(l.0.points.clone())));
    }
    out
}

/// Odległość punktu od najbliższej pętli (jednostki całkowite).
fn dist_to_loops(q: Point, loops: &[Polygon]) -> f64 {
    let mut best = f64::INFINITY;
    for l in loops {
        let n = l.points.len();
        for k in 0..n {
            best = best.min(seg_dist(q, l.points[k], l.points[(k + 1) % n]));
        }
    }
    best
}

/// Szew ściany wewnętrznej przesunięty w kierunku druku o jej odległość od ściany zewnętrznej,
/// co najmniej szerokość linii (Orca `staggered_inner_seams`, `SeamPlacer::place_seam`): szwy
/// kolejnych ścian układają się w zygzak. Wstawia punkt w pętlę i zwraca jego indeks
/// (`widths` – szerokości odcinków kończących się w punktach, wstawiane razem).
fn stagger_seam(
    poly: &mut Polygon,
    start: usize,
    width: f64,
    outer: &[Polygon],
    widths: Option<&mut Vec<f64>>,
) -> usize {
    let n = poly.points.len();
    if n < 3 {
        return start;
    }
    let total: f64 = (0..n).map(|k| poly.points[k].distance_to(poly.points[(k + 1) % n])).sum();
    if total <= 0.0 {
        return start;
    }
    let depth = dist_to_loops(poly.points[start], outer);
    let depth = if depth.is_finite() { depth.max(scaled(width) as f64) } else { scaled(width) as f64 };
    let mut left = depth % total;
    let mut k = start;
    loop {
        let (a, b) = (poly.points[k], poly.points[(k + 1) % n]);
        let l = a.distance_to(b);
        if l >= left {
            if l - left < 1.0 {
                return (k + 1) % n;
            }
            if left < 1.0 {
                return k;
            }
            let t = left / l;
            let q = Point::new(
                a.x + ((b.x - a.x) as f64 * t).round() as i64,
                a.y + ((b.y - a.y) as f64 * t).round() as i64,
            );
            poly.points.insert(k + 1, q);
            if let Some(w) = widths {
                let wk = w[(k + 1) % n];
                w.insert(k + 1, wk);
            }
            return k + 1;
        }
        left -= l;
        k = (k + 1) % n;
    }
}

/// Punkt pętli `pts` (zamkniętej, start = `pts[0]`) w odległości `d` od startu, do przodu
/// (kierunek druku) albo wstecz.
fn along_loop(pts: &[Point], d: f64, forward: bool) -> Point {
    let n = pts.len();
    let mut left = d;
    let mut cur = pts[0];
    for i in 1..=n {
        let next = if forward { pts[i % n] } else { pts[(n - i) % n] };
        let l = cur.distance_to(next);
        if l >= left && l > 0.0 {
            let t = left / l;
            return Point::new(
                cur.x + ((next.x - cur.x) as f64 * t).round() as i64,
                cur.y + ((next.y - cur.y) as f64 * t).round() as i64,
            );
        }
        left -= l;
        cur = next;
    }
    cur
}

/// Kąt od wektora `a` do `b` mierzony przeciwnie do ruchu wskazówek zegara, w [0, 2π).
fn ccw_angle(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 * b.1 - a.1 * b.0).atan2(a.0 * b.0 + a.1 * b.1).rem_euclid(std::f64::consts::TAU)
}

fn rotate_about(p: Point, c: Point, angle: f64) -> Point {
    let (dx, dy) = ((p.x - c.x) as f64, (p.y - c.y) as f64);
    let (s, co) = angle.sin_cos();
    Point::new(c.x + (dx * co - dy * s).round() as i64, c.y + (dx * s + dy * co).round() as i64)
}

/// Punkt w głąb materiału przy początku pętli: punkt pętli w odległości `d` (do przodu albo
/// wstecz) obrócony wokół początku o trzecią część kąta wierzchołka w stronę materiału – jak
/// `wipe_on_loops_destination` i dojazd `wipe_before_external_loop` w Orce (`GCode.cpp`).
fn inward_point(pts: &[Point], d: f64, sample: f64, forward: bool, material_left: bool) -> Option<Point> {
    let start = pts[0];
    let total: f64 = (0..pts.len()).map(|k| pts[k].distance_to(pts[(k + 1) % pts.len()])).sum();
    let sample = sample.min(total / 4.0);
    if sample <= 0.0 {
        return None;
    }
    let a = along_loop(pts, sample, true);
    let b = along_loop(pts, sample, false);
    if a == b || a == start || b == start {
        return None;
    }
    let v = |p: Point| ((p.x - start.x) as f64, (p.y - start.y) as f64);
    // Kąt wierzchołka po stronie materiału (od kierunku „do przodu” do „wstecz”).
    let alpha = if material_left { ccw_angle(v(a), v(b)) } else { ccw_angle(v(b), v(a)) };
    let third = alpha / 3.0;
    if !(0.01..std::f64::consts::TAU / 3.0 - 0.01).contains(&third) {
        return None;
    }
    let p = along_loop(pts, d.min(sample), forward);
    // Od kierunku do przodu obrót w stronę materiału, od kierunku wstecz – przeciwnie.
    let turn = if forward == material_left { third } else { -third };
    Some(rotate_about(p, start, turn))
}

/// Dojazd do początku i ruch po końcu ściany zewnętrznej (`pts[0]` = szew).
fn set_loop_moves(path: &mut ExtrusionPath, opts: LoopOpts) {
    if path.role != Role::OuterWall || path.points.len() < 3 {
        return;
    }
    if let Some(nozzle) = opts.approach {
        // Orca: odległość min(średnica dyszy, szerokość linii), wstecz wzdłuż pętli (tam, gdzie
        // pętla się kończy), obrót o 1/3 kąta wierzchołka do środka.
        let d = scaled(nozzle.min(path.width)) as f64;
        path.approach = inward_point(&path.points, d, d, false, opts.material_left);
    }
    if let Some(nozzle) = opts.exit {
        let d = scaled(nozzle) as f64;
        path.exit = inward_point(&path.points, 0.2 * d, d, true, opts.material_left);
    }
}

/// Szew i ścieżka pętli stałej szerokości (wspólne dla obwodów klasycznych i Arachne).
#[allow(clippy::too_many_arguments)]
fn emit_loop(
    out: &mut Vec<ExtrusionPath>,
    role: Role,
    width: f64,
    height: f64,
    mut poly: Polygon,
    pos: &mut Point,
    seam: &mut SeamState,
    loop_no: &mut usize,
    opts: LoopOpts,
    outer: &[Polygon],
) {
    if poly.points.len() < 3 {
        return;
    }
    let mut start = if role == Role::OuterWall && (!seam.enforce.is_empty() || !seam.block.is_empty()) {
        painted_seam(&mut poly, *pos, seam, *loop_no)
    } else {
        let i = seam_index(&poly, *pos, seam, *loop_no);
        if matches!(role, Role::OuterWall | Role::InnerWall) { supported_seam(&mut poly, i, seam, width) } else { i }
    };
    if role == Role::InnerWall && opts.stagger {
        start = stagger_seam(&mut poly, start, width, outer, None);
    }
    *loop_no += 1;
    if role == Role::OuterWall {
        seam.current = Some(poly.points[start]);
    }
    push_loop(out, role, width, height, &poly, start);
    if let Some(last) = out.last_mut() {
        set_loop_moves(last, opts);
    }
    *pos = poly.points[start];
}

/// Obwody Arachne jednej głębokości: pętle i linie od najbliższej. Pętla o zmiennej szerokości
/// zaczyna się w szwie i zostaje jedną ścieżką zamkniętą z szerokościami odcinków.
#[allow(clippy::too_many_arguments)]
fn order_wall_group(
    out: &mut Vec<ExtrusionPath>,
    g: WallGroup,
    height: f64,
    pos: &mut Point,
    seam: &mut SeamState,
    loop_no: &mut usize,
    anchor_below: &[ExPolygon],
    opts: LoopOpts,
    outer: &[Polygon],
) {
    enum Todo {
        Loop(Polygon),
        Line(VarLine, bool),
        /// Linia otwarta z ustalonym kierunkiem (początek podparty, koniec w powietrzu).
        Anchored(VarLine),
    }
    let role = g.role;
    let mut todo: Vec<Todo> = g.loops.into_iter().map(Todo::Loop).collect();
    todo.extend(g.lines.into_iter().filter(|l| l.0.points.len() >= 2).map(|(mut l, c)| {
        match if c { None } else { anchored_direction(&l.points, anchor_below) } {
            Some(rev) => {
                if rev {
                    l.points.reverse();
                    l.widths.reverse();
                }
                Todo::Anchored(l)
            }
            None => Todo::Line(l, c),
        }
    }));
    while !todo.is_empty() {
        let near = |t: &Todo| match t {
            Todo::Loop(p) => p.points.iter().map(|q| dist2(*q, *pos)).min().unwrap_or(i128::MAX),
            Todo::Line(l, true) => l.points.iter().map(|q| dist2(*q, *pos)).min().unwrap_or(i128::MAX),
            Todo::Line(l, false) => dist2(l.points[0], *pos).min(dist2(*l.points.last().unwrap(), *pos)),
            Todo::Anchored(l) => dist2(l.points[0], *pos),
        };
        let j = (0..todo.len()).min_by_key(|&j| near(&todo[j])).unwrap();
        match todo.swap_remove(j) {
            Todo::Loop(poly) => emit_loop(out, role, g.width, height, poly, pos, seam, loop_no, opts, outer),
            Todo::Line(l, true) => {
                let (lo, hi) = l.widths.iter().fold((f64::MAX, f64::MIN), |a, &w| (a.0.min(w), a.1.max(w)));
                if hi - lo <= crate::arachne::CONSTANT_WIDTH_TOL {
                    let mut pts = l.points;
                    pts.dedup();
                    emit_loop(out, role, (lo + hi) / 2.0, height, Polygon::new(pts), pos, seam, loop_no, opts, outer);
                    continue;
                }
                let mut poly = Polygon::new(l.points.clone());
                let mut widths = l.widths;
                if poly.points.len() < 3 {
                    continue;
                }
                let n0 = poly.points.len();
                let start = if role == Role::OuterWall && (!seam.enforce.is_empty() || !seam.block.is_empty()) {
                    painted_seam(&mut poly, *pos, seam, *loop_no)
                } else {
                    let i = seam_index(&poly, *pos, seam, *loop_no);
                    supported_seam(&mut poly, i, seam, g.width)
                };
                if poly.points.len() > n0 {
                    // Szew wstawiony w odcinek – szerokość jak na początku odcinka.
                    widths.insert(start, widths[start - 1]);
                }
                let start = if role == Role::InnerWall && opts.stagger {
                    stagger_seam(&mut poly, start, g.width, outer, Some(&mut widths))
                } else {
                    start
                };
                *loop_no += 1;
                if role == Role::OuterWall {
                    seam.current = Some(poly.points[start]);
                }
                let mut pts = poly.points;
                pts.rotate_left(start);
                widths.rotate_left(start);
                *pos = pts[0];
                // Jedna ścieżka zamknięta z szerokościami odcinków (szew szalowy, odwracanie
                // nawisów); na ścieżki stałej szerokości dzieli ją `toolpath::split_var_widths`.
                let n = pts.len();
                let seg_w: Vec<f64> = (0..n).map(|i| (widths[(i + n - 1) % n] + widths[i]) / 2.0).collect();
                let (mut sw, mut sl) = (0.0, 0.0);
                for i in 0..n {
                    let l = pts[(i + n - 1) % n].distance_to(pts[i]);
                    sw += seg_w[i] * l;
                    sl += l;
                }
                let mean = if sl > 0.0 { sw / sl } else { (lo + hi) / 2.0 };
                let mut path = ExtrusionPath::new(role, pts, true, mean, height);
                path.widths = seg_w;
                set_loop_moves(&mut path, opts);
                out.push(path);
            }
            Todo::Anchored(l) => {
                *pos = *l.points.last().unwrap();
                for (points, width) in medial::width_runs(&l, 0.025) {
                    out.push(ExtrusionPath::new(role, points, false, width, height));
                }
            }
            Todo::Line(mut l, false) => {
                if dist2(*l.points.last().unwrap(), *pos) < dist2(l.points[0], *pos) {
                    l.points.reverse();
                    l.widths.reverse();
                }
                *pos = *l.points.last().unwrap();
                for (points, width) in medial::width_runs(&l, 0.025) {
                    out.push(ExtrusionPath::new(role, points, false, width, height));
                }
            }
        }
    }
}

/// Linie wypełnienia w kolejności skanowania (zygzak z łącznikami wzdłuż brzegu).
fn emit_line_groups(out: &mut Vec<ExtrusionPath>, groups: Vec<LineGroup>, height: f64, pos: &mut Point) {
    for LineGroup { role, width, lines, link_area, max_link_mm, monotonic, edges } in groups {
        // Linie łączymy odcinkiem wzdłuż krawędzi (zygzak) – bez szczelin przy obwodzie
        // i bez retrakcji; dalsze przerwy to przejazdy jałowe.
        let max_link = dist2(Point::new(0, 0), Point::new(scaled(max_link_mm), 0));
        let todo: Vec<Polyline> = lines.into_iter().filter(|l| l.points.len() >= 2).collect();
        let order = match monotonic.then(|| scan_rows(&todo, width)).flatten() {
            Some(rows) => monotonic_order(&todo, &rows, *pos),
            None => greedy_order(&todo, *pos),
        };
        // Indeksy brzegu i końców linii – dopiero przy pierwszym łączniku wzdłuż brzegu.
        let mut index: Option<(EdgeIndex, EndIndex)> = None;
        let mut prev: Option<(usize, usize)> = None;
        for (j, rev) in order {
            let mut l = todo[j].clone();
            if rev {
                l.reverse();
            }
            let start = l.points[0];
            let prev_end = prev.map(|p| p.0);
            let near = max_link_mm > 0.0 && prev_end.is_some() && dist2(start, *pos) <= max_link;
            let link = if near && link_inside(*pos, start, &link_area, width) {
                Some(Vec::new())
            } else if near && !edges.is_empty() {
                let (edge_idx, ends) = index.get_or_insert_with(|| (EdgeIndex::new(&edges), EndIndex::new(&todo)));
                let prev_line = prev.map_or(j, |p| p.1);
                // Łącznik nie może przejść przez koniec innej linii: po wydrukowanej
                // przeszedłby drugi raz, a niewydrukowana zaczęłaby się na nim.
                edge_path(*pos, start, edge_idx, scaled(max_link_mm) as f64)
                    .filter(|c| !ends.passes_end(c, [prev_line, j], scaled(0.02) as f64))
                    .map(|c| simplify_link(&c))
            } else {
                None
            };
            *pos = *l.points.last().unwrap();
            match (prev_end, link) {
                (Some(k), Some(via)) => {
                    out[k].points.extend(via);
                    out[k].points.extend(l.points);
                    prev = Some((k, j));
                }
                _ => {
                    out.push(ExtrusionPath::new(role, l.points, false, width, height));
                    prev = Some((out.len() - 1, j));
                }
            }
        }
    }
}

/// Linie bez wymaganej kolejności – od najbliższego końca.
fn emit_free_lines(out: &mut Vec<ExtrusionPath>, lines: Vec<(Role, f64, Vec<Polyline>)>, height: f64, pos: &mut Point) {
    for (role, width, lines) in lines {
        let mut todo = lines;
        while !todo.is_empty() {
            let (j, rev) = (0..todo.len())
                .map(|j| {
                    let a = dist2(todo[j].points[0], *pos);
                    let b = dist2(*todo[j].points.last().unwrap(), *pos);
                    if b < a { (j, true, b) } else { (j, false, a) }
                })
                .min_by_key(|t| t.2)
                .map(|t| (t.0, t.1))
                .unwrap();
            let mut l = todo.swap_remove(j);
            if rev {
                l.reverse();
            }
            *pos = *l.points.last().unwrap();
            out.push(ExtrusionPath::new(role, l.points, false, width, height));
        }
    }
}

/// Ustala kolejność: wyspy od najbliższej, w wyspie pętle → linie uporządkowane → pozostałe.
pub fn order_layer(
    islands: Vec<IslandPlan>,
    pre: Vec<ExtrusionPath>,
    height: f64,
    pos: &mut Point,
    seam: &mut SeamState,
    travel: crate::travel::TravelOpts,
) -> Vec<ExtrusionPath> {
    let mut out = pre;
    if let Some(last) = out.last() {
        *pos = last.end();
    }
    let mut remaining = islands;
    let mut loop_no = 0;
    while !remaining.is_empty() {
        let i = (0..remaining.len()).min_by_key(|&i| dist2(remaining[i].anchor, *pos)).unwrap();
        let island = remaining.swap_remove(i);
        let first_path = out.len();
        let entry = *pos;
        let area = island.travel;
        let flow = island.flow;
        let group = island.group;
        let height = island.height.unwrap_or(height);

        let opts = island.loop_opts;
        let outer = if opts.stagger { outer_loops(&island.wall_groups, &island.loops) } else { Vec::new() };
        // Prasowanie zawsze na końcu wyspy; reszta wypełnienia przed albo po ścianach.
        let (ironing, fills): (Vec<LineGroup>, Vec<LineGroup>) =
            island.ordered_lines.into_iter().partition(|g| g.role == Role::Ironing);
        let (free_ironing, free): (Vec<_>, Vec<_>) = island.free_lines.into_iter().partition(|l| l.0 == Role::Ironing);
        let anchor_below = island.anchor_below;
        let (wall_groups, loops, chains, var_lines) =
            (island.wall_groups, island.loops, island.chains, island.var_lines);
        let infill_first = island.infill_first;
        let mut fills = Some((fills, free));
        if infill_first && let Some((f, fr)) = fills.take() {
            emit_line_groups(&mut out, f, height, pos);
            emit_free_lines(&mut out, fr, height, pos);
        }
        for g in wall_groups {
            order_wall_group(&mut out, g, height, pos, seam, &mut loop_no, &anchor_below, opts, &outer);
        }

        for (role, width, loops) in loops {
            let mut todo = loops;
            while !todo.is_empty() {
                let j = (0..todo.len())
                    .min_by_key(|&j| todo[j].points.iter().map(|p| dist2(*p, *pos)).min().unwrap_or(i128::MAX))
                    .unwrap();
                let poly = todo.swap_remove(j);
                emit_loop(&mut out, role, width, height, poly, pos, seam, &mut loop_no, opts, &outer);
            }
        }

        for (role, width, lines) in chains {
            for mut l in lines.into_iter().filter(|l| l.points.len() >= 2) {
                if dist2(*l.points.last().unwrap(), *pos) < dist2(l.points[0], *pos) {
                    l.reverse();
                }
                *pos = *l.points.last().unwrap();
                out.push(ExtrusionPath::new(role, l.points, false, width, height));
            }
        }

        for (role, lines) in var_lines {
            let mut todo = lines;
            let mut fixed: Vec<Option<bool>> =
                todo.iter().map(|l| anchored_direction(&l.points, &anchor_below)).collect();
            while !todo.is_empty() {
                let (j, rev) = nearest_line(todo.iter().map(|l| l.points.as_slice()), &fixed, *pos).unwrap();
                fixed.swap_remove(j);
                let mut l = todo.swap_remove(j);
                if rev {
                    l.points.reverse();
                    l.widths.reverse();
                }
                *pos = *l.points.last().unwrap();
                // Odcinki o zbliżonej szerokości jako jedna ścieżka; kolejne stykają się końcami.
                for (points, width) in medial::width_runs(&l, 0.025) {
                    out.push(ExtrusionPath::new(role, points, false, width, height));
                }
            }
        }

        if let Some((f, fr)) = fills.take() {
            emit_line_groups(&mut out, f, height, pos);
            emit_free_lines(&mut out, fr, height, pos);
        }
        emit_line_groups(&mut out, ironing, height, pos);
        emit_free_lines(&mut out, free_ironing, height, pos);
        // Mosty grube: linia okrągła o średnicy dyszy (wysokość = szerokość).
        for p in out[first_path..].iter_mut() {
            match (p.role, island.thick_bridge, island.thick_internal_bridge) {
                (Role::BridgeInfill, Some(d), _) | (Role::InternalBridgeInfill, _, Some(d)) => p.height = d,
                _ => {}
            }
        }
        if let Some(f) = flow {
            out[first_path..].iter_mut().for_each(|p| p.flow = f);
        }
        if let Some(f) = island.ironing_flow {
            out[first_path..].iter_mut().filter(|p| p.role == Role::Ironing).for_each(|p| p.flow *= f);
        }
        out[first_path..].iter_mut().for_each(|p| p.group = group);
        if let Some(area) = &area
            && (travel.reduce_retraction || travel.avoid_walls)
        {
            crate::travel::plan_travels(&mut out[first_path..], entry, area, travel);
        }
    }
    out
}

#[cfg(test)]
mod monotonic_tests {
    use super::*;

    #[test]
    fn inward_point_and_staggered_seam() {
        let mm = Point::from_mm;
        // Kontur CCW: materiał po lewej (w środku kwadratu).
        let square = vec![mm(0.0, 0.0), mm(10.0, 0.0), mm(10.0, 10.0), mm(0.0, 10.0)];
        let p = inward_point(&square, scaled(0.4) as f64, scaled(0.4) as f64, false, true).unwrap();
        assert!(p.x > 0 && p.y > 0, "{p:?}");
        let q = inward_point(&square, scaled(0.08) as f64, scaled(0.4) as f64, true, true).unwrap();
        assert!(q.x > 0 && q.y > 0, "{q:?}");
        // Szew ściany wewnętrznej przesunięty o odległość od ściany zewnętrznej (≥ szerokość).
        let outer = vec![Polygon::new(vec![mm(-1.0, -1.0), mm(11.0, -1.0), mm(11.0, 11.0), mm(-1.0, 11.0)])];
        let mut inner = Polygon::new(square.clone());
        let i = stagger_seam(&mut inner, 1, 0.4, &outer, None);
        assert_eq!(inner.points[i], mm(10.0, 1.0));
    }

    fn square_edges() -> Vec<Polygon> {
        let mm = Point::from_mm;
        vec![Polygon::new(vec![mm(0.0, 0.0), mm(10.0, 0.0), mm(10.0, 10.0), mm(0.0, 10.0)])]
    }

    #[test]
    fn edge_link_follows_boundary_around_corner() {
        let e = square_edges();
        let mm = Point::from_mm;
        // Końce linii na sąsiednich bokach przy narożniku (10, 0): łącznik przez narożnik.
        let via = edge_link(mm(8.0, 0.0), mm(10.0, 3.0), &e, scaled(6.0) as f64).unwrap();
        assert_eq!(via, vec![mm(10.0, 0.0)]);
        // W drugą stronę też krótszą drogą.
        let via = edge_link(mm(10.0, 3.0), mm(8.0, 0.0), &e, scaled(6.0) as f64).unwrap();
        assert_eq!(via, vec![mm(10.0, 0.0)]);
        // Ten sam bok: bez wierzchołków pośrednich.
        assert_eq!(edge_link(mm(2.0, 0.0), mm(5.0, 0.0), &e, scaled(6.0) as f64), Some(vec![]));
        // Za daleko po brzegu albo punkt poza brzegiem – brak łącznika.
        assert_eq!(edge_link(mm(2.0, 0.0), mm(10.0, 8.0), &e, scaled(6.0) as f64), None);
        assert_eq!(edge_link(mm(2.0, 1.0), mm(5.0, 0.0), &e, scaled(6.0) as f64), None);
    }

    #[test]
    fn edge_link_skips_tiny_boundary_steps() {
        // Brzeg z mikroschodkami 0,01 mm: łącznik bez nich (uproszczony).
        let mm = Point::from_mm;
        let mut pts = vec![mm(0.0, 0.0)];
        for k in 1..100 {
            let x = k as f64 * 0.1;
            pts.push(mm(x, if k % 2 == 0 { 0.0 } else { 0.01 }));
        }
        pts.extend([mm(10.0, 0.0), mm(10.0, 10.0), mm(0.0, 10.0)]);
        let e = vec![Polygon::new(pts)];
        let via = edge_link(mm(1.0, 0.0), mm(10.0, 2.0), &e, scaled(15.0) as f64).unwrap();
        assert_eq!(via, vec![mm(10.0, 0.0)]);
    }

    fn seg(x0: f64, x1: f64, y: f64) -> Polyline {
        Polyline::new(vec![Point::from_mm(x0, y), Point::from_mm(x1, y)])
    }

    /// Poziome rzędy co 0,5 mm; w rzędach 4–7 dziura dzieli linię na lewą i prawą część.
    #[test]
    fn rows_in_order_and_neighbour_below_always_done() {
        let mut lines = Vec::new();
        for r in 0..12 {
            let y = r as f64 * 0.5;
            if (4..8).contains(&r) {
                lines.push(seg(0.0, 4.0, y));
                lines.push(seg(6.0, 10.0, y));
            } else {
                lines.push(seg(0.0, 10.0, y));
            }
        }
        let rows = scan_rows(&lines, 0.45).unwrap();
        assert_eq!(rows.iter().max(), Some(&11));
        // Start przy rogu (0, 0).
        let order = monotonic_order(&lines, &rows, Point::from_mm(-1.0, -1.0));
        assert_eq!(order.len(), lines.len());
        assert_eq!(rows[order[0].0], 0, "start od skrajnego rzędu przy pozycji");
        let mut done = vec![false; lines.len()];
        for &(j, _) in &order {
            if rows[j] > 0 {
                for k in 0..lines.len() {
                    if rows[k] + 1 == rows[j] && overlaps(&lines[k], &lines[j]) {
                        assert!(done[k], "linia {j} przed sąsiadką z rzędu niżej {k}");
                    }
                }
            }
            done[j] = true;
        }
        // Start od drugiej strony – rzędy od góry.
        let order = monotonic_order(&lines, &rows, Point::from_mm(11.0, 7.0));
        assert_eq!(rows[order[0].0], 11);
    }

    /// Kolejność zachłanna przeglądająca wszystkie linie (wzorzec dla wersji z siatką).
    fn greedy_brute(lines: &[Polyline], from: Point) -> Vec<(usize, bool)> {
        let mut done = vec![false; lines.len()];
        let mut order = Vec::new();
        let mut pos = from;
        for _ in 0..lines.len() {
            let (j, rev, _) = (0..lines.len())
                .filter(|&j| !done[j])
                .map(|j| {
                    let a = dist2(lines[j].points[0], pos);
                    let b = dist2(*lines[j].points.last().unwrap(), pos);
                    if b < a { (j, true, b) } else { (j, false, a) }
                })
                .min_by_key(|t| t.2)
                .unwrap();
            done[j] = true;
            order.push((j, rev));
            pos = if rev { lines[j].points[0] } else { *lines[j].points.last().unwrap() };
        }
        order
    }

    fn pseudo_random_lines(n: usize, seed: u64) -> Vec<Polyline> {
        let mut h = seed;
        let mut next = || {
            h ^= h << 13;
            h ^= h >> 7;
            h ^= h << 17;
            (h % 40_000) as f64 / 100.0
        };
        (0..n)
            .map(|k| {
                // Co któraś linia na siatce 1 mm – remisy odległości.
                let (x0, y0) = if k % 7 == 0 { (next().floor(), next().floor()) } else { (next(), next()) };
                Polyline::new(vec![Point::from_mm(x0, y0), Point::from_mm(x0 + next() / 40.0, y0 + next() / 40.0)])
            })
            .collect()
    }

    #[test]
    fn greedy_grid_matches_full_scan() {
        for (n, seed) in [(1, 1), (2, 2), (17, 3), (300, 4), (1000, 5)] {
            let lines = pseudo_random_lines(n, seed);
            for from in [Point::from_mm(-50.0, -50.0), Point::from_mm(200.0, 200.0), Point::from_mm(1000.0, 3.0)] {
                assert_eq!(greedy_order(&lines, from), greedy_brute(&lines, from), "n = {n}");
            }
        }
        // Wszystkie końce w jednym punkcie.
        let same = vec![seg(1.0, 1.0, 1.0); 5];
        assert_eq!(greedy_order(&same, Point::from_mm(0.0, 0.0)), greedy_brute(&same, Point::from_mm(0.0, 0.0)));
    }

    #[test]
    fn greedy_order_of_many_lines_is_fast() {
        // Rzadkie wypełnienie dużej warstwy: ~5000 odcinków w rzędach.
        let lines: Vec<Polyline> =
            (0..5000).map(|k| seg((k % 7) as f64 * 30.0, (k % 7) as f64 * 30.0 + 25.0, (k / 7) as f64 * 0.5)).collect();
        let t = std::time::Instant::now();
        let order = greedy_order(&lines, Point::from_mm(0.0, 0.0));
        assert_eq!(order.len(), lines.len());
        assert!(t.elapsed().as_millis() < 500, "{:?}", t.elapsed());
    }

    #[test]
    fn edge_link_does_not_pass_other_line_ends() {
        // Kwadrat 10 × 10, rzędy co 2 mm przycięte do brzegu; z końca rzędu 0 do końca rzędu 2
        // droga po brzegu mija koniec rzędu 1 – łącznik byłby po nim drugi raz.
        let e = square_edges();
        let lines: Vec<Polyline> = (0..5).map(|r| seg(0.0, 10.0, 1.0 + 2.0 * r as f64)).collect();
        let index = EdgeIndex::new(&e);
        let ends = EndIndex::new(&lines);
        let tol = scaled(0.02) as f64;
        let mm = Point::from_mm;
        let skip_row = edge_path(mm(10.0, 1.0), mm(10.0, 5.0), &index, scaled(10.0) as f64).unwrap();
        assert!(ends.passes_end(&skip_row, [0, 2], tol));
        let next_row = edge_path(mm(10.0, 1.0), mm(10.0, 3.0), &index, scaled(10.0) as f64).unwrap();
        assert!(!ends.passes_end(&next_row, [0, 1], tol));
    }

    #[test]
    fn connector_skips_row_only_without_passing_its_end() {
        // Kwadrat z wcięciem po prawej (y 2,5–3,5 do x = 6): rząd y = 3 kończy się w wcięciu.
        // Z końca rzędu y = 1 najbliższy jest koniec rzędu y = 5; droga po brzegu do niego mija
        // koniec rzędu y = 3 – zamiast łącznika przejazd.
        let mm = Point::from_mm;
        let edge = Polygon::new(vec![
            mm(0.0, 0.0),
            mm(10.0, 0.0),
            mm(10.0, 2.5),
            mm(6.0, 2.5),
            mm(6.0, 3.5),
            mm(10.0, 3.5),
            mm(10.0, 10.0),
            mm(0.0, 10.0),
        ]);
        let lines = vec![seg(0.0, 10.0, 1.0), seg(0.0, 6.0, 3.0), seg(10.0, 0.0, 5.0)];
        let group = LineGroup {
            role: Role::SparseInfill,
            width: 0.45,
            lines,
            link_area: Vec::new(),
            max_link_mm: 15.0,
            monotonic: false,
            edges: vec![edge],
        };
        let plan = IslandPlan { ordered_lines: vec![group], ..Default::default() };
        let mut pos = mm(-1.0, 1.0);
        let out = order_layer(vec![plan], Vec::new(), 0.2, &mut pos, &mut SeamState::default(), Default::default());
        // Łącznik przez wcięcie (narożnik 6; 2,5) mijałby koniec rzędu y = 3.
        assert!(
            out.iter().all(|p| !p.points.contains(&mm(6.0, 2.5))),
            "{:?}",
            out.iter().map(|p| &p.points).collect::<Vec<_>>()
        );
        // Pozostałe rzędy nadal łączone (y = 5 z y = 3 wzdłuż lewego boku).
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn curved_lines_are_not_monotonic() {
        let l = Polyline::new(vec![Point::from_mm(0.0, 0.0), Point::from_mm(1.0, 1.0), Point::from_mm(2.0, 0.0)]);
        assert!(scan_rows(&[l], 0.45).is_none());
    }

    #[test]
    fn hanging_single_lines_start_at_the_supported_end() {
        let p = |x: f64, y: f64| Point::from_mm(x, y);
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| ExPolygon {
            contour: Polygon::new(vec![p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)]),
            holes: vec![],
        };
        // Szczelina i otwarta linia Arachne od podparcia (x < 10) w powietrze; dysza przy końcu
        // w powietrzu.
        let gap = VarLine { points: vec![p(5.0, 5.0), p(13.0, 5.0)], widths: vec![0.3, 0.3] };
        let arachne = VarLine { points: vec![p(13.0, 7.0), p(5.0, 7.0)], widths: vec![0.4, 0.4] };
        let run = |anchored: bool| {
            let plan = IslandPlan {
                var_lines: vec![(Role::GapFill, vec![gap.clone()])],
                wall_groups: vec![WallGroup {
                    role: Role::OuterWall,
                    width: 0.4,
                    loops: vec![],
                    lines: vec![(arachne.clone(), false)],
                }],
                anchor_below: if anchored { vec![rect(0.0, 0.0, 10.0, 10.0)] } else { Vec::new() },
                ..Default::default()
            };
            let mut seam = SeamState::default();
            let mut pos = p(14.0, 6.0);
            order_layer(vec![plan], Vec::new(), 0.2, &mut pos, &mut seam, Default::default())
        };
        let fixed = run(true);
        assert_eq!(fixed.len(), 2);
        assert!(fixed.iter().all(|q| q.first().x == p(5.0, 0.0).x), "{fixed:?}");
        // Bez ustalonego kierunku – od bliższego końca (linia Arachne od końca w powietrzu).
        let free = run(false);
        assert_eq!(free[0].first(), p(13.0, 7.0), "{free:?}");
    }
}
