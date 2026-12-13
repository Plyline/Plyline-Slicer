// SPDX-License-Identifier: AGPL-3.0-or-later
//! Obwody i podział wnętrza na powierzchnie: rzadkie wypełnienie, pełne,
//! górne i mosty.

use crate::params::{Params, spacing};
use core_geom::clip::{self, Join};
use core_geom::{Coord, ExPolygon, Polygon, scaled};
use rayon::prelude::*;

/// Wyspa po wygenerowaniu obwodów.
#[derive(Debug, Clone, Default)]
pub struct IslandWalls {
    pub island: ExPolygon,
    /// Pętle obwodów: indeks 0 = zewnętrzny.
    pub walls: Vec<Vec<Polygon>>,
    /// Obszar wewnątrz ostatniego obwodu (jego wewnętrzna krawędź).
    pub fill_area: Vec<ExPolygon>,
    /// Czy wyspa była za wąska na obwód zewnętrzny.
    pub too_thin: bool,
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

pub fn make_walls(island: &ExPolygon, p: &Params, layer_height: f64, first_layer: bool) -> IslandWalls {
    let (outer_w, inner_w) =
        if first_layer { (p.first_layer_width, p.first_layer_width) } else { (p.outer_wall_width, p.inner_wall_width) };
    let outer_s = spacing(outer_w, layer_height);
    let inner_s = spacing(inner_w, layer_height);
    let mut out = IslandWalls { island: island.clone(), ..Default::default() };
    let base = std::slice::from_ref(island);

    if p.wall_loops == 0 {
        out.fill_area = base.to_vec();
        return out;
    }
    let mut cur = clip::offset(base, -scaled(outer_w / 2.0), Join::Miter);
    if cur.is_empty() {
        out.too_thin = true;
        return out;
    }
    out.walls.push(loops(&cur));
    let mut last_s = outer_s;
    for k in 1..p.wall_loops {
        let step = if k == 1 { outer_s / 2.0 + inner_s / 2.0 } else { inner_s };
        let next = clip::offset(&cur, -scaled(step), Join::Miter);
        if next.is_empty() {
            break;
        }
        cur = next;
        out.walls.push(loops(&cur));
        last_s = inner_s;
    }
    out.fill_area = clip::offset(&cur, -scaled(last_s / 2.0), Join::Miter);
    out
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
    fn walls_of_square() {
        let p = params();
        let w = make_walls(&square(20.0), &p, 0.2, false);
        assert_eq!(w.walls.len(), 2);
        // Oś zewnętrznego obwodu 0.225 mm od krawędzi.
        let outer = &w.walls[0][0];
        assert!((outer.area_mm2() - (20.0 - 0.45f64).powi(2)).abs() < 1e-6);
        assert!(!w.fill_area.is_empty());
        assert!(clip::area_mm2(&w.fill_area) < outer.area_mm2());
    }

    #[test]
    fn thin_island_detected() {
        let w = make_walls(&square(0.3), &params(), 0.2, false);
        assert!(w.too_thin);
    }

    #[test]
    fn classification_of_cube() {
        let p = params();
        let layers: Vec<Vec<IslandWalls>> = (0..10).map(|i| vec![make_walls(&square(20.0), &p, 0.2, i == 0)]).collect();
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
