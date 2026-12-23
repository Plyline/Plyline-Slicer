// SPDX-License-Identifier: AGPL-3.0-or-later
//! Silnik cięcia FDM: siatka + rozwiązana konfiguracja → ścieżki ekstruzji warstwa po warstwie.
//!
//! Etapy: cięcie na kontury → obwody → podział wnętrza (rzadkie / pełne / górne / mosty)
//! → wypełnienie → skirt i brim → kolejność ścieżek i szew.

pub mod adaptive;
pub mod adhesion;
pub mod anchor;
pub mod arachne;
pub mod calib;
pub mod fuzzy;
pub mod infill;
pub mod interlock;
pub mod layer_actions;
pub mod layer_profile;
pub mod lightning;
pub mod medial;
pub mod mmu;
pub mod overhang;
pub mod paint;
pub mod params;
pub mod plan;
pub mod polyhole;
pub mod purge;
pub mod raft;
pub mod regions;
pub mod scarf;
pub mod sequential;
pub mod slice;
pub mod support;
pub mod toolpath;
pub mod tower;
pub mod travel;
pub mod tree;

use config::ResolvedConfig;
use core_geom::clip::{self, Join};
use core_geom::{ExPolygon, Point, Polygon, Polyline, Vec3, scaled, unscaled};
pub use layer_actions::{ActionKind, LayerAction};
use mesh::TriangleMesh;
use params::{Ironing, Params, SolidPattern, SparsePattern, WallSequence, spacing};
use plan::{IslandPlan, LineGroup, SeamState};
use rayon::prelude::*;
use regions::{IslandSurfaces, IslandWalls};
use thiserror::Error;
pub use toolpath::{ExtrusionPath, LayerOverrides, LayerToolpaths, Role, SliceResult, Stage};

#[derive(Debug, Error, PartialEq)]
pub enum SliceError {
    #[error("{}", i18n::tr!("model contains no triangles"))]
    EmptyMesh,
    #[error("{}", i18n::tr!("model does not fit in the printer build volume: {reason}", reason = .0))]
    OutsideBed(String),
    #[error("{}", i18n::tr!("invalid settings: {reason}", reason = .0))]
    BadParams(String),
    /// Druk po obiekcie: obiekty za blisko siebie albo za wysokie (kolizja z głowicą).
    #[error("{}", i18n::tr!("printing object by object: {reason}", reason = .0))]
    Sequential(String),
}

fn check_params(p: &Params) -> Result<(), SliceError> {
    let bad = |m: &str| Err(SliceError::BadParams(m.to_string()));
    if p.layer_height <= 0.0 || p.first_layer_height <= 0.0 {
        return bad(&i18n::tr!("layer height must be positive"));
    }
    for (name, w) in [
        ("initial_layer_line_width", p.first_layer_width),
        ("outer_wall_line_width", p.outer_wall_width),
        ("inner_wall_line_width", p.inner_wall_width),
        ("infill_line_width", p.infill_width),
        ("internal_solid_infill_line_width", p.solid_width),
        ("top_surface_line_width", p.top_width),
    ] {
        if spacing(w, p.layer_height.max(p.first_layer_height)) <= 0.0 {
            return Err(SliceError::BadParams(i18n::tr!(
                "{name} = {w} mm is too small for the layer height",
                name = name,
                w = w
            )));
        }
    }
    Ok(())
}

fn check_bounds(mesh: &TriangleMesh, p: &Params) -> Result<(), SliceError> {
    let bb = mesh.bounding_box().ok_or(SliceError::EmptyMesh)?;
    let eps = 1e-6;
    // Siatka płyty jest już podniesiona o tratwę (`dz`), więc to wysokość całego wydruku.
    if bb.max.z > p.max_height + eps {
        return Err(SliceError::OutsideBed(i18n::tr!(
            "height {h} mm > max. {max} mm",
            h = format!("{:.2}", bb.max.z),
            max = format!("{:.2}", p.max_height)
        )));
    }
    if p.bed_circle {
        let r = p.bed_x / 2.0;
        let (cx, cy) = if p.bed_center_origin { (0.0, 0.0) } else { (r, r) };
        let far = mesh.vertices.iter().map(|v| ((v.x - cx).powi(2) + (v.y - cy).powi(2)).sqrt()).fold(0.0, f64::max);
        if far > r + eps {
            return Err(SliceError::OutsideBed(i18n::tr!(
                "model extends beyond the round bed (r = {r} mm)",
                r = format!("{r:.1}")
            )));
        }
        return Ok(());
    }
    let (x0, y0) = if p.bed_center_origin { (-p.bed_x / 2.0, -p.bed_y / 2.0) } else { (0.0, 0.0) };
    if bb.min.x < x0 - eps || bb.min.y < y0 - eps || bb.max.x > x0 + p.bed_x + eps || bb.max.y > y0 + p.bed_y + eps {
        return Err(SliceError::OutsideBed(i18n::tr!(
            "model X {x0}…{x1}, Y {y0}…{y1}; bed X {bx0}…{bx1}, Y {by0}…{by1}",
            x0 = format!("{:.1}", bb.min.x),
            x1 = format!("{:.1}", bb.max.x),
            y0 = format!("{:.1}", bb.min.y),
            y1 = format!("{:.1}", bb.max.y),
            bx0 = format!("{:.1}", x0),
            bx1 = format!("{:.1}", x0 + p.bed_x),
            by0 = format!("{:.1}", y0),
            by1 = format!("{:.1}", y0 + p.bed_y)
        )));
    }
    Ok(())
}

/// Wszystkie pętle brzegu (kontury i otwory) – łączniki linii wypełnienia wzdłuż brzegu.
fn edge_loops(ex: &[ExPolygon]) -> Vec<Polygon> {
    ex.iter().flat_map(|e| std::iter::once(e.contour.clone()).chain(e.holes.iter().cloned())).collect()
}

/// Kierunek linii mostu: ten, przy którym największa część długości linii jest zakotwiczona
/// na obu końcach (koniec wysunięty o pół milimetra dalej leży na warstwie niżej), a przy
/// podobnym zakotwieniu – najkrótsze linie (prostopadle do przerwy). Kandydaci: co 10°
/// oraz prostopadle do dłuższych krawędzi części wiszącej w powietrzu (brzegi podparcia).
fn bridge_angle(region: &[ExPolygon], below: &[ExPolygon], s: i64, fallback: f64) -> f64 {
    use std::f64::consts::PI;
    let norm = |a: f64| a.rem_euclid(PI);
    let mut cands: Vec<f64> = (0..18).map(|k| (k as f64 * 10.0).to_radians()).collect();
    let air = clip::difference(region, below);
    let mut edges: Vec<(f64, f64)> = Vec::new();
    for e in &air {
        for poly in std::iter::once(&e.contour).chain(&e.holes) {
            let pts = &poly.points;
            for k in 0..pts.len() {
                let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
                let len = a.distance_to(b);
                if len >= scaled(1.0) as f64 {
                    edges.push((len, norm(((b.y - a.y) as f64).atan2((b.x - a.x) as f64) + PI / 2.0)));
                }
            }
        }
    }
    edges.sort_by(|x, y| y.0.total_cmp(&x.0));
    cands.extend(edges.iter().take(8).map(|e| e.1));
    let mut uniq: Vec<f64> = Vec::new();
    for c in cands.into_iter().map(norm) {
        let close = |u: &f64| ((u - c).abs()).min(PI - (u - c).abs()) < 0.5f64.to_radians();
        if !uniq.iter().any(close) {
            uniq.push(c);
        }
    }

    let reach = scaled(0.5) as f64;
    let on_support = |q: Point| below.iter().any(|e| e.contains(q));
    // (zakotwiczona część długości, średnia długość zakotwiczonych linii)
    let mut best: Option<(f64, f64, f64)> = None;
    for angle in uniq {
        let lines = infill::lines(region, s, angle, 0);
        let (dx, dy) = (angle.cos() * reach, angle.sin() * reach);
        let (mut total, mut anchored, mut count) = (0.0, 0.0, 0usize);
        for l in &lines {
            let (a, b) = (l.points[0], *l.points.last().unwrap());
            let len = a.distance_to(b);
            total += len;
            // Kierunek od a do b (linie mogą być odwrócone).
            let sign = if ((b.x - a.x) as f64) * dx + ((b.y - a.y) as f64) * dy >= 0.0 { 1.0 } else { -1.0 };
            let out_a = Point::new(a.x - (sign * dx) as i64, a.y - (sign * dy) as i64);
            let out_b = Point::new(b.x + (sign * dx) as i64, b.y + (sign * dy) as i64);
            if on_support(out_a) && on_support(out_b) {
                anchored += len;
                count += 1;
            }
        }
        if total <= 0.0 {
            continue;
        }
        let score = anchored / total;
        let mean = if count > 0 { anchored / count as f64 } else { f64::INFINITY };
        let better = match best {
            None => true,
            Some((_, bs, bm)) => score > bs + 0.02 || (score > bs - 0.02 && mean < bm * 0.98),
        };
        if better {
            best = Some((angle, score, mean));
        }
    }
    best.filter(|b| b.1 > 0.0).map(|b| b.0).unwrap_or(fallback)
}

/// Kierunek mostu wewnętrznego: w poprzek linii rzadkiego wypełnienia warstwy niżej.
/// Przy siatce i wzorach przestrzennych oba kierunki ukośne do linii wypełnienia są równie
/// dobre – wybieramy ten, który daje mniej (dłuższych) linii, czyli wzdłuż obszaru. Drugi
/// kierunek (+135°) tylko przy wyraźnie mniejszej liczbie linii: przy podobnej (np. obszar
/// zbliżony do kwadratu, nieco inny na kolejnych warstwach) kierunek nie przeskakuje.
fn internal_bridge_angle(p: &Params, li: usize, region: &[ExPolygon], s: i64) -> f64 {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};
    let base = sparse_angle(p, li);
    match p.sparse_pattern {
        // Szablon kątów: prostopadle do linii warstwy niżej.
        SparsePattern::Lines | SparsePattern::ZigZag | SparsePattern::CrossZag | SparsePattern::LockedZag
            if p.details.sparse_template.is_some() =>
        {
            sparse_angle(p, li.saturating_sub(1)) + FRAC_PI_2
        }
        // Linie zmieniają kierunek co warstwę – kierunek tej warstwy jest prostopadły do niższej.
        SparsePattern::Lines | SparsePattern::ZigZag | SparsePattern::CrossZag | SparsePattern::LockedZag
            if li % 2 == 1 =>
        {
            base + FRAC_PI_2
        }
        SparsePattern::Lines | SparsePattern::ZigZag | SparsePattern::CrossZag | SparsePattern::LockedZag => base,
        _ => {
            let (a, b) = (base + FRAC_PI_4, base + 3.0 * FRAC_PI_4);
            let count = |angle: f64| infill::lines(region, s, angle, 0).len();
            if (count(b) as f64) < INTERNAL_BRIDGE_SWITCH * count(a) as f64 { b } else { a }
        }
    }
}

/// Kierunek drugiej warstwy mostu wewnętrznego w warstwie `li`: kierunek mostu warstwy niżej
/// (liczony jak dla niej, z jego obszaru `base`) + 90°.
fn second_bridge_angle(p: &Params, li: usize, base: &[ExPolygon], s: i64) -> f64 {
    internal_bridge_angle(p, li.saturating_sub(1), base, s) + std::f64::consts::FRAC_PI_2
}

/// Próg zmiany kierunku mostu wewnętrznego: drugi kierunek ma dać co najmniej o 15% mniej linii.
const INTERNAL_BRIDGE_SWITCH: f64 = 0.85;

/// Połowa szerokości, poniżej której obszar wewnętrznego pełnego wypełnienia jest wąski
/// i dostaje linie wzdłuż (jak `NARROW_INFILL_AREA_THRESHOLD` w Orce) [mm].
const NARROW_SOLID_HALF_WIDTH: f64 = 3.0;

/// Dane warstwy potrzebne przy planowaniu wyspy.
#[derive(Clone, Copy)]
struct LayerCtx<'a> {
    li: usize,
    z: f64,
    height: f64,
    /// Kontury warstwy poniżej (mosty).
    below: &'a [ExPolygon],
    /// Obwody kolejnej warstwy tej samej grupy.
    upper: &'a [IslandWalls],
    /// Rzut wszystkich warstw powyżej (prasowanie `topmost`).
    above: &'a [ExPolygon],
    /// Linie drzew wypełnienia błyskawicą tej warstwy (całej grupy, nieprzycięte do wysp).
    lightning: &'a [Polyline],
    /// Oś odbicia wzoru (`symmetric_infill_y_axis`): środek obiektu w X.
    mirror_x: core_geom::Coord,
}

/// Osadź pierwszy obrys wystającego elementu w pełnym materiale ostatniej warstwy podstawy.
/// Zwraca pas zajęty przez obrys, który trzeba odjąć od pełnego wypełnienia.
fn embed_perimeters(plan: &mut IslandPlan, surf: &IslandSurfaces, p: &Params, ctx: &LayerCtx) -> Vec<ExPolygon> {
    let mut reserved = Vec::new();
    let bounds = core_geom::BoundingBox2::from_points(surf.solid.iter().flat_map(|e| e.contour.points.iter().copied()));
    for next in ctx.upper {
        let (Some(loops), Some(&width)) = (next.walls.first(), next.widths.first()) else { continue };
        if !bounds.is_some_and(|b| next.island.contour.points.iter().all(|&q| b.contains(q))) {
            continue;
        }
        let footprint = std::slice::from_ref(&next.island);
        // Pętle Arachne o zmiennej szerokości kopiujemy tylko w całości, bez linii otwartych.
        let inside = if next.var_walls.is_empty() && loops.len() == 1 + next.island.holes.len() {
            clip::offset(&clip::union_polygons(loops), -scaled(spacing(width, ctx.height) / 2.0), Join::Miter)
        } else if next.walls.iter().all(Vec::is_empty)
            && next.var_walls.len() == 1 + next.island.holes.len()
            && next.var_walls.iter().all(|l| l.inset == 0 && l.closed)
        {
            next.fill_area.clone()
        } else {
            continue;
        };
        let band = clip::difference(footprint, &inside);
        // Cały obrys musi mieć oparcie w pełnym wypełnieniu, poza mostami i obwodami podstawy.
        if band.is_empty() || !clip::difference(&band, &surf.solid).is_empty() {
            continue;
        }
        let mut loops = loops.clone();
        let mut lines: Vec<_> = next.var_walls.iter().map(|l| (l.line.clone(), true)).collect();
        if p.walls_ext.wall_cw {
            loops.iter_mut().for_each(|l| l.points.reverse());
            for (l, _) in &mut lines {
                l.points.reverse();
                l.widths.reverse();
            }
        }
        if lines.is_empty() {
            plan.loops.push((Role::OuterWall, width, loops));
        } else {
            plan.wall_groups.push(plan::WallGroup { role: Role::OuterWall, width, loops, lines });
        }
        reserved.extend(band);
    }
    reserved
}

