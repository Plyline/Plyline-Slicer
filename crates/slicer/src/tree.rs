// SPDX-License-Identifier: AGPL-3.0-or-later
//! Podpory drzewiaste.
//!
//! Pod nawisem (po warstwach interfejsu) rozmieszczamy czubki: siatka co
//! `tip_distance` plus punkty wzdłuż krawędzi nawisu. Każdy czubek to węzeł,
//! który schodzi warstwa po warstwie:
//! - przesuwa się do najbliższego sąsiada (najwyżej h·tan(kąt gałęzi) na warstwę),
//!   a bliskie węzły łączą się w jeden grubszy pień,
//! - jest odpychany od ścian modelu na odstęp XY + własny promień,
//! - trafiając w górną powierzchnię modelu kończy się na niej
//!   (przy „tylko od stołu” cała gałąź jest usuwana),
//! - średnica rośnie w dół o 2·h·tan(kąt przyrostu) na warstwę.
//!
//! Obszar podpór warstwy to suma kół węzłów minus model z odstępem XY.

use crate::params::{Params, SupportParams, TreeParams, TreeStyle};
use crate::slice::LayerSpec;
use crate::support::{SupportLayer, gap_layers, overhangs};
use core_geom::clip::{self, Join};
use core_geom::{ExPolygon, Point, Polygon, SCALE, scaled};
use rayon::prelude::*;

/// Nawis węższy niż to (mm) nie dostaje interfejsu – podpierają go same czubki.
const WIDE_MM: f64 = 2.0;

/// Styl hybrydowy: nawisy o większym polu [mm²] dostają zwykłe podpory (Orca
/// `thresh_big_overhang` = (10 mm)²).
const BIG_OVERHANG_MM2: f64 = 100.0;

#[derive(Debug, Clone)]
struct Node {
    x: f64,
    y: f64,
    /// warstwy od czubka (do wzrostu średnicy)
    depth: f64,
    /// liczba czubków, które się tu zbiegły (waga przy łączeniu)
    weight: f64,
    /// węzły warstwy wyżej, które spływają do tego
    prev: Vec<usize>,
}

/// Przeszkoda na jednej warstwie: wyspy modelu (test „w środku”) i ich krawędzie w mm.
struct Obstacle {
    islands: Vec<ExPolygon>,
    rings: Vec<Ring>,
}

struct Ring {
    pts: Vec<(f64, f64)>,
    min: (f64, f64),
    max: (f64, f64),
}

fn mm(p: Point) -> (f64, f64) {
    (p.x as f64 / SCALE, p.y as f64 / SCALE)
}

fn pt(x: f64, y: f64) -> Point {
    Point::new(scaled(x), scaled(y))
}

impl Obstacle {
    fn new(islands: &[ExPolygon]) -> Obstacle {
        let simple = clip::simplify(islands, scaled(0.05));
        let mut rings = Vec::new();
        for e in &simple {
            for poly in std::iter::once(&e.contour).chain(e.holes.iter()) {
                let pts: Vec<(f64, f64)> = poly.points.iter().map(|&p| mm(p)).collect();
                if pts.len() < 2 {
                    continue;
                }
                let min = pts.iter().fold((f64::MAX, f64::MAX), |a, p| (a.0.min(p.0), a.1.min(p.1)));
                let max = pts.iter().fold((f64::MIN, f64::MIN), |a, p| (a.0.max(p.0), a.1.max(p.1)));
                rings.push(Ring { pts, min, max });
            }
        }
        Obstacle { islands: simple, rings }
    }

    fn inside(&self, x: f64, y: f64) -> bool {
        let p = pt(x, y);
        self.islands.iter().any(|e| e.contains(p))
    }

