// SPDX-License-Identifier: AGPL-3.0-or-later
//! Obwody i podział wnętrza na powierzchnie: rzadkie wypełnienie, pełne,
//! górne i mosty.

use crate::medial::{self, VarLine};
use crate::params::{Params, spacing};
use core_geom::clip::{self, Join};
use core_geom::{Coord, ExPolygon, Polygon, Polyline, scaled};
use rayon::prelude::*;

/// Wyspa po wygenerowaniu obwodów.
#[derive(Debug, Clone, Default)]
pub struct IslandWalls {
    pub island: ExPolygon,
    /// Pętle obwodów: indeks 0 = zewnętrzny.
    pub walls: Vec<Vec<Polygon>>,
    /// Szerokość linii każdego obwodu [mm].
    pub widths: Vec<f64>,
    /// Obszar wewnątrz ostatniego obwodu (jego wewnętrzna krawędź).
    pub fill_area: Vec<ExPolygon>,
    /// Czy wyspa była za wąska na obwód zewnętrzny (i nie dało się z niej zrobić cienkiej ściany).
    pub too_thin: bool,
    /// Cienkie ściany: fragmenty węższe niż linia obwodu, drukowane linią środkową
    /// o zmiennej szerokości.
    pub thin: Vec<VarLine>,
    /// Szczeliny między obwodami, wypełniane liniami o zmiennej szerokości.
    pub gaps: Vec<VarLine>,
    /// Dodatkowe obwody nad nawisem (`extra_perimeters_on_overhangs`), w kolejności druku –
    /// od krawędzi podparcia na zewnątrz.
    pub overhang_lines: Vec<Polyline>,
}

/// Powierzchnie do wypełnienia w jednej wyspie.
#[derive(Debug, Clone, Default)]
pub struct IslandSurfaces {
    pub sparse: Vec<ExPolygon>,
    pub solid: Vec<ExPolygon>,
    pub top: Vec<ExPolygon>,
    pub bridge: Vec<ExPolygon>,
}

fn loops(ex: &[ExPolygon]) -> Vec<Polygon> {
    ex.iter().flat_map(|e| std::iter::once(e.contour.clone()).chain(e.holes.iter().cloned())).collect()
}

/// Obwody wyspy. `brick`: warstwa „cegiełkowa” – o jeden obwód mniej, szersze linie,
/// z wewnętrzną krawędzią w tym samym miejscu, więc styki obwodów wypadają naprzemiennie.
pub fn make_walls(island: &ExPolygon, p: &Params, layer_height: f64, first_layer: bool, brick: bool) -> IslandWalls {
    make_walls_with(island, p, layer_height, first_layer, brick, None)
}

