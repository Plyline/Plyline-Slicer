// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wypełnienie lightning: w każdej warstwie płaskie drzewo linii, które podpiera
//! pełne powierzchnie warstw wyżej i kończy się na ścianach. Idąc w dół, końce gałęzi
//! skracają się o wysokość warstwy (nachylenie 45°), więc każda linia leży na linii
//! pod nią, a pod dużymi płaskimi górami zostaje tylko rzadka sieć gałęzi.

use crate::regions::IslandSurfaces;
use crate::slice::LayerSpec;
use core_geom::clip;
use core_geom::{ExPolygon, Point, Polyline, scaled};

#[derive(Debug, Clone, Copy)]
struct Node {
    pos: Point,
    /// Rodzic w drzewie; `None` = węzeł przy ścianie (korzeń).
    parent: Option<usize>,
    alive: bool,
}

/// Deterministyczny skrót dwóch liczb całkowitych.
fn hash2(a: i64, b: i64) -> u64 {
    let mut h = (a as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (b as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^ (h >> 29)
}

/// Przesunięcie punktu siatki (-0.5..0.5 w każdej osi), stałe dla danej komórki.
fn jitter(ix: i64, iy: i64) -> (f64, f64) {
    let h = hash2(ix, iy);
    ((h & 0xffff) as f64 / 65535.0 - 0.5, ((h >> 16) & 0xffff) as f64 / 65535.0 - 0.5)
}

fn dist(a: Point, b: Point) -> f64 {
    ((a.x - b.x) as f64).hypot((a.y - b.y) as f64)
}

/// Najbliższy punkt na brzegu regionu.
fn nearest_boundary(region: &[ExPolygon], p: Point) -> Option<(Point, f64)> {
    let mut best: Option<(Point, f64)> = None;
    for ex in region {
        for poly in std::iter::once(&ex.contour).chain(&ex.holes) {
            let pts = &poly.points;
            for i in 0..pts.len() {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                let (abx, aby) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
                let len2 = abx * abx + aby * aby;
                let t = if len2 > 0.0 {
                    (((p.x - a.x) as f64 * abx + (p.y - a.y) as f64 * aby) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let q = Point::new(a.x + (abx * t) as i64, a.y + (aby * t) as i64);
                let d = dist(p, q);
                if best.is_none_or(|b| d < b.1) {
                    best = Some((q, d));
                }
            }
        }
    }
    best
}

/// Odległość punktu od odcinka.
fn seg_dist(p: Point, a: Point, b: Point) -> f64 {
    let (abx, aby) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let len2 = abx * abx + aby * aby;
    let t =
        if len2 > 0.0 { (((p.x - a.x) as f64 * abx + (p.y - a.y) as f64 * aby) / len2).clamp(0.0, 1.0) } else { 0.0 };
    ((p.x - a.x) as f64 - abx * t).hypot((p.y - a.y) as f64 - aby * t)
}

/// Odcinek leży w regionie (sprawdzane w kilku punktach).
fn inside(a: Point, b: Point, region: &[ExPolygon], step: f64) -> bool {
    let n = ((dist(a, b) / step).ceil() as usize).clamp(1, 64);
    (1..n).all(|k| {
        let t = k as f64 / n as f64;
        let p = Point::new(a.x + ((b.x - a.x) as f64 * t) as i64, a.y + ((b.y - a.y) as f64 * t) as i64);
        region.iter().any(|e| e.contains(p))
    })
}

/// Linie lightning dla każdej warstwy (przed przycięciem do wysp).
/// `gap` – odstęp punktów podparcia [mm] (z gęstości), `width` – szerokość linii [mm].
/// `prune_tan` – tg kąta przycinania końców gałęzi w dół (0 = drzewa sięgają pierwszej warstwy),
/// `straighten_tan` – tg kąta prostowania gałęzi w dół.
pub fn generate(
    surfaces: &[Vec<IslandSurfaces>],
    specs: &[LayerSpec],
    gap: f64,
    width: f64,
    prune_tan: f64,
    straighten_tan: f64,
) -> Vec<Vec<Polyline>> {
    let n = surfaces.len();
    let mut out = vec![Vec::new(); n];
    let mut nodes: Vec<Node> = Vec::new();
    let g = scaled(gap.max(width * 2.0));
    let step = scaled(width) as f64;

    for li in (0..n).rev() {
        let sparse: Vec<ExPolygon> =
            clip::union(&surfaces[li].iter().flat_map(|s| s.sparse.clone()).collect::<Vec<_>>());
        if sparse.is_empty() {
            nodes.clear();
            continue;
        }
        // 1. Przycięcie gałęzi o wysokość warstwy · tg kąta (od liści) i usunięcie węzłów poza regionem.
        let prune = scaled(specs[li].height * prune_tan) as f64;
        let mut children = vec![0usize; nodes.len()];
        for nd in nodes.iter().filter(|n| n.alive) {
            if let Some(p) = nd.parent {
                children[p] += 1;
            }
        }
        for i in 0..nodes.len() {
            if !nodes[i].alive || children[i] > 0 {
                continue;
            }
            match nodes[i].parent {
                Some(p) => {
                    let (a, b) = (nodes[i].pos, nodes[p].pos);
                    let d = dist(a, b);
                    if d <= prune {
                        nodes[i].alive = false;
                    } else {
                        let t = prune / d;
                        nodes[i].pos =
                            Point::new(a.x + ((b.x - a.x) as f64 * t) as i64, a.y + ((b.y - a.y) as f64 * t) as i64);
                    }
                }
                None => nodes[i].alive = false,
            }
        }
        // Prostowanie w dół (jak w Curze): węzeł w środku gałęzi przesuwa się o wysokość warstwy ·
        // tg(kąta) w stronę prostej między rodzicem a średnią dzieci – załamania gałęzi wygładzają
        // się warstwa po warstwie, więc gałęzie opadają ukośnie („skrzydła”). Węzeł, który dojdzie
        // do rodzica, łączy się z nim, a jego gałęzie przepinają się do rodzica – stąd rozwidlenia.
        let shift_s = scaled(specs[li].height * straighten_tan) as f64;
        let before: Vec<Point> = nodes.iter().map(|n| n.pos).collect();
        let mut kids: Vec<(i64, i64, i64)> = vec![(0, 0, 0); nodes.len()];
        for (i, n) in nodes.iter().enumerate() {
            if let Some(p) = n.parent
                && n.alive
            {
                let k = &mut kids[p];
                *k = (k.0 + before[i].x, k.1 + before[i].y, k.2 + 1);
            }
        }
        let mut merged = vec![false; nodes.len()];
        for i in 0..nodes.len() {
            let Some(p) = nodes[i].parent else { continue };
            let (sx, sy, cnt) = kids[i];
            if !nodes[i].alive || !nodes[p].alive || cnt == 0 {
                continue;
            }
            let (a, par) = (before[i], before[p]);
            let child = Point::new(sx / cnt, sy / cnt);
            // Rzut na odcinek rodzic–dzieci: cel prostowania.
            let (dx, dy) = ((child.x - par.x) as f64, (child.y - par.y) as f64);
            let l2 = dx * dx + dy * dy;
            let tt = if l2 > 0.0 {
                (((a.x - par.x) as f64 * dx + (a.y - par.y) as f64 * dy) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let target = Point::new(par.x + (dx * tt) as i64, par.y + (dy * tt) as i64);
            let d = dist(a, target);
            if d > 1.0 {
                let k = (shift_s / d).min(1.0);
                nodes[i].pos =
                    Point::new(a.x + ((target.x - a.x) as f64 * k) as i64, a.y + ((target.y - a.y) as f64 * k) as i64);
            }
            if dist(nodes[i].pos, par) < step {
                merged[i] = true;
            }
        }
        // Scalone węzły: ich dzieci przechodzą do najbliższego niescalonego przodka.
        let up = |mut k: usize, nodes: &[Node], merged: &[bool]| {
            while merged[k] {
                match nodes[k].parent {
                    Some(p) => k = p,
                    None => break,
                }
            }
            k
        };
        for i in 0..nodes.len() {
            if let Some(p) = nodes[i].parent
                && merged[p]
            {
                nodes[i].parent = Some(up(p, &nodes, &merged));
            }
        }
        for (i, m) in merged.iter().enumerate() {
            if *m {
                nodes[i].alive = false;
            }
        }
        for i in 0..nodes.len() {
            if nodes[i].alive && !sparse.iter().any(|e| e.contains(nodes[i].pos)) {
                // Węzeł poza obszarem wypełnienia (ściana się przesunęła) – staje się korzeniem przy ścianie
                // albo znika, jeśli jest liściem.
                nodes[i].alive = nodes.iter().any(|c| c.alive && c.parent == Some(i));
                if nodes[i].alive {
                    nodes[i].parent = None;
                }
            }
        }
        // Dzieci martwych rodziców tracą rodzica (podłączane do ściany niżej).
        for i in 0..nodes.len() {
            if let Some(p) = nodes[i].parent
                && !nodes[p].alive
            {
                nodes[i].parent = None;
            }
        }
        // Każdy korzeń musi leżeć przy ścianie – inaczej gałąź wisiałaby w powietrzu.
        // Korzeń w środku obszaru dostaje nowego rodzica: najbliższy punkt brzegu.
        let anchor = (step * 1.5).max(1.0);
        for i in 0..nodes.len() {
            if !nodes[i].alive || nodes[i].parent.is_some() {
                continue;
            }
            if let Some((q, d)) = nearest_boundary(&sparse, nodes[i].pos)
                && d > anchor
            {
                nodes.push(Node { pos: q, parent: None, alive: true });
                let k = nodes.len() - 1;
                nodes[i].parent = Some(k);
            }
        }

        // 2. Nowe punkty podparcia pod pełnymi powierzchniami warstwy wyżej.
        if li + 1 < n {
            let solid: Vec<ExPolygon> = surfaces[li + 1]
                .iter()
                .flat_map(|s| [s.solid.clone(), s.top.clone(), s.bridge.clone(), s.internal_bridge.clone()].concat())
                .collect();
            let need = clip::intersection(&clip::union(&solid), &sparse);
            let mut fresh: Vec<Point> = Vec::new();
            for ex in &need {
                let Some(bb) = core_geom::BoundingBox2::from_points(ex.contour.points.iter().copied()) else {
                    continue;
                };
                let mut any = false;
                // Globalna siatka (te same punkty na kolejnych warstwach) z deterministycznym
                // przesunięciem każdego punktu – bez regularnej siatki gałęzie nie układają się
                // w równoległe „grzebienie”, tylko w nieregularne drzewa jak w Curze.
                let (ix0, iy0) = (bb.min.y.div_euclid(g) - 1, bb.max.y.div_euclid(g) + 1);
                for iy in ix0..=iy0 {
                    for ix in (bb.min.x.div_euclid(g) - 1)..=(bb.max.x.div_euclid(g) + 1) {
                        let (jx, jy) = jitter(ix, iy);
                        let p = Point::new(
                            ix * g + g / 2 + (jx * 0.7 * g as f64) as i64,
                            iy * g + g / 2 + (jy * 0.7 * g as f64) as i64,
                        );
                        if ex.contains(p) {
                            fresh.push(p);
                            any = true;
                        }
                    }
                }
                if !any {
                    // Mała powierzchnia: jeden punkt w środku obwiedni, jeśli leży w środku.
                    let c = Point::new((bb.min.x + bb.max.x) / 2, (bb.min.y + bb.max.y) / 2);
                    if ex.contains(c) {
                        fresh.push(c);
                    }
                }
            }
            // Pomijamy punkty, które drzewo już podpiera: w promieniu połowy odstępu od gałęzi
            // (jak w Curze/Orce – żaden punkt powierzchni nie jest dalej od linii niż pół odstępu).
            let radius = g as f64 * 0.5;
            let near = |p: Point, nodes: &[Node]| {
                nodes.iter().any(|n| {
                    n.alive
                        && match n.parent {
                            Some(q) => seg_dist(p, n.pos, nodes[q].pos) < radius,
                            None => dist(n.pos, p) < radius,
                        }
                })
            };
            // Od najbliższych ściany: pierwsze punkty dostają gałąź do ściany, dalsze dołączają do
            // gałęzi rosnących od ścian – drzewa wyrastają ze wszystkich ścian do środka (jak w Curze),
            // zamiast jednego pnia ze środka z ośćmi wiszącymi na jednym zakotwieniu.
            let mut fresh: Vec<(Point, Point, f64)> = fresh
                .into_iter()
                .filter(|p| !near(*p, &nodes))
                .filter_map(|p| nearest_boundary(&sparse, p).map(|(q, d)| (p, q, d)))
                .collect();
            // Najpierw najbliższe ściany, a w podobnej odległości (pasmo co pół odstępu) kolejność
            // pseudolosowa – drzewa rosną od ścian, ale się rozgałęziają.
            let band = g as f64 * 0.5;
            fresh.sort_by_key(|(p, _, d)| ((d / band) as i64, hash2(p.x / 97, p.y / 89)));
            for (p, wall, dw) in fresh {
                if near(p, &nodes) {
                    continue;
                }
                // Najbliższy węzeł gałęzi (punkt podparcia, nie rzut na odcinek – stąd ukośne,
                // rozgałęzione linie) bliżej niż ściana – dołącz tam; inaczej nowa gałąź do ściany.
                let mut best: Option<(usize, Point, f64)> = None;
                for (i, n) in nodes.iter().enumerate().filter(|(_, n)| n.alive) {
                    let q = n.pos;
                    let d = dist(p, q);
                    if d < dw && best.is_none_or(|b| d < b.2) {
                        best = Some((i, q, d));
                    }
                }
                let parent = match best {
                    Some((i, q, _)) if inside(p, q, &sparse, step) => {
                        if dist(q, nodes[i].pos) < step {
                            Some(i)
                        } else {
                            // Rozgałęzienie w środku odcinka: nowy węzeł między `i` a jego rodzicem.
                            nodes.push(Node { pos: q, parent: nodes[i].parent, alive: true });
                            let k = nodes.len() - 1;
                            nodes[i].parent = Some(k);
                            Some(k)
                        }
                    }
                    _ => {
                        nodes.push(Node { pos: wall, parent: None, alive: true });
                        Some(nodes.len() - 1)
                    }
                };
                nodes.push(Node { pos: p, parent, alive: true });
            }
        }

        // 3. Linie warstwy: każda gałąź od liścia do ściany (bez powtarzania odcinków).
        let mut has_child = vec![false; nodes.len()];
        for nd in nodes.iter().filter(|n| n.alive) {
            if let Some(p) = nd.parent {
                has_child[p] = true;
            }
        }
        let mut used = vec![false; nodes.len()];
        let mut lines = Vec::new();
        for i in 0..nodes.len() {
            if !nodes[i].alive || has_child[i] {
                continue;
            }
            let mut pts = vec![nodes[i].pos];
            let mut cur = i;
            used[i] = true;
            while let Some(p) = nodes[cur].parent {
                pts.push(nodes[p].pos);
                if used[p] {
                    break;
                }
                used[p] = true;
                cur = p;
            }
            if pts.len() >= 2 {
                lines.push(Polyline::new(pts));
            }
        }
        out[li] = clip::clip_polylines(&lines, &clip::offset(&sparse, scaled(width / 2.0), clip::Join::Miter));
        nodes.retain(|_| true);
        // Kompaktowanie co jakiś czas – martwe węzły nie są potrzebne.
        if nodes.len() > 4096 && nodes.iter().filter(|n| !n.alive).count() * 2 > nodes.len() {
            let mut map = vec![usize::MAX; nodes.len()];
            let mut kept = Vec::new();
            for (i, nd) in nodes.iter().enumerate() {
                if nd.alive {
                    map[i] = kept.len();
                    kept.push(*nd);
                }
            }
            for nd in &mut kept {
                nd.parent = nd.parent.and_then(|p| (map[p] != usize::MAX).then_some(map[p]));
            }
            nodes = kept;
        }
    }
    out
}
