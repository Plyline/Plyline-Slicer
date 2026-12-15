// SPDX-License-Identifier: AGPL-3.0-or-later
//! Kotwice rzadkiego wypełnienia (`infill_anchor`, `infill_anchor_max`) – jak `Fill::connect_infill`
//! w PrusaSlicerze i OrcaSlicerze.
//!
//! Końce linii leżą na brzegu obszaru wypełnienia. Sąsiednie wzdłuż brzegu końce dwóch różnych
//! linii łączymy odcinkiem brzegu, gdy jest krótszy niż `anchor_max` (najpierw najkrótsze łuki).
//! Dłuższy łuk dostaje z obu stron kotwice: kawałki brzegu długości do `anchor`. Końce, które
//! zostały bez pary (oba sąsiednie łuki zajęte), dostają kotwicę w stronę dłuższego wolnego łuku.
//! `anchor_max = 0` – linie bez łączenia i bez kotwic; `anchor = 0` – tylko połączenia.
//!
//! Łuk nie może biec po innej linii wypełnienia (bliżej niż 0,8 szerokości) – połączenie przez taki
//! łuk odpada, a kotwica kończy się przed nim (PrusaSlicer: `mark_boundary_segments_touching_infill`).

use crate::plan::{EdgeIndex, cell_of, douglas_peucker, seg_dist};
use core_geom::{Point, Polygon, Polyline, scaled};
use std::collections::HashMap;

/// `infill_anchor_max` od tej wartości [mm] = łączniki bez limitu (dawne łączenie wzdłuż brzegu).
pub const UNLIMITED_MM: f64 = 1000.0;

/// Długość z ustawienia „mm albo %”: `(wartość, czy_procent)`; `None` – niepoprawny tekst.
pub fn parse_length(text: &str) -> Option<(f64, bool)> {
    let t = text.trim();
    let (body, pct) = match t.strip_suffix('%') {
        Some(b) => (b.trim(), true),
        None => (t, false),
    };
    body.parse::<f64>().ok().filter(|x| x.is_finite() && *x >= 0.0).map(|x| (x, pct))
}

/// Długość w mm: procent liczony od `base` – odstępu linii wypełnienia (jak w kodzie Orki i
/// PrusaSlicera: `params.spacing`, szerokość minus h·(1 − π/4) przy nominalnej wysokości warstwy).
pub fn resolve((x, pct): (f64, bool), base: f64) -> f64 {
    if pct { x / 100.0 * base } else { x }
}

/// Parametry łączenia [mm].
#[derive(Clone, Copy, Debug)]
pub struct AnchorOpts {
    /// Najdłuższa kotwica przy jednym końcu linii (`infill_anchor`).
    pub anchor: f64,
    /// Najdłuższe połączenie dwóch linii wzdłuż brzegu (`infill_anchor_max`).
    pub anchor_max: f64,
    /// Szerokość linii wypełnienia.
    pub width: f64,
}

impl AnchorOpts {
    /// Z ustawień (`anchor` nie dłuższa niż `anchor_max`, jak w PrusaSlicerze); procenty od odstępu
    /// linii `spacing`, `width` – szerokość linii tej warstwy.
    pub fn new(anchor: (f64, bool), anchor_max: (f64, bool), spacing: f64, width: f64) -> Self {
        let anchor_max = resolve(anchor_max, spacing).max(0.0);
        AnchorOpts { anchor: resolve(anchor, spacing).clamp(0.0, anchor_max), anchor_max, width }
    }

    /// Dawne łączniki bez limitu (`infill_anchor_max` ≥ 1000 mm).
    pub fn unlimited(&self) -> bool {
        self.anchor_max >= UNLIMITED_MM
    }
}

/// Brzeg (zamknięty) sparametryzowany długością.
struct Contour<'a> {
    pts: &'a [Point],
    /// `cum[i]` – długość od `pts[0]` do `pts[i]`; `cum[n]` – obwód.
    cum: Vec<f64>,
}