fn plan_island(walls: &IslandWalls, surf: &IslandSurfaces, p: &Params, ctx: &LayerCtx) -> IslandPlan {
    let (li, height, below) = (ctx.li, ctx.height, ctx.below);
    let first = li == 0;
    let mut plan =
        IslandPlan { anchor: walls.island.contour.points.first().copied().unwrap_or_default(), ..Default::default() };
    // Linie pojedyncze z jednym końcem w powietrzu – od podpartego końca (krótkie nawisy jak mosty):
    // kontury warstwy poniżej przy wyspie.
    let single_lines = !walls.thin.is_empty() || !walls.gaps.is_empty() || walls.var_walls.iter().any(|l| !l.closed);
    if !first && single_lines && p.walls_ext.short_bridge.is_some() {
        let margin = scaled(1.0);
        if let Some(ib) = walls.island.contour.bounding_box() {
            plan.anchor_below = below
                .iter()
                .filter(|e| {
                    e.contour.bounding_box().is_some_and(|b| {
                        b.min.x <= ib.max.x + margin
                            && b.max.x >= ib.min.x - margin
                            && b.min.y <= ib.max.y + margin
                            && b.max.y >= ib.min.y - margin
                    })
                })
                .cloned()
                .collect();
        }
    }

    // Obwody.
    let n_walls = walls.var_walls.iter().map(|l| l.inset + 1).fold(walls.walls.len(), usize::max);
    // Ściana zewnętrzna z nawisem opiera się na wydrukowanych wcześniej wewnętrznych.
    let sequence = if p.walls_ext.inner_first_on_overhang
        && p.wall_sequence != WallSequence::InnerOuter
        && !first
        && outer_wall_hangs(walls, below, p.outer_wall_width)
    {
        WallSequence::InnerOuter
    } else {
        p.wall_sequence
    };
    let depths: Vec<usize> = match sequence {
        WallSequence::InnerOuter => (0..n_walls).rev().collect(),
        WallSequence::OuterInner => (0..n_walls).collect(),
        WallSequence::InnerOuterInner => {
            let n = n_walls;
            if n >= 3 { (2..n).rev().chain([0, 1]).collect() } else { (0..n).rev().collect() }
        }
    };
    let dt = &p.details;
    plan.infill_first = dt.infill_first;
    plan.loop_opts = plan::LoopOpts {
        stagger: dt.stagger_inner_seams,
        approach: dt.wipe_before_outer.filter(|_| n_walls > 1),
        exit: dt.wipe_on_loops.filter(|_| n_walls > 1),
        material_left: !p.walls_ext.wall_cw,
    };
    plan.thick_bridge = p.bridge.thick;
    plan.thick_internal_bridge = p.bridge.thick_internal;
    for d in depths {
        let role = if d == 0 { Role::OuterWall } else { Role::InnerWall };
        let width = walls.widths.get(d).or(walls.widths.last()).copied().unwrap_or(p.inner_wall_width);
        // Fuzzy skin szerokością linii (Orca `fuzzy_skin_mode` extrusion/combined, tylko Arachne):
        // pętle stałej szerokości tej głębokości jako linie o zmiennej szerokości – także na wyspach
        // bez linii zmiennej szerokości (tryb zależy tylko od generatora Arachne i ustawienia; inne
        // tryby niż przesunięcie są dopuszczane tylko przy Arachne, `WallFeatures::from_config`).
        let width_fuzz = p.walls_ext.arachne.is_some()
            && p.walls_ext
                .fuzzy
                .filter(|f| (ctx.li > 0 || f.first_layer) && f.mode != params::FuzzyMode::Displacement)
                .is_some();
        let mut loops = match walls.walls.get(d) {
            Some(l) if !width_fuzz => fuzzy_walls(l, d, p, ctx, plan.anchor),
            Some(l) => l.clone(),
            None => Vec::new(),
        };
        // Orca `wall_direction = cw`: kontury zgodnie z ruchem wskazówek zegara, otwory odwrotnie.
        if p.walls_ext.wall_cw {
            loops.iter_mut().for_each(|l| l.points.reverse());
        }
        if walls.var_walls.is_empty() && !width_fuzz {
            plan.loops.push((role, width, loops));
        } else {
            // Arachne: pętle stałej szerokości i linie o zmiennej szerokości tej głębokości razem;
            // pętle o zmiennej szerokości też z fuzzy skin (numeracja po pętlach stałych).
            let first = walls.walls.get(d).map_or(0, Vec::len);
            // Pętle stałej szerokości z fuzzy skin szerokością: jako zamknięte linie o zmiennej
            // szerokości (numeracja jak dotąd – najpierw pętle stałe).
            let as_var: Vec<arachne::WallLine> = if width_fuzz {
                std::mem::take(&mut loops)
                    .into_iter()
                    .map(|mut poly| {
                        // Kierunek jak przed odwróceniem wyżej – linie odwracane niżej.
                        if p.walls_ext.wall_cw {
                            poly.points.reverse();
                        }
                        poly
                    })
                    .map(|poly| arachne::WallLine {
                        line: medial::VarLine { widths: vec![width; poly.points.len()], points: poly.points },
                        inset: d,
                        closed: true,
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let first = if width_fuzz { 0 } else { first };
            let lines = as_var
                .iter()
                .chain(walls.var_walls.iter().filter(|l| l.inset == d))
                .enumerate()
                .map(|(k, l)| {
                    let line = if l.closed {
                        let mut v = fuzzy_var_wall(&l.line, d, first + k, p, ctx, plan.anchor);
                        if p.walls_ext.wall_cw {
                            v.points.reverse();
                            v.widths.reverse();
                        }
                        v
                    } else {
                        l.line.clone()
                    };
                    (line, l.closed)
                })
                .collect();
            plan.wall_groups.push(plan::WallGroup { role, width, loops, lines });
        }
    }
    if !walls.overhang_lines.is_empty() {
        let w = walls.widths.get(1).copied().unwrap_or(p.inner_wall_width);
        plan.chains.push((Role::InnerWall, w, walls.overhang_lines.clone()));
    }
    if (p.travel.reduce_retraction || p.travel.avoid_walls) && !walls.walls.is_empty() {
        plan.travel = travel::TravelArea::new(&walls.island, walls.widths[0]);
    }
    if !walls.thin.is_empty() {
        plan.var_lines.push((Role::OuterWall, walls.thin.clone()));
    }
    if !walls.gaps.is_empty() {
        // Orca `filter_out_gap_fill`: bez linii szczelin krótszych niż próg.
        let min = dt.gap_fill_min_length;
        let gaps: Vec<_> = walls.gaps.iter().filter(|g| min <= 0.0 || g.length_mm() >= min).cloned().collect();
        if !gaps.is_empty() {
            plan.var_lines.push((Role::GapFill, gaps));
        }
    }

    let base_angle = sparse_angle(p, li);
    let alt = if li % 2 == 1 { std::f64::consts::FRAC_PI_2 } else { 0.0 };
    let solid_dir = solid_angle(p, li);
    // Region dla osi linii: pół odstępu od wewnętrznej krawędzi obwodu, minus zakładka
    // (górne i dolne powierzchnie – własna zakładka, Orca `top_bottom_infill_wall_overlap`).
    let inset_with = |area: &[ExPolygon], w: f64, overlap: f64| {
        let s = spacing(w, height);
        clip::offset(area, -scaled(s / 2.0 - overlap * s), Join::Miter)
    };
    let surface_overlap = dt.top_bottom_overlap.unwrap_or(p.infill_overlap);

    // Pełne wypełnienia: (rola, szerokość, wzór, obszar).
    let solid_w = if first { p.first_layer_width } else { p.solid_width };
    let solid_pattern = if first { p.bottom_pattern } else { dt.internal_solid_pattern.unwrap_or(SolidPattern::Lines) };
    let remaining;
    let solid = if !first
        && p.wall_loops > 0
        && p.infill_opts.ensure_vertical_shells
        && dt.top_density.is_none()
        && p.tools.top == p.tools.solid
        && p.tools.outer_wall == p.tools.solid
        && !surf.top.is_empty()
        && !surf.solid.is_empty()
    {
        let reserved = embed_perimeters(&mut plan, surf, p, ctx);
        remaining = clip::difference(&surf.solid, &reserved);
        &remaining
    } else {
        &surf.solid
    };
    // (rola, szerokość, wzór, obszar, druga warstwa mostu wewnętrznego).
    let ib_w = p.bridge.thick_internal.unwrap_or(p.infill_width);
    let solids = [
        (Role::SolidInfill, solid_w, solid_pattern, solid, false),
        (Role::BridgeInfill, p.bridge.thick.unwrap_or(p.infill_width), SolidPattern::Lines, &surf.bridge, false),
        (Role::InternalBridgeInfill, ib_w, SolidPattern::Lines, &surf.internal_bridge, false),
        (Role::InternalBridgeInfill, ib_w, SolidPattern::Lines, &surf.internal_bridge_second, true),
        (Role::TopSolidInfill, if first { p.first_layer_width } else { p.top_width }, p.top_pattern, &surf.top, false),
    ];
    for (role, w, pattern, area, second) in solids {
        if area.is_empty() {
            continue;
        }
        // Powierzchnie widoczne: góra i spód na stole (własna zakładka i gęstość).
        let visible = role == Role::TopSolidInfill || (first && role == Role::SolidInfill);
        let overlap = if visible { surface_overlap } else { p.infill_overlap };
        let inset = |a: &[ExPolygon], w: f64| inset_with(a, w, overlap);
        // Gęstość górnej / dolnej powierzchni (Orca `top_surface_density`, `bottom_surface_density`).
        let density = match role {
            Role::TopSolidInfill => dt.top_density.unwrap_or(1.0),
            Role::SolidInfill if first => dt.bottom_density.unwrap_or(1.0),
            _ => 1.0,
        };
        if density <= 0.0 {
            continue;
        }
        // Most gruby (Orca `thick_bridges`): linia okrągła o średnicy dyszy, odstęp średnica
        // + 0,05 mm (`BRIDGE_EXTRA_SPACING`).
        let thick = match role {
            Role::BridgeInfill => p.bridge.thick,
            Role::InternalBridgeInfill => p.bridge.thick_internal,
            _ => None,
        };
        let s = match thick {
            Some(d) => scaled(d + 0.05),
            None => scaled(spacing(w, height) / density),
        };
        // Wąskie obszary wewnętrznego pełnego wypełnienia (pasy przy ścianach, małe kolumny):
        // linie wzdłuż obszaru zamiast krótkich zygzaków w poprzek.
        let narrow_split;
        let area = if role == Role::SolidInfill && !first && !dt.no_narrow_solid {
            let (narrow, wide): (Vec<ExPolygon>, Vec<ExPolygon>) =
                area.iter().cloned().partition(|e| infill::is_narrow(e, scaled(NARROW_SOLID_HALF_WIDTH)));
            if !narrow.is_empty() {
                let first_loop = scaled(spacing(w, height) * (0.5 - p.infill_overlap));
                let (loops, centers) = infill::narrow_solid(&narrow, s, first_loop, w);
                if !loops.is_empty() {
                    plan.loops.push((role, w, loops));
                }
                if !centers.is_empty() {
                    plan.var_lines.push((role, centers));
                }
            }
            narrow_split = wide;
            if narrow_split.is_empty() {
                continue;
            }
            &narrow_split
        } else {
            area
        };
        match pattern {
            SolidPattern::Lines | SolidPattern::MonotonicLines | SolidPattern::Rectilinear => {
                let region = inset(area, w);
                // Mosty: własny kierunek i gęstość linii (rzadsze linie = szczeliny między nimi).
                let (angle, s) = match role {
                    Role::BridgeInfill => {
                        let angle = match p.bridge.angle {
                            Some(a) => a.to_radians(),
                            None => bridge_angle(&region, below, s, solid_dir),
                        };
                        (angle, (s as f64 / p.bridge.density) as i64)
                    }
                    Role::InternalBridgeInfill => {
                        let s = (s as f64 / p.bridge.internal_density) as i64;
                        let angle = match p.bridge.internal_angle {
                            Some(a) if second => a.to_radians() + std::f64::consts::FRAC_PI_2,
                            Some(a) => a.to_radians(),
                            // Druga warstwa mostu wewnętrznego (`enable_extra_bridge_layer`): w poprzek
                            // mostu warstwy niżej (Orca `bridge_over_infill`: jego kąt + 90°).
                            None if second && li > 0 => {
                                second_bridge_angle(p, li, &inset(&surf.internal_bridge_base, w), s)
                            }
                            None => internal_bridge_angle(p, li, &region, s),
                        };
                        (angle, s)
                    }
                    _ => (solid_dir, s),
                };
                // Powierzchnie widoczne (góra, spód na stole) dostają pętlę wzdłuż krawędzi
                // (jak „extra skin wall” w Curze): końce linii kończą się pod nią, więc
                // trójkątne wnęki zygzaka nie wychodzą na krawędź.
                let region = if visible {
                    let edge: Vec<Polygon> = region
                        .iter()
                        .flat_map(|e| std::iter::once(e.contour.clone()).chain(e.holes.iter().cloned()))
                        .collect();
                    plan.loops.push((role, w, edge));
                    clip::offset(&region, -scaled(w / 2.0), Join::Miter)
                } else {
                    region
                };
                let lines = infill::lines(&region, s, angle, 0);
                // Łączniki mogą biec po krawędzi obszaru osi linii (z małym zapasem).
                let link_area = clip::offset(&region, s / 4, Join::Miter);
                plan.ordered_lines.push(LineGroup {
                    monotonic: pattern != SolidPattern::Rectilinear,
                    role,
                    width: w,
                    lines,
                    link_area,
                    max_link_mm: if pattern == SolidPattern::MonotonicLines { 0.0 } else { 3.0 * w },
                    edges: edge_loops(&region),
                });
            }
            SolidPattern::Concentric => {
                plan.loops.push((role, w, infill::concentric(area, s)));
            }
        }
    }

    // Rzadkie wypełnienie (z wypełnieniem stopniowanym: każdy stopień gęstości osobno).
    if p.sparse_density > 0.0 {
        let w = if first { p.first_layer_width } else { p.infill_width };
        let line_angle = base_angle + if p.details.sparse_template.is_some() { 0.0 } else { alt };
        for (region, density) in density_parts(&surf.sparse, &surf.density_levels, p.sparse_density) {
            add_sparse(&mut plan, &region, density, w, line_angle, ctx, p);
        }
    }

    // Prasowanie: drugi przejazd po górnej powierzchni gęstymi liniami z małym przepływem.
    if let Some(ir) = p.ironing.filter(|_| !first) {
        let area: Vec<ExPolygon> = match ir.kind {
            Ironing::Top => surf.top.clone(),
            Ironing::Topmost => clip::difference(&surf.top, ctx.above),
            Ironing::All => clip::union(
                &[
                    surf.top.clone(),
                    surf.solid.clone(),
                    surf.bridge.clone(),
                    surf.internal_bridge.clone(),
                    surf.internal_bridge_second.clone(),
                ]
                .concat(),
            ),
        };
        // Pół linii od krawędzi – dysza nie zjeżdża z powierzchni; dalej `ironing_inset`.
        let region = clip::offset(&area, -scaled(p.top_width / 2.0 + ir.inset), Join::Miter);
        if !region.is_empty() && ir.concentric {
            // Pętle jako linie zamknięte – prasowanie zostaje na końcu wyspy.
            let rings = infill::concentric(&region, scaled(ir.spacing))
                .into_iter()
                .map(|mut l| {
                    l.points.extend(l.points.first().copied());
                    Polyline::new(l.points)
                })
                .collect();
            plan.free_lines.push((Role::Ironing, p.top_width, rings));
        } else if !region.is_empty() {
            // Orca: kąt względem kierunku górnego wypełnienia warstwy, a przy `ironing_angle_fixed`
            // bezwzględny (`Layer::make_ironing`).
            let angle = if ir.fixed { 0.0 } else { solid_dir } + ir.angle.to_radians();
            let lines = infill::lines(&region, scaled(ir.spacing), angle, 0);
            let link_area = clip::offset(&region, scaled(ir.spacing), Join::Miter);
            plan.ordered_lines.push(LineGroup {
                monotonic: true,
                role: Role::Ironing,
                width: p.top_width,
                lines,
                link_area,
                max_link_mm: 2.0,
                edges: Vec::new(),
            });
        }
    }
    plan
}

/// Kierunek bazowy rzadkiego wypełnienia warstwy `li` [rad]: `infill_direction` albo kąt
/// z szablonu `sparse_infill_rotate_template` (wtedy bez naprzemienności co warstwę).
fn sparse_angle(p: &Params, li: usize) -> f64 {
    match &p.details.sparse_template {
        Some(t) => t.angle(li).to_radians(),
        None => p.infill_angle.to_radians(),
    }
}

/// Kierunek pełnego wypełnienia warstwy `li` [rad]: `solid_infill_direction` obrócony o 90° co
/// drugą warstwę albo kąt z szablonu `solid_infill_rotate_template` (Orca
/// `calculate_infill_rotation_angle`, szablon = stały kąt warstwy).
fn solid_angle(p: &Params, li: usize) -> f64 {
    match &p.details.solid_template {
        Some(t) => t.angle(li).to_radians(),
        None => {
            let alt = if li % 2 == 1 { std::f64::consts::FRAC_PI_2 } else { 0.0 };
            p.details.solid_angle.unwrap_or(p.infill_angle).to_radians() + alt
        }
    }
}

/// Czy ściana zewnętrzna wyspy (pętle stałej i zmiennej szerokości) wisi nad powietrzem.
fn outer_wall_hangs(walls: &IslandWalls, below: &[ExPolygon], width: f64) -> bool {
    let mut loops: Vec<Polyline> = walls
        .walls
        .first()
        .into_iter()
        .flatten()
        .map(|p| {
            let mut pts = p.points.clone();
            pts.extend(p.points.first().copied());
            Polyline::new(pts)
        })
        .collect();
    loops.extend(walls.var_walls.iter().filter(|l| l.inset == 0).map(|l| Polyline::new(l.line.points.clone())));
    overhang::outer_wall_hangs(&loops, below, width)
}

/// Obszar rzadkiego wypełnienia podzielony na stopnie gęstości (`levels[k]` → gęstość / 2^k).
fn density_parts(region: &[ExPolygon], levels: &[Vec<ExPolygon>], density: f64) -> Vec<(Vec<ExPolygon>, f64)> {
    if region.is_empty() {
        return Vec::new();
    }
    if levels.is_empty() {
        return vec![(region.to_vec(), density)];
    }
    levels
        .iter()
        .enumerate()
        .map(|(k, l)| (clip::intersection(region, l), density / f64::powi(2.0, k as i32)))
        .filter(|(r, _)| !r.is_empty())
        .collect()
}

/// Łączone wypełnienie wyspy (kilka warstw jedną linią) jako osobny plan z własną wysokością ścieżek.
fn plan_combined(walls: &IslandWalls, surf: &IslandSurfaces, p: &Params, ctx: &LayerCtx) -> Option<IslandPlan> {
    if surf.combined.is_empty() || p.sparse_density <= 0.0 {
        return None;
    }
    let mut plan = IslandPlan {
        anchor: walls.island.contour.points.first().copied().unwrap_or_default(),
        height: Some(surf.combined_height),
        ..Default::default()
    };
    if (p.travel.reduce_retraction || p.travel.avoid_walls) && !walls.walls.is_empty() {
        plan.travel = travel::TravelArea::new(&walls.island, walls.widths[0]);
    }
    // Kierunek linii naprzemiennie co grupę łączonych warstw, a nie co warstwę.
    let alt = if surf.combined_group % 2 == 1 { std::f64::consts::FRAC_PI_2 } else { 0.0 };
    // Jedna linia wysokości H ma mniejszy przekrój niż n linii wysokości h tej samej szerokości
    // (zaokrąglone boki): przekrój = h·(w − h·(1 − π/4)). Szerokość łączonej linii dobrana tak, żeby
    // materiału było tyle, co w n zwykłych warstwach: w' = w + (H − h)·(1 − π/4).
    let (h, big_h) = (ctx.height, surf.combined_height);
    let w = p.infill_width + (big_h - h).max(0.0) * (1.0 - std::f64::consts::FRAC_PI_4);
    let ctx = LayerCtx { height: big_h, ..*ctx };
    for (region, density) in density_parts(&surf.combined, &surf.density_levels, p.sparse_density) {
        // Szablon kątów – kąt warstwy bez naprzemienności.
        let alt = if p.details.sparse_template.is_some() { 0.0 } else { alt };
        add_sparse(&mut plan, &region, density, w, sparse_angle(p, ctx.li) + alt, &ctx, p);
    }
    Some(plan)
}

/// Rzadkie wypełnienie obszaru `area` o gęstości `density` (0..1) liniami szerokości `w`;
/// `angle` – kierunek linii wzoru „linie” w tej warstwie.
fn add_sparse(plan: &mut IslandPlan, area: &[ExPolygon], density: f64, w: f64, angle: f64, ctx: &LayerCtx, p: &Params) {
    use std::f64::consts::FRAC_PI_2;
    if area.is_empty() || density <= 0.0 {
        return;
    }
    let base_angle = sparse_angle(p, ctx.li);
    let inset = |a: &[ExPolygon], w: f64| {
        let s = spacing(w, ctx.height);
        clip::offset(a, -scaled(s / 2.0 - p.infill_overlap * s), Join::Miter)
    };
    // Geometria wzoru z nominalnej wysokości warstwy i szerokości linii, a nie z bieżącej warstwy:
    // wzór jest zakotwiczony w początku stołu, więc nawet ułamek milimetra różnicy odstępu
    // (zmienna wysokość warstwy, modyfikator, pierwsza warstwa) przesuwał linie o milimetry.
    let s = spacing(p.infill_width, p.layer_height);
    let io = &p.details.infill;
    // Orca `fill_multiline`: grupy n równoległych linii, grupy n razy rzadziej (ta sama ilość
    // materiału). Wzory zygzakowe go nie używają (`FillRectilinear::fill_surface`).
    let n = io.multiline.max(1);
    let anchors = anchor::AnchorOpts::new(p.infill_anchor, p.infill_anchor_max, s, w);
    // Linie wzoru (zestawy kierunków) z obszaru `region`. Kotwice jak w Orce / PrusaSlicerze
    // (`anchor::connect`, wszystkie kierunki razem); `infill_anchor_max` ≥ 1000 mm – dawne łączniki
    // wzdłuż brzegu, każdy kierunek osobnym zygzakiem (do 2 odstępów linii, najwyżej 15 mm).
    let mut emit = |sets: Vec<Vec<Polyline>>, region: &[ExPolygon], gap: f64, anchored: bool, w: f64| {
        if anchored && !anchors.unlimited() {
            let lines = anchor::connect(sets.concat(), &edge_loops(region), anchors);
            plan.ordered_lines.push(LineGroup {
                monotonic: false,
                role: Role::SparseInfill,
                width: w,
                lines,
                link_area: Vec::new(),
                max_link_mm: 0.0,
                edges: Vec::new(),
            });
            return;
        }
        let link_area = edge_band(region, s, w);
        for lines in sets {
            // Rzadkie wypełnienie: kolejność najbliższego końca (nie rząd po rzędzie) – mniej
            // powrotów przez całą wyspę; sąsiednie linie łączone wzdłuż brzegu (`edges`).
            plan.ordered_lines.push(LineGroup {
                monotonic: false,
                role: Role::SparseInfill,
                width: w,
                lines,
                link_area: link_area.clone(),
                // `infill_anchor_max` = 0: linie bez łączenia (PrusaSlicer: „0 (not anchored)”).
                max_link_mm: if anchors.anchor_max > 0.0 { (2.0 * gap).min(15.0) } else { 0.0 },
                edges: edge_loops(region),
            });
        }
    };
    // Wzory krzywych z wielolinią: wzór na obszarze powiększonym o szerokość grupy, kopie linii
    // (Orca `multiline_fill`), przycięte do obszaru. Pętle w całości w obszarze drukowane jako
    // pętle (bez kotwic i bez nakładania się końców w miejscu zamknięcia).
    let curves = |lines: Vec<Polyline>, region: &[ExPolygon]| -> (Vec<Polyline>, Vec<Polygon>) {
        if n <= 1 {
            return (lines, Vec::new());
        }
        let (mut open, mut rings) = (Vec::new(), Vec::new());
        for l in clip::clip_polylines(&infill::multiline_fill(lines, n, scaled(s)), region) {
            if l.points.len() >= 4 && l.points.first() == l.points.last() {
                let mut pts = l.points;
                pts.pop();
                rings.push(Polygon::new(pts));
            } else {
                open.push(l);
            }
        }
        (open, rings)
    };
    let grown = |region: &[ExPolygon]| {
        if n > 1 { clip::offset(region, scaled(s * n as f64), Join::Miter) } else { region.to_vec() }
    };
    // Zygzak (Orca `FillZigZag` i pochodne): linie jak „rectilinear”, łączone zygzakiem wzdłuż
    // brzegu; przy `symmetric_infill_y_axis` wzór odbity względem osi Y przez środek obiektu.
    let zigzag = |region: &[ExPolygon], gap: f64, angle: f64, shift: core_geom::Coord| {
        if io.symmetric_y {
            let m = infill::mirror_region(region, ctx.mirror_x);
            let mut l = infill::lines(&m, scaled(gap), angle, shift);
            infill::mirror_lines(&mut l, ctx.mirror_x);
            l
        } else {
            infill::lines(region, scaled(gap), angle, shift)
        }
    };
    match p.sparse_pattern {
        SparsePattern::Lines | SparsePattern::Grid => {
            let (gap_mm, angles) = if p.sparse_pattern == SparsePattern::Lines {
                (s * n as f64 / density, vec![angle])
            } else {
                (2.0 * s * n as f64 / density, vec![base_angle, base_angle + FRAC_PI_2])
            };
            let region = inset(area, w);
            let sets =
                angles.into_iter().map(|a| infill::lines_multi(&region, scaled(gap_mm), a, 0, n, scaled(s))).collect();
            // Linie (rectilinear) łączy zygzak bez kotwic – jak `fill_surface_by_lines` w Orce i
            // PrusaSlicerze; siatka i wielolinia – kotwice (`fill_surface_by_multilines` + `connect_infill`):
            // Orca przy `fill_multiline` > 1 przechodzi na wielolinie z kotwicami także dla linii
            // (`FillRectilinear::fill_surface`), bo zygzak łączyłby kopie jednej grupy ze sobą.
            emit(sets, &region, gap_mm, p.sparse_pattern == SparsePattern::Grid || n > 1, w);
        }
        SparsePattern::ZigZag | SparsePattern::CrossZag => {
            let region = inset(area, w);
            let gap = s / density;
            let shift = if p.sparse_pattern == SparsePattern::CrossZag {
                infill::crosszag_shift(ctx.li, io.shift_step)
            } else {
                0
            };
            emit(vec![zigzag(&region, gap, angle, shift)], &region, gap, false, w);
        }
        SparsePattern::LockedZag => {
            // Orca `FillLockedZag::fill_surface_locked_zag`: skóra – pas `skin_infill_depth` przy
            // brzegu obszaru wypełnienia, crosszag; szkielet – środek poszerzony o
            // `infill_lock_depth` (zachodzi na skórę), zygzak obrócony o 90°, bez przesuwania.
            // Odstęp linii z linii wypełnienia, szerokości ścieżek skóry / szkieletu własne.
            let lk = io.locked;
            let core = clip::offset(area, -scaled(lk.skin_depth), Join::Miter);
            let skin = clip::difference(area, &core);
            let skeleton = clip::intersection(&clip::offset(&core, scaled(lk.lock_depth), Join::Miter), area);
            if lk.skeleton_density > 0.0 && !skeleton.is_empty() {
                let region = inset(&skeleton, w);
                let gap = s / lk.skeleton_density;
                emit(vec![zigzag(&region, gap, angle + FRAC_PI_2, 0)], &region, gap, false, lk.skeleton_width);
            }
            if lk.skin_density > 0.0 && !skin.is_empty() {
                let region = inset(&skin, w);
                let gap = s / lk.skin_density;
                let shift = infill::crosszag_shift(ctx.li, io.shift_step);
                emit(vec![zigzag(&region, gap, angle, shift)], &region, gap, false, lk.skin_width);
            }
        }
        SparsePattern::LateralLattice => {
            let region = inset(area, w);
            let gap = 2.0 * s * n as f64 / density;
            let sets =
                infill::lateral_lattice(&region, scaled(gap), base_angle, ctx.z, io.lateral_angles, n, scaled(s));
            emit(sets, &region, gap, true, w);
        }
        SparsePattern::LateralHoneycomb => {
            let region = inset(area, w);
            let sd = s * n as f64 / density;
            let sets = infill::lateral_honeycomb(&region, sd, base_angle, ctx.z, io.overhang_angle, n, scaled(s));
            emit(sets, &region, 4.0 / 3.0 * sd, true, w);
        }
        SparsePattern::Concentric => {
            plan.loops.push((
                Role::SparseInfill,
                w,
                infill::concentric_multi(area, scaled(s * n as f64 / density), n, scaled(s)),
            ));
        }
        SparsePattern::Cubic => {
            let region = inset(area, w);
            let gap = 3.0 * s * n as f64 / density;
            emit(infill::cubic_multi(&region, scaled(gap), base_angle, ctx.z, n, scaled(s)), &region, gap, true, w);
        }
        SparsePattern::Gyroid | SparsePattern::Honeycomb => {
            let region = inset(area, w);
            let base = grown(&region);
            // Długość linii na pole = gęstość / odstęp: gyroid ma 2 krzywe na okres, ~1.2× dłuższe od prostej;
            // plaster miodu o boku a: 4a / (3√3/2·a²) (pionowe ścianki podwójne).
            let (lines, gap) = if p.sparse_pattern == SparsePattern::Gyroid {
                let period = 2.4 * s * n as f64 / density;
                (infill::gyroid(&base, period, ctx.z), period / 2.0)
            } else {
                let side = 4.0 / (1.5 * 3f64.sqrt()) * s * n as f64 / density;
                // Wspólne ścianki komórek: sąsiednie linie (grupy linii) obok siebie – odstęp
                // linii, a przy wielolinii szerokość grupy (n odstępów).
                (infill::honeycomb(&base, side, if n > 1 { s * n as f64 } else { w }), side)
            };
            let (open, rings) = curves(lines, &region);
            emit(vec![open], &region, gap, true, w);
            if !rings.is_empty() {
                plan.loops.push((Role::SparseInfill, w, rings));
            }
        }
        SparsePattern::Lightning => {
            // Drzewa całej warstwy (`lightning::generate`) przycięte do obszaru wyspy (Orca
            // `FillLightning::Filler`); z wielolinią – kopie gałęzi.
            let region = inset(area, w);
            let lines = clip::clip_polylines(ctx.lightning, &grown(&region));
            let (open, rings) = curves(lines, &region);
            emit(vec![open], &region, s * n as f64 / density, true, w);
            if !rings.is_empty() {
                plan.loops.push((Role::SparseInfill, w, rings));
            }
        }
    }
}

/// Czy pętla obwodu o głębokości `depth` dostaje fuzzy skin (`ccw` – kontur, nie otwór).
fn fuzzy_on(f: &params::FuzzyParams, depth: usize, ccw: bool) -> bool {
    use params::FuzzyKind;
    match f.kind {
        FuzzyKind::External => depth == 0 && ccw,
        FuzzyKind::All => depth == 0,
        FuzzyKind::AllWalls => true,
    }
}

fn fuzzy_seed(li: usize, depth: usize, k: usize, anchor: Point) -> u64 {
    let island_seed = (anchor.x as u64).wrapping_mul(31) ^ (anchor.y as u64);
    fuzzy::seed(li, depth * 1000 + k) ^ island_seed
}

/// Fuzzy skin pętli obwodu o głębokości `depth` (0 = zewnętrzny); bez zmian na pierwszej warstwie.
fn fuzzy_walls(loops: &[Polygon], depth: usize, p: &Params, ctx: &LayerCtx, anchor: Point) -> Vec<Polygon> {
    let li = ctx.li;
    let Some(f) = p.walls_ext.fuzzy.filter(|f| li > 0 || f.first_layer) else {
        return loops.to_vec();
    };
    loops
        .iter()
        .enumerate()
        .map(|(k, poly)| {
            if fuzzy_on(&f, depth, poly.is_ccw()) {
                fuzzy::fuzz(poly, &f, fuzzy_seed(li, depth, k, anchor), ctx.z)
            } else {
                poly.clone()
            }
        })
        .collect()
}

/// Fuzzy skin pętli Arachne o zmiennej szerokości (`k` – numer pętli na tej głębokości).
fn fuzzy_var_wall(
    line: &medial::VarLine,
    depth: usize,
    k: usize,
    p: &Params,
    ctx: &LayerCtx,
    anchor: Point,
) -> medial::VarLine {
    let li = ctx.li;
    match p.walls_ext.fuzzy.filter(|f| li > 0 || f.first_layer) {
        Some(f) if fuzzy_on(&f, depth, Polygon::new(line.points.clone()).is_ccw()) => {
            fuzzy::fuzz_var(line, &f, fuzzy_seed(li, depth, k, anchor), ctx.z, ctx.height)
        }
        _ => line.clone(),
    }
}

/// Zakres wysokości obiektu z innymi ustawieniami (od `from_z` do `to_z` nad stołem, mm).
pub struct HeightRange<'a> {
    pub from_z: f64,
    pub to_z: f64,
    pub config: &'a ResolvedConfig,
}

/// Obiekt płyty: siatka (we współrzędnych drukarki), opcjonalnie własne ustawienia
/// i zakresy wysokości. Ustawienia całej płyty (warstwy, podpory, skirt, szew, stół) są wspólne.
/// `paint` – malowanie szwu i podpór na trójkątach siatki (indeksy jak w `mesh.triangles`).
pub struct SliceObject<'a> {
    pub mesh: &'a TriangleMesh,
    /// Własne ustawienia obiektu; obiekty wskazujące tę samą konfigurację (ten sam adres), bez
    /// zakresów i malowania kolorów, są cięte razem jak obiekty bez ustawień (części nachodzące
    /// na siebie łączą się).
    pub config: Option<&'a ResolvedConfig>,
    pub ranges: Vec<HeightRange<'a>>,
    pub paint: Option<&'a mesh::paint::FacetPaint>,
    /// Ręczny profil wysokości warstw `[z0, h0, z1, h1, …]` (z od dołu obiektu), patrz
    /// [`layer_profile`]; ma pierwszeństwo przed zakresami i automatyczną wysokością warstw.
    pub layer_profile: Option<&'a [f64]>,
}

/// Parametry regionu: bazowe i zakresy wysokości (późniejszy zakres wygrywa).
struct RegionParams {
    base: Params,
    ranges: Vec<(f64, f64, Params)>,
}

impl RegionParams {
    /// Parametry warstwy, której środek leży na wysokości `z`.
    fn at(&self, z: f64) -> &Params {
        self.ranges.iter().rev().find(|(a, b, _)| z >= *a && z < *b).map(|r| &r.2).unwrap_or(&self.base)
    }
}

/// Grupa obiektów cięta razem (te same ustawienia).
struct Group<'a> {
    meshes: Vec<&'a TriangleMesh>,
    params: RegionParams,
    /// Obiekt z malowaniem kolorów (indeks w `objects`) – grupa dzielona na regiony filamentów.
    color: Option<usize>,
    /// Obiekt malowany, z którego pochodzi grupa (regiony jednego obiektu są rozłączne).
    family: Option<usize>,
}

