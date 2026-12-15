// SPDX-License-Identifier: AGPL-3.0-or-later
//! Kolejność druku w warstwie i wybór szwu.

use crate::medial::{self, VarLine};
use crate::params::Seam;
use crate::toolpath::{ExtrusionPath, Role};
use core_geom::{ExPolygon, Point, Polygon, Polyline, scaled};

/// Ścieżki jednej wyspy przed ustaleniem kolejności.
#[derive(Debug, Default)]
pub struct IslandPlan {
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
}

impl IslandPlan {
    /// Dzieli wyspę na części drukowane różnymi filamentami (`tool` – filament typu linii);
    /// kolejność typów w każdej części zostaje zachowana.
    pub fn split_by(self, tool: impl Fn(Role) -> Option<usize>) -> Vec<IslandPlan> {
        let mut parts: Vec<IslandPlan> = Vec::new();
        let (anchor, flow, travel, height, group) = (self.anchor, self.flow, self.travel, self.height, self.group);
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
                ..Default::default()
            });
            parts.len() - 1
        };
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

/// Położenie punktu na brzegu: (wielokąt, odcinek), gdy punkt leży na nim (z dokładnością `tol`).
fn on_edge(q: Point, edges: &[Polygon], tol: f64) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize, f64)> = None;
    for (pi, poly) in edges.iter().enumerate() {
        let pts = &poly.points;
        let n = pts.len();
        for i in 0..n {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
            let (qx, qy) = ((q.x - a.x) as f64, (q.y - a.y) as f64);
            let l2 = dx * dx + dy * dy;
            let t = if l2 > 0.0 { ((qx * dx + qy * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let d = (qx - t * dx).hypot(qy - t * dy);
            if d <= tol && best.is_none_or(|bb| d < bb.2) {
                best = Some((pi, i, d));
            }
        }
    }
    best.map(|b| (b.0, b.1))
}

/// Łącznik z `a` do `b` wzdłuż brzegu (krótszą stroną), nie dłuższy niż `max_len`;
/// zwraca wierzchołki pośrednie.
fn edge_link(a: Point, b: Point, edges: &[Polygon], max_len: f64) -> Option<Vec<Point>> {
    let tol = scaled(0.005) as f64 + 2.0;
    let (pa, ia) = on_edge(a, edges, tol)?;
    let (pb, ib) = on_edge(b, edges, tol)?;
    if pa != pb {
        return None;
    }
    let pts = &edges[pa].points;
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
    // Brzeg z przekroju siatki ma wierzchołek co ułamek milimetra – łącznik upraszczamy
    // (odchyłka do 0,05 mm), żeby nie składał się z mikroodcinków.
    let mut chain = Vec::with_capacity(via.len() + 2);
    chain.push(a);
    chain.extend(via);
    chain.push(b);
    let keep = douglas_peucker(&chain, scaled(0.05) as f64);
    Some(keep[1..keep.len() - 1].to_vec())
}

/// Upraszczanie łamanej (Douglas–Peucker) z tolerancją `tol` (jednostki całkowite); końce zostają.
fn douglas_peucker(pts: &[Point], tol: f64) -> Vec<Point> {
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

/// Kolejność zachłanna (najbliższy koniec) – dla linii krzywych.
fn greedy_order(lines: &[Polyline], from: Point) -> Vec<(usize, bool)> {
    let mut done = vec![false; lines.len()];
    let mut order = Vec::with_capacity(lines.len());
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

        for (role, width, loops) in island.loops {
            let mut todo = loops;
            while !todo.is_empty() {
                let j = (0..todo.len())
                    .min_by_key(|&j| todo[j].points.iter().map(|p| dist2(*p, *pos)).min().unwrap_or(i128::MAX))
                    .unwrap();
                let mut poly = todo.swap_remove(j);
                if poly.points.len() < 3 {
                    continue;
                }
                let start = if role == Role::OuterWall && (!seam.enforce.is_empty() || !seam.block.is_empty()) {
                    painted_seam(&mut poly, *pos, seam, loop_no)
                } else {
                    seam_index(&poly, *pos, seam, loop_no)
                };
                loop_no += 1;
                if role == Role::OuterWall {
                    seam.current = Some(poly.points[start]);
                }
                push_loop(&mut out, role, width, height, &poly, start);
                *pos = poly.points[start];
            }
        }

        for (role, width, lines) in island.chains {
            for mut l in lines.into_iter().filter(|l| l.points.len() >= 2) {
                if dist2(*l.points.last().unwrap(), *pos) < dist2(l.points[0], *pos) {
                    l.reverse();
                }
                *pos = *l.points.last().unwrap();
                out.push(ExtrusionPath::new(role, l.points, false, width, height));
            }
        }

        for (role, lines) in island.var_lines {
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

        for LineGroup { role, width, lines, link_area, max_link_mm, monotonic, edges } in island.ordered_lines {
            // Linie łączymy odcinkiem wzdłuż krawędzi (zygzak) – bez szczelin przy obwodzie
            // i bez retrakcji; dalsze przerwy to przejazdy jałowe.
            let max_link = dist2(Point::new(0, 0), Point::new(scaled(max_link_mm), 0));
            let todo: Vec<Polyline> = lines.into_iter().filter(|l| l.points.len() >= 2).collect();
            let order = match scan_rows(&todo, width).filter(|_| monotonic) {
                Some(rows) => monotonic_order(&todo, &rows, *pos),
                None => greedy_order(&todo, *pos),
            };
            let mut prev_end: Option<usize> = None;
            for (j, rev) in order {
                let mut l = todo[j].clone();
                if rev {
                    l.reverse();
                }
                let start = l.points[0];
                let near = max_link_mm > 0.0 && prev_end.is_some() && dist2(start, *pos) <= max_link;
                let link = if near && link_inside(*pos, start, &link_area, width) {
                    Some(Vec::new())
                } else if near && !edges.is_empty() {
                    edge_link(*pos, start, &edges, scaled(max_link_mm) as f64)
                } else {
                    None
                };
                *pos = *l.points.last().unwrap();
                match (prev_end, link) {
                    (Some(k), Some(via)) => {
                        out[k].points.extend(via);
                        out[k].points.extend(l.points);
                    }
                    _ => {
                        out.push(ExtrusionPath::new(role, l.points, false, width, height));
                        prev_end = Some(out.len() - 1);
                    }
                }
            }
        }

        for (role, width, lines) in island.free_lines {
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
        if let Some(f) = flow {
            out[first_path..].iter_mut().for_each(|p| p.flow = f);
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

    #[test]
    fn curved_lines_are_not_monotonic() {
        let l = Polyline::new(vec![Point::from_mm(0.0, 0.0), Point::from_mm(1.0, 1.0), Point::from_mm(2.0, 0.0)]);
        assert!(scan_rows(&[l], 0.45).is_none());
    }
}
