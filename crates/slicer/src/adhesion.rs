// SPDX-License-Identifier: AGPL-3.0-or-later
//! Skirt, osłona (draft shield) i brim.
//!
//! - Skirt: pętle w odległości `skirt_distance` od obrysu wszystkiego, co leży na stole (model,
//!   podpory, tratwa, brim, wieża) na wysokości skirtu (`skirt_height` warstw albo – przy osłonie
//!   `draft_shield` – cały wydruk). `skirt_type = combined` – wokół otoczki wypukłej (jak Orca
//!   `Print::_make_skirt`), `perobject` – wokół każdej wyspy osobno (pętle bliskich wysp scalają
//!   się). Pętli przybywa, aż wyciśnięta długość filamentu osiągnie `min_skirt_length`.
//!   `single_loop_draft_shield` – nad pierwszą warstwą tylko jedna pętla. Pętle zaczynają się
//!   w kierunku `skirt_start_angle` od środka (Orca `Skirt::find_start_point`).
//! - Brim: pętle wokół konturów (zewnętrzny) i/lub w otworach (wewnętrzny) pierwszej warstwy,
//!   `brim_object_gap` od modelu; „uszy” – brim tylko w ostrych narożnikach (Orca
//!   `make_brim_ears_auto`).

use crate::params::{Brim, Params, spacing};
use crate::toolpath::{ExtrusionPath, Role};
use core_geom::clip::{self, Join};
use core_geom::{ExPolygon, Point, Polygon, Polyline, SCALE, convex_hull, scaled};

fn contours(ex: &[ExPolygon]) -> Vec<Polygon> {
    ex.iter().map(|e| e.contour.clone()).collect()
}

fn closed(poly: &Polygon) -> Polyline {
    let mut pts = poly.points.clone();
    if let Some(&f) = pts.first() {
        pts.push(f);
    }
    Polyline::new(pts)
}

/// Punkt konturu w odległości łukowej `s` od początku (kontur zamknięty, `cum` – narastające
/// długości krawędzi).
fn point_at(pts: &[(f64, f64)], cum: &[f64], perimeter: f64, s: f64) -> (f64, f64) {
    let s = s.rem_euclid(perimeter);
    let i = cum.partition_point(|&c| c <= s).saturating_sub(1).min(pts.len() - 1);
    let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
    let len = cum[i + 1] - cum[i];
    let t = if len > 0.0 { (s - cum[i]) / len } else { 0.0 };
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// Ostre wypukłe narożniki konturu (przeciwnie do wskazówek zegara) na uszy brimu: zakręt
/// mierzony między punktami odległymi o `window` mm po obwodzie po obu stronach wierzchołka,
/// narożnik o kącie mniejszym niż `max_angle`; z sąsiednich kandydatów (w promieniu 2·`window`)
/// zostaje najostrzejszy (uproszczone Orca `make_brim_ear_points`).
pub fn ear_points(contour: &Polygon, window: f64, max_angle: f64) -> Vec<Point> {
    let pts: Vec<(f64, f64)> =
        contour.points.iter().map(|p| (p.x as f64 / core_geom::SCALE, p.y as f64 / core_geom::SCALE)).collect();
    let n = pts.len();
    if n < 3 || max_angle <= 0.0 {
        return Vec::new();
    }
    let mut cum = vec![0.0; n + 1];
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        cum[i + 1] = cum[i] + (b.0 - a.0).hypot(b.1 - a.1);
    }
    let perimeter = cum[n];
    if perimeter <= 0.0 {
        return Vec::new();
    }
    let window = window.min(perimeter / 8.0);
    let cos_limit = ((180.0 - max_angle).to_radians()).cos();
    let ccw = contour.is_ccw();
    // (indeks, cos zakrętu, położenie po obwodzie)
    let mut cand: Vec<(usize, f64, f64)> = Vec::new();
    for i in 0..n {
        let p = pts[i];
        let (pa, pb) = if window > 0.0 {
            (point_at(&pts, &cum, perimeter, cum[i] - window), point_at(&pts, &cum, perimeter, cum[i] + window))
        } else {
            (pts[(i + n - 1) % n], pts[(i + 1) % n])
        };
        let a = (p.0 - pa.0, p.1 - pa.1);
        let b = (pb.0 - p.0, pb.1 - p.1);
        let (la, lb) = (a.0.hypot(a.1), b.0.hypot(b.1));
        if la < 1e-9 || lb < 1e-9 {
            continue;
        }
        let cross = a.0 * b.1 - a.1 * b.0;
        // Tylko narożniki wypukłe (zakręt w lewo dla konturu CCW).
        if (cross <= 0.0) == ccw {
            continue;
        }
        let dot = (a.0 * b.0 + a.1 * b.1) / (la * lb);
        if dot < cos_limit {
            cand.push((i, dot, cum[i]));
        }
    }
    cand.sort_by(|x, y| x.1.total_cmp(&y.1));
    let mut picked: Vec<(usize, f64)> = Vec::new();
    let suppress = (2.0 * window).max(0.01);
    for (i, _, arc) in cand {
        let near = picked.iter().any(|&(_, a)| {
            let d = (arc - a).abs();
            d.min(perimeter - d) < suppress
        });
        if !near {
            picked.push((i, arc));
        }
    }
    picked.into_iter().map(|(i, _)| contour.points[i]).collect()
}