impl RegionParams {
    /// Te same ustawienia z filamentem `tool` dla wszystkich linii obiektu (region koloru).
    fn recolored(&self, tool: usize) -> RegionParams {
        let set = |q: &Params| {
            let tools = params::Tools {
                object: tool,
                wall: tool,
                sparse: tool,
                solid: tool,
                outer_wall: tool,
                inner_wall: tool,
                top: tool,
                bottom: tool,
                ..q.tools
            };
            Params { tools, ..q.clone() }
        };
        RegionParams { base: set(&self.base), ranges: self.ranges.iter().map(|(a, b, q)| (*a, *b, set(q))).collect() }
    }

    /// Czy wszystkie linie obiektu (ściany, wypełnienia) mają filament `tool` – wtedy
    /// [`RegionParams::recolored`] niczego nie zmienia.
    fn uniform(&self, tool: usize) -> bool {
        std::iter::once(&self.base).chain(self.ranges.iter().map(|r| &r.2)).all(|q| {
            let t = &q.tools;
            [t.object, t.wall, t.sparse, t.solid, t.outer_wall, t.inner_wall, t.top, t.bottom]
                .iter()
                .all(|&x| x == tool)
        })
    }
}

/// Warstwy barwione kolorem pomalowanej góry / spodu: z ustawienia, a przy 0 – powłoka.
fn color_layers(penetration: usize, shell: usize) -> usize {
    if penetration > 0 { penetration } else { shell.max(1) }
}

