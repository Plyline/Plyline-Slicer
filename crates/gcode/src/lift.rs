// SPDX-License-Identifier: AGPL-3.0-or-later
//! Z-hop (podniesienie dyszy przy przejeździe po retrakcji): rodzaj podniesienia
//! (`z_hop_types`), warunki wysokości (`retract_lift_above` / `retract_lift_below`) i powierzchni
//! (`retract_lift_enforce`), oraz mapa górnych powierzchni warstwy do sprawdzania przejazdów.

use slicer::{LayerToolpaths, Role};
use std::collections::HashSet;

/// Rodzaj podniesienia (`z_hop_types`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiftKind {
    /// Pionowo w górę, przejazd, pionowo w dół.
    Normal,
    /// Z rośnie razem z początkiem przejazdu (pod kątem `travel_slope`).
    Slope,
    /// Spirala (G2 z ruchem Z) w miejscu – wymaga obsługi łuków w firmware.
    Spiral,
    /// Pochyłe nad górnymi powierzchniami, zwykłe gdzie indziej.
    Auto,
}

impl LiftKind {
    pub fn parse(s: &str) -> LiftKind {
        match s {
            "slope" => LiftKind::Slope,
            "spiral" => LiftKind::Spiral,
            "auto" => LiftKind::Auto,
            _ => LiftKind::Normal,
        }
    }
}

/// Na jakich powierzchniach podnosić dyszę (`retract_lift_enforce`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enforce {
    All,
    /// Tylko przy przejazdach nad górnymi powierzchniami (albo z nich).
    TopOnly,
    /// Tylko na pierwszej warstwie.
    BottomOnly,
    TopAndBottom,
}

impl Enforce {
    pub fn parse(s: &str) -> Enforce {
        match s {
            "top_only" => Enforce::TopOnly,
            "bottom_only" => Enforce::BottomOnly,
            "top_and_bottom" => Enforce::TopAndBottom,
            _ => Enforce::All,
        }
    }

    /// Czy potrzebna jest mapa górnych powierzchni.
    pub fn needs_top(self) -> bool {
        matches!(self, Enforce::TopOnly | Enforce::TopAndBottom)
    }
}

/// Ustawienia z-hopu jednego filamentu.
#[derive(Debug, Clone, Copy)]
pub struct LiftCfg {
    pub height: f64,
    pub kind: LiftKind,
    pub enforce: Enforce,
    /// Podnosić tylko, gdy Z ≥ `above`.
    pub above: f64,
    /// Podnosić tylko, gdy Z ≤ `below` (0 = bez limitu).
    pub below: f64,
    /// Kąt wznoszenia przy podniesieniu pochyłym i spiralnym [°].
    pub slope_deg: f64,
}

impl LiftCfg {
    /// Wysokość podniesienia przy przejeździe na wysokości `z` (0 = bez podniesienia).
    pub fn height_at(&self, z: f64, first_layer: bool, over_top: impl FnOnce() -> bool) -> f64 {
        if self.height <= 0.0 || z < self.above - 1e-9 || (self.below > 0.0 && z > self.below + 1e-9) {
            return 0.0;
        }
        let ok = match self.enforce {
            Enforce::All => true,
            Enforce::BottomOnly => first_layer,
            Enforce::TopOnly => over_top(),
            Enforce::TopAndBottom => first_layer || over_top(),
        };
        if ok { self.height } else { 0.0 }
    }

    /// tan kąta wznoszenia (ograniczony do rozsądnego zakresu).
    pub fn slope_tan(&self) -> f64 {
        self.slope_deg.clamp(0.5, 89.0).to_radians().tan()
    }
}

/// Komórki siatki (bok `CELL` mm) pokryte górnymi powierzchniami warstwy (górne wypełnienie
/// pełne i prasowanie, z szerokością linii).
#[derive(Debug, Default, Clone)]
pub struct TopCells {
    cells: HashSet<(i32, i32)>,
}

const CELL: f64 = 1.0;

fn cell(x: f64, y: f64) -> (i32, i32) {
    ((x / CELL).floor() as i32, (y / CELL).floor() as i32)
}

