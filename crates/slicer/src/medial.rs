// SPDX-License-Identifier: AGPL-3.0-or-later
//! Oś środkowa wąskich obszarów (cienkie ściany, szczeliny między obwodami)
//! z lokalną szerokością – do linii o zmiennej szerokości.
//!
//! Brzeg obszaru jest próbkowany co kilka setnych milimetra i triangulowany
//! (ograniczona triangulacja Delaunaya, krawędzie brzegu jako ograniczenia).
//! Krawędzie wewnętrzne trójkątów łączą przeciwległe brzegi; ich środki leżą
//! na osi, a długość to lokalna szerokość („chordal axis”). Trójkąt z dwiema
//! krawędziami wewnętrznymi łączy ich środki, z trzema – środki ze środkiem trójkąta.

use core_geom::{ExPolygon, Point, Polygon, SCALE};
use spade::{ConstrainedDelaunayTriangulation, Point2, Triangulation};
use std::collections::HashMap;

/// Linia z szerokością w każdym wierzchołku [mm].
#[derive(Debug, Clone, PartialEq)]
pub struct VarLine {
    pub points: Vec<Point>,
    pub widths: Vec<f64>,
}

impl VarLine {
    pub fn length_mm(&self) -> f64 {
        self.points.windows(2).map(|w| w[0].distance_to(w[1])).sum::<f64>() / SCALE
    }
}

fn to_mm(p: Point) -> Point2<f64> {
    Point2::new(p.x as f64 / SCALE, p.y as f64 / SCALE)
}

fn from_mm(x: f64, y: f64) -> Point {
    Point::new((x * SCALE).round() as i64, (y * SCALE).round() as i64)
}

/// Osie środkowe obszaru. `step` – gęstość próbkowania brzegu [mm].
pub fn centerlines(region: &[ExPolygon], step: f64) -> Vec<VarLine> {
    region.iter().flat_map(|ex| centerlines_one(ex, step)).collect()
}