/// Tnie jedną siatkę z jedną konfiguracją.
pub fn slice(mesh: &TriangleMesh, cfg: &ResolvedConfig) -> Result<SliceResult, SliceError> {
    slice_objects(&[SliceObject { mesh, config: None, ranges: Vec::new(), paint: None, layer_profile: None }], cfg)
}

/// Pas przy krawędzi obszaru linii wypełnienia rzadkiego: łączniki między końcami linii muszą
/// biec wzdłuż krawędzi. Bez tego prosty łącznik mógł przeciąć wnętrze na skos, a przy zmianie
/// kształtu obszaru (napis, wcięcie) łączniki zmieniały przebieg z warstwy na warstwę.
fn edge_band(region: &[ExPolygon], s: f64, w: f64) -> Vec<ExPolygon> {
    let outer = clip::offset(region, scaled(s / 4.0), Join::Miter);
    let inner = clip::offset(region, -scaled(1.5 * w), Join::Miter);
    clip::difference(&outer, &inner)
}

/// Kompensacja XY: kontury zewnętrzne przesunięte o `contour`, otwory powiększone o `hole`
/// (wartości dodatnie powiększają odpowiednio obrys i otwór).
fn compensate_xy(layer: &[ExPolygon], contour: f64, hole: f64) -> Vec<ExPolygon> {
    let outer: Vec<ExPolygon> =
        layer.iter().map(|e| ExPolygon { contour: e.contour.clone(), holes: Vec::new() }).collect();
    let holes: Vec<ExPolygon> = layer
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
    let outer = if contour.abs() > 1e-6 { clip::offset(&outer, scaled(contour), Join::Miter) } else { outer };
    let holes =
        if hole.abs() > 1e-6 && !holes.is_empty() { clip::offset(&holes, scaled(hole), Join::Round) } else { holes };
    if holes.is_empty() { outer } else { clip::difference(&outer, &holes) }
}

/// Podnosi stropy nad pustką o `raise` mm: część warstwy, która nie leży na warstwie niższej
/// (dalej niż pół linii – mosty, górna połowa otworów poziomych), pojawia się dopiero wyżej.
/// Kompensuje opadanie stropu otworu drukowanego poziomo.
fn raise_roofs(slices: &mut [Vec<ExPolygon>], specs: &[slice::LayerSpec], raise: f64, width: f64) {
    let orig = slices.to_vec();
    for i in 1..orig.len() {
        let support = clip::offset(&orig[i - 1], scaled(width / 2.0), Join::Miter);
        let roof = clip::opening(&clip::difference(&orig[i], &support), scaled(width / 4.0));
        if clip::area_mm2(&roof) < 0.05 {
            continue;
        }
        let bottom = specs[i].z - specs[i].height;
        for j in i..orig.len() {
            let jb = specs[j].z - specs[j].height;
            if jb - bottom > raise - specs[j].height / 2.0 {
                break;
            }
            slices[j] = clip::difference(&slices[j], &roof);
        }
    }
}

/// Postęp cięcia: etap i wykonana część tego etapu (0..=1). Wywoływany z wielu wątków
/// naraz i często (co warstwę) – odbiorca sam ogranicza liczbę powiadomień.
pub type Progress<'a> = &'a (dyn Fn(Stage, f32) + Sync);

/// Tnie płytę z obiektami o własnych ustawieniach i zakresach wysokości.
pub fn slice_objects(objects: &[SliceObject], cfg: &ResolvedConfig) -> Result<SliceResult, SliceError> {
    slice_objects_with_progress(objects, cfg, &|_, _| {})
}

/// [`slice_objects`] z powiadomieniami o postępie.
pub fn slice_objects_with_progress(
    objects: &[SliceObject],
    cfg: &ResolvedConfig,
    progress: Progress,
) -> Result<SliceResult, SliceError> {
    slice_plate_named(objects, &[], cfg, &[], progress)
}

/// [`slice_objects_with_progress`] z akcjami na warstwach płyty (suwak warstw podglądu):
/// przejścia na inny filament zmieniają filament linii od swojej warstwy w górę.
/// Pozostałe akcje (pauza, zmiana koloru, własny G-code) wstawia generator G-code.
pub fn slice_plate(
    objects: &[SliceObject],
    cfg: &ResolvedConfig,
    actions: &[LayerAction],
    progress: Progress,
) -> Result<SliceResult, SliceError> {
    slice_plate_named(objects, &[], cfg, actions, progress)
}

/// [`slice_objects_with_progress`] z nazwami obiektów (`names[i]` – obiekt `objects[i]`, do
/// komunikatów o kolizjach przy druku po obiekcie; brak nazwy – „object N”).
///
/// Druk po obiekcie (`print_sequence = by_object`) przy kilku obiektach: każdy obiekt cięty
/// osobno i drukowany w całości przed następnym ([`sequential`]); warstwy wyniku to kolejne
/// obiekty (`LayerToolpaths::object`), numerowane od 0 dla każdego obiektu.
pub fn slice_named_with_progress(
    objects: &[SliceObject],
    names: &[&str],
    cfg: &ResolvedConfig,
    progress: Progress,
) -> Result<SliceResult, SliceError> {
    slice_plate_named(objects, names, cfg, &[], progress)
}

/// [`slice_plate`] z nazwami obiektów ([`slice_named_with_progress`]). Przy druku po obiekcie
/// akcje warstw (przejścia na inny filament) dotyczą wysokości w każdym obiekcie osobno.
pub fn slice_plate_named(
    objects: &[SliceObject],
    names: &[&str],
    cfg: &ResolvedConfig,
    actions: &[LayerAction],
    progress: Progress,
) -> Result<SliceResult, SliceError> {
    if objects.iter().filter(|o| !o.mesh.is_empty()).count() > 1
        && let Some(c) = sequential::Clearance::from_config(cfg)
    {
        return slice_sequential(objects, names, cfg, actions, &c, progress);
    }
    slice_part(objects, cfg, actions, progress, None)
}

/// Obiekt cięty osobno przy druku po obiekcie.
#[derive(Default)]
struct Part {
    /// Skirt tego obiektu; `false` – wspólny skirt płyty (dokładany potem do pierwszego obiektu).
    own_skirt: bool,
    /// Obszar, który otacza skirt (obiekt, podpory, tratwa, brim) – zwracany, gdy bez własnego skirtu.
    skirt_base: Vec<ExPolygon>,
}