    /// Najbliższy punkt krawędzi modelu (pomijając pierścienie dalsze niż `reach`).
    fn nearest(&self, x: f64, y: f64, reach: f64) -> Option<(f64, f64, f64)> {
        let mut best: Option<(f64, f64, f64)> = None;
        for r in &self.rings {
            let dx = (r.min.0 - x).max(x - r.max.0).max(0.0);
            let dy = (r.min.1 - y).max(y - r.max.1).max(0.0);
            if dx * dx + dy * dy > reach * reach {
                continue;
            }
            let n = r.pts.len();
            for i in 0..n {
                let a = r.pts[i];
                let b = r.pts[(i + 1) % n];
                let (ex, ey) = (b.0 - a.0, b.1 - a.1);
                let len2 = ex * ex + ey * ey;
                let t = if len2 > 0.0 { (((x - a.0) * ex + (y - a.1) * ey) / len2).clamp(0.0, 1.0) } else { 0.0 };
                let (qx, qy) = (a.0 + ex * t, a.1 + ey * t);
                let d = ((qx - x).powi(2) + (qy - y).powi(2)).sqrt();
                if best.is_none_or(|b| d < b.2) {
                    best = Some((qx, qy, d));
                }
            }
        }
        best
    }

    /// Pozycja w odległości co najmniej `need` od modelu (None = kolizji nie da się usunąć).
    fn push_out(&self, mut x: f64, mut y: f64, need: f64) -> Option<(f64, f64)> {
        for _ in 0..4 {
            let inside = self.inside(x, y);
            let reach = if inside { f64::MAX } else { need };
            let Some((qx, qy, d)) = self.nearest(x, y, reach) else {
                return Some((x, y));
            };
            if !inside && d >= need - 1e-6 {
                return Some((x, y));
            }
            if d < 1e-9 {
                return None;
            }
            // Kierunek na zewnątrz modelu.
            let (ux, uy) = if inside { ((qx - x) / d, (qy - y) / d) } else { ((x - qx) / d, (y - qy) / d) };
            x = qx + ux * (need + 1e-3);
            y = qy + uy * (need + 1e-3);
        }
        let ok = !self.inside(x, y) && self.nearest(x, y, need).is_none_or(|n| n.2 >= need * 0.9);
        ok.then_some((x, y))
    }
}

fn circle(x: f64, y: f64, r: f64) -> Polygon {
    let n = 20;
    Polygon::new(
        (0..n)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                pt(x + r * a.cos(), y + r * a.sin())
            })
            .collect(),
    )
}

/// Czubki pod nawisem: siatka (wyrównana globalnie) i punkty wzdłuż krawędzi.
fn tips(area: &[ExPolygon], d: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for e in area {
        let Some(bb) = e.contour.bounding_box() else { continue };
        let (x0, y0) = mm(bb.min);
        let (x1, y1) = mm(bb.max);
        let mut gy = (y0 / d).ceil() * d;
        while gy <= y1 {
            let mut gx = (x0 / d).ceil() * d;
            while gx <= x1 {
                if e.contains(pt(gx, gy)) {
                    out.push((gx, gy));
                }
                gx += d;
            }
            gy += d;
        }
        // Krawędź: co `d` po obwodzie (wąskie paski nie złapią punktu siatki).
        for poly in std::iter::once(&e.contour).chain(e.holes.iter()) {
            let pts: Vec<(f64, f64)> = poly.points.iter().map(|&p| mm(p)).collect();
            let mut carry = 0.0;
            for i in 0..pts.len() {
                let a = pts[i];
                let b = pts[(i + 1) % pts.len()];
                let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
                let mut t = carry;
                while t < len {
                    out.push((a.0 + (b.0 - a.0) * t / len, a.1 + (b.1 - a.1) * t / len));
                    t += d;
                }
                carry = t - len;
            }
        }
    }
    out
}

