// SPDX-License-Identifier: AGPL-3.0-or-later
//! Podpory zwykłe (siatkowe).
//!
//! 1. Nawis: część warstwy wystająca poza warstwę niżej dalej niż h / tan(próg).
//! 2. Obszar podpór rośnie od nawisu w dół (z odstępem Z od góry) aż do stołu
//!    albo do modelu (z odstępem Z od dołu); zawsze z odstępem XY od modelu.
//! 3. Kilka warstw tuż pod nawisem to gęsty interfejs, niżej rzadka podstawa.
//!
//! Malowanie na modelu: obszar wymuszenia dodaje nawisy niezależnie od kąta (wystarczy,
//! że warstwa wystaje poza niższą), obszar blokady usuwa nawisy – pod nim podpór nie ma.

use crate::infill;
use crate::paint::LayerPaint;
use crate::params::{Params, SupportParams, spacing};
use crate::plan::{IslandPlan, LineGroup};
use crate::slice::LayerSpec;
use crate::toolpath::Role;
use core_geom::clip::{self, Join};
use core_geom::{ExPolygon, Polygon, scaled};

#[derive(Debug, Default, Clone)]
pub struct SupportLayer {
    pub base: Vec<ExPolygon>,
    pub interface: Vec<ExPolygon>,
}

impl SupportLayer {
    pub fn is_empty(&self) -> bool {
        self.base.is_empty() && self.interface.is_empty()
    }

    pub fn footprint(&self) -> Vec<ExPolygon> {
        let mut all = self.base.clone();
        all.extend(self.interface.iter().cloned());
        clip::union(&all)
    }
}

/// Liczba warstw odpowiadająca odstępowi `dist` (0 mm = brak odstępu).
pub(crate) fn gap_layers(dist: f64, layer_height: f64) -> usize {
    if dist <= 1e-6 { 0 } else { ((dist / layer_height) - 0.01).ceil().max(1.0) as usize }
}

/// Nawisy każdej warstwy (warstwa 0 leży na stole – brak nawisów). Próg kąta 0° wyłącza
/// wykrywanie automatyczne – zostają tylko nawisy z malowania (`paint`, może być puste).
pub fn overhangs(
    slices: &[Vec<ExPolygon>],
    specs: &[LayerSpec],
    sp: &SupportParams,
    paint: &[LayerPaint],
) -> Vec<Vec<ExPolygon>> {
    let angle = sp.threshold_angle.clamp(0.0, 90.0);
    let mut out = vec![Vec::new(); slices.len()];
    // Tylko szum numeryczny: wąskie paski na łagodnych skosach muszą zostać.
    let sliver = scaled(0.02);
    for i in 1..slices.len() {
        if angle > 0.0 {
            let allow = scaled(specs[i].height / angle.to_radians().tan().max(1e-6));
            let below = clip::offset(&slices[i - 1], allow, Join::Miter);
            out[i] = clip::opening(&clip::difference(&slices[i], &below), sliver);
        }
        let Some(lp) = paint.get(i) else { continue };
        if !lp.support_enforce.is_empty() {
            // Wymuszenie: każda część warstwy wystająca poza niższą, bez dozwolonego wysięgu.
            let region = clip::intersection(&slices[i], &lp.support_enforce);
            let forced = clip::opening(&clip::difference(&region, &slices[i - 1]), sliver);
            if !forced.is_empty() {
                out[i] = clip::union(&[std::mem::take(&mut out[i]), forced].concat());
            }
        }
        if !lp.support_block.is_empty() && !out[i].is_empty() {
            out[i] = clip::opening(&clip::difference(&out[i], &lp.support_block), sliver);
        }
    }
    out
}