/// Jak [`make_walls`]; `upper` – kontury warstwy powyżej (dla `only_one_wall_top`:
/// na odsłoniętej górnej powierzchni tylko obwód zewnętrzny).
pub fn make_walls_with(
    island: &ExPolygon,
    p: &Params,
    layer_height: f64,
    first_layer: bool,
    brick: bool,
    upper: Option<&[ExPolygon]>,
) -> IslandWalls {
    let (mut out, levels) = loops_only(island, p, layer_height, first_layer, brick, upper);
    let outer_w = if first_layer { p.first_layer_width } else { p.outer_wall_width };
    let inner_w = if first_layer { p.first_layer_width } else { p.inner_wall_width };
    if p.wall_loops == 0 {
        return out;
    }
    let base = std::slice::from_ref(island);
    // Rzeczywista szerokość obwodu zewnętrznego (na warstwie cegiełkowej szersza niż zwykła).
    let wall_w = out.widths.first().copied().unwrap_or(outer_w).max(outer_w);
    // Fragmenty, w których nie mieści się zewnętrzny obwód. Na warstwie cegiełkowej liczone
    // z szerokości szerokiego obwodu – inaczej wąski ząb, w który szeroki obwód nie wchodzi,
    // zostawał pusty i dostawał tylko osobny, niepołączony kawałek wypełnienia szczelin.
    let thin_region = if p.thin_walls || wall_w > outer_w + 1e-6 {
        let opened =
            clip::offset(&clip::offset(base, -scaled(wall_w / 2.0), Join::Miter), scaled(wall_w / 2.0), Join::Miter);
        let d = clip::difference(base, &opened);
        clip::opening(&d, scaled(0.01))
    } else {
        Vec::new()
    };
    if !thin_region.is_empty() {
        let min_feature = 0.3 * outer_w;
        let min_bead = 0.8 * outer_w;
        for l in medial::centerlines(&thin_region, 0.04) {
            for part in medial::split_by_width(&medial::decimate(&l, 0.05), min_feature, wall_w) {
                if part.length_mm() < outer_w {
                    continue;
                }
                let widths = part.widths.iter().map(|w| w.max(min_bead)).collect();
                out.thin.push(VarLine { points: part.points, widths });
            }
        }
    }
    if out.too_thin && !out.thin.is_empty() {
        out.too_thin = false;
    }
    // Szczeliny: to, czego nie pokrywają obwody, cienkie ściany ani wnętrze.
    if p.gap_fill && !levels.is_empty() {
        // Wnętrze pokrywa wypełnienie tylko tam, gdzie mieści się jego linia.
        let infill_s = spacing(p.infill_width, layer_height);
        let mut covered: Vec<ExPolygon> = clip::opening(&out.fill_area, scaled(infill_s / 2.0));
        for (lv, w) in &levels {
            covered.extend(clip::difference(
                &clip::offset(lv, scaled(w / 2.0), Join::Miter),
                &clip::offset(lv, -scaled(w / 2.0), Join::Miter),
            ));
        }
        covered.extend(thin_region.iter().cloned());
        let min_gap = 0.25 * inner_w;
        let gaps = clip::opening(&clip::difference(base, &clip::union(&covered)), scaled(min_gap / 2.0));
        for l in medial::centerlines(&gaps, 0.04) {
            for part in medial::split_by_width(&medial::decimate(&l, 0.05), min_gap, 2.0 * inner_w) {
                if part.length_mm() >= 2.0 * inner_w {
                    out.gaps.push(part);
                }
            }
        }
    }
    out
}

/// Pętle obwodów i obszar wnętrza; zwraca też poziomy obwodów (obszar, szerokość) do szczelin.
fn loops_only(
    island: &ExPolygon,
    p: &Params,
    layer_height: f64,
    first_layer: bool,
    brick: bool,
    upper: Option<&[ExPolygon]>,
) -> (IslandWalls, Vec<(Vec<ExPolygon>, f64)>) {
    let mut levels: Vec<(Vec<ExPolygon>, f64)> = Vec::new();
    let (outer_w, inner_w) =
        if first_layer { (p.first_layer_width, p.first_layer_width) } else { (p.outer_wall_width, p.inner_wall_width) };
    let outer_s = spacing(outer_w, layer_height);
    let inner_s = spacing(inner_w, layer_height);
    let mut out = IslandWalls { island: island.clone(), ..Default::default() };
    let base = std::slice::from_ref(island);

    if p.wall_loops == 0 {
        out.fill_area = base.to_vec();
        return (out, levels);
    }
    let n = p.wall_loops;
    if brick && n >= 2 && !first_layer {
        // Głębokość wewnętrznej krawędzi zwykłych obwodów (od konturu).
        let depth = outer_w / 2.0 + outer_s / 2.0 + inner_s / 2.0 + (n - 2) as f64 * inner_s + inner_s / 2.0;
        let m = n - 1;
        // depth = w/2 + (m − ½)·spacing(w)  ⇒  w = (depth + (m − ½)·h·(1 − π/4)) / m
        let k = outer_w - outer_s;
        let w = (depth + (m as f64 - 0.5) * k) / m as f64;
        let s = spacing(w, layer_height);
        let mut cur = clip::offset(base, -scaled(w / 2.0), Join::Miter);
        let mut walls = Vec::new();
        let mut widths = Vec::new();
        let mut lv = Vec::new();
        if !cur.is_empty() {
            walls.push(loops(&cur));
            widths.push(w);
            lv.push((cur.clone(), w));
            for _ in 1..m {
                let next = clip::offset(&cur, -scaled(s), Join::Miter);
                if next.is_empty() {
                    break;
                }
                cur = next;
                walls.push(loops(&cur));
                widths.push(w);
                lv.push((cur.clone(), w));
            }
            // Wąskie fragmenty, w których szerokie obwody się nie mieszczą, dostają zwykłe.
            if walls.len() == m {
                out.walls = walls;
                out.widths = widths;
                out.fill_area = clip::offset(&cur, -scaled(s / 2.0), Join::Miter);
                return (out, lv);
            }
        }
    }
    let mut cur = clip::offset(base, -scaled(outer_w / 2.0), Join::Miter);
    if cur.is_empty() {
        out.too_thin = true;
        return (out, levels);
    }
    out.walls.push(loops(&cur));
    out.widths.push(outer_w);
    levels.push((cur.clone(), outer_w));
    if let (Some(min_w), Some(upper)) = (p.walls_ext.one_wall_top, upper)
        && n >= 2
        && !first_layer
        && one_wall_top(&mut out, &mut levels, &cur, upper, min_w, outer_s, inner_w, inner_s, n)
    {
        return (out, levels);
    }
    let mut last_s = outer_s;
    for k in 1..n {
        let step = if k == 1 { outer_s / 2.0 + inner_s / 2.0 } else { inner_s };
        let next = clip::offset(&cur, -scaled(step), Join::Miter);
        if next.is_empty() {
            break;
        }
        cur = next;
        out.walls.push(loops(&cur));
        out.widths.push(inner_w);
        levels.push((cur.clone(), inner_w));
        last_s = inner_s;
    }
    out.fill_area = clip::offset(&cur, -scaled(last_s / 2.0), Join::Miter);
    (out, levels)
}