impl Contour<'_> {
    fn len(&self) -> f64 {
        *self.cum.last().unwrap()
    }

    fn seg_len(&self, i: usize) -> f64 {
        self.cum[i + 1] - self.cum[i]
    }

    /// Odcinek zawierający parametr `t` (0 ≤ t < obwód).
    fn seg(&self, t: f64) -> usize {
        let n = self.pts.len();
        self.cum[..n].partition_point(|&c| c <= t).saturating_sub(1).min(n - 1)
    }

    fn wrap(&self, t: f64) -> f64 {
        let l = self.len();
        if l > 0.0 { t.rem_euclid(l) } else { 0.0 }
    }

    fn at(&self, t: f64) -> Point {
        let n = self.pts.len();
        let i = self.seg(t);
        let (a, b) = (self.pts[i], self.pts[(i + 1) % n]);
        let l = self.seg_len(i);
        let f = if l > 0.0 { ((t - self.cum[i]) / l).clamp(0.0, 1.0) } else { 0.0 };
        Point::new(a.x + ((b.x - a.x) as f64 * f).round() as i64, a.y + ((b.y - a.y) as f64 * f).round() as i64)
    }

    /// Droga po brzegu z parametru `u` o długości `len` (w przód – rosnący parametr).
    fn walk(&self, u: f64, len: f64, fwd: bool) -> Vec<Point> {
        let n = self.pts.len();
        let mut out = vec![self.at(u)];
        let i = self.seg(u);
        if fwd {
            let (mut k, mut d) = ((i + 1) % n, self.cum[i + 1] - u);
            for _ in 0..=n {
                if d >= len {
                    break;
                }
                out.push(self.pts[k]);
                d += self.seg_len(k);
                k = (k + 1) % n;
            }
        } else {
            let (mut k, mut d) = (i, u - self.cum[i]);
            for _ in 0..=n {
                if d >= len {
                    break;
                }
                out.push(self.pts[k]);
                k = (k + n - 1) % n;
                d += self.seg_len(k);
            }
        }
        out.push(self.at(self.wrap(if fwd { u + len } else { u - len })));
        out.dedup();
        out
    }
}

/// Odcinki linii wypełnienia w siatce: czy punkt brzegu leży na innej linii.
struct SegIndex {
    cell: i64,
    cells: HashMap<(i64, i64), Vec<(u32, u32)>>,
}

impl SegIndex {
    fn new(lines: &[Polyline], tol: f64) -> Self {
        // Punkt w odległości ≤ tol od odcinka leży w komórce sąsiedniej do komórki próbki odcinka
        // (próbki co komórkę), gdy tol < ~0,86 komórki.
        let cell = scaled(1.0).max((tol * 1.25).ceil() as i64).max(1);
        let mut cells: HashMap<(i64, i64), Vec<(u32, u32)>> = HashMap::new();
        let mut keys = Vec::new();
        for (j, l) in lines.iter().enumerate() {
            for (s, w) in l.points.windows(2).enumerate() {
                let (a, b) = (w[0], w[1]);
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
                    cells.entry(key).or_default().push((j as u32, s as u32));
                }
            }
        }
        SegIndex { cell, cells }
    }

    /// Punkt `q` leży bliżej niż `tol` od linii; linie z `skip` pomijamy, gdy `q` jest blisko ich
    /// końca (odległość < `clip`) – łuk zaczyna się na końcu własnej linii.
    fn hits(&self, q: Point, lines: &[Polyline], tol: f64, skip: &[(usize, Point)], clip: f64) -> bool {
        self.cells.get(&cell_of(q, self.cell)).is_some_and(|v| {
            v.iter().any(|&(j, s)| {
                let (j, s) = (j as usize, s as usize);
                if skip.iter().any(|&(k, end)| k == j && q.distance_to(end) < clip) {
                    return false;
                }
                let p = &lines[j].points;
                seg_dist(q, p[s], p[s + 1]) < tol
            })
        })
    }
}

/// Koniec linii na brzegu.
#[derive(Clone, Copy)]
struct End {
    contour: usize,
    param: f64,
}

struct Graph<'a> {
    lines: &'a [Polyline],
    contours: Vec<Contour<'a>>,
    ends: Vec<Option<End>>,
    next: Vec<usize>,
    prev: Vec<usize>,
    segs: SegIndex,
    tol: f64,
    clip: f64,
    step: f64,
}