fn circle(c: Point, r: f64) -> Polygon {
    let n = 32;
    Polygon::new(
        (0..n)
            .map(|k| {
                let a = std::f64::consts::TAU * k as f64 / n as f64;
                Point::new(c.x + scaled(r * a.cos()), c.y + scaled(r * a.sin()))
            })
            .collect(),
    )
}

/// Brim pierwszej warstwy wokół `islands` (już z kompensacją stopy słonia): ścieżki od
/// zewnątrz do środka i obszar zajęty przez model z brimem (dla skirtu).
pub fn brim(islands: &[ExPolygon], p: &Params, height: f64) -> (Vec<ExtrusionPath>, Vec<ExPolygon>) {
    let w = p.first_layer_width;
    let s = spacing(w, height);
    let ad = &p.adhesion;
    let mut footprint = islands.to_vec();
    if p.brim == Brim::None || p.brim_width <= 0.0 || ad.raft.is_some() || islands.is_empty() {
        return (Vec::new(), footprint);
    }
    // Obrys bez kompensacji stopy słonia (Orca `brim_use_efc_outline` wyłączone): brim zaczyna
    // się przy krawędzi modelu, nie przy zwężonej pierwszej warstwie.
    let base = if !ad.brim_efc_outline && p.elephant_foot > 0.0 {
        clip::offset(islands, scaled(p.elephant_foot), Join::Miter)
    } else {
        islands.to_vec()
    };
    let gap = ad.brim_gap.max(0.0);
    let count = (((p.brim_width - gap).max(0.0) - s / 2.0) / s + 1.0).floor().max(0.0) as i64;
    let ring = |k: i64| scaled(gap + s / 2.0 + k as f64 * s);
    let mut out = Vec::new();
    let outer = matches!(p.brim, Brim::Outer | Brim::Both);
    let inner = matches!(p.brim, Brim::Inner | Brim::Both);
    if outer {
        let solid: Vec<ExPolygon> =
            base.iter().map(|e| ExPolygon { contour: e.contour.clone(), holes: Vec::new() }).collect();
        let mut loops: Vec<Polygon> = Vec::new();
        for k in 0..count {
            let r = clip::offset(&solid, ring(k), Join::Round);
            loops.extend(contours(&r));
            if k == count - 1 {
                footprint =
                    clip::union(&[footprint, clip::offset(&solid, ring(k) + scaled(s / 2.0), Join::Round)].concat());
            }
        }
        for poly in loops.into_iter().rev() {
            out.push(ExtrusionPath::new(Role::Brim, poly.points, true, w, height));
        }
    }
    if inner {
        // Brim w otworach: pętle od krawędzi otworu do jego środka.
        let mut loops: Vec<Polygon> = Vec::new();
        for e in &base {
            for h in &e.holes {
                let mut hole = h.clone();
                if !hole.is_ccw() {
                    hole.reverse();
                }
                let hole = clip::union_polygons(&[hole]);
                for k in 0..count {
                    let r = clip::offset(&hole, -ring(k), Join::Round);
                    if r.is_empty() {
                        break;
                    }
                    for e in r {
                        loops.push(e.contour);
                        loops.extend(e.holes);
                    }
                }
            }
        }
        // Wyspy w otworach (np. inna część w środku pierścienia): pętle omijają je z odstępem.
        let inside: Vec<ExPolygon> = {
            let holes: Vec<ExPolygon> = base
                .iter()
                .flat_map(|e| e.holes.iter())
                .map(|h| {
                    let mut c = h.clone();
                    if !c.is_ccw() {
                        c.reverse();
                    }
                    ExPolygon { contour: c, holes: Vec::new() }
                })
                .collect();
            clip::intersection(&base, &clip::union(&holes))
        };
        if inside.is_empty() {
            for poly in loops {
                out.push(ExtrusionPath::new(Role::Brim, poly.points, true, w, height));
            }
        } else {
            let keep_out = clip::offset(&inside, scaled(gap + s / 2.0), Join::Round);
            let all = clip::offset(&base, scaled(p.brim_width + s), Join::Miter);
            let region = clip::difference(&all, &keep_out);
            let lines: Vec<Polyline> = loops.iter().map(closed).collect();
            for l in clip::clip_polylines(&lines, &region).into_iter().filter(|l| l.points.len() >= 2) {
                out.push(ExtrusionPath::new(Role::Brim, l.points, false, w, height));
            }
        }
    }
    if p.brim == Brim::Ears {
        // Uszy: koła w ostrych narożnikach (promień = szerokość brimu − odstęp − linia), w nich
        // odcinki pętli brimu.
        let size = p.brim_width - gap - s;
        if size > 0.0 {
            let start = clip::offset(&base, scaled(gap), Join::Round);
            let circles: Vec<Polygon> = start
                .iter()
                .flat_map(|e| ear_points(&e.contour, ad.ears_detection_length, ad.ears_max_angle))
                .map(|c| circle(c, size))
                .collect();
            if !circles.is_empty() {
                let ears = clip::difference(&clip::union_polygons(&circles), &start);
                let solid: Vec<ExPolygon> =
                    base.iter().map(|e| ExPolygon { contour: e.contour.clone(), holes: Vec::new() }).collect();
                let mut lines: Vec<Polyline> = Vec::new();
                for k in (0..count).rev() {
                    let r = clip::offset(&solid, ring(k), Join::Round);
                    lines.extend(clip::clip_polylines(&contours(&r).iter().map(closed).collect::<Vec<_>>(), &ears));
                }
                for l in lines.into_iter().filter(|l| l.points.len() >= 2) {
                    out.push(ExtrusionPath::new(Role::Brim, l.points, false, w, height));
                }
                footprint = clip::union(&[footprint, ears].concat());
            }
        }
    }
    (out, footprint)
}