pub fn generate(slices: &[Vec<ExPolygon>], specs: &[LayerSpec], p: &Params, paint: &[LayerPaint]) -> Vec<SupportLayer> {
    let n = slices.len();
    let Some(sp) = &p.support else {
        return vec![SupportLayer::default(); n];
    };
    if let Some(tree) = &sp.tree {
        return crate::tree::generate(slices, specs, p, sp, tree, paint);
    }
    let over = overhangs(slices, specs, sp, paint);
    let top_gap = gap_layers(sp.top_z, p.layer_height);
    let bottom_gap = gap_layers(sp.bottom_z, p.layer_height);
    let xy = scaled(sp.xy_distance);
    let clean = scaled(sp.width / 2.0);
    let close = scaled(sp.width);

    // Dla „tylko od stołu”: wszystko, co leży na tej warstwie lub niżej.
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

    // Rzut nawisów w dół: zatrzymuje go tylko sam model (górne powierzchnie).
    // Odstęp XY odejmujemy osobno na każdej warstwie – inaczej rzut łagodnych
    // skosów ginąłby przy ścianie, zanim się od niej oddali.
    let mut area: Vec<Vec<ExPolygon>> = vec![Vec::new(); n];
    let mut proj: Vec<ExPolygon> = Vec::new();
    for k in (0..n).rev() {
        if let Some(o) = over.get(k + 1 + top_gap) {
            proj.extend(o.iter().cloned());
        }
        if proj.is_empty() {
            continue;
        }
        // Domknięcie: nawisy łagodnego skosu to wąskie pierścienie rozdzielone
        // dozwolonym wysięgiem – scalamy je w ciągły pas.
        let grown = clip::offset(&clip::union(&proj), close, Join::Miter);
        let closed = clip::simplify(&clip::offset(&grown, -close, Join::Miter), scaled(0.02));
        proj = clip::difference(&closed, &slices[k]);
        let mut blocked = clip::offset(&slices[k], xy, Join::Miter);
        for j in 1..=bottom_gap.min(k) {
            blocked.extend(slices[k - j].iter().cloned());
        }
        if sp.plate_only {
            blocked.extend(clip::offset(&below_all[k], xy, Join::Miter));
        }
        area[k] = clip::opening(&clip::difference(&proj, &clip::union(&blocked)), clean);
    }

    (0..n)
        .map(|k| {
            if area[k].is_empty() {
                return SupportLayer::default();
            }
            let mut contact: Vec<ExPolygon> = Vec::new();
            for j in 0..sp.interface_layers {
                if let Some(o) = over.get(k + 1 + top_gap + j) {
                    contact.extend(o.iter().cloned());
                }
            }
            if contact.is_empty() {
                return SupportLayer { base: area[k].clone(), interface: Vec::new() };
            }
            let contact = clip::offset(&clip::union(&contact), scaled(sp.width), Join::Miter);
            let interface = clip::intersection(&area[k], &contact);
            let base = clip::opening(&clip::difference(&area[k], &interface), clean);
            SupportLayer { base, interface }
        })
        .collect()
}

