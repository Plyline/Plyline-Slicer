// SPDX-License-Identifier: AGPL-3.0-or-later
//! Silnik cięcia FDM: siatka + rozwiązana konfiguracja → ścieżki ekstruzji warstwa po warstwie.
//!
//! Etapy: cięcie na kontury → obwody → podział wnętrza (rzadkie / pełne / górne / mosty)
//! → wypełnienie → skirt i brim → kolejność ścieżek i szew.

pub mod infill;
pub mod lightning;
pub mod params;
pub mod plan;
pub mod regions;
pub mod slice;
pub mod support;
pub mod toolpath;
pub mod tree;

use config::ResolvedConfig;
use core_geom::clip::{self, Join};
use core_geom::{ExPolygon, Point, Polygon, Vec3, scaled};
use mesh::TriangleMesh;
use params::{Brim, Ironing, Params, SolidPattern, SparsePattern, WallSequence, spacing};
use plan::{IslandPlan, LineGroup, SeamState};
use rayon::prelude::*;
use regions::{IslandSurfaces, IslandWalls};
use thiserror::Error;
pub use toolpath::{ExtrusionPath, LayerToolpaths, Role, SliceResult};

#[derive(Debug, Error, PartialEq)]
pub enum SliceError {
    #[error("model nie zawiera trójkątów")]
    EmptyMesh,
    #[error("model nie mieści się w przestrzeni roboczej drukarki: {0}")]
    OutsideBed(String),
    #[error("niepoprawne ustawienia: {0}")]
    BadParams(String),
}

fn check_params(p: &Params) -> Result<(), SliceError> {
    let bad = |m: &str| Err(SliceError::BadParams(m.to_string()));
    if p.layer_height <= 0.0 || p.first_layer_height <= 0.0 {
        return bad("wysokość warstwy musi być dodatnia");
    }
    for (name, w) in [
        ("initial_layer_line_width", p.first_layer_width),
        ("outer_wall_line_width", p.outer_wall_width),
        ("inner_wall_line_width", p.inner_wall_width),
        ("infill_line_width", p.infill_width),
        ("top_surface_line_width", p.top_width),
    ] {
        if spacing(w, p.layer_height.max(p.first_layer_height)) <= 0.0 {
            return Err(SliceError::BadParams(format!("{name} = {w} mm jest za mała względem wysokości warstwy")));
        }
    }
    Ok(())
}

fn check_bounds(mesh: &TriangleMesh, p: &Params) -> Result<(), SliceError> {
    let bb = mesh.bounding_box().ok_or(SliceError::EmptyMesh)?;
    let eps = 1e-6;
    if bb.max.z > p.max_height + eps {
        return Err(SliceError::OutsideBed(format!("wysokość {:.2} mm > maks. {:.2} mm", bb.max.z, p.max_height)));
    }
    if p.bed_circle {
        let r = p.bed_x / 2.0;
        let (cx, cy) = if p.bed_center_origin { (0.0, 0.0) } else { (r, r) };
        let far = mesh.vertices.iter().map(|v| ((v.x - cx).powi(2) + (v.y - cy).powi(2)).sqrt()).fold(0.0, f64::max);
        if far > r + eps {
            return Err(SliceError::OutsideBed(format!("model wystaje poza okrągły stół (r = {r:.1} mm)")));
        }
        return Ok(());
    }
    let (x0, y0) = if p.bed_center_origin { (-p.bed_x / 2.0, -p.bed_y / 2.0) } else { (0.0, 0.0) };
    if bb.min.x < x0 - eps || bb.min.y < y0 - eps || bb.max.x > x0 + p.bed_x + eps || bb.max.y > y0 + p.bed_y + eps {
        return Err(SliceError::OutsideBed(format!(
            "model X {:.1}…{:.1}, Y {:.1}…{:.1}; stół X {:.1}…{:.1}, Y {:.1}…{:.1}",
            bb.min.x,
            bb.max.x,
            bb.min.y,
            bb.max.y,
            x0,
            x0 + p.bed_x,
            y0,
            y0 + p.bed_y
        )));
    }
    Ok(())
}

fn contours(ex: &[ExPolygon]) -> Vec<Polygon> {
    ex.iter().map(|e| e.contour.clone()).collect()
}