/// Jedna ściana na górnej powierzchni (Orca `only_one_wall_top`): część wnętrza obwodu
/// zewnętrznego, której nie przykrywa warstwa powyżej (szersza niż `min_w`), nie dostaje
/// obwodów wewnętrznych – od razu wypełnienie górne. Obwody wewnętrzne obiegają resztę.
/// Zwraca `false`, gdy nie ma takiej powierzchni (zwykłe obwody).
#[allow(clippy::too_many_arguments)]
fn one_wall_top(
    out: &mut IslandWalls,
    levels: &mut Vec<(Vec<ExPolygon>, f64)>,
    outer: &[ExPolygon],
    upper: &[ExPolygon],
    min_w: f64,
    outer_s: f64,
    inner_w: f64,
    inner_s: f64,
    n: usize,
) -> bool {
    let inner_edge = clip::offset(outer, -scaled(outer_s / 2.0), Join::Miter);
    let top = clip::opening(&clip::difference(&inner_edge, upper), scaled(min_w / 2.0));
    if top.is_empty() {
        return false;
    }
    let rest = clip::difference(&inner_edge, &top);
    let mut fill = top;
    let mut cur = clip::offset(&rest, -scaled(inner_s / 2.0), Join::Miter);
    let mut last = None;
    for _ in 1..n {
        if cur.is_empty() {
            break;
        }
        out.walls.push(loops(&cur));
        out.widths.push(inner_w);
        levels.push((cur.clone(), inner_w));
        let next = clip::offset(&cur, -scaled(inner_s), Join::Miter);
        last = Some(std::mem::replace(&mut cur, next));
    }
    match last {
        Some(l) => fill.extend(clip::offset(&l, -scaled(inner_s / 2.0), Join::Miter)),
        None => fill.extend(rest),
    }
    out.fill_area = clip::union(&fill);
    true
}

fn intersect_all(base: Vec<ExPolygon>, others: &[&Vec<ExPolygon>]) -> Vec<ExPolygon> {
    let mut acc = base;
    for o in others {
        if acc.is_empty() {
            break;
        }
        acc = clip::intersection(&acc, o);
    }
    acc
}