fn centerlines_one(ex: &ExPolygon, step: f64) -> Vec<VarLine> {
    let mut cdt: ConstrainedDelaunayTriangulation<Point2<f64>> = ConstrainedDelaunayTriangulation::new();
    let rings: Vec<&Polygon> = std::iter::once(&ex.contour).chain(ex.holes.iter()).collect();
    for ring in rings {
        let pts = &ring.points;
        if pts.len() < 3 {
            continue;
        }
        let mut handles = Vec::new();
        for i in 0..pts.len() {
            let (a, b) = (to_mm(pts[i]), to_mm(pts[(i + 1) % pts.len()]));
            let len = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
            let n = ((len / step).ceil() as usize).max(1);
            for k in 0..n {
                let t = k as f64 / n as f64;
                if let Ok(h) = cdt.insert(Point2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)) {
                    if handles.last() != Some(&h) {
                        handles.push(h);
                    }
                }
            }
        }
        if handles.len() > 1 && handles.first() == handles.last() {
            handles.pop();
        }
        for i in 0..handles.len() {
            let (a, b) = (handles[i], handles[(i + 1) % handles.len()]);
            if a != b {
                cdt.try_add_constraint(a, b);
            }
        }
    }

    // Trójkąty wewnątrz obszaru (środek ciężkości w obszarze).
    let mut inside = vec![false; cdt.num_all_faces()];
    for f in cdt.inner_faces() {
        let [a, b, c] = f.positions();
        let p = from_mm((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0);
        // Prawie płaskie trójkąty z trzech kolejnych próbek tego samego brzegu nie łączą
        // przeciwległych brzegów – traktujemy je jak zewnętrze.
        let area = ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs() / 2.0;
        let longest = [(a, b), (b, c), (c, a)]
            .iter()
            .map(|(u, v)| (u.x - v.x).powi(2) + (u.y - v.y).powi(2))
            .fold(0.0_f64, f64::max);
        let sliver = area < 0.02 * longest;
        inside[f.fix().index()] = !sliver && ex.contains(p);
    }

    // Węzły: środki krawędzi wewnętrznych (i środki trójkątów-rozgałęzień).
    let mut nodes: Vec<(f64, f64, f64)> = Vec::new();
    let mut edge_node: HashMap<usize, usize> = HashMap::new();
    let mut adj: Vec<Vec<usize>> = Vec::new();
    let mut node_of =
        |nodes: &mut Vec<(f64, f64, f64)>, adj: &mut Vec<Vec<usize>>, key: Option<usize>, v: (f64, f64, f64)| {
            if let Some(k) = key
                && let Some(&i) = edge_node.get(&k)
            {
                return i;
            }
            nodes.push(v);
            adj.push(Vec::new());
            if let Some(k) = key {
                edge_node.insert(k, nodes.len() - 1);
            }
            nodes.len() - 1
        };
    for f in cdt.inner_faces() {
        if !inside[f.fix().index()] {
            continue;
        }
        let mut ids = Vec::new();
        for e in f.adjacent_edges() {
            let und = e.as_undirected();
            if und.data().is_constraint_edge() {
                continue;
            }
            let other = e.rev().face().as_inner().map(|g| inside[g.index()]).unwrap_or(false);
            if !other {
                continue;
            }
            let [p, q] = e.positions();
            let w = ((q.x - p.x).powi(2) + (q.y - p.y).powi(2)).sqrt();
            let id = node_of(&mut nodes, &mut adj, Some(und.fix().index()), ((p.x + q.x) / 2.0, (p.y + q.y) / 2.0, w));
            ids.push(id);
        }
        match ids.len() {
            2 => {
                adj[ids[0]].push(ids[1]);
                adj[ids[1]].push(ids[0]);
            }
            3 => {
                let [a, b, c] = f.positions();
                let w = ids.iter().map(|&i| nodes[i].2).fold(f64::MAX, f64::min);
                let center = node_of(&mut nodes, &mut adj, None, ((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0, w));
                for &i in &ids {
                    adj[i].push(center);
                    adj[center].push(i);
                }
            }
            _ => {}
        }
    }

    // Szerokość: minimum z sąsiadów – cięciwy na ukos zawyżają szerokość.
    let raw: Vec<f64> = nodes.iter().map(|n| n.2).collect();
    let width: Vec<f64> = (0..nodes.len()).map(|i| adj[i].iter().map(|&j| raw[j]).fold(raw[i], f64::min)).collect();

    // Przycinanie „ostróg”: krótkie odgałęzienia od rozgałęzienia do narożnika brzegu
    // (krótsze niż szerokość w rozgałęzieniu) nie są osią wąskiego pasa.
    let dist = |a: usize, b: usize| ((nodes[a].0 - nodes[b].0).powi(2) + (nodes[a].1 - nodes[b].1).powi(2)).sqrt();
    for _ in 0..2 {
        for leaf in 0..nodes.len() {
            if adj[leaf].len() != 1 {
                continue;
            }
            let mut path = vec![leaf];
            let (mut prev, mut cur) = (leaf, adj[leaf][0]);
            let mut len = dist(leaf, cur);
            while adj[cur].len() == 2 && len < 2.0 * raw[cur] {
                let nxt = if adj[cur][0] == prev { adj[cur][1] } else { adj[cur][0] };
                path.push(cur);
                len += dist(cur, nxt);
                prev = cur;
                cur = nxt;
            }
            if adj[cur].len() >= 3 && len < raw[cur] {
                let last = *path.last().unwrap();
                adj[cur].retain(|&x| x != last);
                for &n in &path {
                    adj[n].clear();
                }
            }
        }
    }

    // Łańcuchy między węzłami o stopniu ≠ 2, potem pozostałe pętle.
    let mut used = vec![false; nodes.len()];
    let mut visited_edge: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
    let mut out = Vec::new();
    let walk = |start: usize,
                next: usize,
                visited_edge: &mut std::collections::HashSet<(usize, usize)>,
                used: &mut Vec<bool>| {
        let mut chain = vec![start];
        let (mut prev, mut cur) = (start, next);
        visited_edge.insert((start.min(next), start.max(next)));
        loop {
            chain.push(cur);
            used[cur] = true;
            if adj[cur].len() != 2 || cur == start {
                break;
            }
            let nxt = if adj[cur][0] == prev { adj[cur][1] } else { adj[cur][0] };
            if !visited_edge.insert((cur.min(nxt), cur.max(nxt))) {
                break;
            }
            prev = cur;
            cur = nxt;
        }
        used[start] = true;
        chain
    };
    let mut chains = Vec::new();
    for (s, neighbours) in adj.iter().enumerate() {
        if neighbours.len() == 2 {
            continue;
        }
        for &n in neighbours {
            if !visited_edge.contains(&(s.min(n), s.max(n))) {
                chains.push(walk(s, n, &mut visited_edge, &mut used));
            }
        }
    }
    for s in 0..nodes.len() {
        if !used[s] && adj[s].len() == 2 {
            let n = adj[s][0];
            chains.push(walk(s, n, &mut visited_edge, &mut used));
        }
    }
    for c in chains {
        if c.len() < 2 {
            continue;
        }
        out.push(VarLine {
            points: c.iter().map(|&i| from_mm(nodes[i].0, nodes[i].1)).collect(),
            widths: c.iter().map(|&i| width[i]).collect(),
        });
    }
    out
}

/// Usuwa wierzchołki bliżej niż `min_step` mm od poprzedniego (zostawia końce).
pub fn decimate(line: &VarLine, min_step: f64) -> VarLine {
    let min2 = (min_step * SCALE).powi(2);
    let mut out = VarLine { points: vec![line.points[0]], widths: vec![line.widths[0]] };
    let n = line.points.len();
    for i in 1..n {
        let p = line.points[i];
        let last = *out.points.last().unwrap();
        let d2 = ((p.x - last.x) as f64).powi(2) + ((p.y - last.y) as f64).powi(2);
        if d2 >= min2 || i == n - 1 {
            out.points.push(p);
            out.widths.push(line.widths[i]);
        }
    }
    out
}

/// Upraszcza linię (Douglas–Peucker): zostawia wierzchołki odchylone od cięciwy o więcej niż
/// `tol` mm albo o szerokości różnej od interpolowanej o więcej niż `width_tol` mm. Oś z
/// triangulacji ma wierzchołek co kilka setnych milimetra – po uproszczeniu prosty pas to
/// jeden ruch zamiast kilkudziesięciu. Szerokość nowego odcinka to średnia usuniętych
/// (ważona długością), więc ilość materiału się nie zmienia.
pub fn simplify(line: &VarLine, tol: f64, width_tol: f64) -> VarLine {
    let n = line.points.len();
    if n <= 2 {
        return line.clone();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let tol2 = (tol * SCALE).powi(2);
    let mut stack = vec![(0usize, n - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (pa, pb) = (line.points[a], line.points[b]);
        let (dx, dy) = ((pb.x - pa.x) as f64, (pb.y - pa.y) as f64);
        let len2 = dx * dx + dy * dy;
        let total: f64 = line.points[a..=b].windows(2).map(|w| w[0].distance_to(w[1])).sum();
        let mut along = 0.0;
        let mut worst: Option<(usize, f64)> = None;
        for i in a + 1..b {
            along += line.points[i - 1].distance_to(line.points[i]);
            let q = line.points[i];
            let (qx, qy) = ((q.x - pa.x) as f64, (q.y - pa.y) as f64);
            let d2 = if len2 > 0.0 {
                let c = dx * qy - dy * qx;
                c * c / len2
            } else {
                qx * qx + qy * qy
            };
            let t = if total > 0.0 { along / total } else { 0.0 };
            let w = line.widths[a] + (line.widths[b] - line.widths[a]) * t;
            // Odchylenie względne: położenie / tolerancja, szerokość / tolerancja szerokości.
            let score = (d2 / tol2).max(((line.widths[i] - w) / width_tol).powi(2));
            if score > 1.0 && worst.is_none_or(|(_, s)| score > s) {
                worst = Some((i, score));
            }
        }
        if let Some((i, _)) = worst {
            keep[i] = true;
            stack.push((a, i));
            stack.push((i, b));
        }
    }
    // Szerokość odcinka wynikowego: średnia ważona długością z odcinków, które zastępuje (ta sama
    // objętość). Odcinek ma stałą szerokość – gdy sąsiednie odcinki różnią się szerokością,
    // wierzchołek jest podwojony (odcinek zerowej długości, [`width_runs`] go pomija). Średnia
    // w wierzchołku zmieniałaby objętość: długi wąski odcinek obok krótkiego szerokiego dostałby
    // połowę skoku szerokości na całej długości.
    let mut kept: Vec<usize> = (0..n).filter(|&i| keep[i]).collect();
    // (objętość na jednostkę szerokości × długość, długość) każdego odcinka wynikowego.
    let mut spans: Vec<(f64, f64)> = kept
        .windows(2)
        .map(|k| {
            let (mut sw, mut sl) = (0.0, 0.0);
            for i in k[0]..k[1] {
                let l = line.points[i].distance_to(line.points[i + 1]);
                sw += l * (line.widths[i] + line.widths[i + 1]) / 2.0;
                sl += l;
            }
            (sw, sl)
        })
        .collect();
    // Mikroodcinki (np. przejście między szerokościami) dołączamy do sąsiada o bliższej
    // szerokości – objętość zostaje, a linia nie dostaje ścieżki krótszej niż `MICRO`.
    const MICRO: f64 = 0.1 * SCALE;
    let mean = |s: (f64, f64)| if s.1 > 0.0 { s.0 / s.1 } else { 0.0 };
    while spans.len() > 1 {
        let Some(j) =
            (0..spans.len()).filter(|&j| spans[j].1 < MICRO).min_by(|&a, &b| spans[a].1.total_cmp(&spans[b].1))
        else {
            break;
        };
        let w = mean(spans[j]);
        let into_prev = match (j.checked_sub(1), spans.get(j + 1)) {
            (Some(p), Some(&next)) => (mean(spans[p]) - w).abs() <= (mean(next) - w).abs(),
            (Some(_), None) => true,
            _ => false,
        };
        let (k, gone) = if into_prev { (j - 1, j) } else { (j + 1, j + 1) };
        let m = spans.remove(j);
        let k = if k > j { k - 1 } else { k };
        spans[k].0 += m.0;
        spans[k].1 += m.1;
        // Wspólny wierzchołek odcinków znika.
        kept.remove(gone);
    }
    let means: Vec<f64> = spans
        .iter()
        .zip(kept.windows(2))
        .map(|(&s, k)| if s.1 > 0.0 { mean(s) } else { (line.widths[k[0]] + line.widths[k[1]]) / 2.0 })
        .collect();
    let mut out = VarLine { points: vec![line.points[kept[0]]], widths: vec![means[0]] };
    for (j, &w) in means.iter().enumerate() {
        if j > 0 && (w - means[j - 1]).abs() > 1e-9 {
            out.points.push(line.points[kept[j]]);
            out.widths.push(w);
        }
        out.points.push(line.points[kept[j + 1]]);
        out.widths.push(w);
    }
    out
}

/// Dzieli linię na odcinki o szerokości z przedziału [`min`, ∞): węższe miejsca przerywają linię,
/// szersze niż `max` są przycinane do `max`.
pub fn split_by_width(line: &VarLine, min: f64, max: f64) -> Vec<VarLine> {
    let mut out = Vec::new();
    let mut cur = VarLine { points: Vec::new(), widths: Vec::new() };
    for (p, &w) in line.points.iter().zip(&line.widths) {
        if w < min {
            if cur.points.len() >= 2 {
                out.push(std::mem::replace(&mut cur, VarLine { points: Vec::new(), widths: Vec::new() }));
            } else {
                cur.points.clear();
                cur.widths.clear();
            }
            continue;
        }
        cur.points.push(*p);
        cur.widths.push(w.min(max));
    }
    if cur.points.len() >= 2 {
        out.push(cur);
    }
    out
}

/// Odcinki linii pogrupowane w ścieżki o (prawie) stałej szerokości: `(punkty, szerokość)`.
/// Kolejne grupy stykają się końcami, więc drukują się bez przejazdu.
pub fn width_runs(line: &VarLine, tolerance: f64) -> Vec<(Vec<Point>, f64)> {
    let mut out: Vec<(Vec<Point>, f64)> = Vec::new();
    let mut pts = vec![line.points[0]];
    let (mut sum_w, mut sum_l) = (0.0_f64, 0.0_f64);
    let mut first_w = f64::NAN;
    for i in 1..line.points.len() {
        let w = (line.widths[i - 1] + line.widths[i]) / 2.0;
        let l = line.points[i - 1].distance_to(line.points[i]) / SCALE;
        if l <= 0.0 {
            // Podwojony wierzchołek (skok szerokości, [`simplify`]) – bez objętości.
            continue;
        }
        if !first_w.is_nan() && (w - first_w).abs() > tolerance {
            out.push((std::mem::replace(&mut pts, vec![line.points[i - 1]]), sum_w / sum_l.max(1e-9)));
            sum_w = 0.0;
            sum_l = 0.0;
            first_w = f64::NAN;
        }
        if first_w.is_nan() {
            first_w = w;
        }
        pts.push(line.points[i]);
        sum_w += w * l;
        sum_l += l;
    }
    if pts.len() >= 2 {
        out.push((pts, sum_w / sum_l.max(1e-9)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(contour: Polygon) -> ExPolygon {
        ExPolygon { contour, holes: Vec::new() }
    }

    #[test]
    fn simplify_keeps_corners_and_width_changes() {
        // Prosta z łamaniem i skokiem szerokości, próbkowana co 0,05 mm.
        let mut line = VarLine { points: Vec::new(), widths: Vec::new() };
        for i in 0..=200 {
            let x = i as f64 * 0.05;
            let y = if x <= 5.0 { 0.0 } else { x - 5.0 };
            line.points.push(from_mm(x, y + if i % 2 == 0 { 0.005 } else { -0.005 }));
            line.widths.push(if x < 2.5 { 0.4 } else { 0.6 });
        }
        let s = simplify(&line, 0.02, 0.05);
        assert!(s.points.len() <= 6, "{}", s.points.len());
        assert_eq!(s.points.first(), line.points.first());
        assert_eq!(s.points.last(), line.points.last());
        assert!(s.points.iter().any(|p| (p.x as f64 / SCALE - 5.0).abs() < 0.06), "łamanie zachowane");
        let has = |x: f64| s.widths.iter().any(|&w| (w - x).abs() < 0.005);
        assert!(has(0.4) && has(0.6), "{:?}", s.widths);
        // Ta sama objętość (długość × szerokość) co przed uproszczeniem.
        let volume = |l: &VarLine| -> f64 {
            l.points.windows(2).zip(l.widths.windows(2)).map(|(p, w)| p[0].distance_to(p[1]) * (w[0] + w[1])).sum()
        };
        assert!((volume(&s) / volume(&line) - 1.0).abs() < 0.03, "{} vs {}", volume(&s), volume(&line));
        assert!((s.length_mm() - (5.0 + 5.0 * 2f64.sqrt())).abs() < 0.1, "{}", s.length_mm());
    }

    #[test]
    fn simplify_keeps_volume_of_each_run_at_width_step() {
        // 10 mm linii 0,45 mm, potem 1 mm linii 0,9 mm (próbki co 0,05 mm). Objętość liczona
        // tak jak przy emisji: ścieżki z `width_runs` (długość × szerokość).
        let mut line = VarLine { points: Vec::new(), widths: Vec::new() };
        for i in 0..=220 {
            let x = i as f64 * 0.05;
            line.points.push(from_mm(x, 0.0));
            line.widths.push(if x <= 10.0 { 0.45 } else { 0.9 });
        }
        let emitted = |l: &VarLine| -> (f64, f64) {
            let runs = width_runs(l, 0.025);
            let len = |pts: &[Point]| pts.windows(2).map(|w| w[0].distance_to(w[1]) / SCALE).sum::<f64>();
            let narrow: f64 = runs.iter().filter(|r| r.1 < 0.6).map(|r| len(&r.0) * r.1).sum();
            let total: f64 = runs.iter().map(|r| len(&r.0) * r.1).sum();
            (narrow, total)
        };
        let s = simplify(&line, 0.02, 0.1);
        assert!(s.points.len() <= 4, "{:?}", s.points.len());
        let (n0, t0) = emitted(&line);
        let (n1, t1) = emitted(&s);
        assert!((t1 / t0 - 1.0).abs() < 0.01, "{t1} vs {t0}");
        // Długi wąski odcinek nie dostaje połowy skoku szerokości.
        assert!((n1 / n0 - 1.0).abs() < 0.01, "{n1} vs {n0}");
        assert!(width_runs(&s, 0.025).iter().all(|r| r.0.len() >= 2 && r.0[0] != r.0[1]));
    }

    fn rect(w: f64, h: f64) -> ExPolygon {
        ex(Polygon::new(vec![
            Point::from_mm(0.0, 0.0),
            Point::from_mm(w, 0.0),
            Point::from_mm(w, h),
            Point::from_mm(0.0, h),
        ]))
    }

    #[test]
    fn strip_gives_centerline_with_its_width() {
        let lines = centerlines(&[rect(10.0, 0.3)], 0.05);
        let total: f64 = lines.iter().map(VarLine::length_mm).sum();
        assert!(total > 9.0 && total < 10.8, "{total}");
        for l in &lines {
            for (p, w) in l.points.iter().zip(&l.widths).filter(|(_, w)| **w > 0.25) {
                let y = p.y as f64 / SCALE;
                assert!((y - 0.15).abs() < 0.03, "y = {y}");
                if p.x as f64 / SCALE > 0.5 && (p.x as f64 / SCALE) < 9.5 {
                    assert!((w - 0.3).abs() < 0.03, "w = {w}");
                }
            }
        }
    }

    #[test]
    fn wedge_width_grows() {
        // Klin: szerokość od 0.1 do 0.6 mm na długości 10 mm.
        let wedge = ex(Polygon::new(vec![
            Point::from_mm(0.0, -0.05),
            Point::from_mm(10.0, -0.3),
            Point::from_mm(10.0, 0.3),
            Point::from_mm(0.0, 0.05),
        ]));
        let lines = centerlines(&[wedge], 0.05);
        let pts: Vec<(f64, f64)> =
            lines.iter().flat_map(|l| l.points.iter().zip(&l.widths).map(|(p, w)| (p.x as f64 / SCALE, *w))).collect();
        let near = |x: f64| pts.iter().min_by(|a, b| (a.0 - x).abs().total_cmp(&(b.0 - x).abs())).unwrap().1;
        assert!((near(2.0) - 0.2).abs() < 0.05, "{}", near(2.0));
        assert!((near(8.0) - 0.5).abs() < 0.06, "{}", near(8.0));
    }

    #[test]
    fn runs_split_on_width_change() {
        let line = VarLine {
            points: (0..5).map(|i| Point::from_mm(i as f64, 0.0)).collect(),
            widths: vec![0.3, 0.3, 0.3, 0.5, 0.5],
        };
        let runs = width_runs(&line, 0.05);
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].0.last(), runs[1].0.first());
        let parts = split_by_width(&line, 0.4, 1.0);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].points.len(), 2);
    }
}