/// Pętle skirtu (od najbliższej obiektom do najdalszej) wokół obszaru `base`, z punktem startu
/// w kierunku `skirt_start_angle`.
pub fn skirt_loops(base: &[ExPolygon], p: &Params, height: f64) -> Vec<Polygon> {
    let ad = &p.adhesion;
    let w = p.first_layer_width;
    let s = spacing(w, height);
    if base.is_empty() || p.skirt_loops == 0 {
        return Vec::new();
    }
    let base: Vec<ExPolygon> = if ad.skirt_per_object {
        base.to_vec()
    } else {
        let hull = convex_hull(base.iter().flat_map(|e| e.contour.points.iter().copied()));
        if hull.points.len() < 3 { base.to_vec() } else { vec![ExPolygon { contour: hull, holes: Vec::new() }] }
    };
    // Filament [mm] na mm pętli: przekrój linii (h · odstęp) / przekrój filamentu.
    let e_per_mm = height * s / ad.filament_area.max(1e-6);
    let mut loops: Vec<Polygon> = Vec::new();
    let mut extruded = 0.0;
    let mut k = 0i64;
    // Zabezpieczenie przed nieskończonością przy ogromnym `min_skirt_length`.
    while (k < p.skirt_loops as i64 || extruded < ad.min_skirt_length) && k < 1000 {
        let ring = clip::offset(&base, scaled(p.skirt_distance.max(0.0) + s / 2.0 + k as f64 * s), Join::Round);
        let cs = contours(&ring);
        if cs.is_empty() {
            break;
        }
        extruded += cs.iter().map(Polygon::perimeter_mm).sum::<f64>() * e_per_mm;
        loops.extend(cs);
        k += 1;
    }
    for poly in &mut loops {
        rotate_start(poly, ad.skirt_start_angle);
    }
    loops
}