/// Skirt i brim na pierwszej warstwie (od zewnątrz do środka).
fn skirt_and_brim(islands: &[ExPolygon], p: &Params, height: f64, warnings: &mut Vec<String>) -> Vec<ExtrusionPath> {
    let w = p.first_layer_width;
    let s = scaled(spacing(w, height));
    let mut out = Vec::new();
    let mut brim_loops: Vec<Polygon> = Vec::new();
    let mut footprint = islands.to_vec();

    if matches!(p.brim, Brim::Inner | Brim::Both) {
        warnings.push("brim wewnętrzny nie jest jeszcze obsługiwany (użyto zewnętrznego)".into());
    }
    if p.brim != Brim::None && p.brim_width > 0.0 {
        let count = ((scaled(p.brim_width) - s / 2) / s + 1).max(0);
        for k in 0..count {
            let ring = clip::offset(islands, s / 2 + k * s, Join::Round);
            brim_loops.extend(contours(&ring));
            if k == count - 1 {
                footprint = ring;
            }
        }
    }
    let mut skirt_loops = Vec::new();
    for k in 0..p.skirt_loops as i64 {
        let ring = clip::offset(&footprint, scaled(p.skirt_distance) + s / 2 + k * s, Join::Round);
        skirt_loops.extend(contours(&ring));
    }
    for poly in skirt_loops.into_iter().rev() {
        out.push(ExtrusionPath { role: Role::Skirt, points: poly.points, closed: true, width: w, height });
    }
    for poly in brim_loops.into_iter().rev() {
        out.push(ExtrusionPath { role: Role::Brim, points: poly.points, closed: true, width: w, height });
    }
    out
}

/// Kierunek linii mostu: kąt (co 15°), przy którym najwięcej końców linii
/// opiera się o materiał warstwy poniżej – linie przechodzą nad szczeliną.
fn bridge_angle(region: &[ExPolygon], below: &[ExPolygon], s: i64, fallback: f64) -> f64 {
    let reach = scaled(1.0) as f64;
    let mut best = (fallback, -1.0f64);
    for k in 0..12 {
        let angle = (k as f64 * 15.0).to_radians();
        let lines = infill::lines(region, s, angle, 0);
        if lines.is_empty() {
            continue;
        }
        let (dx, dy) = (angle.cos() * reach, angle.sin() * reach);
        let mut anchored = 0usize;
        let mut total = 0usize;
        for l in &lines {
            let (a, b) = (l.points[0], *l.points.last().unwrap());
            // Kierunek od a do b (linie mogą być odwrócone przez zygzak).
            let sign = if ((b.x - a.x) as f64) * dx + ((b.y - a.y) as f64) * dy >= 0.0 { 1.0 } else { -1.0 };
            let out_a = Point::new(a.x - (sign * dx) as i64, a.y - (sign * dy) as i64);
            let out_b = Point::new(b.x + (sign * dx) as i64, b.y + (sign * dy) as i64);
            for q in [out_a, out_b] {
                total += 1;
                if below.iter().any(|e| e.contains(q)) {
                    anchored += 1;
                }
            }
        }
        let score = anchored as f64 / total as f64;
        if score > best.1 + 1e-9 {
            best = (angle, score);
        }
    }
    best.0
}

/// Dane warstwy potrzebne przy planowaniu wyspy.
struct LayerCtx<'a> {
    li: usize,
    z: f64,
    height: f64,
    /// Kontury warstwy poniżej (mosty).
    below: &'a [ExPolygon],
    /// Rzut wszystkich warstw powyżej (prasowanie `topmost`).
    above: &'a [ExPolygon],
    /// Linie lightning całej warstwy.
    lightning: &'a [core_geom::Polyline],
}