/// Druk po obiekcie: obiekty w kolejności z kontroli kolizji, każdy cięty osobno (własne
/// warstwy, pierwsza warstwa, brim, tratwa, podpory). Wspólny skirt (`skirt_type = combined`)
/// otacza wszystkie obiekty i drukowany jest z pierwszym (jak Orca); skirt obiektu i osłona –
/// wokół każdego obiektu osobno. Wieża czyszcząca nie jest drukowana (Orca wyłącza ją przy
/// druku po obiekcie).
fn slice_sequential(
    objects: &[SliceObject],
    names: &[&str],
    cfg: &ResolvedConfig,
    actions: &[LayerAction],
    c: &sequential::Clearance,
    progress: Progress,
) -> Result<SliceResult, SliceError> {
    let p = Params::from_config(cfg);
    check_params(&p)?;
    let live: Vec<usize> = (0..objects.len()).filter(|&i| !objects[i].mesh.is_empty()).collect();
    let fallback: Vec<String> = live.iter().map(|&i| i18n::tr!("object {n}", n = i + 1)).collect();
    let items: Vec<sequential::Item> = live
        .iter()
        .zip(&fallback)
        .map(|(&i, f)| {
            let name = names.get(i).copied().filter(|n| !n.trim().is_empty()).unwrap_or(f);
            // Brim / tratwa według ustawień obiektu (albo płyty).
            let margin = objects[i]
                .config
                .map_or_else(|| sequential::margin(&p), |oc| sequential::margin(&Params::from_config(oc)));
            sequential::Item::new(name, objects[i].mesh, c, margin)
        })
        .collect();
    let plan = sequential::plan(&items, c);
    if !plan.errors.is_empty() {
        return Err(SliceError::Sequential(plan.errors.join("; ")));
    }
    let mut warnings = plan.warnings;
    if p.tower.is_some() && p.extruders > 1 && !p.spiral {
        warnings.push(i18n::tr!("the prime tower is not printed when printing object by object"));
    }
    let combined = p.skirt_loops > 0 && !p.adhesion.skirt_per_object && !p.adhesion.draft_shield;
    let n = plan.order.len();
    let mut layers: Vec<LayerToolpaths> = Vec::new();
    let mut bases: Vec<ExPolygon> = Vec::new();
    let mut timings: Vec<(Stage, std::time::Duration)> = Vec::new();
    // Liczba warstw pierwszego obiektu (do wspólnego skirtu).
    let mut first_layers = 0;
    for (k, &ii) in plan.order.iter().enumerate() {
        let oi = live[ii];
        // Postęp całości: kolejne obiekty to kolejne części każdego etapu.
        let part_progress = |stage: Stage, f: f32| progress(stage, (k as f32 + f) / n as f32);
        let mut part = Part { own_skirt: !combined, ..Default::default() };
        let r = slice_part(std::slice::from_ref(&objects[oi]), cfg, actions, &part_progress, Some(&mut part))?;
        bases.extend(part.skirt_base);
        for w in r.warnings {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
        for (stage, d) in r.timings {
            match timings.iter_mut().find(|t| t.0 == stage) {
                Some(t) => t.1 += d,
                None => timings.push((stage, d)),
            }
        }
        if k == 0 {
            first_layers = r.layers.len();
        }
        layers.extend(r.layers.into_iter().map(|l| LayerToolpaths { object: Some(oi), ..l }));
    }
    // Wspólny skirt wokół wszystkich obiektów – na pierwszych warstwach pierwszego obiektu.
    if combined && first_layers > 0 {
        let loops = adhesion::skirt_loops(&clip::union(&bases), &p, layers[0].height);
        let skirt_n = p.adhesion.skirt_height.max(1).min(first_layers);
        for (li, l) in layers.iter_mut().take(skirt_n).enumerate() {
            let tool = l.paths.iter().find(|q| q.points.len() >= 2).map_or(p.tools.object, |q| q.extruder);
            let mut skirt = adhesion::skirt_paths(&loops, &p, li, l.height);
            for q in &mut skirt {
                q.extruder = tool;
            }
            skirt.append(&mut l.paths);
            l.paths = skirt;
        }
    }
    Ok(SliceResult { layers, warnings, timings })
}

/// Linie drzew wypełnienia błyskawicą każdej warstwy grupy (puste, gdy grupa go nie używa).
/// Obszar drzew: rzadkie (i łączone) wypełnienie wszystkich wysp warstwy (Orca
/// `FillLightning::Generator`: powierzchnie `stInternal`).
///
/// Jak w Orce jeden generator na obiekt: promień podparcia i kąty z pierwszych ustawień
/// z błyskawicą (obiekt albo zakres wysokości); drzewa przycinane do obszarów z tym wzorem.
/// Wypełnienie stopniowane i różne gęstości zakresów nie zmieniają drzew (jak w Orce).
fn group_lightning(
    g: &Group,
    surfaces: &[Vec<IslandSurfaces>],
    heights: &[f64],
    progress: &dyn Fn(f32),
) -> Vec<Vec<Polyline>> {
    let rp = &g.params;
    let all = || std::iter::once(&rp.base).chain(rp.ranges.iter().map(|r| &r.2));
    let Some(q) = all().find(|q| q.sparse_pattern == SparsePattern::Lightning && q.sparse_density > 0.0) else {
        return Vec::new();
    };
    let infill: Vec<Vec<ExPolygon>> = surfaces
        .iter()
        .map(|l| clip::union(&l.iter().flat_map(|s| s.sparse.iter().chain(&s.combined).cloned()).collect::<Vec<_>>()))
        .collect();
    let io = &q.details.infill;
    let (oa, pa, sa) = io.lightning_angles;
    // Końce gałęzi przy rozgałęzieniach skrócone o pół odstępu minus zakładkę (Orca
    // `convertToLines(…, 0.5·spacing − overlap)`).
    let s = spacing(q.infill_width, q.layer_height);
    let lp = lightning::LightningParams {
        supporting_radius: q.infill_width * io.multiline.max(1) as f64 / q.sparse_density,
        overhang_angle: oa,
        prune_angle: pa,
        straightening_angle: sa,
        overhang_inset: None,
        junction_overlap: ((0.5 - q.infill_overlap) * s).max(0.0),
    };
    lightning::generate(&infill, heights, &lp, progress)
}

/// Drzewka błyskawicy w podstawie podpór drzewiastych (Orca `TreeSupport`, `support_base_pattern
/// = lightning`): obszar – podstawa warstwy, nawis – podstawa zwężona o dwie szerokości linii
/// minus podstawa warstwy wyżej; gęstość z odstępu linii podstawy (podwojona), kąty 45°.
fn support_lightning(supports: &mut [support::SupportLayer], heights: &[f64], p: &Params) {
    let Some(sp) = p.support.as_ref().filter(|sp| sp.base_pattern == params::SupportBasePattern::Lightning) else {
        return;
    };
    let base: Vec<Vec<ExPolygon>> = supports.iter().map(|l| l.base.clone()).collect();
    if base.iter().all(Vec::is_empty) {
        return;
    }
    let s = spacing(sp.width, p.layer_height);
    let density = (s / (sp.base_spacing + s) * 2.0).clamp(0.15, 1.0);
    let lp = lightning::LightningParams {
        supporting_radius: sp.width / density,
        overhang_angle: 45.0,
        prune_angle: 45.0,
        straightening_angle: 45.0,
        overhang_inset: Some(2.0 * sp.width),
        junction_overlap: 0.0,
    };
    for (l, lines) in supports.iter_mut().zip(lightning::generate(&base, heights, &lp, &|_| {})) {
        l.lightning = lines;
    }
}

/// Tnie płytę (albo jeden obiekt przy druku po obiekcie – `part`).
fn slice_part(
    objects: &[SliceObject],
    cfg: &ResolvedConfig,
    actions: &[LayerAction],
    progress: Progress,
    part: Option<&mut Part>,
) -> Result<SliceResult, SliceError> {
    if objects.iter().all(|o| o.mesh.is_empty()) {
        return Err(SliceError::EmptyMesh);
    }
    let mut timer = Timer::new(progress);
    let mut p = Params::from_config(cfg);
    check_params(&p)?;
    if part.is_some() {
        // Druk po obiekcie: bez wieży czyszczącej (Orca `normalize_fdm`).
        p.tower = None;
    }
    let mut warnings: Vec<String> =
        p.unsupported.iter().map(|u| i18n::tr!("not supported: {what}", what = u)).collect();
    let extruders = p.extruders;
    let mut bad_tool = p.tools.clamp(extruders);
    let mut spiral_color = false;

    // Kompensacja skurczu filamentu: każdy obiekt skalowany względem środka swojej podstawy.
    let grown: Vec<Option<TriangleMesh>> = objects
        .iter()
        .map(|o| {
            let op = o.config.map(Params::from_config);
            let (sx, sz) = op.as_ref().map(|q| (q.shrink_xy, q.shrink_z)).unwrap_or((p.shrink_xy, p.shrink_z));
            if ((sx - 1.0).abs() < 1e-9 && (sz - 1.0).abs() < 1e-9) || o.mesh.is_empty() {
                return None;
            }
            let bb = o.mesh.bounding_box()?;
            let c = bb.center();
            let mut m = o.mesh.clone();
            m.translate(Vec3::new(-c.x, -c.y, -bb.min.z));
            m.scale(Vec3::new(sx, sx, sz));
            m.translate(Vec3::new(c.x, c.y, bb.min.z));
            Some(m)
        })
        .collect();
    let sources: Vec<&TriangleMesh> = objects.iter().zip(&grown).map(|(o, g)| g.as_ref().unwrap_or(o.mesh)).collect();

    // Cała płyta: dół na z = 0, kontrola stołu i szczelności.
    let mut plate = TriangleMesh::default();
    for m in &sources {
        let base = plate.vertices.len() as u32;
        plate.vertices.extend(&m.vertices);
        plate.triangles.extend(m.triangles.iter().map(|t| t.map(|i| i + base)));
    }
    let bb = plate.bounding_box().ok_or(SliceError::EmptyMesh)?;
    // Tratwa: obiekty podniesione o jej grubość i odstęp od niej (Orca `object_print_z_min`).
    let raft_heights: Vec<f64> = p.adhesion.raft.map(|r| r.heights(p.first_layer_height)).unwrap_or_default();
    let raft_n = raft_heights.len();
    let lift = p.adhesion.raft.map_or(0.0, |r| raft_heights.iter().sum::<f64>() + r.contact_distance);
    let dz = -bb.min.z + lift;
    let shifted: Vec<TriangleMesh>;
    let meshes: Vec<&TriangleMesh> = if dz.abs() > 1e-9 {
        plate.translate(Vec3::new(0.0, 0.0, dz));
        shifted = sources
            .iter()
            .map(|o| {
                let mut m = (*o).clone();
                m.translate(Vec3::new(0.0, 0.0, dz));
                m
            })
            .collect();
        shifted.iter().collect()
    } else {
        sources.clone()
    };
    check_bounds(&plate, &p)?;
    let stats = plate.stats();
    if !stats.is_watertight() {
        warnings.push(i18n::tr!(
            "mesh is not watertight (open edges: {open}, non-manifold: {nonmanifold}, flipped: {flipped}) – the result may contain errors",
            open = stats.open_edges,
            nonmanifold = stats.non_manifold_edges,
            flipped = stats.flipped_edges
        ));
    }

    // Grupy: obiekty bez własnych ustawień razem, obiekty z tą samą konfiguracją (ten sam adres)
    // razem, pozostałe osobno.
    let mut groups: Vec<Group> = Vec::new();
    let mut plain: Vec<&TriangleMesh> = Vec::new();
    let mut shared: Vec<(*const ResolvedConfig, usize)> = Vec::new();
    for (oi, (o, m)) in objects.iter().zip(&meshes).enumerate() {
        if m.is_empty() {
            continue;
        }
        let painted_color = o.paint.is_some_and(|pt| pt.has_color());
        spiral_color |= painted_color && p.spiral;
        let colored = painted_color && !p.spiral;
        if o.config.is_none() && o.ranges.is_empty() && !colored {
            plain.push(m);
            continue;
        }
        let shareable = o.ranges.is_empty() && !colored;
        if shareable
            && let Some(c) = o.config
            && let Some(&(_, gi)) = shared.iter().find(|(ptr, _)| std::ptr::eq(*ptr, c))
        {
            groups[gi].meshes.push(m);
            continue;
        }
        let mut base = o.config.map(Params::from_config).unwrap_or_else(|| p.clone());
        check_params(&base)?;
        bad_tool |= base.tools.clamp(extruders);
        let mut ranges = Vec::new();
        for r in &o.ranges {
            let mut rp = Params::from_config(r.config);
            check_params(&rp)?;
            bad_tool |= rp.tools.clamp(extruders);
            ranges.push((r.from_z + dz, r.to_z + dz, rp));
        }
        if shareable && let Some(c) = o.config {
            shared.push((c as *const ResolvedConfig, groups.len()));
        }
        groups.push(Group {
            meshes: vec![m],
            params: RegionParams { base, ranges },
            color: colored.then_some(oi),
            family: colored.then_some(oi),
        });
    }
    if spiral_color {
        warnings.push(i18n::tr!("spiral vase: colour painting is ignored – the object is printed with one filament"));
    }
    if bad_tool {
        warnings.push(i18n::tr!(
            "an object or supports use a filament number higher than the number of filaments ({extruders}) – the last one was used",
            extruders = extruders
        ));
    }
    if !plain.is_empty() {
        groups.insert(
            0,
            Group {
                meshes: plain,
                params: RegionParams { base: p.clone(), ranges: Vec::new() },
                color: None,
                family: None,
            },
        );
    }

    // Warstwy wspólne dla płyty; zakres z inną wysokością warstwy zmienia ją na tej wysokości.
    let height = plate.bounding_box().map(|b| b.max.z).unwrap_or(0.0);
    // Zmienna wysokość warstw z nachylenia powierzchni całej płyty (zakresy mają pierwszeństwo).
    let adaptive = p.adaptive.as_ref().map(|a| adaptive::Adaptive::for_objects(&meshes, p.layer_height, a));
    // Ręczne profile wysokości warstw obiektów – pierwszeństwo przed zakresami i automatem.
    // Granice grubości z ustawień obiektu (zmiany obiektu nałożone na płytę), jak w edytorze.
    let profiles = {
        let list = objects
            .iter()
            .zip(&meshes)
            .filter_map(|(o, m)| {
                let profile = layer_profile::sanitize(o.layer_profile?);
                let bb = m.bounding_box()?;
                let (min, max) = layer_profile::limits(o.config.unwrap_or(cfg), p.layer_height);
                Some(layer_profile::ObjectProfile { z0: bb.min.z, z1: bb.max.z, profile, min, max })
            })
            .collect();
        layer_profile::Profiles::new(list)
    };
    let height_at = |z: f64| {
        if let Some(h) = profiles.at(z) {
            if let Some(ad) = &adaptive {
                ad.set_prev(h);
            }
            return Some(h);
        }
        let ranged = groups
            .iter()
            .flat_map(|g| &g.params.ranges)
            .rev()
            .find(|(a, b, _)| z >= *a && z < *b)
            .map(|r| r.2.layer_height);
        match (&adaptive, ranged) {
            (Some(ad), Some(h)) => {
                ad.set_prev(h);
                Some(h)
            }
            (Some(ad), None) => Some(ad.next(z)),
            (None, r) => r,
        }
    };
    let specs = if raft_n == 0 {
        slice::layer_specs_with(p.first_layer_height, p.layer_height, height, height_at)
    } else {
        // Warstwy tratwy, potem obiektu od `lift` – pierwsza warstwa obiektu ma zwykłą wysokość
        // (Orca `first_object_layer_height` z tratwą).
        let mut specs = Vec::with_capacity(raft_n);
        let mut z = 0.0;
        for h in &raft_heights {
            specs.push(slice::LayerSpec { z: z + h, height: *h, slice_z: z + h / 2.0 });
            z += h;
        }
        specs.extend(
            slice::layer_specs_with(p.layer_height, p.layer_height, height - lift, |z| height_at(z + lift))
                .into_iter()
                .map(|s| slice::LayerSpec { z: s.z + lift, height: s.height, slice_z: s.slice_z + lift }),
        );
        specs
    };
    let mut specs = specs;
    // Ostatnie warstwy dopasowane do wysokości płyty – najwyższego obiektu (Orca
    // `precise_z_height`; warstwy są wspólne, więc niższe obiekty nie są dopasowywane). Bez
    // zmiennej wysokości warstw, profili i zakresów z własną wysokością warstwy na górze.
    if p.details.precise_z {
        let top_from = specs.len().checked_sub(6).map_or(0.0, |i| specs[i].z);
        let ranged_top = groups
            .iter()
            .flat_map(|g| &g.params.ranges)
            .any(|(a, b, rp)| *b > top_from && *a < height && (rp.layer_height - p.layer_height).abs() > 1e-9);
        if adaptive.is_some() || objects.iter().any(|o| o.layer_profile.is_some()) {
            warnings.push(i18n::tr!("precise Z height is not used with adaptive or manual layer heights"));
        } else if ranged_top {
            warnings.push(i18n::tr!(
                "precise Z height is not used: a height range changes the layer height of the top layers"
            ));
        } else if specs.len() < raft_n + 6 {
            warnings.push(i18n::tr!("precise Z height: too few layers to match the model height"));
        } else {
            let nozzle = cfg.f64("nozzle_diameter").filter(|d| *d > 0.0).unwrap_or(0.4);
            let min_h = cfg.f64("min_layer_height").filter(|h| *h > 0.0).unwrap_or(0.05).min(p.layer_height);
            let max_h = cfg.f64("max_layer_height").filter(|h| *h > 0.0).unwrap_or(0.75 * nozzle).max(p.layer_height);
            // Z tratwą dopasowywane tylko warstwy obiektu.
            if !slice::align_top(&mut specs[raft_n..], height, min_h, max_h) {
                warnings.push(i18n::tr!(
                    "precise Z height: the model height cannot be matched within the minimum and maximum layer height"
                ));
            }
        }
    }
    let n = specs.len();
    timer.lap(Stage::Prepare);

    // Malowanie na modelach przeniesione na warstwy (szew, podpory).
    let support_settings = params::support_params(cfg);
    let painted: Vec<(&TriangleMesh, &mesh::paint::FacetPaint)> = objects
        .iter()
        .zip(&meshes)
        .filter_map(|(o, m)| o.paint.filter(|pt| pt.has_seam_or_support()).map(|pt| (*m, pt)))
        .collect();
    let paint_layers =
        if painted.is_empty() { Vec::new() } else { paint::layers(&painted, &specs, support_settings.width / 2.0) };

    // Kontury każdej grupy i suma płyty (mosty, podpory, skirt, prasowanie).
    let mut group_slices: Vec<Vec<Vec<ExPolygon>>> = groups
        .iter()
        .map(|g| {
            let mut gm = TriangleMesh::default();
            for m in &g.meshes {
                let base = gm.vertices.len() as u32;
                gm.vertices.extend(&m.vertices);
                gm.triangles.extend(m.triangles.iter().map(|t| t.map(|i| i + base)));
            }
            let gp = &g.params.base;
            let mut s = slice::slice_mesh_with(&gm, &specs, p.resolution, gp.details.slicing_mode);
            // Domknięcie szczelin przekroju (Orca `slice_closing_radius`, `closing_ex`): powiększenie
            // z zaokrąglonymi narożnikami i zmniejszenie z ostrymi – narożniki wypukłe wracają
            // dokładnie (bez ścięcia ostrych narożników przez limit miter).
            let r = gp.details.closing_radius;
            if r > 1e-6 {
                s.par_iter_mut().for_each(|layer| {
                    *layer = clip::offset(&clip::offset(layer, scaled(r), Join::Round), -scaled(r), Join::Miter);
                });
            }
            if gp.contour_comp.abs() > 1e-6 || gp.hole_comp.abs() > 1e-6 {
                for layer in s.iter_mut() {
                    *layer = compensate_xy(layer, gp.contour_comp, gp.hole_comp);
                }
            }
            if let Some(ph) = &gp.polyhole {
                polyhole::apply(&mut s, ph);
            }
            if gp.roof_raise > 1e-6 {
                raise_roofs(&mut s, &specs, gp.roof_raise, gp.outer_wall_width);
            }
            if let Some((angle, hole)) = gp.walls_ext.printable_overhangs {
                overhang::make_printable(&mut s, &specs, angle, hole);
            }
            if let Some(depth) = gp.walls_ext.ceiling_teardrop {
                overhang::teardrop_ceilings(&mut s, &specs, depth);
            }
            // Kompensacja stopy słonia na pierwszych warstwach, malejąca liniowo (Orca
            // `elefant_foot_compensation_layers`: warstwa i dostaje efc − efc/n·i).
            if p.elephant_foot > 0.0 {
                let n = p.details.elephant_foot_layers.max(1);
                for (i, layer) in s.iter_mut().take(n).enumerate() {
                    let amount = p.elephant_foot - p.elephant_foot / n as f64 * i as f64;
                    *layer = clip::offset(layer, -scaled(amount), Join::Miter);
                }
            }
            s
        })
        .collect();
    // Malowanie kolorów: obiekt dzielony na regiony filamentów (każdy jako osobna grupa
    // z filamentem regionu); kontur całego obiektu zostaje do rozpoznawania powierzchni.
    let mut outlines: Vec<Option<std::sync::Arc<Vec<Vec<ExPolygon>>>>> = vec![None; groups.len()];
    let mut bad_color = false;
    for gi in 0..groups.len() {
        let Some(paint) = groups[gi].color.and_then(|oi| objects[oi].paint) else { continue };
        let oi = groups[gi].color.unwrap_or(0);
        let base = &groups[gi].params.base;
        let inp = mmu::SegmentInput {
            mesh: meshes[oi],
            paint,
            specs: &specs,
            slices: &group_slices[gi],
            params: base.mmu,
            tolerance: 0.05
                + 2.0 * p.resolution
                + base.contour_comp.abs()
                + base.hole_comp.abs()
                + p.elephant_foot.max(0.0),
            // Orca: liczba warstw koloru pomalowanej góry / spodu, 0 = grubość powłoki.
            top_depth: color_layers(base.mmu.top_layers, base.top_layers) as f64 * base.layer_height,
            bottom_depth: color_layers(base.mmu.bottom_layers, base.bottom_layers) as f64 * base.layer_height,
            min_width: base.outer_wall_width,
        };
        let seg = mmu::segment(&inp);
        let object_tool = base.tools.object;
        let own_uniform = groups[gi].params.uniform(object_tool);
        let outline = std::sync::Arc::new(std::mem::take(&mut group_slices[gi]));
        let mut by_tool: std::collections::BTreeMap<usize, Vec<Vec<ExPolygon>>> = Default::default();
        let mut own: Vec<Vec<ExPolygon>> = vec![Vec::new(); n];
        for (li, layer) in seg.into_iter().enumerate() {
            for (state, region) in layer {
                let tool = if state == 0 {
                    object_tool
                } else if (state as usize) > extruders {
                    bad_color = true;
                    extruders - 1
                } else {
                    state as usize - 1
                };
                // Region w kolorze filamentu obiektu zostaje w grupie obiektu tylko wtedy, gdy
                // wszystkie jej linie mają ten filament (jak przy innych kolorach).
                let slot = if state == 0 || (tool == object_tool && own_uniform) {
                    &mut own[li]
                } else {
                    &mut by_tool.entry(tool).or_insert_with(|| vec![Vec::new(); n])[li]
                };
                slot.extend(region);
            }
        }
        group_slices[gi] = own.into_iter().map(|l| clip::union(&l)).collect();
        for (tool, layers) in by_tool {
            let params = groups[gi].params.recolored(tool);
            groups.push(Group { meshes: Vec::new(), params, color: None, family: Some(oi) });
            group_slices.push(layers.into_iter().map(|l| clip::union(&l)).collect());
            outlines.push(Some(outline.clone()));
        }
        outlines[gi] = Some(outline);
    }
    if bad_color {
        warnings.push(i18n::tr!(
            "painted colours use a filament number higher than the number of filaments ({extruders}) – the last one was used",
            extruders = extruders
        ));
    }
    // Struktura zazębiająca na styku regionów o różnych filamentach.
    if let Some(ip) = &p.interlock
        && groups.len() > 1
        && !p.spiral
    {
        let tool = |gi: usize, li: usize| groups[gi].params.at(specs[li].slice_z).tools.object;
        interlock::apply(&mut group_slices, &tool, ip);
    }
    let mut slices: Vec<Vec<ExPolygon>> = if group_slices.len() == 1 {
        group_slices[0].clone()
    } else {
        (0..n)
            .map(|li| clip::union(&group_slices.iter().flat_map(|g| g[li].iter().cloned()).collect::<Vec<_>>()))
            .collect()
    };
    if groups.len() > 1 {
        // Regiony kolorów jednego obiektu są rozłączne z założenia – bez sprawdzania.
        let pairs: Vec<(usize, usize)> = (0..groups.len())
            .flat_map(|a| (a + 1..groups.len()).map(move |b| (a, b)))
            .filter(|&(a, b)| groups[a].family.is_none() || groups[a].family != groups[b].family)
            .collect();
        let overlap = !pairs.is_empty()
            && (0..n).into_par_iter().any(|li| {
                pairs.iter().any(|&(a, b)| {
                    let (ga, gb) = (&group_slices[a][li], &group_slices[b][li]);
                    !ga.is_empty() && !gb.is_empty() && clip::area_mm2(&clip::intersection(ga, gb)) > 0.01
                })
            });
        if overlap {
            warnings.push(i18n::tr!("objects with different settings overlap – the shared part will be printed twice"));
        }
    }

    timer.lap(Stage::Slice);

    // Pomalowane wymuszenia podpór działają także przy wyłączonych podporach
    // (wtedy tylko one – bez wykrywania nawisów z kąta).
    let enforced = paint_layers.iter().any(|l| !l.support_enforce.is_empty());
    let sup_owned;
    let sup_p: &Params = if p.support.is_none() && enforced {
        sup_owned = Params {
            support: Some(params::SupportParams { manual_only: true, ..support_settings.clone() }),
            ..p.clone()
        };
        &sup_owned
    } else {
        &p
    };
    // Z tratwą podpory stoją na niej: liczone dla warstw obiektu (pierwsza leży „na stole”).
    let mut supports: Vec<support::SupportLayer> = {
        let paint_obj = if paint_layers.len() > raft_n { &paint_layers[raft_n..] } else { &[] };
        let mut all = vec![support::SupportLayer::default(); raft_n];
        all.extend(support::generate(&slices[raft_n..], &specs[raft_n..], sup_p, paint_obj));
        all
    };
    // Tratwa pod pierwszą warstwą obiektów i podporami na tej wysokości.
    let raft_layers: Vec<raft::RaftLayer> = match p.adhesion.raft {
        Some(rp) if raft_n > 0 && raft_n < n => {
            let sp = sup_p.support.clone().unwrap_or_else(|| support_settings.clone());
            let l = raft::layers(&rp, &sp, &slices[raft_n], &supports[raft_n], rp.layer_height);
            // Wierzch tratwy podpiera pierwszą warstwę obiektu (bez mostów i nawisów nad nią).
            slices[raft_n - 1] = raft::top(&l);
            l
        }
        _ => Vec::new(),
    };
    if raft_n > 0 && p.brim != params::Brim::None && p.brim_width > 0.0 {
        warnings.push(i18n::tr!("the brim is not printed with a raft – the raft holds the model on the bed"));
    }
    // Skirt, osłona i tratwa są wspólne dla płyty; brim – osobno dla obiektów (jak Orca).
    if groups.iter().any(|g| adhesion::plate_wide_differs(&g.params.base, &p)) {
        warnings.push(i18n::tr!(
            "skirt, draft shield and raft settings apply to the whole plate – the values set for an object are ignored"
        ));
    }
    // Brim pierwszej warstwy obiektów (grupy o tych samych ustawieniach brimu razem).
    let (brim_paths, brim_area) = if n > 0 && raft_n == 0 {
        let mut buckets: Vec<(Vec<ExPolygon>, &Params)> = Vec::new();
        for (g, gs) in groups.iter().zip(&group_slices) {
            let q = &g.params.base;
            let islands = gs.first().cloned().unwrap_or_default();
            match buckets.iter_mut().find(|(_, b)| adhesion::same_brim(b, q)) {
                Some(b) => b.0.extend(islands),
                None => buckets.push((islands, q)),
            }
        }
        if buckets.len() == 1 {
            // Jedne ustawienia: wyspy płyty po wszystkich korektach (np. przeplot).
            adhesion::brim(&slices[0], buckets[0].1, specs[0].height)
        } else {
            let buckets: Vec<(Vec<ExPolygon>, &Params)> =
                buckets.into_iter().map(|(i, q)| (clip::union(&i), q)).filter(|(i, _)| !i.is_empty()).collect();
            adhesion::brim_objects(&buckets, specs[0].height)
        }
    } else {
        (Vec::new(), Vec::new())
    };
    // Podpory na stole (kołnierz, brim drzew) nie wchodzą na brim obiektów.
    if raft_n == 0
        && !brim_paths.is_empty()
        && let Some(l0) = supports.first_mut()
        && !l0.is_empty()
    {
        let clean = scaled(sup_p.support.as_ref().map_or(0.4, |s| s.width) / 2.0);
        for part in [&mut l0.base, &mut l0.interface, &mut l0.bottom, &mut l0.contact] {
            if !part.is_empty() {
                *part = clip::opening(&clip::difference(part, &brim_area), clean);
            }
        }
    }
    support_lightning(&mut supports, &specs.iter().map(|s| s.height).collect::<Vec<_>>(), sup_p);
    // Rozpuszczalne podpory: bez wieży (jedna dysza) filamenty mieszają się po każdej zmianie,
    // bez warstw styku rozpuszczalny styk nie powstaje.
    let (soluble_base, soluble_interface) = params::soluble_support(cfg);
    let has_support = supports.iter().any(|l| !l.is_empty());
    // Do wersji z OrcaSlicerowym progiem 0° oznaczało ono tylko malowane wymuszenia.
    if has_support && p.support.is_some() && cfg.f64("support_threshold_angle").is_some_and(|a| a <= 0.0) {
        warnings.push(i18n::tr!(
            "overhang threshold 0° means automatic supports wherever a layer rests on the one below by less than the threshold overlap (as in OrcaSlicer) – for supports only under painted enforcers, turn off “Generate support”"
        ));
    }
    if has_support && extruders > 1 {
        if (soluble_base || soluble_interface)
            && matches!(p.purge.mode, params::PurgeMode::SingleNozzle | params::PurgeMode::Printer)
            && (p.tower.is_none() || p.spiral)
        {
            warnings.push(i18n::tr!(
                "supports use a soluble filament but the prime tower is off – after each filament change the soluble filament mixes into the model; turn on the prime tower"
            ));
        }
        if soluble_interface && !soluble_base && sup_p.support.as_ref().is_some_and(|s| s.interface_layers == 0) {
            warnings.push(i18n::tr!(
                "the support interface filament is soluble but there are no interface layers – the supports touch the model with the non-soluble filament"
            ));
        }
    }
    if p.purge.matrix_bad && extruders > 1 {
        warnings.push(i18n::tr!(
            "the purge volume matrix does not match the number of filaments ({n}) – the purge volume per filament change is used instead",
            n = extruders
        ));
    }
    timer.lap(Stage::Supports);

    // Tryb wazy: nad warstwami dolnymi jeden obwód, bez wypełnienia i powłok górnych.
    let spiral_from = if p.spiral { raft_n + p.bottom_layers.max(1) } else { usize::MAX };
    if p.spiral {
        let multi = slices.iter().skip(spiral_from).filter(|s| s.len() > 1).count();
        if multi > 0 {
            warnings.push(i18n::trn!(
                multi,
                "spiral vase: {n} layer has several separate outlines – the spiral is continuous for only one|spiral vase: {n} layers have several separate outlines – the spiral is continuous for only one"
            ));
        }
    }
    // Rzut wszystkich warstw powyżej danej (prasowanie tylko najwyższych powierzchni).
    let topmost = groups.iter().any(|g| {
        std::iter::once(&g.params.base)
            .chain(g.params.ranges.iter().map(|r| &r.2))
            .any(|q| q.ironing.is_some_and(|i| i.kind == Ironing::Topmost))
    });
    let above: Vec<Vec<ExPolygon>> = if topmost {
        let mut acc: Vec<ExPolygon> = Vec::new();
        let mut out = vec![Vec::new(); n];
        for li in (0..n).rev() {
            out[li] = acc.clone();
            acc = clip::union(&[acc, slices[li].clone()].concat());
        }
        out
    } else {
        vec![Vec::new(); n]
    };

    // Parametry warstwy li w grupie (zakresy, tryb wazy).
    let spiral_params: Vec<Params> =
        groups.iter().map(|g| Params { wall_loops: 1, brick_layers: false, ..g.params.base.clone() }).collect();
    let params_at = |gi: usize, li: usize| -> &Params {
        if li >= spiral_from { &spiral_params[gi] } else { groups[gi].params.at(specs[li].slice_z) }
    };

    let mut group_plans: Vec<Vec<Vec<IslandPlan>>> = Vec::with_capacity(groups.len());
    let mut thin = 0;
    timer.lap(Stage::Prepare);
    // Postęp etapów liczonych co warstwę: wszystkie grupy razem.
    let layer_steps = (groups.len() * n).max(1) as f32;
    let walls_done = std::sync::atomic::AtomicUsize::new(0);
    let infill_done = std::sync::atomic::AtomicUsize::new(0);
    let step = |counter: &std::sync::atomic::AtomicUsize, stage: Stage| {
        let d = counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        progress(stage, (d as f32 / layer_steps).min(1.0));
    };
    for (gi, g) in groups.iter().enumerate() {
        let gs = &group_slices[gi];
        let walls: Vec<Vec<IslandWalls>> = gs
            .par_iter()
            .zip(specs.par_iter())
            .enumerate()
            .map(|(li, (islands, spec))| {
                let base = params_at(gi, li);
                // Orca: jedna ściana na pierwszej warstwie (`only_one_wall_first_layer`), dodatkowa
                // ściana co drugą warstwę przy rzadkim wypełnieniu (`alternate_extra_wall`).
                let d = &base.details;
                let one = d.one_wall_first_layer && li == 0 && base.wall_loops > 1;
                let extra = d.alternate_extra_wall
                    && li % 2 == 1
                    && li < spiral_from
                    && base.sparse_density > 0.0
                    && base.wall_loops > 0;
                let adjusted;
                let pp = if one || extra {
                    adjusted = Params { wall_loops: if one { 1 } else { base.wall_loops + 1 }, ..base.clone() };
                    &adjusted
                } else {
                    base
                };
                let brick = pp.brick_layers && li % 2 == 1;
                let upper = pp.walls_ext.one_wall_top.map(|_| slices.get(li + 1).map_or(&[][..], |u| u.as_slice()));
                let extra = pp.walls_ext.extra_perimeters_on_overhangs && li > 0 && li < spiral_from;
                let below: &[ExPolygon] = if li > 0 && li < spiral_from { &slices[li - 1] } else { &[] };
                islands
                    .iter()
                    .flat_map(|i| {
                        let walls_of = |i: &ExPolygon| {
                            let mut w = regions::make_walls_with(i, pp, spec.height, li == 0, brick, upper);
                            if extra {
                                let iw = w.widths.get(1).copied().unwrap_or(pp.inner_wall_width);
                                overhang::extra_perimeters(&mut w, &slices[li - 1], iw, spec.height);
                            }
                            w
                        };
                        // Otwór z pogłębieniem (`counterbore_hole_bridging`): obwody tylko wokół
                        // części podpartej, obszar nad pogłębieniem jako wypełnienie (most).
                        let Some(region) = regions::counterbore_region(i, below, pp) else {
                            return vec![walls_of(i)];
                        };
                        let rest = clip::difference(std::slice::from_ref(i), &region);
                        let (held, loose): (Vec<ExPolygon>, Vec<ExPolygon>) = rest
                            .into_iter()
                            .partition(|e| !clip::intersection(std::slice::from_ref(e), below).is_empty());
                        let mut out: Vec<IslandWalls> = held.iter().map(walls_of).collect();
                        // Osobna „wyspa” bez obwodów: cała wyspa (warstwa wyżej widzi ją jako podparcie),
                        // wypełnienie – obszar pogłębienia.
                        let fill = clip::union(&[region, loose].concat());
                        out.push(IslandWalls { island: i.clone(), fill_area: fill, ..Default::default() });
                        out
                    })
                    .collect::<Vec<_>>()
            })
            .inspect(|_| step(&walls_done, Stage::Walls))
            .collect();
        thin += walls.iter().flatten().filter(|w| w.too_thin).count();
        timer.lap(Stage::Walls);
        // Warstwy tratwy bez modelu; pierwsza warstwa obiektu leży na tratwie jak na stole (bez
        // mostu pod spodem).
        let mut surfaces: Vec<Vec<IslandSurfaces>> = vec![Vec::new(); raft_n];
        // Orca `interface_shells`: powierzchnie z obrysu samego regionu – pełne powłoki tam,
        // gdzie stykają się filamenty (bez – z obrysu całego obiektu).
        let outline = outlines[gi].as_deref().filter(|_| !g.params.base.details.interface_shells);
        surfaces.extend(regions::classify_layers_in(
            &walls[raft_n..],
            &specs[raft_n..],
            &g.params.base,
            outline.map(|o| &o[raft_n..]),
        ));
        regions::extra_bridge_layers(&mut surfaces[raft_n..], &g.params.base);
        for layer in surfaces.iter_mut().skip(spiral_from) {
            for s in layer.iter_mut() {
                *s = IslandSurfaces::default();
            }
        }
        regions::refine_infill(&mut surfaces, &specs, &g.params.base);
        let heights: Vec<f64> = specs.iter().map(|s| s.height).collect();
        let ng = groups.len() as f32;
        let lightning_lines =
            group_lightning(g, &surfaces, &heights, &|f| progress(Stage::Surfaces, (gi as f32 + f) / ng));
        // Oś odbicia wzorów zygzakowych (`symmetric_infill_y_axis`): środek obiektu w X (Orca:
        // obwiednia obiektu), obiekt wyspy – ten, którego obwiednia zawiera środek wyspy; bez
        // takiego – środek grupy.
        let boxes: Vec<_> = g.meshes.iter().filter_map(|m| m.bounding_box()).collect();
        let group_x = boxes
            .iter()
            .map(|b| (b.min.x, b.max.x))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
            .map_or(0, |(a, b)| scaled((a + b) / 2.0));
        let mirror_of = |island: &ExPolygon| {
            let Some(bb) = core_geom::BoundingBox2::from_points(island.contour.points.iter().copied()) else {
                return group_x;
            };
            let (cx, cy) =
                (core_geom::unscaled((bb.min.x + bb.max.x) / 2), core_geom::unscaled((bb.min.y + bb.max.y) / 2));
            boxes
                .iter()
                .find(|b| (b.min.x..=b.max.x).contains(&cx) && (b.min.y..=b.max.y).contains(&cy))
                .map_or(group_x, |b| scaled((b.min.x + b.max.x) / 2.0))
        };
        timer.lap(Stage::Surfaces);
        let plans: Vec<Vec<IslandPlan>> = (0..n)
            .into_par_iter()
            .map(|li| {
                walls[li]
                    .iter()
                    .zip(&surfaces[li])
                    .filter(|(w, _)| !w.too_thin)
                    .flat_map(|(w, s)| {
                        let ctx = LayerCtx {
                            li,
                            z: specs[li].z,
                            height: specs[li].height,
                            below: if li > 0 { &slices[li - 1] } else { &[] },
                            upper: walls.get(li + 1).map_or(&[], Vec::as_slice),
                            above: &above[li],
                            lightning: lightning_lines.get(li).map_or(&[][..], Vec::as_slice),
                            mirror_x: mirror_of(&w.island),
                        };
                        let pp = params_at(gi, li);
                        let base = p.gcode.flow_ratio;
                        let flow = (base > 0.0 && (pp.gcode.flow_ratio - base).abs() > 1e-9)
                            .then(|| pp.gcode.flow_ratio / base);
                        let mut ip = plan_island(w, s, pp, &ctx);
                        ip.flow = flow;
                        ip.group = gi;
                        let combined = plan_combined(w, s, pp, &ctx).map(|c| IslandPlan { flow, group: gi, ..c });
                        let first = li == 0;
                        let mut parts = ip.split_by(|r| pp.tools.for_role_at(r, first));
                        parts.extend(combined.into_iter().flat_map(|c| c.split_by(|r| pp.tools.for_role_at(r, first))));
                        parts
                    })
                    .collect::<Vec<_>>()
            })
            .inspect(|_| step(&infill_done, Stage::Infill))
            .collect();
        group_plans.push(plans);
        timer.lap(Stage::Infill);
    }
    if thin > 0 {
        warnings.push(i18n::trn!(
            thin,
            "skipped {n} fragment too narrow to print|skipped {n} fragments too narrow to print"
        ));
    }

    let mut plans: Vec<Vec<IslandPlan>> = (0..n).map(|_| Vec::new()).collect();
    for gp in group_plans {
        for (li, l) in gp.into_iter().enumerate() {
            plans[li].extend(l);
        }
    }
    // Przejścia na inny filament z suwaka warstw (PrusaSlicer / Orca `extruder_override` w trybie
    // „MultiAsSingle”): wyspy obiektów od warstwy akcji w górę drukowane tym filamentem, zmiana
    // i płukanie – zwykłą drogą. Jak w PrusaSlicer / Orca (`ToolOrdering`: przełączenia tylko, gdy
    // wszystkie obiekty drukują jednym filamentem) – płyta z malowaniem kolorów albo filamentami
    // obiektów / zakresów / linii pomija przełączenia z ostrzeżeniem. Podpory i tratwa (dodawane
    // niżej) zostają przy swoich filamentach; podpory „dowolnym” drukują bieżącym.
    let tops: Vec<f64> = specs.iter().map(|s| s.z).collect();
    let switches: Vec<&LayerAction> =
        actions.iter().filter(|a| matches!(a.kind, ActionKind::ToolChange { .. }) && a.z > 0.0).collect();
    if switches.iter().any(|a| matches!(a.kind, ActionKind::ToolChange { extruder } if extruder >= extruders)) {
        warnings.push(i18n::tr!(
            "a filament change on the layer slider uses a filament the printer does not have – ignored"
        ));
    }
    if !switches.is_empty() {
        let mut object_tools: Vec<usize> = plans.iter().flatten().filter_map(|ip| ip.extruder).collect();
        object_tools.sort_unstable();
        object_tools.dedup();
        if object_tools.len() > 1 {
            warnings.push(i18n::tr!(
                "filament switches on the layer slider are ignored – the objects already use several filaments (colour painting or filaments set per object, range or feature), as in PrusaSlicer / OrcaSlicer"
            ));
        } else {
            for (l, tool) in plans.iter_mut().zip(layer_actions::tool_overrides(&tops, actions, extruders)) {
                if let Some(e) = tool {
                    for ip in l.iter_mut() {
                        ip.extruder = Some(e);
                    }
                }
            }
        }
    }
    // Prasowanie styku podpór drukowane filamentem styku.
    let support_tool = |r: Role| p.tools.for_role(if r == Role::Ironing { Role::SupportInterface } else { r });
    for (li, l) in plans.iter_mut().enumerate() {
        if let Some(sp) = support::plan_layer(&supports[li], sup_p, li, specs[li].height) {
            l.extend(sp.split_by(support_tool));
        }
        if let Some(rl) = raft_layers.get(li) {
            let sp = sup_p.support.clone().unwrap_or_else(|| support_settings.clone());
            if let Some(rp) = raft::plan_layer(rl, &p, &sp, specs[li].height) {
                l.extend(rp.split_by(support_tool));
            }
        }
    }
    timer.lap(Stage::Supports);

    // Kolejność filamentów w warstwach: najpierw bieżący (bez zmiany), potem rosnąco.
    let mut by_tool: Vec<Vec<purge::Block>> = Vec::with_capacity(n);
    let avoid_for_body = if p.tools.support.is_none()
        && cfg.get_for("support_interface_not_for_body", 0).and_then(|r| r.value.as_bool()).unwrap_or(true)
    {
        p.tools.support_interface
    } else {
        None
    };
    // Filament załadowany przed każdą warstwą (ostatni blok poprzedniej warstwy).
    let mut loaded_before: Vec<Option<usize>> = Vec::with_capacity(n);
    let mut cur: Option<usize> = None;
    // Orca `toolchange_ordering` = `cyclic`: ta sama kolejność filamentów na każdej warstwie
    // (rosnąco, bez zaczynania od załadowanego – więcej zmian, dłuższe stygnięcie warstwy);
    // pierwsza warstwa jak zwykle (`toolchange_cyclic_first_layer` domyślnie wyłączone).
    let cyclic =
        cfg.get_for("toolchange_ordering", 0).and_then(|r| r.value.as_str().map(|v| v == "cyclic")).unwrap_or(false);
    for (li, layer) in plans.into_iter().enumerate() {
        let mut any = Vec::new();
        let mut tools: Vec<(usize, Vec<IslandPlan>)> = Vec::new();
        for ip in layer {
            match ip.extruder {
                None => any.push(ip),
                Some(e) => match tools.iter_mut().find(|(t, _)| *t == e) {
                    Some(g) => g.1.push(ip),
                    None => tools.push((e, vec![ip])),
                },
            }
        }
        if cyclic && li > 0 {
            tools.sort_by_key(|(t, _)| *t);
        } else {
            tools.sort_by_key(|(t, _)| (Some(*t) != cur, *t));
        }
        if tools.is_empty() {
            tools.push((cur.unwrap_or(p.tools.object), Vec::new()));
        }
        // Podstawa podpór „dowolnym” filamentem – nie filamentem styku, jeśli jest inny blok
        // (Orca `support_interface_not_for_body`).
        // Orca (`GCode.cpp`, „dontcare extruder”): nie filamentem rozpuszczalnym ani podporowym
        // (`filament_is_support`), gdy na warstwie jest inny.
        let plain = |t: usize| !p.purge.is_soluble(t) && !p.purge.is_support(t);
        let host = avoid_for_body
            .and_then(|a| tools.iter().position(|(t, _)| *t != a))
            .filter(|&i| plain(tools[i].0) || !tools.iter().any(|(t, _)| plain(*t)))
            .or_else(|| tools.iter().position(|(t, _)| plain(*t) && Some(*t) != avoid_for_body))
            .or_else(|| avoid_for_body.and_then(|a| tools.iter().position(|(t, _)| *t != a)))
            .unwrap_or(0);
        tools[host].1.extend(any);
        let blocks: Vec<purge::Block> =
            tools.into_iter().map(|(tool, plans)| purge::Block { tool, plans, ..Default::default() }).collect();
        loaded_before.push(cur);
        cur = blocks.last().map(|b| b.tool);
        by_tool.push(blocks);
    }
    // Płukanie każdej zmiany: na wieży, w obiektach (przeniesione części) albo w drukarce.
    // `wipe` = false – bez płukania w obiekty (wieży nie ma).
    let plan_purge = |by_tool: &mut [Vec<purge::Block>], wipe: bool| -> Vec<Vec<f64>> {
        for (li, blocks) in by_tool.iter_mut().enumerate() {
            let group = |gi: usize| {
                let pp = params_at(gi.min(groups.len().saturating_sub(1)), li);
                purge::GroupInfo { into: pp.flush_into, wall_loops: pp.wall_loops }
            };
            let ctx = purge::LayerCtx {
                purge: &p.purge,
                tower: wipe,
                support: p.flush_into.support,
                group: &group,
                height: specs[li].height,
            };
            purge::plan_layer(blocks, loaded_before[li], &ctx);
        }
        // Płukanie na wieży kolejnych zmian każdej warstwy [mm³].
        by_tool.iter().map(|bs| bs.iter().filter(|b| b.change).map(|b| b.tower).collect()).collect()
    };
    let (bx0, by0) = if p.bed_center_origin { (-p.bed_x / 2.0, -p.bed_y / 2.0) } else { (0.0, 0.0) };
    let bed = if p.bed_circle {
        // Kwadrat wpisany w okrągły stół.
        let r = p.bed_x / 2.0 / std::f64::consts::SQRT_2;
        let (cx, cy) = if p.bed_center_origin { (0.0, 0.0) } else { (p.bed_x / 2.0, p.bed_x / 2.0) };
        [cx - r, cy - r, cx + r, cy + r]
    } else {
        [bx0, by0, bx0 + p.bed_x, by0 + p.bed_y]
    };
    let mut obstacles: Vec<tower::Rect> =
        meshes.iter().filter_map(|m| m.bounding_box()).map(|b| [b.min.x, b.min.y, b.max.x, b.max.y]).collect();
    // Wykluczony obszar stołu (Orca `bed_exclude_area`): wieża go omija, model na nim – ostrzeżenie.
    if !p.bed_exclude.is_empty() {
        let pts: Vec<Point> = p.bed_exclude.iter().map(|&(x, y)| Point::new(scaled(x), scaled(y))).collect();
        let mut contour = Polygon::new(pts);
        if !contour.is_ccw() {
            contour.reverse();
        }
        let area = [ExPolygon { contour, holes: Vec::new() }];
        let first = slices.first().map(Vec::as_slice).unwrap_or_default();
        if clip::area_mm2(&clip::intersection(first, &area)) > 0.01 {
            warnings.push(i18n::tr!("objects are placed on the excluded area of the bed (bed_exclude_area)"));
        }
        let (xs, ys): (Vec<f64>, Vec<f64>) = p.bed_exclude.iter().copied().unzip();
        let lo = |v: &[f64]| v.iter().copied().fold(f64::MAX, f64::min);
        let hi = |v: &[f64]| v.iter().copied().fold(f64::MIN, f64::max);
        obstacles.push([lo(&xs), lo(&ys), hi(&xs), hi(&ys)]);
    }
    // Orca `Print::validate` (`enable_wrapping_detection`): obrys obiektu na obszarze wykrywania
    // oblepienia dyszy – możliwa kolizja (tu – prostokąt obrysu obiektu).
    if p.wrapping_exclude.len() >= 3 {
        let pts: Vec<Point> = p.wrapping_exclude.iter().map(|&(x, y)| Point::new(scaled(x), scaled(y))).collect();
        let mut contour = Polygon::new(pts);
        if !contour.is_ccw() {
            contour.reverse();
        }
        let area = [ExPolygon { contour, holes: Vec::new() }];
        let hits = meshes.iter().filter_map(|m| m.bounding_box()).any(|b| {
            let rect = Polygon::new(vec![
                Point::new(scaled(b.min.x), scaled(b.min.y)),
                Point::new(scaled(b.max.x), scaled(b.min.y)),
                Point::new(scaled(b.max.x), scaled(b.max.y)),
                Point::new(scaled(b.min.x), scaled(b.max.y)),
            ]);
            clip::area_mm2(&clip::intersection(&[ExPolygon { contour: rect, holes: Vec::new() }], &area)) > 0.01
        });
        if hits {
            warnings.push(i18n::tr!(
                "objects are too close to the clumping detection area (wrapping_exclude_area) – there may be collisions when printing"
            ));
        }
    }
    let raft_margin = p.adhesion.raft.map_or(0.0, |r| r.expansion + r.first_layer_expansion);
    let margin = p.brim_width.max(0.0) + p.skirt_distance.max(0.0) + raft_margin + 3.0;
    let heights: Vec<f64> = specs.iter().map(|s| s.height).collect();
    // Wieża czyszcząca do ostatniej warstwy ze zmianą filamentu: (wieża, przesunięta) albo
    // `Err(głębokość)`, gdy nie mieści się na stole.
    // Z warstw wieży: bez rzadkich warstw (Orca / PrusaSlicer `wipe_tower_no_sparse_layers`)
    // wieża rośnie tylko na warstwach ze zmianą – każda jej warstwa leży na poprzedniej
    // (`WipeTowerIntegration::tool_change`: `m_last_wipe_tower_print_z + layer_height`).
    // IDEX/IQEX kopia i lustro: druga głowica powtarza ruchy – bez napełniania i wieży obniżonej.
    let parallel = !matches!(
        cfg.get_for("imex_parallel_mode", 0).and_then(|r| r.value.as_str().map(str::to_string)).as_deref(),
        None | Some("") | Some("primary")
    );
    let no_sparse = !parallel && p.tower.is_some_and(|t| t.no_sparse);
    let tower_z = |volumes: &[Vec<f64>]| -> Vec<f64> {
        let mut z = 0.0;
        specs
            .iter()
            .enumerate()
            .map(|(li, s)| {
                if !no_sparse {
                    return s.z;
                }
                if li == 0 || !volumes[li].is_empty() {
                    z = if li == 0 { s.z } else { z + s.height };
                }
                z
            })
            .collect()
    };
    let place_tower = |volumes: &[Vec<f64>]| -> Option<Result<(tower::Tower, bool, bool), f64>> {
        let tp = p.tower.filter(|_| !p.spiral)?;
        let last = volumes.iter().rposition(|c| !c.is_empty())?;
        let lw = p.infill_width;
        // Ściana z żebrami: wieża kwadratowa (Orca `WipeTower2::generate`).
        let (width, depth) = tower::Tower::size(&tp, lw, &volumes[..=last], &heights[..=last]);
        let tp = params::TowerParams { width, ..tp };
        let height = tower_z(volumes)[last];
        Some(match tower::Tower::place(&tp, lw, depth, height, bed, &obstacles, margin, last) {
            (Some(t), moved) => Ok((t, moved, false)),
            // Stożek stabilizujący rośnie z wysokością wieży (tan(kąt / 2) × wysokość, Orca go nie
            // ogranicza) – gdy nie mieści się na stole, wieża bez stożka zamiast bez wieży.
            (None, _) if tp.wall == params::TowerWall::Cone => {
                let flat = params::TowerParams { wall: params::TowerWall::Rectangle, ..tp };
                match tower::Tower::place(&flat, lw, depth, height, bed, &obstacles, margin, last) {
                    (Some(t), moved) => Ok((t, moved, true)),
                    (None, _) => Err(depth),
                }
            }
            (None, _) => Err(depth),
        })
    };
    // Płukanie w obiekty tylko, gdy wieża naprawdę powstanie: najpierw bez płukania w obiekty
    // (największa wieża); gdy ta się mieści, mniejsza po płukaniu w obiekty też się zmieści.
    let mut tower_volumes = plan_purge(&mut by_tool, false);
    if matches!(place_tower(&tower_volumes), Some(Ok(_))) {
        tower_volumes = plan_purge(&mut by_tool, true);
    }
    let tower = match place_tower(&tower_volumes) {
        Some(Ok((t, moved, no_cone))) => {
            if no_cone {
                warnings.push(i18n::tr!(
                    "the stabilization cone of the prime tower does not fit on the bed – the tower is printed without the cone (lower the cone angle)"
                ));
            }
            if moved {
                warnings.push(i18n::tr!(
                    "the prime tower overlapped objects or extended beyond the bed – moved to X {x}, Y {y}",
                    x = format!("{:.1}", t.x0),
                    y = format!("{:.1}", t.y0)
                ));
            }
            Some(t)
        }
        Some(Err(depth)) => {
            warnings.push(i18n::tr!(
                "no room on the bed for the {w} × {d} mm prime tower – filament changes without a tower",
                w = format!("{:.0}", p.tower.map(|t| t.width).unwrap_or(0.0)),
                d = format!("{:.0}", depth)
            ));
            None
        }
        None => None,
    };
    let tower_zs = tower_z(&tower_volumes);
    if let Some(t) = &tower
        && (0..=t.last_layer).any(|li| tower_zs[li] < specs[li].z - 1e-6)
    {
        warnings.push(i18n::tr!(
            "no sparse layers: the prime tower is printed lower than the current layer on layers with a filament change – the print head moves down to it, make sure it cannot hit the printed objects"
        ));
    }
    let tp_interface = tower.is_some() && p.tower.is_some_and(|t| t.interface);
    let mut prev_tower_changes = false;
    let type1 = params::tower_type1(cfg);
    let kind = |e: usize| {
        cfg.get_for("filament_type", e).and_then(|r| r.value.as_str().map(str::to_string)).unwrap_or_default()
    };
    let mut prev_kinds: Vec<String> = Vec::new();
    // Orca `single_extruder_multi_material_priming` (`WipeTower2::prime`): wszystkie filamenty
    // wydruku napełniane na przedniej krawędzi stołu, na końcu ten, którym zaczyna się wydruk.
    let mut priming_paths: Vec<ExtrusionPath> = Vec::new();
    if parallel && tower.is_some() && p.tower.is_some_and(|t| t.priming || t.no_sparse) {
        warnings.push(i18n::tr!(
            "IDEX/IQEX copy and mirror modes: priming of all extruders and prime tower without sparse layers are not used"
        ));
    }
    if tower.is_some()
        && !parallel
        && p.tower.is_some_and(|t| t.priming)
        && let Some(first) = by_tool.first().and_then(|b| b.first()).map(|b| b.tool)
    {
        let mut used: Vec<usize> = by_tool.iter().flatten().map(|b| b.tool).collect();
        used.sort_unstable();
        used.dedup();
        used.retain(|&t| t != first);
        used.push(first);
        if used.len() > 1 {
            // Orca: 20 mm³ każdego filamentu, ostatni płucze poprzedni (objętość z macierzy).
            let mut vols = vec![20.0; used.len()];
            let (prev, last) = (used[used.len() - 2], first);
            // Ostatni filament płucze poprzedni: na stole (jedna dysza) albo – gdy płucze drukarka
            // (`purge_in_prime_tower` wyłączone) – w G-code zmiany (`flush_length`), na stole
            // tylko napełnienie.
            let mut flush = 0.0;
            vols[used.len() - 1] = match p.purge.mode {
                params::PurgeMode::SingleNozzle => p.purge.flush_volume(prev, last),
                params::PurgeMode::Printer | params::PurgeMode::Bambu => {
                    flush = p.purge.printer_flush(last, p.purge.flush_volume(prev, last));
                    p.purge.prime_for(last)
                }
                params::PurgeMode::MultiNozzle => p.purge.prime_for(last),
            }
            .max(1.0);
            priming_paths = tower::priming(bed, &used, &vols, p.infill_width, specs[0].height);
            if let Some(q) = priming_paths.last_mut() {
                q.flush = flush;
            }
            let bb = |q: &ExtrusionPath| q.points.iter().map(|pt| (unscaled(pt.x), unscaled(pt.y))).collect::<Vec<_>>();
            let pts: Vec<(f64, f64)> = priming_paths.iter().flat_map(bb).collect();
            let r = [
                pts.iter().map(|q| q.0).fold(f64::MAX, f64::min) - 0.5,
                pts.iter().map(|q| q.1).fold(f64::MAX, f64::min) - 0.5,
                pts.iter().map(|q| q.0).fold(f64::MIN, f64::max) + 0.5,
                pts.iter().map(|q| q.1).fold(f64::MIN, f64::max) + 0.5,
            ];
            // Obiekty z brimem, skirtem i odstępem (jak przy wieży); wieża z brimem.
            let grow = margin + p.skirt_loops as f64 * p.infill_width;
            let hit = obstacles
                .iter()
                .map(|o| [o[0] - grow, o[1] - grow, o[2] + grow, o[3] + grow])
                .chain(tower.iter().map(|t| t.footprint()))
                .any(|o| r[0] < o[2] && o[0] < r[2] && r[1] < o[3] && o[1] < r[3]);
            let outside = r[1] < bed[1] - 0.5 || r[3] > bed[3] || r[0] < bed[0] - 0.5 || r[2] > bed[2] + 0.5;
            if hit || outside {
                priming_paths.clear();
                warnings.push(i18n::tr!(
                    "priming of all extruders skipped: the priming lines at the front edge of the bed would overlap the print, its skirt / brim or the prime tower, or do not fit on the bed – move the objects back"
                ));
            }
        }
    }

    let mut pos = Point::new(0, 0);
    // W trybie wazy szew wyrównany – każda warstwa zaczyna się tam, gdzie skończyła poprzednia.
    let seam_mode = if p.spiral { params::Seam::Aligned } else { p.seam };
    let mut seam = SeamState { mode: seam_mode, ..Default::default() };
    // Szew poza nawisami: oś ściany co najmniej ćwierć linii nad warstwą poniżej.
    let mut seam_support: Vec<Vec<ExPolygon>> = (0..n)
        .into_par_iter()
        .map(|li| {
            if li > 0 && li < spiral_from {
                clip::offset(&slices[li - 1], -scaled(p.outer_wall_width / 4.0), Join::Miter)
            } else {
                Vec::new()
            }
        })
        .collect();
    // Brim wokół pierwszej warstwy obiektów; skirt (i osłona) wokół wszystkiego, co leży na
    // stole na wysokości skirtu: obiekty, podpory, tratwa, brim i wieża czyszcząca.
    let skirt_n = if p.adhesion.draft_shield { n } else { p.adhesion.skirt_height.max(1).min(n) };
    let skirt_loops = if p.skirt_loops > 0 && n > 0 {
        let mut base: Vec<ExPolygon> = (0..skirt_n)
            .into_par_iter()
            .map(|li| {
                let mut l = slices[li].clone();
                l.extend(supports[li].footprint());
                if let Some(r) = raft_layers.get(li) {
                    l.extend(r.area.iter().cloned());
                }
                clip::union(&l)
            })
            .reduce(Vec::new, |a, b| if b.is_empty() { a } else { clip::union(&[a, b].concat()) });
        base.extend(brim_area.iter().cloned());
        if let Some(t) = &tower {
            let [x0, y0, x1, y1] = t.footprint();
            let pt = |x: f64, y: f64| Point::new(scaled(x), scaled(y));
            base.push(ExPolygon {
                contour: Polygon::new(vec![pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)]),
                holes: Vec::new(),
            });
        }
        let base = clip::union(&base);
        match part {
            Some(part) if !part.own_skirt => {
                part.skirt_base = base;
                Vec::new()
            }
            _ => adhesion::skirt_loops(&base, &p, specs[0].height),
        }
    } else {
        Vec::new()
    };
    // Tratwa, podpory na stole i brim muszą się zmieścić na stole (model sprawdza `check_bounds`).
    if n > 0 {
        let mut first: Vec<ExPolygon> = supports[0].footprint();
        if let Some(r) = raft_layers.first() {
            first.extend(r.area.iter().cloned());
        }
        first.extend(brim_area.iter().cloned());
        if let Some(what) = adhesion::outside_bed(&first, &p) {
            warnings.push(i18n::tr!(
                "the raft, brim or supports on the first layer extend beyond the bed ({what}) – move the model towards the centre or reduce the raft expansion / brim width",
                what = what
            ));
        }
    }
    let mut brim_paths = Some(brim_paths);
    let mut layers = Vec::with_capacity(n);
    for (li, (tools, spec)) in by_tool.into_iter().zip(&specs).enumerate() {
        let mut pre = if li < skirt_n { adhesion::skirt_paths(&skirt_loops, &p, li, spec.height) } else { Vec::new() };
        if li == 0 {
            pre.extend(brim_paths.take().unwrap_or_default());
        }
        seam.layer = li;
        seam.set_support(std::mem::take(&mut seam_support[li]));
        if let Some(lp) = paint_layers.get(li) {
            seam.enforce.clone_from(&lp.seam_enforce);
            seam.block.clone_from(&lp.seam_block);
        }
        let volumes = &tower_volumes[li];
        // Bez rzadkich warstw: wieża tylko na pierwszej warstwie i na warstwach ze zmianą.
        let in_tower = tower.as_ref().filter(|t| li <= t.last_layer && !(no_sparse && li > 0 && volumes.is_empty()));
        let tower_dz = (tower_zs[li] - spec.z).min(0.0);
        // Orca `enable_tower_interface_features`: warstwa wieży nad warstwą ze zmianami
        // (stykiem materiałów) drukowana najwyżej 20 mm/s (`WipeTower2::finish_layer`).
        let tower_slow = if tp_interface && prev_tower_changes { 20.0 } else { 0.0 };
        // Styk materiałów: wieża typu 2 – każda warstwa ze zmianami (`WipeTower2`,
        // `m_current_layer_has_interface = toolchanges_depth() > 0`); typ 1 – zmiana na filament,
        // którego rodzaju (`filament_type`, Orca `filament_adhesiveness_category`) nie było na
        // poprzedniej warstwie (`WipeTowerLayerType::Contact`).
        let layer_kinds: Vec<String> = tools.iter().map(|b| kind(b.tool)).collect();
        let is_interface = |tool: usize| tp_interface && (!type1 || !prev_kinds.contains(&kind(tool)));
        let layer_interface = tools.iter().any(|b| b.change && is_interface(b.tool));
        if in_tower.is_some() {
            prev_tower_changes = layer_interface;
        }
        // Wizyta drukująca ścianę i rzadką część: pierwsza zmiana na filament wieży
        // (`wipe_tower_filament`) albo na filament nierozpuszczalny i nie podporowy (Orca
        // `first_toolchange_to_nonsoluble_nonsupport`); inaczej pierwsza wizyta.
        let finish_visit = {
            let changes: Vec<usize> = tools.iter().filter(|b| b.change).map(|b| b.tool).collect();
            let wall = |t: usize| match p.tower.and_then(|t| t.filament) {
                Some(f) => t == f,
                None => !p.purge.is_soluble(t) && !p.purge.is_support(t),
            };
            changes.iter().position(|&t| wall(t)).unwrap_or(0)
        };
        let mut paths: Vec<ExtrusionPath> = Vec::new();
        // Napełnienie filamentów na przedniej krawędzi stołu przed wydrukiem (Orca
        // `single_extruder_multi_material_priming`, wieża typu 2).
        if li == 0 {
            paths.append(&mut priming_paths);
            if let Some(last) = paths.last() {
                pos = last.end();
            }
        }
        let mut visit = 0;
        // Filament załadowany według planu płukania (także po warstwie bez ścieżek) – odwiedziny
        // wieży zgodne z objętościami zmian.
        let mut prev = loaded_before[li];
        for (k, block) in tools.into_iter().enumerate() {
            let tool = block.tool;
            let mut lead = std::mem::take(&mut pre);
            let changed = block.change;
            debug_assert_eq!(changed, prev.is_some_and(|e| e != tool));
            if let Some(t) = in_tower
                && (changed || (k == 0 && volumes.is_empty()))
            {
                // Ramming poprzedniego filamentu na wieży, zanim zostanie wyciągnięty.
                if changed
                    && let Some(old) = prev
                    && let Some(mut ram) = t.ram_lane(li, spec.height, volumes, visit, old)
                {
                    tower::adjust(std::slice::from_mut(&mut ram), tower_dz, 0.0);
                    pos = ram.end();
                    paths.push(ram);
                }
                let v = tower::Visit {
                    li,
                    z: tower_zs[li],
                    h: spec.height,
                    volumes,
                    index: visit,
                    finish: visit == finish_visit,
                    interface: changed && is_interface(tool),
                };
                let mut tw = t.visit(&v, tool);
                // Ściana i rzadka część wolniej nad stykiem; cała wieża niżej bez rzadkich warstw.
                for q in &mut tw {
                    let slow = if q.tower_interface || q.role == Role::Brim { 0.0 } else { tower_slow };
                    tower::adjust(std::slice::from_mut(q), tower_dz, slow);
                }
                lead.extend(tw);
                visit += 1;
            }
            for l in &mut lead {
                l.extruder = tool;
            }
            // Części wypłukane w obiekty zaraz po zmianie (po wieży), potem reszta bloku.
            let lead = if block.wipe.is_empty() {
                lead
            } else {
                let lead_len = lead.len();
                let mut w = plan::order_layer(block.wipe, lead, spec.height, &mut pos, &mut seam, p.travel);
                for path in &mut w[lead_len..] {
                    path.purge = true;
                }
                w
            };
            let mut part = plan::order_layer(block.plans, lead, spec.height, &mut pos, &mut seam, p.travel);
            for path in &mut part {
                path.extruder = tool;
            }
            // Płukanie w drukarce przy pierwszej ścieżce, przy której G-code zmienia filament
            // (ścieżki krótsze niż 2 punkty są pomijane).
            if changed && let Some(first) = part.iter_mut().find(|q| q.points.len() >= 2) {
                first.flush = block.flush;
            }
            paths.extend(part);
            prev = Some(tool);
        }
        prev_kinds = layer_kinds;
        if seam.current.is_some() {
            seam.previous = seam.current.take();
        }
        // Temperatura, PA i retrakcja z zakresu / obiektu (pierwsza różna od ustawień płyty).
        let mut ov = LayerOverrides::default();
        for gi in 0..groups.len() {
            let g = params_at(gi, li).gcode;
            let differs = |a: f64, b: f64| (a - b).abs() > 1e-9;
            let pick = |slot: &mut Option<f64>, v: f64, base: f64| {
                if slot.is_none() && differs(v, base) {
                    *slot = Some(v);
                }
            };
            pick(&mut ov.nozzle_temperature, g.nozzle_temperature, p.gcode.nozzle_temperature);
            pick(&mut ov.pressure_advance, g.pressure_advance, p.gcode.pressure_advance);
            pick(&mut ov.retraction_length, g.retraction_length, p.gcode.retraction_length);
            pick(&mut ov.retraction_speed, g.retraction_speed, p.gcode.retraction_speed);
        }
        // Długość pętli ścian (małe obwody) – przed podziałem pętli na odcinki.
        for path in paths.iter_mut().filter(|q| q.closed && matches!(q.role, Role::OuterWall | Role::InnerWall)) {
            path.loop_len = path.length_mm();
        }
        layers.push(LayerToolpaths {
            index: li,
            z: spec.z,
            height: spec.height,
            paths,
            spiral: li >= spiral_from,
            overrides: ov,
            object: None,
        });
    }
    // Odwracanie ścian z nawisem, szew szalowy, podział według stopnia nawisu (warstwy niezależne)
    // – z ustawień obiektu / zakresu wysokości, z którego pochodzi ścieżka.
    layers.par_iter_mut().filter(|l| l.index > 0 && l.index < spiral_from).for_each(|l| {
        let features: Vec<&params::WallFeatures> =
            (0..groups.len()).map(|gi| &params_at(gi, l.index).walls_ext).collect();
        let paths = std::mem::take(&mut l.paths);
        l.paths = overhang::post_process_walls(paths, &slices[l.index - 1], l.index, l.height, &features);
    });
    // Przerwa w szwie na pierwszej warstwie (wyższe – w `post_process_walls`; pierwsza warstwa
    // nigdy nie jest spiralna).
    if let Some(l) = layers.first_mut() {
        for path in l.paths.iter_mut() {
            let gap = params_at(path.group.min(groups.len().saturating_sub(1)), 0).walls_ext.seam_gap;
            if gap > 0.0 && path.closed && matches!(path.role, Role::OuterWall | Role::InnerWall) {
                overhang::clip_loop_end(path, gap);
            }
        }
    }
    // Podwinięte krawędzie nawisów warstwy poniżej: wolniej nad nimi, przejazdy z podniesieniem.
    let curled: Vec<Vec<ExPolygon>> = layers
        .par_iter()
        .map(|l| {
            // Ustawienia warstwy, na której krawędź się podwija (ta sama, która dzieliła ściany).
            let on = l.index > 0
                && l.index + 1 < n.min(spiral_from)
                && (0..groups.len()).any(|gi| params_at(gi, l.index).walls_ext.curled_slowdown);
            if on { overhang::curled_spots(&l.paths) } else { Vec::new() }
        })
        .collect();
    let ends: Vec<Option<Point>> = layers.iter().map(|l| l.paths.last().map(ExtrusionPath::end)).collect();
    layers.par_iter_mut().enumerate().skip(1).for_each(|(i, l)| {
        let paths = std::mem::take(&mut l.paths);
        l.paths = overhang::slow_down_over_curled(paths, &curled[i - 1], ends[i - 1]);
    });
    // Pętle Arachne o zmiennej szerokości → ścieżki o stałej szerokości (po szwie szalowym
    // i odwracaniu nawisów, które potrzebowały całej pętli).
    layers.par_iter_mut().for_each(|l| {
        let paths = std::mem::take(&mut l.paths);
        l.paths = toolpath::split_var_widths(paths, 0.025);
    });
    timer.lap(Stage::Ordering);
    Ok(SliceResult { layers, warnings, timings: timer.stages })
}