/// Początek pętli w punkcie najbliższym kierunkowi `angle` [°] od środka jej obwiedni
/// (Orca `Skirt::find_start_point`).
fn rotate_start(poly: &mut Polygon, angle: f64) {
    let Some(bb) = core_geom::BoundingBox2::from_points(poly.points.iter().copied()) else { return };
    let (cx, cy) = ((bb.min.x + bb.max.x) as f64 / 2.0, (bb.min.y + bb.max.y) as f64 / 2.0);
    let r = (cx - bb.min.x as f64).hypot(cy - bb.min.y as f64);
    let a = angle.to_radians();
    let target = (cx + r * a.cos(), cy + r * a.sin());
    let Some(best) = (0..poly.points.len()).min_by(|&i, &j| {
        let d = |k: usize| (poly.points[k].x as f64 - target.0).hypot(poly.points[k].y as f64 - target.1);
        d(i).total_cmp(&d(j))
    }) else {
        return;
    };
    poly.points.rotate_left(best);
}

/// Ścieżki skirtu warstwy `li` (pętle `loops` od środka na zewnątrz): drukowane od zewnątrz,
/// nad pierwszą warstwą przy `single_loop_draft_shield` tylko najbliższa obiektom.
pub fn skirt_paths(loops: &[Polygon], p: &Params, li: usize, height: f64) -> Vec<ExtrusionPath> {
    let w = p.first_layer_width;
    let take = if li > 0 && p.adhesion.single_loop { loops.len().min(1) } else { loops.len() };
    loops[..take]
        .iter()
        .rev()
        .map(|poly| ExtrusionPath::new(Role::Skirt, poly.points.clone(), true, w, height))
        .collect()
}