fn plan_island(walls: &IslandWalls, surf: &IslandSurfaces, p: &Params, ctx: &LayerCtx) -> IslandPlan {
    let (li, height, below) = (ctx.li, ctx.height, ctx.below);
    let first = li == 0;
    let mut plan =
        IslandPlan { anchor: walls.island.contour.points.first().copied().unwrap_or_default(), ..Default::default() };

    // Obwody.
    let depths: Vec<usize> = match p.wall_sequence {
        WallSequence::InnerOuter => (0..walls.walls.len()).rev().collect(),
        WallSequence::OuterInner => (0..walls.walls.len()).collect(),
        WallSequence::InnerOuterInner => {
            let n = walls.walls.len();
            if n >= 3 { (2..n).rev().chain([0, 1]).collect() } else { (0..n).rev().collect() }
        }
    };
    for d in depths {
        let role = if d == 0 { Role::OuterWall } else { Role::InnerWall };
        plan.loops.push((role, walls.widths[d], walls.walls[d].clone()));
    }

    let base_angle = p.infill_angle.to_radians();
    let alt = if li % 2 == 1 { std::f64::consts::FRAC_PI_2 } else { 0.0 };
    // Region dla osi linii: pół odstępu od wewnętrznej krawędzi obwodu, minus zakładka.
    let inset = |area: &[ExPolygon], w: f64| {
        let s = spacing(w, height);
        clip::offset(area, -scaled(s / 2.0 - p.infill_overlap * s), Join::Miter)
    };

    // Pełne wypełnienia: (rola, szerokość, wzór, obszar).
    let solid_w = if first { p.first_layer_width } else { p.infill_width };
    let solid_pattern = if first { p.bottom_pattern } else { SolidPattern::Lines };
    let solids = [
        (Role::SolidInfill, solid_w, solid_pattern, &surf.solid),
        (Role::BridgeInfill, p.infill_width, SolidPattern::Lines, &surf.bridge),
        (Role::TopSolidInfill, if first { p.first_layer_width } else { p.top_width }, p.top_pattern, &surf.top),
    ];
    for (role, w, pattern, area) in solids {
        if area.is_empty() {
            continue;
        }
        let s = scaled(spacing(w, height));
        match pattern {
            SolidPattern::Lines => {
                let region = inset(area, w);
                let angle = if role == Role::BridgeInfill {
                    bridge_angle(&region, below, s, base_angle + alt)
                } else {
                    base_angle + alt
                };
                // Powierzchnie widoczne (góra, spód na stole) dostają pętlę wzdłuż krawędzi
                // (jak „extra skin wall” w Curze): końce linii kończą się pod nią, więc
                // trójkątne wnęki zygzaka nie wychodzą na krawędź.
                let visible = role == Role::TopSolidInfill || (first && role == Role::SolidInfill);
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
                plan.ordered_lines.push(LineGroup { role, width: w, lines, link_area, max_link_mm: 3.0 * w });
            }
            SolidPattern::Concentric => {
                plan.loops.push((role, w, infill::concentric(area, s)));
            }
        }
    }

    // Rzadkie wypełnienie.
    if !surf.sparse.is_empty() && p.sparse_density > 0.0 {
        let w = if first { p.first_layer_width } else { p.infill_width };
        let s = spacing(w, height);
        match p.sparse_pattern {
            SparsePattern::Lines | SparsePattern::Grid => {
                // Siatka = dwa kierunki, każdy drukowany osobnym zygzakiem.
                let (gap_mm, angles) = if p.sparse_pattern == SparsePattern::Lines {
                    (s / p.sparse_density, vec![base_angle + alt])
                } else {
                    (2.0 * s / p.sparse_density, vec![base_angle, base_angle + std::f64::consts::FRAC_PI_2])
                };
                let region = inset(&surf.sparse, w);
                let link_area = clip::offset(&region, scaled(s / 4.0), Join::Miter);
                for angle in angles {
                    let lines = infill::lines(&region, scaled(gap_mm), angle, 0);
                    plan.ordered_lines.push(LineGroup {
                        role: Role::SparseInfill,
                        width: w,
                        lines,
                        link_area: link_area.clone(),
                        max_link_mm: (2.0 * gap_mm).min(15.0),
                    });
                }
            }
            SparsePattern::Lightning => {
                // Drzewa policzone dla całej warstwy – tu tylko część w tej wyspie (do połowy linii w ścianę,
                // żeby gałęzie były zakotwiczone).
                let region = clip::offset(&surf.sparse, scaled(w / 2.0), Join::Miter);
                let lines = clip::clip_polylines(ctx.lightning, &region);
                if !lines.is_empty() {
                    plan.free_lines.push((Role::SparseInfill, w, lines));
                }
            }
            SparsePattern::Concentric => {
                plan.loops.push((
                    Role::SparseInfill,
                    w,
                    infill::concentric(&surf.sparse, scaled(s / p.sparse_density)),
                ));
            }
            SparsePattern::Cubic => {
                let region = inset(&surf.sparse, w);
                let gap = 3.0 * s / p.sparse_density;
                let link_area = clip::offset(&region, scaled(s / 4.0), Join::Miter);
                for lines in infill::cubic(&region, scaled(gap), base_angle, ctx.z) {
                    plan.ordered_lines.push(LineGroup {
                        role: Role::SparseInfill,
                        width: w,
                        lines,
                        link_area: link_area.clone(),
                        max_link_mm: (2.0 * gap).min(15.0),
                    });
                }
            }
            SparsePattern::Gyroid | SparsePattern::Honeycomb => {
                let region = inset(&surf.sparse, w);
                // Długość linii na pole = gęstość / odstęp: gyroid ma 2 krzywe na okres, ~1.2× dłuższe od prostej;
                // plaster miodu o boku a: 4a / (3√3/2·a²) (pionowe ścianki podwójne).
                let (lines, gap) = if p.sparse_pattern == SparsePattern::Gyroid {
                    let period = 2.4 * s / p.sparse_density;
                    (infill::gyroid(&region, period, ctx.z), period / 2.0)
                } else {
                    let side = 4.0 / (1.5 * 3f64.sqrt()) * s / p.sparse_density;
                    (infill::honeycomb(&region, side, w), side)
                };
                let link_area = clip::offset(&region, scaled(s / 4.0), Join::Miter);
                plan.ordered_lines.push(LineGroup {
                    role: Role::SparseInfill,
                    width: w,
                    lines,
                    link_area,
                    max_link_mm: (2.0 * gap).min(15.0),
                });
            }
        }
    }

    // Prasowanie: drugi przejazd po górnej powierzchni gęstymi liniami z małym przepływem.
    if let Some(ir) = p.ironing.filter(|_| !first) {
        let area: Vec<ExPolygon> = match ir.kind {
            Ironing::Top => surf.top.clone(),
            Ironing::Topmost => clip::difference(&surf.top, ctx.above),
            Ironing::All => clip::union(&[surf.top.clone(), surf.solid.clone(), surf.bridge.clone()].concat()),
        };
        // Pół linii od krawędzi – dysza nie zjeżdża z powierzchni.
        let region = clip::offset(&area, -scaled(p.top_width / 2.0), Join::Miter);
        if !region.is_empty() {
            let angle = base_angle + alt + std::f64::consts::FRAC_PI_4;
            let lines = infill::lines(&region, scaled(ir.spacing), angle, 0);
            let link_area = clip::offset(&region, scaled(ir.spacing), Join::Miter);
            plan.ordered_lines.push(LineGroup {
                role: Role::Ironing,
                width: p.top_width,
                lines,
                link_area,
                max_link_mm: 2.0,
            });
        }
    }
    plan
}