pub fn generate(
    slices: &[Vec<ExPolygon>],
    specs: &[LayerSpec],
    p: &Params,
    sp: &SupportParams,
    tp: &TreeParams,
    paint: &[crate::paint::LayerPaint],
) -> Vec<SupportLayer> {
    let over = overhangs(slices, specs, p, sp, paint);
    if tp.style != TreeStyle::Hybrid {
        return branches(slices, specs, p, sp, tp, &over);
    }
    // Hybrydowe: duże płaskie nawisy na zwykłych podporach, reszta na gałęziach.
    let (big, small): (Vec<Vec<ExPolygon>>, Vec<Vec<ExPolygon>>) = over
        .into_iter()
        .map(|o| o.into_iter().partition(|e| clip::area_mm2(std::slice::from_ref(e)) > BIG_OVERHANG_MM2))
        .unzip();
    let trees = branches(slices, specs, p, sp, tp, &small);
    if big.iter().all(|b| b.is_empty()) {
        return trees;
    }
    let normal = crate::support::normal(slices, p, sp, &big);
    trees
        .into_par_iter()
        .zip(normal)
        .map(|(t, n)| {
            let u = |a: Vec<ExPolygon>, b: Vec<ExPolygon>| if b.is_empty() { a } else { clip::union(&[a, b].concat()) };
            let interface = u(t.interface, n.interface);
            let base = clip::difference(&u(t.base, n.base), &interface);
            SupportLayer { base, interface, contact: u(t.contact, n.contact), bottom: Vec::new() }
        })
        .collect()
}