impl TopCells {
    pub fn from_layer(layer: &LayerToolpaths) -> TopCells {
        let mut cells = HashSet::new();
        for p in layer.paths.iter().filter(|p| matches!(p.role, Role::TopSolidInfill | Role::Ironing)) {
            let pts: Vec<(f64, f64)> =
                p.points.iter().map(|q| (core_geom::unscaled(q.x), core_geom::unscaled(q.y))).collect();
            let half = p.width / 2.0;
            let mut mark = |x: f64, y: f64| {
                let (c0, c1) = (cell(x - half, y - half), cell(x + half, y + half));
                for cx in c0.0..=c1.0 {
                    for cy in c0.1..=c1.1 {
                        cells.insert((cx, cy));
                    }
                }
            };
            let segs = pts.windows(2).map(|w| (w[0], w[1]));
            let close = (p.closed && pts.len() > 2).then(|| (pts[pts.len() - 1], pts[0]));
            for (a, b) in segs.chain(close) {
                let len = (b.0 - a.0).hypot(b.1 - a.1);
                let n = (len / (CELL / 2.0)).ceil().max(1.0) as usize;
                for k in 0..=n {
                    let t = k as f64 / n as f64;
                    mark(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                }
            }
            if pts.len() == 1 {
                mark(pts[0].0, pts[0].1);
            }
        }
        TopCells { cells }
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Czy przejazd przez punkty `pts` przechodzi nad górną powierzchnią.
    pub fn crossed(&self, pts: &[(f64, f64)]) -> bool {
        if self.cells.is_empty() {
            return false;
        }
        pts.windows(2).any(|w| {
            let (a, b) = (w[0], w[1]);
            let len = (b.0 - a.0).hypot(b.1 - a.1);
            let n = (len / (CELL / 2.0)).ceil().max(1.0) as usize;
            (0..=n).any(|k| {
                let t = k as f64 / n as f64;
                self.cells.contains(&cell(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_geom::{Point, scaled};
    use slicer::ExtrusionPath;

    fn layer_with_top() -> LayerToolpaths {
        let pts = vec![Point::new(scaled(10.0), scaled(10.0)), Point::new(scaled(20.0), scaled(10.0))];
        LayerToolpaths {
            index: 3,
            z: 1.0,
            height: 0.2,
            paths: vec![ExtrusionPath::new(Role::TopSolidInfill, pts, false, 0.45, 0.2)],
            spiral: false,
            overrides: Default::default(),
            object: None,
        }
    }

    #[test]
    fn top_cells_detect_crossing() {
        let cells = TopCells::from_layer(&layer_with_top());
        assert!(cells.crossed(&[(15.0, 0.0), (15.0, 30.0)]));
        assert!(!cells.crossed(&[(30.0, 0.0), (30.0, 30.0)]));
    }

    #[test]
    fn lift_conditions() {
        let mut c = LiftCfg {
            height: 0.4,
            kind: LiftKind::Normal,
            enforce: Enforce::All,
            above: 0.0,
            below: 0.0,
            slope_deg: 3.0,
        };
        assert_eq!(c.height_at(1.0, false, || false), 0.4);
        c.above = 2.0;
        assert_eq!(c.height_at(1.0, false, || false), 0.0);
        assert_eq!(c.height_at(2.0, false, || false), 0.4);
        c.below = 5.0;
        assert_eq!(c.height_at(5.2, false, || false), 0.0);
        c = LiftCfg { above: 0.0, below: 0.0, enforce: Enforce::TopOnly, ..c };
        assert_eq!(c.height_at(1.0, false, || false), 0.0);
        assert_eq!(c.height_at(1.0, false, || true), 0.4);
        c.enforce = Enforce::BottomOnly;
        assert_eq!(c.height_at(0.2, true, || false), 0.4);
        assert_eq!(c.height_at(1.0, false, || true), 0.0);
        c.enforce = Enforce::TopAndBottom;
        assert_eq!(c.height_at(0.2, true, || false), 0.4);
        assert_eq!(c.height_at(1.0, false, || true), 0.4);
        assert_eq!(c.height_at(1.0, false, || false), 0.0);
    }
}