/// Dzieli obszary wypełnienia wszystkich warstw na powierzchnie.
///
/// Rzadkie wypełnienie = obszar, który jest wypełniany także w `top_layers`
/// warstwach powyżej i `bottom_layers` poniżej. Reszta jest pełna i dzieli się na:
/// górną (odsłoniętą od góry), most (bez podparcia od dołu, poza pierwszą
/// warstwą) i wewnętrzną pełną.
/// Jak daleko linie mostu wchodzą na podporę [mm].
const BRIDGE_ANCHOR_MM: f64 = 2.0;

pub fn classify(walls: &[Vec<IslandWalls>], p: &Params) -> Vec<Vec<IslandSurfaces>> {
    let n = walls.len();
    let fill: Vec<Vec<ExPolygon>> = walls
        .par_iter()
        .map(|l| clip::union(&l.iter().flat_map(|w| w.fill_area.clone()).collect::<Vec<_>>()))
        .collect();
    let islands: Vec<Vec<ExPolygon>> = walls.iter().map(|l| l.iter().map(|w| w.island.clone()).collect()).collect();
    let empty: Vec<ExPolygon> = Vec::new();
    let infill_s = scaled(spacing(p.infill_width, p.layer_height));

    (0..n)
        .into_par_iter()
        .map(|li| {
            let mut neighbours: Vec<&Vec<ExPolygon>> = Vec::new();
            for k in 1..=p.top_layers {
                neighbours.push(fill.get(li + k).unwrap_or(&empty));
            }
            for k in 1..=p.bottom_layers {
                neighbours.push(if li >= k { &fill[li - k] } else { &empty });
            }
            // Wąskie paski rzadkiego wypełnienia i tak by się nie wydrukowały – idą do pełnego.
            let sparse_layer = clip::opening(&intersect_all(fill[li].clone(), &neighbours), infill_s / 2);
            let above = islands.get(li + 1).unwrap_or(&empty);
            let exposed_top = clip::difference(&fill[li], above);
            // Obszar bez podparcia, poszerzony o zakotwienie na podporach (jak w PrusaSlicer),
            // z pominięciem drobnych resztek węższych niż linia.
            let exposed_bottom = if li == 0 {
                Vec::new()
            } else {
                let raw = clip::opening(&clip::difference(&fill[li], &islands[li - 1]), infill_s / 2);
                clip::offset(&raw, scaled(BRIDGE_ANCHOR_MM), Join::Miter)
            };

            walls[li]
                .iter()
                .map(|w| {
                    if w.fill_area.is_empty() {
                        return IslandSurfaces::default();
                    }
                    let sparse = clip::intersection(&w.fill_area, &sparse_layer);
                    let solid_all = clip::difference(&w.fill_area, &sparse);
                    let top = clip::intersection(&solid_all, &exposed_top);
                    let rest = clip::difference(&solid_all, &top);
                    let bridge = clip::intersection(&rest, &exposed_bottom);
                    // Resztki pełnego wypełnienia węższe niż linia dołączamy do mostu.
                    let (solid, bridge) = if bridge.is_empty() {
                        (rest, bridge)
                    } else {
                        let solid = clip::opening(&clip::difference(&rest, &bridge), infill_s / 2);
                        let bridge = clip::difference(&rest, &solid);
                        (solid, bridge)
                    };
                    IslandSurfaces { sparse, solid, top, bridge }
                })
                .collect()
        })
        .collect()
}