/// Gałęzie pod nawisami `over`.
fn branches(
    slices: &[Vec<ExPolygon>],
    specs: &[LayerSpec],
    p: &Params,
    sp: &SupportParams,
    tp: &TreeParams,
    over: &[Vec<ExPolygon>],
) -> Vec<SupportLayer> {
    let _ = specs;
    let n = slices.len();
    let top_gap = gap_layers(sp.top_z, p.layer_height);
    let bottom_gap = gap_layers(sp.bottom_z, p.layer_height);
    let xy = sp.xy_distance;
    // Organiczne: łączenie gałęzi pod preferowanym (łagodniejszym) kątem.
    let angle = if tp.angle_slow > 0.0 { tp.angle_slow.min(tp.branch_angle) } else { tp.branch_angle };
    let max_move = p.layer_height * angle.clamp(0.0, 80.0).to_radians().tan();
    let tip_r = (tp.tip_diameter / 2.0).max(sp.width / 2.0);
    let max_r = (tp.max_diameter / 2.0).max(tip_r);
    let grow = p.layer_height * tp.diameter_angle.clamp(0.0, 45.0).to_radians().tan();
    let radius = |nd: &Node| (tip_r + nd.depth * grow).min(max_r);
    // „Strong”: gałęzie przyciągają się z mniejszej odległości – mniej łączenia, więcej pni.
    let influence = if tp.style == TreeStyle::Strong { 1.5 } else { 3.0 } * tp.tip_distance;
    let obstacles: Vec<Obstacle> = slices.iter().map(|s| Obstacle::new(s)).collect();

    // Interfejs tylko pod szerokimi (płaskimi) nawisami; wąskie paski na skosach
    // podpierają bezpośrednio czubki gałęzi – interfejs byłby tam schodkowymi
    // paskami w powietrzu.
    let wide: Vec<Vec<ExPolygon>> = over.iter().map(|o| clip::opening(o, scaled(WIDE_MM / 2.0))).collect();
    let thin: Vec<Vec<ExPolygon>> = over.iter().zip(&wide).map(|(o, w)| clip::difference(o, w)).collect();
    // Warstwa, na której zaczynają się czubki dla nawisu warstwy `o`.
    let tip_layer_wide = |o: usize| o.checked_sub(1 + top_gap + sp.interface_layers);
    let tip_layer_thin = |o: usize| o.checked_sub(1 + top_gap);

    let mut layers: Vec<Vec<Node>> = vec![Vec::new(); n];
    for k in (0..n).rev() {
        // 1. Węzły z warstwy wyżej; te, które trafiają w górę modelu, kończą się.
        let mut cur: Vec<Node> = Vec::new();
        if k + 1 < n {
            for (i, up) in layers[k + 1].iter().enumerate() {
                let lands = (0..=bottom_gap.min(k)).any(|j| obstacles[k - j].inside(up.x, up.y));
                if lands {
                    continue;
                }
                cur.push(Node { x: up.x, y: up.y, depth: up.depth + 1.0, weight: up.weight, prev: vec![i] });
            }
        }

        // 2. Przyciąganie do najbliższego sąsiada.
        let targets: Vec<Option<(f64, f64)>> = (0..cur.len())
            .map(|i| {
                (0..cur.len())
                    .filter(|&j| j != i)
                    .map(|j| (j, (cur[j].x - cur[i].x).hypot(cur[j].y - cur[i].y)))
                    .filter(|&(_, d)| d < influence)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(j, _)| (cur[j].x, cur[j].y))
            })
            .collect();
        let mut kept = Vec::with_capacity(cur.len());
        for (mut nd, target) in cur.into_iter().zip(targets) {
            let (ox, oy) = (nd.x, nd.y);
            if let Some((tx, ty)) = target {
                let d = (tx - nd.x).hypot(ty - nd.y);
                let step = max_move.min(d / 2.0);
                if d > 1e-9 {
                    nd.x += (tx - nd.x) / d * step;
                    nd.y += (ty - nd.y) / d * step;
                }
            }
            // 3. Odstęp od ścian modelu; gdy się nie da – próba z pozycji sprzed ruchu.
            let need = xy + radius(&nd);
            let fixed = obstacles[k].push_out(nd.x, nd.y, need).or_else(|| obstacles[k].push_out(ox, oy, need));
            if let Some((x, y)) = fixed {
                nd.x = x;
                nd.y = y;
                kept.push(nd);
            }
        }
        let mut cur = kept;

        // 4. Łączenie bliskich węzłów.
        let mut i = 0;
        while i < cur.len() {
            let mut j = i + 1;
            while j < cur.len() {
                let d = (cur[j].x - cur[i].x).hypot(cur[j].y - cur[i].y);
                if d < radius(&cur[i]).max(radius(&cur[j])) {
                    let b = cur.swap_remove(j);
                    let a = &mut cur[i];
                    let w = a.weight + b.weight;
                    a.x = (a.x * a.weight + b.x * b.weight) / w;
                    a.y = (a.y * a.weight + b.y * b.weight) / w;
                    a.weight = w;
                    a.depth = a.depth.max(b.depth);
                    a.prev.extend(b.prev);
                    j = i + 1;
                } else {
                    j += 1;
                }
            }
            i += 1;
        }

        // 5. Nowe czubki pod nawisami (pomijane, gdy w pobliżu jest już gałąź).
        let mut sources: Vec<&Vec<ExPolygon>> = Vec::new();
        for o in k + 1..n {
            if tip_layer_wide(o) == Some(k) && !wide[o].is_empty() {
                sources.push(&wide[o]);
            }
            if tip_layer_thin(o) == Some(k) && !thin[o].is_empty() {
                sources.push(&thin[o]);
            }
        }
        for area in sources {
            for (x, y) in tips(area, tp.tip_distance) {
                if cur.iter().any(|c| (c.x - x).hypot(c.y - y) < tp.tip_distance / 2.0) {
                    continue;
                }
                let nd = Node { x, y, depth: 0.0, weight: 1.0, prev: Vec::new() };
                if let Some((x, y)) = obstacles[k].push_out(x, y, xy + tip_r) {
                    cur.push(Node { x, y, ..nd });
                }
            }
        }
        layers[k] = cur;
    }

    // „Tylko od stołu”: zostają gałęzie, które docierają do warstwy 0.
    let mut alive: Vec<Vec<bool>> = layers.iter().map(|l| vec![!sp.plate_only; l.len()]).collect();
    if sp.plate_only && n > 0 {
        alive[0].iter_mut().for_each(|a| *a = true);
        for k in 0..n - 1 {
            for (i, nd) in layers[k].iter().enumerate() {
                if alive[k][i] {
                    for &u in &nd.prev {
                        alive[k + 1][u] = true;
                    }
                }
            }
        }
    }

    // Model z narastającą sumą w dół (dla interfejsu przy „tylko od stołu”).
    let below_all: Vec<Vec<ExPolygon>> = if sp.plate_only {
        let mut acc: Vec<ExPolygon> = Vec::new();
        slices
            .iter()
            .map(|s| {
                let mut both = acc.clone();
                both.extend(s.iter().cloned());
                acc = clip::union(&both);
                acc.clone()
            })
            .collect()
    } else {
        Vec::new()
    };

    let clean = scaled(sp.width / 4.0);
    (0..n)
        .map(|k| {
            let gap = if k == 0 { sp.first_layer_gap.unwrap_or(xy) } else { xy };
            let keep_out = clip::offset(&slices[k], scaled(gap), Join::Miter);
            let mut blocked = keep_out.clone();
            for j in 1..=bottom_gap.min(k) {
                blocked.extend(slices[k - j].iter().cloned());
            }
            if sp.plate_only {
                blocked.extend(clip::offset(&below_all[k], scaled(xy), Join::Miter));
            }
            let blocked = clip::union(&blocked);

            // Interfejs: nawisy z warstw tuż nad tą (pod odstępem Z).
            let mut contact = Vec::new();
            for j in 0..sp.interface_layers {
                if let Some(o) = wide.get(k + 1 + top_gap + j) {
                    contact.extend(o.iter().cloned());
                }
            }
            let interface = if contact.is_empty() {
                Vec::new()
            } else {
                let c = clip::offset(&clip::union(&contact), scaled(sp.width / 2.0), Join::Miter);
                clip::opening(&clip::difference(&c, &blocked), clean)
            };
            let contact = match wide.get(k + 1 + top_gap) {
                Some(o) if !o.is_empty() && !interface.is_empty() => {
                    clip::intersection(&interface, &clip::offset(o, scaled(sp.width / 2.0), Join::Miter))
                }
                _ => Vec::new(),
            };

            // Brim pod pniami na stole (Orca `tree_support_brim_width`, automatycznie: szerszy
            // pod wyższymi gałęziami, 2–12 mm od osi).
            let brim = |nd: &Node| -> f64 {
                if k > 0 || p.adhesion.raft.is_some() {
                    return 0.0;
                }
                let r = radius(nd);
                match tp.brim_width {
                    Some(w) => w,
                    None => {
                        let branch_r = (tp.max_diameter / 2.0).max(0.1);
                        let h = nd.depth * p.layer_height;
                        ((r + h / branch_r * 0.5).min(12.0) - r).max(2.0)
                    }
                }
            };
            let circles: Vec<Polygon> = layers[k]
                .iter()
                .zip(&alive[k])
                .filter(|(_, a)| **a)
                .map(|(nd, _)| circle(nd.x, nd.y, radius(nd) + brim(nd)))
                .collect();
            let base = if circles.is_empty() {
                Vec::new()
            } else {
                let area = clip::difference(&clip::union_polygons(&circles), &blocked);
                clip::opening(&clip::difference(&area, &interface), clean)
            };
            SupportLayer { base, interface, contact, bottom: Vec::new() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slice::layer_specs;

    fn square(cx: f64, cy: f64, half: f64) -> Vec<ExPolygon> {
        clip::union_polygons(&[Polygon::new(vec![
            pt(cx - half, cy - half),
            pt(cx + half, cy - half),
            pt(cx + half, cy + half),
            pt(cx - half, cy + half),
        ])])
    }

    fn params(plate_only: bool) -> Params {
        let mut p = crate::regions::tests::params();
        p.support = Some(SupportParams {
            threshold_angle: 45.0,
            plate_only,
            top_z: 0.2,
            bottom_z: 0.2,
            xy_distance: 0.35,
            base_spacing: 2.5,
            interface_spacing: 0.5,
            interface_layers: 2,
            width: 0.45,
            tree: Some(TreeParams {
                branch_angle: 40.0,
                tip_distance: 5.0,
                tip_diameter: 0.8,
                max_diameter: 5.0,
                diameter_angle: 5.0,
                ..Default::default()
            }),
            ..Default::default()
        });
        p
    }

    fn run(slices: &[Vec<ExPolygon>], specs: &[LayerSpec], p: &Params) -> Vec<SupportLayer> {
        let sp = p.support.as_ref().unwrap();
        generate(slices, specs, p, sp, sp.tree.as_ref().unwrap(), &[])
    }

    #[test]
    fn mushroom_tree_reaches_bed_and_avoids_post() {
        // Słupek 10×10 do 15 mm, płyta 30×30×3 mm.
        let specs = layer_specs(0.2, 0.2, 18.0);
        let slices: Vec<Vec<ExPolygon>> = specs
            .iter()
            .map(|s| if s.z <= 15.0 + 1e-9 { square(50.0, 50.0, 5.0) } else { square(50.0, 50.0, 15.0) })
            .collect();
        let p = params(false);
        let sup = run(&slices, &specs, &p);
        let cap = specs.iter().position(|s| s.z > 15.0 + 1e-9).unwrap();
        assert!(sup[cap - 1].is_empty(), "odstęp Z");
        assert!(!sup[cap - 2].interface.is_empty());
        assert!(!sup[0].base.is_empty(), "gałęzie dochodzą do stołu");
        for (k, l) in sup.iter().enumerate() {
            let hit = clip::intersection(&l.footprint(), &slices[k]);
            assert!(clip::area_mm2(&hit) < 0.01, "warstwa {k}: podpora w modelu");
        }
        // Gałęzie łączą się: na stole mniej pola niż pod nawisem i mniej niż w zwykłych podporach.
        let tips_area = clip::area_mm2(&sup[cap - 4].base);
        let bed_area = clip::area_mm2(&sup[0].base);
        assert!(bed_area < 400.0, "pole na stole {bed_area}, pod nawisem {tips_area}");
    }

    #[test]
    fn slope_has_tips_but_no_interface() {
        // Odwrócony stożek schodkowy (skos ~30°): nawisy to wąskie pierścienie.
        let specs = layer_specs(0.2, 0.2, 10.0);
        let slices: Vec<Vec<ExPolygon>> =
            specs.iter().enumerate().map(|(i, _)| square(50.0, 50.0, 2.0 + 0.35 * i as f64)).collect();
        let sup = run(&slices, &specs, &params(false));
        assert!(sup.iter().all(|l| l.interface.is_empty()), "bez interfejsu na skosie");
        assert!(sup.iter().any(|l| !l.base.is_empty()), "czubki pod skosem");
        assert!(!sup[0].base.is_empty(), "gałęzie do stołu");
    }

    #[test]
    fn plate_only_tree_drops_branches_on_model() {
        // Płyta 20×20 nad szerokim klockiem 30×30 (wysokość 5 mm) – bez stołu pod nawisem.
        let specs = layer_specs(0.2, 0.2, 13.0);
        let slices: Vec<Vec<ExPolygon>> = specs
            .iter()
            .map(|s| {
                if s.z <= 5.0 + 1e-9 {
                    square(50.0, 50.0, 15.0)
                } else if s.z <= 10.0 + 1e-9 {
                    square(50.0, 50.0, 3.0)
                } else {
                    square(50.0, 50.0, 10.0)
                }
            })
            .collect();
        let on_model = run(&slices, &specs, &params(false));
        let mid = specs.iter().position(|s| s.z > 7.0).unwrap();
        assert!(!on_model[mid].base.is_empty(), "drzewo stoi na klocku");
        let plate = run(&slices, &specs, &params(true));
        assert!(plate[mid].base.is_empty(), "przy „tylko od stołu” brak gałęzi");
    }
}