/// Pomiar czasu etapów: `lap` dolicza czas od poprzedniego pomiaru do etapu
/// (etapy powtarzane dla kilku grup sumują się, kolejność wg pierwszego wystąpienia).
struct Timer<'a> {
    last: std::time::Instant,
    stages: Vec<(Stage, std::time::Duration)>,
    progress: Progress<'a>,
}

impl<'a> Timer<'a> {
    fn new(progress: Progress<'a>) -> Self {
        Timer { last: std::time::Instant::now(), stages: Vec::new(), progress }
    }

    /// Koniec etapu `stage` (czas doliczany do etapu, postęp: etap zakończony).
    fn lap(&mut self, stage: Stage) {
        (self.progress)(stage, 1.0);
        let now = std::time::Instant::now();
        let d = now - self.last;
        self.last = now;
        match self.stages.iter_mut().find(|(s, _)| *s == stage) {
            Some(e) => e.1 += d,
            None => self.stages.push((stage, d)),
        }
    }
}

#[cfg(test)]
mod internal_bridge_tests {
    use super::*;

    fn rect(w: f64, h: f64) -> Vec<ExPolygon> {
        let mm = Point::from_mm;
        vec![ExPolygon { contour: Polygon::new(vec![mm(0.0, 0.0), mm(w, 0.0), mm(w, h), mm(0.0, h)]), holes: vec![] }]
    }

