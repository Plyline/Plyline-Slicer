// SPDX-License-Identifier: AGPL-3.0-or-later
//! Tratwa (raft) pod obiektami – jak OrcaSlicer (`Slicing.cpp`, `SupportCommon.cpp`
//! `generate_raft_base` i ścieżki warstw tratwy).
//!
//! - `raft_layers` warstw: dolna połowa to podstawa (rzadka, wzór podstawy podpór), górna
//!   (zaokrąglona w górę) to warstwy styku (gęste, odstęp linii styku podpór), ostatnia to
//!   warstwa kontaktowa. Pierwsza warstwa ma wysokość pierwszej warstwy, pozostałe
//!   max(wysokość warstwy, ¾ średnicy dyszy).
//! - Obiekt zaczyna się `raft_contact_distance` nad tratwą (0, gdy styk podpór jest bez
//!   odstępu, np. rozpuszczalny), jego pierwsza warstwa ma zwykłą wysokość i szerokość linii.
//! - Obszar tratwy: pierwsza warstwa obiektu poszerzona o `raft_expansion` plus podpory, które
//!   na tratwie stoją; pierwsza warstwa tratwy dodatkowo o `raft_first_layer_expansion`, z
//!   gęstością `raft_first_layer_density` i obwodem.
//! - Podstawa – typ linii „Podpory”, styk – „Interfejs podpór” (filamenty podpór i ich styku,
//!   podgląd jak podpory – tak samo Orca).

use crate::infill;
use crate::params::{Params, RaftParams, SupportBasePattern, SupportParams, spacing};
use crate::plan::{IslandPlan, LineGroup};
use crate::toolpath::Role;
use core_geom::clip::{self, Join};
use core_geom::{ExPolygon, Polygon, scaled};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

/// Jedna warstwa tratwy.
#[derive(Debug, Clone, Default)]
pub struct RaftLayer {
    pub area: Vec<ExPolygon>,
    pub role: Option<Role>,
    /// Gęstość linii (0..1).
    pub density: f64,
    /// Kierunek linii [rad].
    pub angle: f64,
    /// Pierwsza warstwa (szerokość linii pierwszej warstwy, obwód).
    pub first: bool,
}

/// Obszary i wypełnienie warstw tratwy pod obiektami (`object` – pierwsza warstwa obiektów,
/// `supports` – podpory stojące na tratwie, ich pierwsza warstwa).
///
/// Jak Orca `generate_raft_base`: styk (pierwsza warstwa obiektu poszerzona o `raft_expansion`,
/// SupportMaterial.cpp, oraz styk podpór) poszerzony o 0,5 mm przy więcej niż jednej warstwie,
/// do tego niepowiększone kolumny podstawy podpór; pierwsza warstwa jeszcze o
/// `raft_first_layer_expansion` − 0,5 mm.
pub fn layers(
    rp: &RaftParams,
    sp: &SupportParams,
    object: &[ExPolygon],
    supports: &crate::support::SupportLayer,
    height: f64,
) -> Vec<RaftLayer> {
    let n = rp.layers;
    if n == 0 || (object.is_empty() && supports.is_empty()) {
        return vec![RaftLayer::default(); n];
    }
    let fine = if n > 1 { 0.5 } else { 0.0 };
    let mut contact = clip::offset(object, scaled(rp.expansion), Join::Miter);
    contact.extend(supports.interface.iter().cloned());
    contact.extend(supports.bottom.iter().cloned());
    let mut all = clip::offset(&clip::union(&contact), scaled(fine), Join::Miter);
    all.extend(supports.base.iter().cloned());
    let area = clip::union(&all);
    let first_area = clip::offset(&area, scaled((rp.first_layer_expansion - fine).max(0.0)), Join::Round);
    let base_layers = rp.base_layers();
    let iface_layers = n - base_layers;

    // Kierunki jak Orca `SupportParameters` (raft_angle_1st_layer / base / interface).
    let base_angle = sp.angle.to_radians();
    let iface_angle = base_angle + FRAC_PI_2;
    let (first_angle, raft_base_angle, raft_iface_angle) = if base_layers > 1 {
        let iface = if iface_layers % 2 == 0 { iface_angle + FRAC_PI_2 } else { iface_angle };
        (iface_angle, base_angle, iface)
    } else if base_layers == 1 || iface_layers > 1 {
        (base_angle, base_angle, iface_angle + FRAC_PI_2)
    } else {
        (FRAC_PI_2, base_angle, FRAC_PI_2)
    };

    let s = spacing(sp.width.max(0.1), height);
    let base_density = s / (s + sp.base_spacing.max(0.0));
    let iface_density = s / (s + sp.interface_spacing.max(0.0));
    (0..n)
        .map(|i| {
            if i == 0 {
                return RaftLayer {
                    area: first_area.clone(),
                    role: Some(if base_layers > 0 { Role::Support } else { Role::SupportInterface }),
                    density: rp.first_layer_density,
                    angle: first_angle,
                    first: true,
                };
            }
            if i < base_layers {
                return RaftLayer {
                    area: area.clone(),
                    role: Some(Role::Support),
                    density: base_density,
                    angle: raft_base_angle,
                    first: false,
                };
            }
            // Warstwy styku: ±45° od kierunku styku na przemian (Orca `raft_interface_angle`).
            let id = i - base_layers;
            let turn = if id % 2 == 1 { -FRAC_PI_4 } else { FRAC_PI_4 };
            RaftLayer {
                area: area.clone(),
                role: Some(Role::SupportInterface),
                density: iface_density,
                angle: raft_iface_angle + turn,
                first: false,
            }
        })
        .collect()
}