impl Graph<'_> {
    fn end_point(&self, e: usize) -> Point {
        let l = &self.lines[e / 2].points;
        if e % 2 == 0 { l[0] } else { *l.last().unwrap() }
    }

    /// Długość łuku od końca `e` do następnego na brzegu (cały obwód, gdy jedyny).
    fn arc_len(&self, e: usize) -> f64 {
        let (a, f) = (self.ends[e].unwrap(), self.next[e]);
        let c = &self.contours[a.contour];
        if f == e {
            return c.len();
        }
        c.wrap(self.ends[f].unwrap().param - a.param)
    }

    /// Droga po brzegu od końca `e` długości `len` (w przód albo w tył).
    fn path(&self, e: usize, len: f64, fwd: bool) -> Vec<Point> {
        let a = self.ends[e].unwrap();
        self.contours[a.contour].walk(a.param, len, fwd)
    }

    /// Ile drogi `path` (od jej początku) nie biegnie po innej linii wypełnienia; `skip` – linie,
    /// których końce leżą na końcach drogi.
    fn free(&self, path: &[Point], skip: &[(usize, Point)]) -> f64 {
        let mut done = 0.0;
        for w in path.windows(2) {
            let (a, b) = (w[0], w[1]);
            let l = a.distance_to(b);
            let k = ((l / self.step).ceil() as usize).max(1);
            for i in 0..=k {
                let t = i as f64 / k as f64;
                let q = Point::new(a.x + ((b.x - a.x) as f64 * t) as i64, a.y + ((b.y - a.y) as f64 * t) as i64);
                if self.segs.hits(q, self.lines, self.tol, skip, self.clip) {
                    return (done + t * l - self.step).max(0.0);
                }
            }
            done += l;
        }
        f64::INFINITY
    }
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// Łączy linie wypełnienia (końce na brzegu `boundary`) odcinkami brzegu i dodaje kotwice.
/// Zwraca łamane do druku (każda bez dalszych łączników).
pub fn connect(lines: Vec<Polyline>, boundary: &[Polygon], o: AnchorOpts) -> Vec<Polyline> {
    let lines: Vec<Polyline> = lines.into_iter().filter(|l| l.points.len() >= 2).collect();
    if o.anchor_max <= 0.0 || lines.is_empty() || boundary.is_empty() {
        return lines;
    }
    let w = scaled(o.width) as f64;
    let (anchor, anchor_max, hw) = (scaled(o.anchor) as f64, scaled(o.anchor_max) as f64, w / 2.0);

    let contours: Vec<Contour> = boundary
        .iter()
        .map(|p| {
            let n = p.points.len();
            let mut cum = Vec::with_capacity(n + 1);
            cum.push(0.0);
            for i in 0..n {
                cum.push(cum[i] + p.points[i].distance_to(p.points[(i + 1) % n]));
            }
            Contour { pts: &p.points, cum }
        })
        .collect();

    // Końce linii na brzegu (z dokładnością 5 µm, jak łączniki w `plan`).
    let index = EdgeIndex::new(boundary);
    let tol_on = scaled(0.005) as f64 + 2.0;
    let mut ends: Vec<Option<End>> = vec![None; 2 * lines.len()];
    for (j, l) in lines.iter().enumerate() {
        let (a, b) = (l.points[0], *l.points.last().unwrap());
        if a == b {
            continue;
        }
        for (k, q) in [a, b].into_iter().enumerate() {
            if let Some((c, i)) = index.on_edge(q, tol_on) {
                let cont = &contours[c];
                if cont.pts.len() < 3 || cont.len() <= 0.0 {
                    continue;
                }
                let param = (cont.cum[i] + cont.pts[i].distance_to(q).min(cont.seg_len(i))).min(cont.len());
                ends[2 * j + k] = Some(End { contour: c, param: cont.wrap(param) });
            }
        }
    }
    // Sąsiedzi wzdłuż brzegu.
    let n_ends = ends.len();
    let (mut next, mut prev) = ((0..n_ends).collect::<Vec<_>>(), (0..n_ends).collect::<Vec<_>>());
    let mut by_contour: Vec<Vec<usize>> = vec![Vec::new(); contours.len()];
    for (e, end) in ends.iter().enumerate() {
        if let Some(end) = end {
            by_contour[end.contour].push(e);
        }
    }
    for list in &mut by_contour {
        list.sort_by(|&a, &b| ends[a].unwrap().param.total_cmp(&ends[b].unwrap().param).then(a.cmp(&b)));
        let m = list.len();
        for k in 0..m {
            next[list[k]] = list[(k + 1) % m];
            prev[list[(k + 1) % m]] = list[k];
        }
    }

    let tol = 0.8 * w;
    let g = Graph {
        segs: SegIndex::new(&lines, tol),
        lines: &lines,
        contours,
        ends,
        next,
        prev,
        tol,
        clip: 1.7 * w,
        step: (w / 4.0).min(scaled(0.1) as f64).max(1.0),
    };

    let mut parent: Vec<usize> = (0..lines.len()).collect();
    let mut polys: Vec<Vec<Point>> = lines.iter().map(|l| l.points.clone()).collect();
    let mut consumed = vec![false; n_ends];
    // Łuk od końca e do next[e]: zajęty połączeniem, długość kotwic od początku i od końca.
    let mut joined = vec![false; n_ends];
    let mut taken_a = vec![0.0f64; n_ends];
    let mut taken_b = vec![0.0f64; n_ends];

    let simplify = |pts: Vec<Point>| douglas_peucker(&pts, scaled(0.05) as f64);
    // Kotwica przy końcu e: droga od końca na zewnątrz linii.
    let extend = |polys: &mut [Vec<Point>], parent: &mut [usize], e: usize, path: Vec<Point>| {
        let r = find(parent, e / 2);
        let end = g.end_point(e);
        let path = simplify(path);
        let poly = &mut polys[r];
        if *poly.last().unwrap() == end {
            poly.extend_from_slice(&path[1..]);
        } else if poly[0] == end {
            let mut head: Vec<Point> = path[1..].iter().rev().copied().collect();
            head.append(poly);
            *poly = head;
        }
    };
    let anchor_from =
        |e: usize, fwd: bool, avail: f64, taken: &mut f64, polys: &mut [Vec<Point>], parent: &mut [usize]| {
            let len = anchor.min(avail);
            if len <= 1.0 {
                return;
            }
            let path = g.path(e, len, fwd);
            let len = len.min(g.free(&path, &[(e / 2, g.end_point(e))]));
            if len <= 1.0 {
                return;
            }
            *taken = len;
            extend(polys, parent, e, g.path(e, len, fwd));
        };

    // 1. Łuki od najkrótszego: połączenie albo kotwice z obu stron.
    let mut arcs: Vec<(f64, usize)> =
        (0..n_ends).filter(|&e| g.ends[e].is_some() && g.next[e] != e).map(|e| (g.arc_len(e), e)).collect();
    arcs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    for &(len, e) in &arcs {
        let f = g.next[e];
        if consumed[e] || consumed[f] {
            continue;
        }
        let (ra, rb) = (find(&mut parent, e / 2), find(&mut parent, f / 2));
        if ra == rb {
            continue;
        }
        let path = (len < anchor_max).then(|| g.path(e, len, true));
        let free = path
            .as_ref()
            .is_some_and(|p| g.free(p, &[(e / 2, g.end_point(e)), (f / 2, g.end_point(f))]) >= len - g.step);
        if let (Some(path), true) = (path, free) {
            let (pe, pf) = (g.end_point(e), g.end_point(f));
            let mut a = std::mem::take(&mut polys[ra]);
            if *a.last().unwrap() != pe {
                a.reverse();
            }
            let mut b = std::mem::take(&mut polys[rb]);
            if b[0] != pf {
                b.reverse();
            }
            let path = simplify(path);
            a.extend_from_slice(&path[1..path.len() - 1]);
            a.extend(b);
            polys[ra] = a;
            parent[rb] = ra;
            joined[e] = true;
            consumed[e] = true;
            consumed[f] = true;
        } else if anchor > 1.0 {
            let mut ta = 0.0;
            anchor_from(e, true, len - hw, &mut ta, &mut polys, &mut parent);
            taken_a[e] = ta;
            let mut tb = 0.0;
            anchor_from(f, false, len - ta - hw, &mut tb, &mut polys, &mut parent);
            taken_b[e] = tb;
            consumed[e] = true;
            consumed[f] = true;
        }
    }

    // 2. Końce bez pary: kotwica w stronę dłuższego wolnego łuku.
    if anchor > 1.0 {
        for e in 0..n_ends {
            if consumed[e] || g.ends[e].is_none() {
                continue;
            }
            consumed[e] = true;
            let (n, p) = (g.next[e], g.prev[e]);
            let fwd = if joined[e] || taken_a[e] > 0.0 { f64::MIN } else { g.arc_len(e) - taken_b[e] - hw };
            let bwd = if p == e || joined[p] || taken_b[p] > 0.0 { f64::MIN } else { g.arc_len(p) - taken_a[p] - hw };
            if fwd.max(bwd) <= 0.0 {
                continue;
            }
            if fwd >= bwd {
                let mut t = 0.0;
                anchor_from(e, true, fwd, &mut t, &mut polys, &mut parent);
                taken_a[e] = t;
                if n == e {
                    taken_b[e] = t;
                }
            } else {
                let mut t = 0.0;
                anchor_from(e, false, bwd, &mut t, &mut polys, &mut parent);
                taken_b[p] = t;
            }
        }
    }

    polys.into_iter().filter(|p| p.len() >= 2).map(Polyline::new).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(x: f64, y: f64) -> Point {
        Point::from_mm(x, y)
    }

    fn rect(w: f64, h: f64) -> Vec<Polygon> {
        vec![Polygon::new(vec![mm(0.0, 0.0), mm(w, 0.0), mm(w, h), mm(0.0, h)])]
    }

    /// Poziome linie co `gap` mm w prostokącie 20 × h, końce na brzegu.
    fn rows(n: usize, gap: f64) -> Vec<Polyline> {
        (0..n).map(|r| Polyline::new(vec![mm(0.0, 1.0 + gap * r as f64), mm(20.0, 1.0 + gap * r as f64)])).collect()
    }

    fn opts(anchor: f64, anchor_max: f64) -> AnchorOpts {
        AnchorOpts { anchor, anchor_max, width: 0.45 }
    }

    fn total_len(ls: &[Polyline]) -> f64 {
        ls.iter().map(|l| l.length_mm()).sum()
    }

    /// Każdy punkt poza liniami wejściowymi leży na brzegu.
    fn on_boundary(ls: &[Polyline], b: &[Polygon]) -> bool {
        let idx = EdgeIndex::new(b);
        ls.iter().flat_map(|l| l.points.iter()).all(|&p| idx.on_edge(p, scaled(0.005) as f64 + 2.0).is_some())
    }

    #[test]
    fn parse_and_resolve_lengths() {
        assert_eq!(parse_length("400%"), Some((400.0, true)));
        assert_eq!(parse_length(" 20 "), Some((20.0, false)));
        assert_eq!(parse_length("2.5 %"), Some((2.5, true)));
        assert_eq!(parse_length("abc"), None);
        assert_eq!(parse_length("-1"), None);
        assert!((resolve((400.0, true), 0.45) - 1.8).abs() < 1e-9);
        assert_eq!(resolve((20.0, false), 0.45), 20.0);
        // Kotwica nie dłuższa niż anchor_max (PrusaSlicer: min).
        let o = AnchorOpts::new((10.0, false), (500.0, true), 0.4, 0.45);
        assert!((o.anchor_max - 2.0).abs() < 1e-9 && (o.anchor - 2.0).abs() < 1e-9);
        assert!(AnchorOpts::new((0.0, false), (1000.0, false), 0.4, 0.4).unlimited());
        assert!(!AnchorOpts::new((0.0, false), (999.0, false), 0.4, 0.4).unlimited());
    }

    #[test]
    fn anchor_max_zero_leaves_lines_unconnected() {
        let b = rect(20.0, 20.0);
        let ls = rows(5, 4.0);
        let out = connect(ls.clone(), &b, opts(1.8, 0.0));
        assert_eq!(out.len(), 5);
        assert!((total_len(&out) - total_len(&ls)).abs() < 1e-6);
    }

    #[test]
    fn short_arcs_connect_lines_into_zigzag() {
        // Rzędy co 4 mm, anchor_max 20 mm: wszystkie w jednej łamanej (zygzak po brzegu),
        // dodatkowo 4 łączniki po 4 mm i kotwice przy dwóch skrajnych końcach.
        let b = rect(20.0, 20.0);
        let ls = rows(5, 4.0);
        let out = connect(ls.clone(), &b, opts(1.8, 20.0));
        assert_eq!(out.len(), 1, "{out:?}");
        let extra = total_len(&out) - total_len(&ls);
        assert!(extra > 4.0 * 4.0 - 1e-6, "{extra}");
        assert!(on_boundary(&out, &b));
        // Kolejne punkty łamanej: końce rzędów naprzemiennie po lewej i prawej.
        let p = &out[0].points;
        assert!(p.windows(2).all(|w| w[0] != w[1]));
    }

    #[test]
    fn connection_limited_by_anchor_max() {
        // Łuki 4 mm, anchor_max 3 mm: bez połączeń, każda linia z kotwicami po 1,8 mm na obu końcach
        // (oprócz kawałków, gdzie brakuje miejsca).
        let b = rect(20.0, 20.0);
        let ls = rows(5, 4.0);
        let out = connect(ls.clone(), &b, opts(1.8, 3.0));
        assert_eq!(out.len(), 5);
        let extra = total_len(&out) - total_len(&ls);
        // 10 końców, każdy z kotwicą ≤ 1,8 mm.
        assert!(extra <= 10.0 * 1.8 + 1e-6, "{extra}");
        assert!(extra >= 8.0 * 1.8 - 1e-6, "{extra}");
        assert!(on_boundary(&out, &b));
    }

    #[test]
    fn anchor_length_in_mm_and_percent() {
        let b = rect(20.0, 20.0);
        let ls = rows(2, 10.0);
        // Łuk 10 mm między rzędami > anchor_max 5 mm: kotwice 1 mm przy każdym z 4 końców.
        let out = connect(ls.clone(), &b, opts(1.0, 5.0));
        assert_eq!(out.len(), 2);
        assert!((total_len(&out) - total_len(&ls) - 4.0).abs() < 0.01, "{}", total_len(&out) - total_len(&ls));
        // 400% odstępu linii (0,45 mm przy warstwie 0,24 mm: 0,3985 mm) = 1,594 mm, jak w Orce.
        let s = crate::params::spacing(0.45, 0.24);
        let o = AnchorOpts::new((400.0, true), (5.0, false), s, 0.45);
        assert!((o.anchor - 1.594).abs() < 0.001, "{}", o.anchor);
        let out = connect(ls.clone(), &b, o);
        assert!((total_len(&out) - total_len(&ls) - 4.0 * o.anchor).abs() < 0.01);
        // anchor = 0: bez kotwic.
        let out = connect(ls.clone(), &b, opts(0.0, 5.0));
        assert!((total_len(&out) - total_len(&ls)).abs() < 1e-6);
    }

    #[test]
    fn large_anchor_max_connects_long_arcs() {
        let b = rect(20.0, 20.0);
        let ls = rows(2, 10.0);
        let out = connect(ls.clone(), &b, opts(1.8, 50.0));
        assert_eq!(out.len(), 1);
        // Połączenie 10 mm i kotwice przy dwóch wolnych końcach.
        let extra = total_len(&out) - total_len(&ls);
        assert!((extra - 10.0 - 2.0 * 1.8).abs() < 0.01, "{extra}");
    }

    #[test]
    fn connection_never_runs_along_another_line() {
        // Linia biegnąca wzdłuż dolnego brzegu (0,2 mm od niego) między końcami dwóch pionowych linii:
        // łuk po dolnym brzegu nachodziłby na nią – zamiast połączenia kotwice obok.
        let b = rect(20.0, 20.0);
        let ls = vec![
            Polyline::new(vec![mm(5.0, 0.0), mm(5.0, 20.0)]),
            Polyline::new(vec![mm(9.0, 0.0), mm(9.0, 20.0)]),
            Polyline::new(vec![mm(6.0, 0.2), mm(8.0, 0.2)]),
        ];
        let out = connect(ls.clone(), &b, opts(1.8, 3.0));
        for l in &out {
            for w in l.points.windows(2) {
                // Żaden odcinek po dolnym brzegu między x = 6 a 8.
                let on_bottom = w[0].y == 0 && w[1].y == 0;
                let (x0, x1) = (w[0].x.min(w[1].x), w[0].x.max(w[1].x));
                assert!(!(on_bottom && x0 < scaled(7.5) && x1 > scaled(6.5)), "{w:?}");
            }
        }
    }

    #[test]
    fn single_line_gets_anchors_and_lines_off_boundary_stay() {
        let b = rect(20.0, 20.0);
        let ls =
            vec![Polyline::new(vec![mm(0.0, 10.0), mm(20.0, 10.0)]), Polyline::new(vec![mm(5.0, 5.0), mm(6.0, 5.0)])];
        let out = connect(ls.clone(), &b, opts(2.0, 20.0));
        assert_eq!(out.len(), 2);
        assert!((total_len(&out) - total_len(&ls) - 4.0).abs() < 0.01);
        assert!(out.iter().any(|l| l.points == ls[1].points));
    }
}