/// Opis wyjścia obszaru `area` poza stół (`None` – mieści się; tolerancja 0,05 mm).
pub fn outside_bed(area: &[ExPolygon], p: &Params) -> Option<String> {
    let pts = || area.iter().flat_map(|e| e.contour.points.iter()).map(|q| (q.x as f64 / SCALE, q.y as f64 / SCALE));
    let eps = 0.05;
    if p.bed_circle {
        let r = p.bed_x / 2.0;
        let (cx, cy) = if p.bed_center_origin { (0.0, 0.0) } else { (r, r) };
        let far = pts().map(|(x, y)| (x - cx).hypot(y - cy)).fold(0.0, f64::max);
        return (far > r + eps).then(|| format!("r = {far:.1} > {r:.1} mm"));
    }
    let (x0, y0) = if p.bed_center_origin { (-p.bed_x / 2.0, -p.bed_y / 2.0) } else { (0.0, 0.0) };
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for (x, y) in pts() {
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    if lo.0 > hi.0 {
        return None;
    }
    let out = lo.0 < x0 - eps || lo.1 < y0 - eps || hi.0 > x0 + p.bed_x + eps || hi.1 > y0 + p.bed_y + eps;
    out.then(|| format!("X {:.1}…{:.1}, Y {:.1}…{:.1} mm", lo.0, hi.0, lo.1, hi.1))
}

/// Czy ustawienia obiektu zmieniają coś, co dotyczy całej płyty (skirt, osłona, tratwa) – te
/// są brane z płyty, ustawienia obiektu są pomijane.
pub fn plate_wide_differs(object: &Params, plate: &Params) -> bool {
    let (a, b) = (&object.adhesion, &plate.adhesion);
    object.skirt_loops != plate.skirt_loops
        || (object.skirt_distance - plate.skirt_distance).abs() > 1e-9
        || a.skirt_height != b.skirt_height
        || a.draft_shield != b.draft_shield
        || a.single_loop != b.single_loop
        || (a.min_skirt_length - b.min_skirt_length).abs() > 1e-9
        || a.skirt_per_object != b.skirt_per_object
        || (a.skirt_start_angle - b.skirt_start_angle).abs() > 1e-9
        || a.raft != b.raft
}

/// Czy dwa zestawy ustawień dają ten sam brim.
pub fn same_brim(a: &Params, b: &Params) -> bool {
    let (x, y) = (&a.adhesion, &b.adhesion);
    a.brim == b.brim
        && (a.brim_width - b.brim_width).abs() < 1e-9
        && (a.elephant_foot - b.elephant_foot).abs() < 1e-9
        && (a.first_layer_width - b.first_layer_width).abs() < 1e-9
        && (x.brim_gap - y.brim_gap).abs() < 1e-9
        && (x.ears_max_angle - y.ears_max_angle).abs() < 1e-9
        && (x.ears_detection_length - y.ears_detection_length).abs() < 1e-9
        && x.brim_efc_outline == y.brim_efc_outline
}

/// Brim obiektów o różnych ustawieniach brimu (jak Orca: brim należy do obiektu). `objects` –
/// wyspy pierwszej warstwy z ustawieniami; brim obiektu nie wchodzi na inne obiekty ani na brim
/// obiektów wcześniejszych (pętle przecięte w tym miejscu).
pub fn brim_objects(objects: &[(Vec<ExPolygon>, &Params)], height: f64) -> (Vec<ExtrusionPath>, Vec<ExPolygon>) {
    if let [(islands, q)] = objects {
        return brim(islands, q, height);
    }
    let mut paths = Vec::new();
    let mut taken: Vec<ExPolygon> = Vec::new();
    for (i, (islands, q)) in objects.iter().enumerate() {
        let (own, area) = brim(islands, q, height);
        let mut others: Vec<ExPolygon> = taken.clone();
        for (j, (o, _)) in objects.iter().enumerate() {
            if j != i {
                others.extend(o.iter().cloned());
            }
        }
        let s = spacing(q.first_layer_width, height);
        let others = clip::offset(&clip::union(&others), scaled(s / 2.0), Join::Miter);
        if others.is_empty() || clip::intersection(&area, &others).is_empty() {
            paths.extend(own);
        } else {
            let region = clip::difference(&clip::offset(&area, scaled(s), Join::Miter), &others);
            for path in own {
                let mut pts = path.points.clone();
                if path.closed
                    && let Some(&f) = pts.first()
                {
                    pts.push(f);
                }
                for l in clip::clip_polylines(&[Polyline::new(pts)], &region) {
                    if l.points.len() >= 2 {
                        paths.push(ExtrusionPath::new(Role::Brim, l.points, false, path.width, height));
                    }
                }
            }
        }
        taken = clip::union(&[taken, area].concat());
    }
    (paths, taken)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> ExPolygon {
        let p = |x: f64, y: f64| Point::new(scaled(x), scaled(y));
        ExPolygon { contour: Polygon::new(vec![p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)]), holes: Vec::new() }
    }

    #[test]
    fn ears_on_square_corners_only() {
        let sq = rect(0.0, 0.0, 20.0, 20.0);
        // Narożniki 90° < 125° – cztery uszy; bez narożników na krawędziach.
        assert_eq!(ear_points(&sq.contour, 1.0, 125.0).len(), 4);
        // Próg 80° – kąt prosty go przekracza, uszu brak.
        assert!(ear_points(&sq.contour, 1.0, 80.0).is_empty());
        // Okrąg (gęsty wielokąt) nie ma ostrych narożników.
        let c = circle(Point::new(0, 0), 10.0);
        assert!(ear_points(&c, 1.0, 125.0).is_empty());
    }

    #[test]
    fn combined_skirt_is_one_loop_around_hull() {
        let mut p = crate::regions::tests::params();
        p.skirt_loops = 1;
        p.adhesion.skirt_per_object = false;
        let base = vec![rect(0.0, 0.0, 10.0, 10.0), rect(50.0, 0.0, 60.0, 10.0)];
        assert_eq!(skirt_loops(&base, &p, 0.2).len(), 1);
        p.adhesion.skirt_per_object = true;
        assert_eq!(skirt_loops(&base, &p, 0.2).len(), 2);
    }

    #[test]
    fn min_skirt_length_adds_loops() {
        let mut p = crate::regions::tests::params();
        p.skirt_loops = 1;
        let base = vec![rect(0.0, 0.0, 10.0, 10.0)];
        assert_eq!(skirt_loops(&base, &p, 0.2).len(), 1);
        // Pętla ~45–60 mm ≈ 1,6–2 mm filamentu 1,75 mm: 5 mm filamentu wymaga trzech pętli.
        p.adhesion.min_skirt_length = 5.0;
        let n = skirt_loops(&base, &p, 0.2).len();
        assert_eq!(n, 3);
    }

    #[test]
    fn skirt_starts_at_angle() {
        let mut p = crate::regions::tests::params();
        p.adhesion.skirt_start_angle = 0.0;
        let loops = skirt_loops(&[rect(0.0, 0.0, 10.0, 10.0)], &p, 0.2);
        // Kierunek 0° – najbardziej na prawo (x maksymalne).
        let start = loops[0].points[0];
        let max_x = loops[0].points.iter().map(|q| q.x).max().unwrap();
        assert!(max_x - start.x < scaled(0.5), "start {start:?}");
    }

    #[test]
    fn brim_gap_inner_and_ears() {
        let mut p = crate::regions::tests::params();
        p.brim_width = 3.0;
        let mut island = rect(0.0, 0.0, 20.0, 20.0);
        let mut hole = rect(5.0, 5.0, 15.0, 15.0).contour;
        hole.reverse();
        island.holes.push(hole);
        let islands = vec![island];
        p.brim = Brim::Outer;
        p.adhesion.brim_gap = 0.5;
        let (outer, _) = brim(&islands, &p, 0.2);
        assert!(!outer.is_empty());
        // Najbliższa pętla: odstęp + pół linii od modelu.
        let inside = Polygon::new(rect(-0.5, -0.5, 20.5, 20.5).contour.points);
        let touching =
            outer.iter().flat_map(|q| q.points.iter()).filter(|q| inside.contains(**q) && !inside.on_edge(**q)).count();
        assert_eq!(touching, 0, "brim przy modelu mimo odstępu");
        p.brim = Brim::Inner;
        let (inner, _) = brim(&islands, &p, 0.2);
        assert!(!inner.is_empty());
        assert!(inner.iter().flat_map(|q| q.points.iter()).all(|q| q.x > scaled(5.0) && q.x < scaled(15.0)));
        p.brim = Brim::Ears;
        p.brim_width = 5.0;
        let (ears, _) = brim(&islands, &p, 0.2);
        assert!(!ears.is_empty() && ears.iter().all(|e| !e.closed));
        // Uszy tylko przy narożnikach – nic na środku boku.
        let mid = Point::new(scaled(10.0), scaled(-1.0));
        assert!(ears.iter().flat_map(|e| e.points.iter()).all(|q| q.distance_to(mid) > scaled(3.0) as f64));
    }

    /// Brim wewnętrzny omija wyspę leżącą w otworze.
    #[test]
    fn inner_brim_avoids_island_in_hole() {
        let mut p = crate::regions::tests::params();
        p.brim = Brim::Inner;
        p.brim_width = 5.0;
        let mut ring = rect(0.0, 0.0, 30.0, 30.0);
        let mut hole = rect(5.0, 5.0, 25.0, 25.0).contour;
        hole.reverse();
        ring.holes.push(hole);
        let islands = vec![ring, rect(13.0, 13.0, 17.0, 17.0)];
        let (paths, _) = brim(&islands, &p, 0.2);
        assert!(!paths.is_empty());
        let near = |q: &Point| {
            let (x, y) = (q.x as f64 / SCALE, q.y as f64 / SCALE);
            let dx = (13.0 - x).max(x - 17.0).max(0.0);
            let dy = (13.0 - y).max(y - 17.0).max(0.0);
            dx.hypot(dy) < 0.2
        };
        assert!(paths.iter().flat_map(|e| e.points.iter()).all(|q| !near(q)), "brim na wyspie w otworze");
    }
}