    #[test]
    fn internal_bridge_direction_is_stable_for_similar_counts() {
        let p = regions::tests::params();
        let s = scaled(0.5);
        let (a, b) = ((p.infill_angle + 45.0).to_radians(), (p.infill_angle + 135.0).to_radians());
        // Prawie kwadrat (o kilka procent dłuższy w jedną lub drugą stronę): zawsze ten sam kierunek.
        for (w, h) in [(20.0, 20.0), (20.0, 19.0), (19.0, 20.0), (20.5, 20.0)] {
            assert_eq!(internal_bridge_angle(&p, 3, &rect(w, h), s), a, "{w} × {h}");
            // Druga warstwa: w poprzek mostu warstwy niżej (jego obszar, nie obszar drugiej).
            let below = internal_bridge_angle(&p, 3, &rect(w, h), s);
            let d = second_bridge_angle(&p, 4, &rect(w, h), s) - below;
            assert!((d - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        }
        // Wyraźnie wydłużony pas: kierunek z mniejszą liczbą linii (wzdłuż pasa).
        let long_x = internal_bridge_angle(&p, 3, &rect(40.0, 8.0), s);
        let long_y = internal_bridge_angle(&p, 3, &rect(8.0, 40.0), s);
        assert_ne!(long_x, long_y);
        assert!(long_x == b || long_y == b);
    }
}