/// Odstęp osi linii w jednostkach całkowitych.
pub fn scaled_spacing(w: f64, h: f64) -> Coord {
    scaled(spacing(w, h))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::params::*;
    use core_geom::Point;

    pub fn params() -> Params {
        Params {
            layer_height: 0.2,
            first_layer_height: 0.2,
            first_layer_width: 0.5,
            outer_wall_width: 0.45,
            inner_wall_width: 0.45,
            infill_width: 0.45,
            top_width: 0.45,
            wall_loops: 2,
            wall_sequence: WallSequence::InnerOuter,
            top_layers: 3,
            bottom_layers: 3,
            sparse_density: 0.15,
            sparse_pattern: SparsePattern::Grid,
            top_pattern: SolidPattern::Lines,
            bottom_pattern: SolidPattern::Lines,
            infill_angle: 45.0,
            infill_overlap: 0.15,
            seam: Seam::Aligned,
            resolution: 0.0125,
            elephant_foot: 0.0,
            shrink_xy: 1.0,
            shrink_z: 1.0,
            contour_comp: 0.0,
            hole_comp: 0.0,
            roof_raise: 0.0,
            skirt_loops: 1,
            skirt_distance: 3.0,
            brim: Brim::None,
            brim_width: 0.0,
            bed_x: 220.0,
            bed_y: 220.0,
            bed_center_origin: false,
            bed_circle: false,
            max_height: 250.0,
            support: None,
            brick_layers: false,
            spiral: false,
            adaptive: None,
            travel: Default::default(),
            gcode: Default::default(),
            thin_walls: true,
            gap_fill: true,
            ironing: None,
            extruders: 1,
            tools: Default::default(),
            tower: None,
            walls_ext: Default::default(),
            unsupported: vec![],
        }
    }

    fn square(size: f64) -> ExPolygon {
        ExPolygon {
            contour: Polygon::new(vec![
                Point::from_mm(0.0, 0.0),
                Point::from_mm(size, 0.0),
                Point::from_mm(size, size),
                Point::from_mm(0.0, size),
            ]),
            holes: vec![],
        }
    }

    #[test]
    fn brick_layer_has_one_wide_wall_less_with_same_inner_edge() {
        let p = Params { wall_loops: 3, ..params() };
        let normal = make_walls(&square(20.0), &p, 0.2, false, false);
        let brick = make_walls(&square(20.0), &p, 0.2, false, true);
        assert_eq!(normal.widths, vec![0.45; 3]);
        assert_eq!(brick.walls.len(), 2);
        assert!(brick.widths[0] > 0.6 && brick.widths[0] < 0.7, "{:?}", brick.widths);
        // Zewnętrzna krawędź i obszar wypełnienia bez zmian, styki obwodów przesunięte.
        let a = clip::area_mm2(&normal.fill_area);
        assert!((a - clip::area_mm2(&brick.fill_area)).abs() < 1e-3 * a);
        let edge = |w: &IslandWalls| 10.0 - w.walls[0][0].area_mm2().sqrt() / 2.0 - w.widths[0] / 2.0;
        assert!(edge(&brick).abs() < 1e-6 && edge(&normal).abs() < 1e-6);
        // Wąski pasek: szerokie obwody się nie mieszczą – zwykłe.
        let thin = make_walls(&square(1.4), &p, 0.2, false, true);
        assert!(thin.widths.iter().all(|&w| w == 0.45));
    }

    #[test]
    fn brick_layer_narrow_tooth_gets_thin_wall() {
        // Kwadrat z wąskim zębem (0,8 × 3 mm): zwykły obwód wchodzi w ząb, szeroki cegiełkowy nie.
        let mm = Point::from_mm;
        let island = ExPolygon {
            contour: Polygon::new(vec![
                mm(0.0, 0.0),
                mm(20.0, 0.0),
                mm(20.0, 9.6),
                mm(23.0, 9.6),
                mm(23.0, 10.4),
                mm(20.0, 10.4),
                mm(20.0, 20.0),
                mm(0.0, 20.0),
            ]),
            holes: vec![],
        };
        let p = Params { wall_loops: 2, thin_walls: false, gap_fill: true, ..params() };
        let brick = make_walls(&island, &p, 0.2, false, true);
        assert!(brick.widths[0] > 0.6, "{:?}", brick.widths);
        // Ząb wypełnia cienka ściana sięgająca do obwodu, a nie osobny kawałek wypełnienia szczelin.
        let tooth: f64 = brick.thin.iter().map(|l| l.length_mm()).sum();
        assert!(tooth > 2.0, "cienka ściana w zębie: {tooth} mm");
        let reach = brick.thin.iter().flat_map(|l| l.points.iter()).map(|q| q.x).min().unwrap();
        assert!(
            core_geom::unscaled(reach) < 20.3,
            "cienka ściana nie dochodzi do obwodu: {}",
            core_geom::unscaled(reach)
        );
        let gaps_in_tooth =
            brick.gaps.iter().flat_map(|g| g.points.iter()).filter(|q| core_geom::unscaled(q.x) > 20.5).count();
        assert_eq!(gaps_in_tooth, 0);
    }

    #[test]
    fn walls_of_square() {
        let p = params();
        let w = make_walls(&square(20.0), &p, 0.2, false, false);
        assert_eq!(w.walls.len(), 2);
        // Oś zewnętrznego obwodu 0.225 mm od krawędzi.
        let outer = &w.walls[0][0];
        assert!((outer.area_mm2() - (20.0 - 0.45f64).powi(2)).abs() < 1e-6);
        assert!(!w.fill_area.is_empty());
        assert!(clip::area_mm2(&w.fill_area) < outer.area_mm2());
    }

    #[test]
    fn one_wall_on_exposed_top() {
        let p = Params { wall_loops: 3, ..params() };
        let one = Params { walls_ext: WallFeatures { one_wall_top: Some(1.35), ..Default::default() }, ..p.clone() };
        // Nic powyżej: cała powierzchnia górna – tylko obwód zewnętrzny.
        let top = make_walls_with(&square(20.0), &one, 0.2, false, false, Some(&[]));
        assert_eq!(top.walls.len(), 1);
        let normal = make_walls(&square(20.0), &p, 0.2, false, false);
        assert!(clip::area_mm2(&top.fill_area) > clip::area_mm2(&normal.fill_area) + 5.0);
        // Warstwa w pełni przykryta – bez zmian.
        let covered = make_walls_with(&square(20.0), &one, 0.2, false, false, Some(&[square(20.0)]));
        assert_eq!(covered.walls.len(), 3);
        // Przykryta lewa połowa: obwody wewnętrzne tylko wokół niej.
        let half = ExPolygon {
            contour: Polygon::new(vec![
                Point::from_mm(0.0, 0.0),
                Point::from_mm(10.0, 0.0),
                Point::from_mm(10.0, 20.0),
                Point::from_mm(0.0, 20.0),
            ]),
            holes: vec![],
        };
        let part = make_walls_with(&square(20.0), &one, 0.2, false, false, Some(&[half]));
        assert_eq!(part.walls.len(), 3);
        let max_x = part.walls[1].iter().flat_map(|l| &l.points).map(|q| q.x).max().unwrap();
        assert!(core_geom::unscaled(max_x) < 10.5, "{}", core_geom::unscaled(max_x));
        // Wąski odsłonięty pasek (< min_w) nie liczy się jako górna powierzchnia.
        let almost = ExPolygon {
            contour: Polygon::new(vec![
                Point::from_mm(0.0, 0.0),
                Point::from_mm(19.0, 0.0),
                Point::from_mm(19.0, 20.0),
                Point::from_mm(0.0, 20.0),
            ]),
            holes: vec![],
        };
        let strip = make_walls_with(&square(20.0), &one, 0.2, false, false, Some(&[almost]));
        assert_eq!(strip.walls.len(), 3);
    }

    #[test]
    fn thin_island_detected() {
        let w = make_walls(&square(0.3), &params(), 0.2, false, false);
        assert!(w.too_thin);
    }

    #[test]
    fn classification_of_cube() {
        let p = params();
        let layers: Vec<Vec<IslandWalls>> =
            (0..10).map(|i| vec![make_walls(&square(20.0), &p, 0.2, i == 0, false)]).collect();
        let s = classify(&layers, &p);
        // Dół i góra pełne, środek rzadki.
        assert!(s[0][0].sparse.is_empty() && !s[0][0].solid.is_empty());
        assert!(s[2][0].sparse.is_empty());
        assert!(!s[5][0].sparse.is_empty() && s[5][0].solid.is_empty());
        assert!(!s[9][0].top.is_empty());
        assert!(s[8][0].top.is_empty() && !s[8][0].solid.is_empty());
        assert!(s.iter().all(|l| l[0].bridge.is_empty()));
    }
}