/// Ścieżki podpór jednej warstwy jako „wyspa” do ustalenia kolejności.
pub fn plan_layer(layer: &SupportLayer, p: &Params, li: usize, height: f64) -> Option<IslandPlan> {
    let sp = p.support.as_ref()?;
    if layer.is_empty() {
        return None;
    }
    let w = if li == 0 { p.first_layer_width } else { sp.width };
    let s = spacing(w, height);
    let base_angle = p.infill_angle.to_radians();
    let mut plan = IslandPlan::default();
    let groups = [
        (Role::SupportInterface, &layer.interface, s + sp.interface_spacing, base_angle + std::f64::consts::FRAC_PI_2),
        (Role::Support, &layer.base, s + sp.base_spacing, base_angle),
    ];
    for (role, area, gap, angle) in groups {
        if area.is_empty() {
            continue;
        }
        let mut region = clip::offset(area, -scaled(w / 2.0), Join::Miter);
        if role == Role::Support && sp.tree.is_some() {
            // Gałęzie: obrys + linie w środku (sztywniejsze niż same linie).
            let edge: Vec<Polygon> =
                region.iter().flat_map(|e| std::iter::once(e.contour.clone()).chain(e.holes.iter().cloned())).collect();
            plan.loops.push((role, w, edge));
            region = clip::offset(&region, -scaled(s), Join::Miter);
        }
        let lines = infill::lines(&region, scaled(gap), angle, 0);
        if lines.is_empty() {
            continue;
        }
        let link_area = clip::offset(&region, scaled(s / 4.0), Join::Miter);
        plan.ordered_lines.push(LineGroup {
            monotonic: true,
            role,
            width: w,
            lines,
            link_area,
            max_link_mm: (2.0 * gap).min(15.0),
            edges: Vec::new(),
        });
    }
    plan.anchor = layer.footprint().first().and_then(|e| e.contour.points.first().copied()).unwrap_or_default();
    (!plan.ordered_lines.is_empty() || !plan.loops.is_empty()).then_some(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slice::layer_specs;
    use core_geom::{Point, Polygon};

    fn square(cx: f64, cy: f64, half: f64) -> Vec<ExPolygon> {
        let p = |x: f64, y: f64| Point::new(scaled(cx + x), scaled(cy + y));
        clip::union_polygons(&[Polygon::new(vec![p(-half, -half), p(half, -half), p(half, half), p(-half, half)])])
    }

    fn sp(plate_only: bool) -> SupportParams {
        SupportParams {
            threshold_angle: 45.0,
            plate_only,
            top_z: 0.2,
            bottom_z: 0.2,
            xy_distance: 0.35,
            base_spacing: 2.5,
            interface_spacing: 0.5,
            interface_layers: 2,
            width: 0.45,
            tree: None,
        }
    }

    /// Słupek 10×10 mm do 10 mm, na nim płyta 30×30×3 mm.
    fn mushroom() -> (Vec<Vec<ExPolygon>>, Vec<LayerSpec>) {
        let specs = layer_specs(0.2, 0.2, 13.0);
        let slices = specs
            .iter()
            .map(|s| if s.z <= 10.0 + 1e-9 { square(50.0, 50.0, 5.0) } else { square(50.0, 50.0, 15.0) })
            .collect();
        (slices, specs)
    }

    #[test]
    fn mushroom_cap_is_supported() {
        let (slices, specs) = mushroom();
        let mut p = crate::regions::tests::params();
        p.support = Some(sp(false));
        let over = overhangs(&slices, &specs, p.support.as_ref().unwrap(), &[]);
        let cap = specs.iter().position(|s| s.z > 10.0 + 1e-9).unwrap();
        // Płyta minus słupek powiększony o dozwolony wysięg (h / tan 45° = 0.2 mm).
        let a = clip::area_mm2(&over[cap]);
        assert!((a - (900.0 - 10.4 * 10.4)).abs() < 0.5, "nawis {a}");
        assert!(over.iter().enumerate().all(|(i, o)| i == cap || o.is_empty()));

        let sup = generate(&slices, &specs, &p, &[]);
        // Odstęp Z: warstwa tuż pod płytą bez podpór, niżej interfejs.
        assert!(sup[cap - 1].is_empty());
        assert!(!sup[cap - 2].interface.is_empty() && !sup[cap - 3].interface.is_empty());
        assert!(sup[cap - 4].interface.is_empty() && !sup[cap - 4].base.is_empty());
        // Do stołu, z odstępem XY od słupka: pierścień między 10.7 a 30 mm.
        let a = clip::area_mm2(&sup[0].footprint());
        assert!(a > 760.0 && a < 900.0 - 10.7 * 10.7 + 0.5, "pole podpór na stole {a}");
        assert!(clip::intersection(&sup[0].footprint(), &slices[0]).is_empty());
        assert!(plan_layer(&sup[0], &p, 0, specs[0].height).is_some());
    }

    #[test]
    fn gentle_slope_is_supported() {
        // Odwrócony stożek schodkowy: promień rośnie o 0.35 mm na warstwę (skos ~30° od poziomu).
        let specs = layer_specs(0.2, 0.2, 10.0);
        let slices: Vec<Vec<ExPolygon>> =
            specs.iter().enumerate().map(|(i, _)| square(50.0, 50.0, 2.0 + 0.35 * i as f64)).collect();
        let mut p = crate::regions::tests::params();
        p.support = Some(sp(false));
        let sup = generate(&slices, &specs, &p, &[]);
        let a = clip::area_mm2(&sup[5].footprint());
        assert!(a > 100.0, "pod skosem są podpory (pole {a})");
        for (k, l) in sup.iter().enumerate() {
            assert!(clip::intersection(&l.footprint(), &slices[k]).is_empty());
        }
    }

    #[test]
    fn plate_only_skips_support_on_model() {
        // Płyta 30×30 na słupku, a pod jej lewą połową niski klocek: tam podpora stałaby na modelu.
        let specs = layer_specs(0.2, 0.2, 13.0);
        let slices: Vec<Vec<ExPolygon>> = specs
            .iter()
            .map(|s| {
                if s.z > 10.0 + 1e-9 {
                    square(50.0, 50.0, 15.0)
                } else if s.z <= 2.0 + 1e-9 {
                    let mut v = square(50.0, 50.0, 5.0);
                    v.extend(square(40.0, 50.0, 3.0));
                    clip::union(&v)
                } else {
                    square(50.0, 50.0, 5.0)
                }
            })
            .collect();
        let mut p = crate::regions::tests::params();
        p.support = Some(sp(false));
        let normal = generate(&slices, &specs, &p, &[]);
        p.support = Some(sp(true));
        let plate = generate(&slices, &specs, &p, &[]);
        let above_block = specs.iter().position(|s| s.z > 3.0).unwrap();
        let probe = square(40.0, 50.0, 1.0);
        assert!(!clip::intersection(&normal[above_block].footprint(), &probe).is_empty());
        assert!(clip::intersection(&plate[above_block].footprint(), &probe).is_empty());
        // Z daleka od klocka podpory nadal są.
        assert!(!clip::intersection(&plate[above_block].footprint(), &square(62.0, 50.0, 1.0)).is_empty());
    }

    /// Malowanie: wymuszenie pod stromym skosem (bez podpór automatycznych).
    #[test]
    fn painted_enforcer_supports_steep_slope() {
        // Promień rośnie o 0.1 mm na warstwę 0.2 mm – skos ~63° od poziomu, ponad próg 45°.
        let specs = layer_specs(0.2, 0.2, 10.0);
        let slices: Vec<Vec<ExPolygon>> =
            specs.iter().enumerate().map(|(i, _)| square(50.0, 50.0, 2.0 + 0.1 * i as f64)).collect();
        let mut p = crate::regions::tests::params();
        p.support = Some(sp(false));
        let auto = generate(&slices, &specs, &p, &[]);
        assert!(auto.iter().all(|l| l.is_empty()), "skos stromszy niż próg – bez podpór");
        // Pomalowana prawa połowa (x > 50).
        let paint: Vec<LayerPaint> = specs
            .iter()
            .map(|_| LayerPaint { support_enforce: square(60.0, 50.0, 10.0), ..Default::default() })
            .collect();
        let sup = generate(&slices, &specs, &p, &paint);
        let fp = sup[10].footprint();
        assert!(clip::area_mm2(&fp) > 3.0, "pod pomalowanym skosem są podpory");
        assert!(clip::intersection(&fp, &square(40.0, 50.0, 9.0)).is_empty(), "tylko pod pomalowaną częścią");
        for (k, l) in sup.iter().enumerate() {
            assert!(clip::intersection(&l.footprint(), &slices[k]).is_empty());
        }
        // Próg 0° (podpory wyłączone, tylko malowanie) daje te same podpory.
        p.support = Some(SupportParams { threshold_angle: 0.0, ..sp(false) });
        assert!(generate(&slices, &specs, &p, &[]).iter().all(|l| l.is_empty()));
        assert!(!generate(&slices, &specs, &p, &paint)[10].is_empty());
    }

    /// Malowanie: blokada usuwa podpory pod częścią nawisu.
    #[test]
    fn painted_blocker_removes_support() {
        let (slices, specs) = mushroom();
        let mut p = crate::regions::tests::params();
        p.support = Some(sp(false));
        let cap = specs.iter().position(|s| s.z > 10.0 + 1e-9).unwrap();
        // Lewa połowa płyty (x < 50) zablokowana na warstwach płyty.
        let paint: Vec<LayerPaint> = (0..specs.len())
            .map(|i| LayerPaint {
                support_block: if i >= cap { square(35.0, 50.0, 15.0) } else { Vec::new() },
                ..Default::default()
            })
            .collect();
        let sup = generate(&slices, &specs, &p, &paint);
        let fp = sup[2].footprint();
        assert!(clip::intersection(&fp, &square(38.0, 50.0, 2.0)).is_empty(), "pod blokadą brak podpór");
        assert!(!clip::intersection(&fp, &square(62.0, 50.0, 2.0)).is_empty(), "poza blokadą podpory zostają");
    }
}