/// Tnie siatkę ustawioną już na stole (współrzędne drukarki, mm).
/// Model jest opuszczany tak, by jego dół leżał na z = 0.
pub fn slice(mesh: &TriangleMesh, cfg: &ResolvedConfig) -> Result<SliceResult, SliceError> {
    if mesh.is_empty() {
        return Err(SliceError::EmptyMesh);
    }
    let p = Params::from_config(cfg);
    check_params(&p)?;
    let mut warnings: Vec<String> = p.unsupported.iter().map(|u| format!("nieobsługiwane: {u}")).collect();

    let bb = mesh.bounding_box().ok_or(SliceError::EmptyMesh)?;
    let dropped;
    let mesh = if bb.min.z.abs() > 1e-9 {
        let mut m = mesh.clone();
        m.translate(Vec3::new(0.0, 0.0, -bb.min.z));
        dropped = m;
        &dropped
    } else {
        mesh
    };
    check_bounds(mesh, &p)?;
    let stats = mesh.stats();
    if !stats.is_watertight() {
        warnings.push(format!(
            "siatka nie jest szczelna (otwarte krawędzie: {}, niemanifoldowe: {}, odwrócone: {}) – wynik może mieć błędy",
            stats.open_edges, stats.non_manifold_edges, stats.flipped_edges
        ));
    }

    let height = mesh.bounding_box().map(|b| b.max.z).unwrap_or(0.0);
    let specs = slice::layer_specs(p.first_layer_height, p.layer_height, height);
    let mut slices = slice::slice_mesh(mesh, &specs, p.resolution);
    if p.elephant_foot > 0.0
        && let Some(first) = slices.first_mut()
    {
        *first = clip::offset(first, -scaled(p.elephant_foot), Join::Miter);
    }

    // Tryb wazy: nad warstwami dolnymi jeden obwód, bez wypełnienia i powłok górnych.
    let spiral_from = if p.spiral { p.bottom_layers.max(1) } else { usize::MAX };
    let p_spiral = Params { wall_loops: 1, brick_layers: false, ..p.clone() };
    if p.spiral {
        let multi = slices.iter().skip(spiral_from).filter(|s| s.len() > 1).count();
        if multi > 0 {
            warnings.push(format!(
                "tryb wazy: {multi} warstw ma kilka osobnych obrysów – spirala jest ciągła tylko dla jednego"
            ));
        }
    }
    let walls: Vec<Vec<IslandWalls>> = slices
        .par_iter()
        .zip(specs.par_iter())
        .enumerate()
        .map(|(li, (islands, spec))| {
            let brick = p.brick_layers && li % 2 == 1;
            let pp = if li >= spiral_from { &p_spiral } else { &p };
            islands.iter().map(|i| regions::make_walls(i, pp, spec.height, li == 0, brick)).collect()
        })
        .collect();
    let thin: usize = walls.iter().flatten().filter(|w| w.too_thin).count();
    if thin > 0 {
        warnings.push(format!("pominięto {thin} fragmentów węższych niż linia zewnętrznego obwodu"));
    }
    let mut surfaces = regions::classify(&walls, &p);
    for layer in surfaces.iter_mut().skip(spiral_from) {
        for s in layer.iter_mut() {
            *s = IslandSurfaces::default();
        }
    }
    let light: Vec<Vec<core_geom::Polyline>> = if p.sparse_pattern == SparsePattern::Lightning && p.sparse_density > 0.0
    {
        let s = spacing(p.infill_width, p.layer_height);
        lightning::generate(&surfaces, &specs, s / p.sparse_density, p.infill_width)
    } else {
        vec![Vec::new(); slices.len()]
    };
    // Rzut wszystkich warstw powyżej danej (prasowanie tylko najwyższych powierzchni).
    let above: Vec<Vec<ExPolygon>> = if p.ironing.is_some_and(|i| i.kind == Ironing::Topmost) {
        let mut acc: Vec<ExPolygon> = Vec::new();
        let mut out = vec![Vec::new(); slices.len()];
        for li in (0..slices.len()).rev() {
            out[li] = acc.clone();
            acc = clip::union(&[acc, slices[li].clone()].concat());
        }
        out
    } else {
        vec![Vec::new(); slices.len()]
    };

    let supports = support::generate(&slices, &specs, &p);
    let plans: Vec<Vec<IslandPlan>> = (0..specs.len())
        .into_par_iter()
        .map(|li| {
            let mut plans: Vec<IslandPlan> = walls[li]
                .iter()
                .zip(&surfaces[li])
                .filter(|(w, _)| !w.too_thin)
                .map(|(w, s)| {
                    let ctx = LayerCtx {
                        li,
                        z: specs[li].z,
                        height: specs[li].height,
                        below: if li > 0 { &slices[li - 1] } else { &[] },
                        above: &above[li],
                        lightning: &light[li],
                    };
                    plan_island(w, s, if li >= spiral_from { &p_spiral } else { &p }, &ctx)
                })
                .collect();
            plans.extend(support::plan_layer(&supports[li], &p, li, specs[li].height));
            plans
        })
        .collect();

    let mut pos = Point::new(0, 0);
    // W trybie wazy szew wyrównany – każda warstwa zaczyna się tam, gdzie skończyła poprzednia.
    let seam_mode = if p.spiral { params::Seam::Aligned } else { p.seam };
    let mut seam = SeamState { mode: seam_mode, previous: None, current: None, layer: 0 };
    let mut layers = Vec::with_capacity(specs.len());
    for (li, (plan, spec)) in plans.into_iter().zip(&specs).enumerate() {
        let pre = if li == 0 {
            // Skirt obejmuje także podpory na stole.
            let mut base = slices[0].clone();
            base.extend(supports[0].footprint());
            skirt_and_brim(&clip::union(&base), &p, spec.height, &mut warnings)
        } else {
            Vec::new()
        };
        seam.layer = li;
        let paths = plan::order_layer(plan, pre, spec.height, &mut pos, &mut seam);
        if seam.current.is_some() {
            seam.previous = seam.current.take();
        }
        layers.push(LayerToolpaths { index: li, z: spec.z, height: spec.height, paths, spiral: li >= spiral_from });
    }
    Ok(SliceResult { layers, warnings })
}