/// Ścieżki warstwy tratwy jako wyspa.
pub fn plan_layer(layer: &RaftLayer, p: &Params, sp: &SupportParams, height: f64) -> Option<IslandPlan> {
    let role = layer.role?;
    if layer.area.is_empty() {
        return None;
    }
    let w = if layer.first { p.first_layer_width } else { sp.width };
    let s = spacing(w, height);
    let mut plan = IslandPlan::default();
    let mut region = clip::offset(&layer.area, -scaled(w / 2.0), Join::Miter);
    if layer.first {
        // Obwód pierwszej warstwy (Orca: „sheath” na pierwszej warstwie).
        let edge: Vec<Polygon> =
            region.iter().flat_map(|e| std::iter::once(e.contour.clone()).chain(e.holes.iter().cloned())).collect();
        plan.loops.push((role, w, edge));
        region = clip::offset(&region, -scaled(s), Join::Miter);
    }
    let gap = s / layer.density.clamp(0.05, 1.0);
    if role == Role::Support && !layer.first && sp.base_pattern == SupportBasePattern::Honeycomb {
        let side = 4.0 / (1.5 * 3f64.sqrt()) * gap;
        let lines = infill::honeycomb(&region, side, w);
        if !lines.is_empty() {
            plan.free_lines.push((role, w, lines));
        }
    } else {
        let lines = infill::lines(&region, scaled(gap), layer.angle, 0);
        if !lines.is_empty() {
            plan.ordered_lines.push(LineGroup {
                monotonic: true,
                role,
                width: w,
                lines,
                link_area: clip::offset(&region, scaled(s / 4.0), Join::Miter),
                max_link_mm: (2.0 * gap).min(15.0),
                edges: Vec::new(),
            });
        }
    }
    plan.anchor = layer.area.first().and_then(|e| e.contour.points.first().copied()).unwrap_or_default();
    (!plan.loops.is_empty() || !plan.ordered_lines.is_empty() || !plan.free_lines.is_empty()).then_some(plan)
}

/// Wierzch tratwy (warstwa kontaktowa) – podparcie pierwszej warstwy obiektu.
pub fn top(layers: &[RaftLayer]) -> Vec<ExPolygon> {
    layers.last().map(|l| l.area.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_geom::Point;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<ExPolygon> {
        let p = |x: f64, y: f64| Point::new(scaled(x), scaled(y));
        vec![ExPolygon { contour: Polygon::new(vec![p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)]), holes: Vec::new() }]
    }

    fn rp(layers: usize) -> RaftParams {
        RaftParams {
            layers,
            contact_distance: 0.1,
            expansion: 1.5,
            first_layer_density: 0.9,
            first_layer_expansion: 2.0,
            layer_height: 0.3,
        }
    }

    #[test]
    fn layer_split_and_heights() {
        // Orca: połowa w górę to styk.
        assert_eq!(rp(1).base_layers(), 0);
        assert_eq!(rp(2).base_layers(), 1);
        assert_eq!(rp(3).base_layers(), 1);
        assert_eq!(rp(4).base_layers(), 2);
        assert_eq!(rp(5).base_layers(), 2);
        assert_eq!(rp(3).heights(0.2), vec![0.2, 0.3, 0.3]);
    }

    #[test]
    fn raft_area_expansion_and_roles() {
        let sp = SupportParams { width: 0.45, base_spacing: 2.5, interface_spacing: 0.5, ..Default::default() };
        let l = layers(&rp(4), &sp, &rect(0.0, 0.0, 10.0, 10.0), &Default::default(), 0.3);
        assert_eq!(l.len(), 4);
        // Obiekt 10×10 + 2 × (1,5 + 0,5) = 14×14; pierwsza warstwa jeszcze + 2 × 1,5 = 17×17.
        let a = clip::area_mm2(&l[1].area);
        assert!((a - 196.0).abs() < 1.0, "pole tratwy {a}");
        let a0 = clip::area_mm2(&l[0].area);
        assert!(a0 > 280.0 && a0 < 290.0, "pole pierwszej warstwy {a0}");
        assert_eq!(l[0].role, Some(Role::Support));
        assert_eq!(l[1].role, Some(Role::Support));
        assert_eq!(l[2].role, Some(Role::SupportInterface));
        assert_eq!(l[3].role, Some(Role::SupportInterface));
        assert!(l[1].density < 0.3 && l[3].density > 0.4);
        // Kolejne warstwy styku – kierunki prostopadłe.
        let d = (l[3].angle - l[2].angle).abs();
        assert!((d - FRAC_PI_2).abs() < 1e-9);
    }
}
