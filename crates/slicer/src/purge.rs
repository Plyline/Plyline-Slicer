// SPDX-License-Identifier: AGPL-3.0-or-later
//! Płukanie dyszy przy zmianie filamentu: ile wypłukać (macierz objętości z → na) i gdzie
//! (wieża, rzadkie wypełnienie, podpory, obiekty ofiarne, a w drukarkach Bambu – sama drukarka
//! w G-code zmiany).
//!
//! Wzorowane na OrcaSlicerze (`Print::_make_wipe_tower`, `WipingExtrusions::
//! mark_wiping_extrusions` w `GCode/ToolOrdering.cpp`) i PrusaSlicerze (to samo, klucze
//! `wipe_into_infill` / `wipe_into_objects`):
//!
//! - jedna dysza (MMU, CFS): objętość z macierzy razy mnożnik; najpierw najmniejsze płukanie na
//!   wieży (`filament_minimal_purge_on_wipe_tower` – usuwa najsilniejsze zabrudzenie), reszta
//!   w nienadrukowane jeszcze części warstwy, które wolno zabarwić; czego nie dało się wypłukać
//!   w obiekty, trafia na wieżę;
//! - Bambu (AMS): drukarka płucze dyszę w G-code zmiany (`flush_length`) – objętość z macierzy
//!   minus wypłukane w obiekty; wieża dostaje tylko `prime_volume`;
//! - osobne dysze (IDEX, zmieniacz narzędzi): kolor się nie miesza, dysza jest tylko napełniana
//!   (`prime_volume` na wieży), bez płukania w obiekty;
//! - płukanie poza wieżą (Orca `purge_in_prime_tower` = 0): slicer nie płucze – cała objętość
//!   z macierzy trafia do G-code zmiany jako `flush_length` (płukać musi drukarka / firmware albo
//!   G-code producenta), wieża dostaje tylko `prime_volume`.
//!
//! Przy płukaniu w drukarce objętość jest mniejsza o `grab_length` × 2,4 mm³ (Orca: filament
//! wytłaczany, gdy ekstruder chwyta nowy filament – Bambu H2/X2).
//!
//! Filament rozpuszczalny nie jest płukany w obiekty i nic nie jest płukane w niego.

use crate::params::{FlushInto, PurgeMode, PurgeParams};
use crate::plan::IslandPlan;
use crate::toolpath::Role;
use core_geom::SCALE;
use std::f64::consts::PI;

/// Część warstwy drukowana jednym filamentem.
#[derive(Debug, Default)]
pub struct Block {
    pub tool: usize,
    pub plans: Vec<IslandPlan>,
    /// Części wysp drukowane zaraz po zmianie na ten filament (płukanie w obiekty).
    pub wipe: Vec<IslandPlan>,
    /// Przed blokiem jest zmiana filamentu.
    pub change: bool,
    /// Płukanie zmiany na wieży [mm³].
    pub tower: f64,
    /// Płukanie zmiany w samej drukarce (Bambu, `flush_length`) [mm³].
    pub flush: f64,
    /// Objętość części wypłukanych w obiekty [mm³] (szacowana).
    pub wiped: f64,
}

/// Ustawienia obiektu (grupy) wyspy na tej warstwie, potrzebne do płukania.
#[derive(Debug, Clone, Copy, Default)]
pub struct GroupInfo {
    pub into: FlushInto,
    /// Liczba ścian: przy jednej ściana barwione wypełnienie może prześwitywać – bez płukania.
    pub wall_loops: usize,
}

/// Zapas przy szacowaniu objętości wypłukanej w obiekty: liczona jest mniejsza, żeby płukanie
/// nigdy nie było za krótkie (brakująca część trafia na wieżę).
const WIPE_MARGIN: f64 = 0.9;

pub struct LayerCtx<'a> {
    pub purge: &'a PurgeParams,
    /// Wieża włączona (bez niej nie ma płukania w obiekty – jak w Orce i PrusaSlicerze).
    pub tower: bool,
    /// Płukanie w podpory (ustawienie płyty – podpory są wspólne dla płyty).
    pub support: bool,
    /// Ustawienia grupy obiektu o danym numerze na tej warstwie.
    pub group: &'a dyn Fn(usize) -> GroupInfo,
    pub height: f64,
}

/// Pole przekroju linii (jak w generatorze G-code i wieży).
fn area(w: f64, h: f64) -> f64 {
    if w >= h { (w - h) * h + PI * h * h / 4.0 } else { PI * w * h / 4.0 }
}

fn polyline_mm(pts: &[core_geom::Point], closed: bool) -> f64 {
    let open: f64 = pts.windows(2).map(|w| w[0].distance_to(w[1])).sum();
    let close = match (closed, pts.first(), pts.last()) {
        (true, Some(a), Some(b)) if pts.len() > 2 => b.distance_to(*a),
        _ => 0.0,
    };
    (open + close) / SCALE
}

/// Typy linii części wyspy.
pub fn roles(p: &IslandPlan) -> impl Iterator<Item = Role> + '_ {
    p.wall_groups
        .iter()
        .map(|g| g.role)
        .chain(p.loops.iter().map(|l| l.0))
        .chain(p.ordered_lines.iter().map(|l| l.role))
        .chain(p.free_lines.iter().map(|l| l.0))
        .chain(p.var_lines.iter().map(|l| l.0))
        .chain(p.chains.iter().map(|l| l.0))
}

/// Szacowana objętość ekstruzji części wyspy [mm³] (bez łączników linii wypełnienia).
pub fn volume(p: &IslandPlan, height: f64) -> f64 {
    let h = p.height.unwrap_or(height);
    let var = |l: &crate::medial::VarLine| {
        let w = if l.widths.is_empty() { 0.0 } else { l.widths.iter().sum::<f64>() / l.widths.len() as f64 };
        l.length_mm() * area(w, h)
    };
    let mut v = 0.0;
    for g in &p.wall_groups {
        v += g.loops.iter().map(|l| polyline_mm(&l.points, true)).sum::<f64>() * area(g.width, h);
        v += g.lines.iter().map(|(l, _)| var(l)).sum::<f64>();
    }
    for (_, w, loops) in &p.loops {
        v += loops.iter().map(|l| polyline_mm(&l.points, true)).sum::<f64>() * area(*w, h);
    }
    for g in &p.ordered_lines {
        // Mosty grube: linia okrągła o średnicy dyszy (wysokość = szerokość).
        let gh = match (g.role, p.thick_bridge, p.thick_internal_bridge) {
            (Role::BridgeInfill, Some(d), _) | (Role::InternalBridgeInfill, _, Some(d)) => d,
            _ => h,
        };
        v += g.lines.iter().map(|l| l.length_mm()).sum::<f64>() * area(g.width, gh);
    }
    for (_, w, lines) in p.free_lines.iter().chain(&p.chains) {
        v += lines.iter().map(|l| l.length_mm()).sum::<f64>() * area(*w, h);
    }
    for (_, lines) in &p.var_lines {
        v += lines.iter().map(var).sum::<f64>();
    }
    v
}

fn is_empty(p: &IslandPlan) -> bool {
    roles(p).next().is_none()
}

/// Część podpór drukowana „bieżącym” filamentem (filament podpór / styku 0).
fn is_free_support(p: &IslandPlan) -> bool {
    p.extruder.is_none() && !is_empty(p) && roles(p).all(|r| matches!(r, Role::Support | Role::SupportInterface))
}

fn is_support(p: &IslandPlan) -> bool {
    roles(p).any(|r| matches!(r, Role::Support | Role::SupportInterface))
}

/// Ustala płukanie wszystkich zmian warstwy: zmiany między blokami (i przed pierwszym, gdy
/// `cur` – filament z poprzedniej warstwy – jest inny), objętości na wieży i w drukarce,
/// części wypłukane w obiekty (przeniesione do `wipe` bloku po zmianie). Zwraca filament
/// załadowany na końcu warstwy.
pub fn plan_layer(blocks: &mut [Block], cur: Option<usize>, ctx: &LayerCtx) -> Option<usize> {
    let mut prev = cur.or_else(|| blocks.first().map(|b| b.tool));
    for k in 0..blocks.len() {
        let to = blocks[k].tool;
        let Some(from) = prev.filter(|&f| f != to) else {
            prev = Some(to);
            continue;
        };
        let p = ctx.purge;
        let total = p.flush_volume(from, to);
        // Orca: filament rozpuszczalny i podporowy (`filament_is_support`) nie jest płukany
        // w obiekty ani nic nie jest w nie płukane.
        let can_wipe =
            ctx.tower && !p.is_soluble(from) && !p.is_soluble(to) && !p.is_support(from) && !p.is_support(to);
        let b = &mut blocks[k];
        b.change = true;
        match p.mode {
            PurgeMode::SingleNozzle => {
                // Orca: `volume_to_wipe -= filament_minimal_purge_on_wipe_tower`, płukanie
                // w obiekty, potem `+=` – wieża dostaje co najmniej minimum, ale nie więcej niż
                // całe płukanie z macierzy (wpis 0 albo 5 mm³ nie wymusza 15 mm³).
                let minimal = p.minimal_for(to).min(total);
                let target = total - minimal;
                let wiped = if can_wipe && target > 0.0 { wipe_into(blocks, k, target, ctx) } else { 0.0 };
                let b = &mut blocks[k];
                b.wiped = wiped;
                b.tower = (total - wiped).max(minimal);
            }
            PurgeMode::Bambu => {
                // Orca (BBL): cała objętość z macierzy może iść w obiekty, resztę płucze drukarka.
                let wiped = if can_wipe && total > 0.0 { wipe_into(blocks, k, total, ctx) } else { 0.0 };
                let b = &mut blocks[k];
                b.wiped = wiped;
                b.flush = p.printer_flush(to, total - wiped);
                b.tower = p.prime_for(to);
            }
            PurgeMode::Printer => {
                b.flush = p.printer_flush(to, total);
                b.tower = p.prime_volume;
            }
            PurgeMode::MultiNozzle => b.tower = p.prime_for(to),
        }
        // Orca `enable_tower_interface_features` (wieża typu 2): każda zmiana płucze na wieży
        // dodatkowo `filament_tower_interface_purge_volume` nowego filamentu.
        blocks[k].tower += p.extra_for(to);
        prev = Some(to);
    }
    prev
}

/// Przenosi do `blocks[k].wipe` części warstwy, w które wolno wypłukać dyszę po zmianie na
/// filament bloku `k`, aż do objętości `target`; zwraca objętość przeniesionych części (może
/// być większa – części są brane w całości, jak w Orce / PrusaSlicerze).
fn wipe_into(blocks: &mut [Block], k: usize, target: f64, ctx: &LayerCtx) -> f64 {
    let p = ctx.purge;
    let mut done = 0.0;
    // Objętość, jaką części wytłoczy nowy filament: z przepływem wyspy i filamentu, z zapasem.
    let to = blocks[k].tool;
    let printed =
        |pl: &IslandPlan| volume(pl, ctx.height) * pl.flow.unwrap_or(1.0) * p.flow_ratio_for(to) * WIPE_MARGIN;
    // Część wolno zabarwić, gdy jej filament nie jest rozpuszczalny.
    let free = |pl: &IslandPlan, tool: usize| !p.is_soluble(pl.extruder.unwrap_or(tool));

    // 1. Obiekty ofiarne (`flush_into_objects`) – całe części wysp, z każdego bloku.
    // 2. Rzadkie wypełnienie (`flush_into_infill`) wysp, których ściany są już wydrukowane.
    // 3. Podpory drukowane „bieżącym” filamentem (`flush_into_support`).
    for stage in 0..3 {
        for j in 0..blocks.len() {
            let mut i = 0;
            while i < blocks[j].plans.len() {
                if done >= target {
                    return done;
                }
                let tool = blocks[j].tool;
                let pl = &blocks[j].plans[i];
                let info = (ctx.group)(pl.group);
                let take_whole = match stage {
                    0 => !is_support(pl) && info.into.objects && free(pl, tool),
                    2 => ctx.support && is_free_support(pl),
                    _ => false,
                };
                // Ostatnia część innego bloku zostaje – inaczej zniknęłaby jego zmiana filamentu.
                let last = j != k && blocks[j].plans.len() == 1 && blocks[j].wipe.is_empty();
                if take_whole {
                    if last {
                        i += 1;
                        continue;
                    }
                    let pl = blocks[j].plans.remove(i);
                    done += printed(&pl);
                    blocks[k].wipe.push(pl);
                    continue;
                }
                let sparse_ok = stage == 1
                    && info.into.infill
                    && !info.into.objects
                    && !is_support(pl)
                    && info.wall_loops >= 2
                    && free(pl, tool)
                    && roles(pl).any(|r| r == Role::SparseInfill)
                    && walls_done(blocks, k, j, i);
                if !sparse_ok {
                    i += 1;
                    continue;
                }
                let pl = blocks[j].plans.remove(i);
                let e = pl.extruder;
                let mut parts = pl.split_by(|r| if r == Role::SparseInfill { Some(usize::MAX) } else { e });
                let at = parts.iter().position(|q| q.extruder == Some(usize::MAX));
                let Some(at) = at else {
                    blocks[j].plans.splice(i..i, parts);
                    i += 1;
                    continue;
                };
                let mut sparse = parts.remove(at);
                sparse.extruder = e;
                let rest: Vec<IslandPlan> = parts.into_iter().filter(|q| !is_empty(q)).collect();
                if rest.is_empty() && last {
                    blocks[j].plans.insert(i, sparse);
                    i += 1;
                    continue;
                }
                done += printed(&sparse);
                blocks[k].wipe.push(sparse);
                let n = rest.len();
                blocks[j].plans.splice(i..i, rest);
                i += n;
            }
        }
    }
    done
}

fn is_wall(r: Role) -> bool {
    matches!(r, Role::OuterWall | Role::InnerWall)
}

/// Ta sama wyspa: części powstałe z jednej wyspy (`split_by` – filament na typ linii, kolory
/// malowania) mają wspólną grupę i punkt zaczepienia.
fn same_island(a: &IslandPlan, b: &IslandPlan) -> bool {
    a.group == b.group && a.anchor == b.anchor
}

/// Ściany wyspy `blocks[j].plans[i]` są już wydrukowane przed zmianą na blok `k`: żadna część
/// tej wyspy ze ścianami (w dowolnym filamencie, także malowanym) nie jest drukowana w bloku
/// `k` ani później. Sama część w bloku `j < k` drukuje ściany przed zmianą.
fn walls_done(blocks: &[Block], k: usize, j: usize, i: usize) -> bool {
    let pl = &blocks[j].plans[i];
    if j >= k && roles(pl).any(is_wall) {
        return false;
    }
    !blocks[k..]
        .iter()
        .flat_map(|b| b.plans.iter().chain(&b.wipe))
        .any(|q| !std::ptr::eq(q, pl) && same_island(q, pl) && roles(q).any(is_wall))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::LineGroup;
    use core_geom::{Point, Polyline};

    fn lines(role: Role, n: usize, len: f64) -> LineGroup {
        LineGroup {
            role,
            width: 0.45,
            lines: (0..n)
                .map(|i| Polyline::new(vec![Point::from_mm(0.0, i as f64), Point::from_mm(len, i as f64)]))
                .collect(),
            link_area: Vec::new(),
            max_link_mm: 0.0,
            monotonic: false,
            edges: Vec::new(),
        }
    }

    /// Wyspa obiektu z grupy `group`: ściana (jako linie) i rzadkie wypełnienie.
    fn island(group: usize, extruder: usize, sparse_len: f64) -> IslandPlan {
        IslandPlan {
            ordered_lines: vec![lines(Role::OuterWall, 1, 10.0), lines(Role::SparseInfill, 10, sparse_len)],
            extruder: Some(extruder),
            group,
            ..Default::default()
        }
    }

    fn purge(matrix: &str, minimal: f64) -> PurgeParams {
        let (matrix, side) = crate::params::parse_matrix(matrix);
        PurgeParams {
            mode: PurgeMode::SingleNozzle,
            matrix,
            side,
            multiplier: 1.0,
            prime_volume: 45.0,
            minimal: vec![minimal; 2],
            soluble: vec![false; 2],
            flow_ratio: vec![1.0; 2],
            matrix_bad: false,
            grab: vec![0.0; 2],
            prime: Vec::new(),
            support: vec![false; 2],
            tower_extra: Vec::new(),
        }
    }

    fn info(into: FlushInto) -> impl Fn(usize) -> GroupInfo {
        move |_| GroupInfo { into, wall_loops: 2 }
    }

    fn ctx<'a>(p: &'a PurgeParams, group: &'a dyn Fn(usize) -> GroupInfo) -> LayerCtx<'a> {
        LayerCtx { purge: p, tower: true, support: true, group, height: 0.2 }
    }

    fn two_blocks(sparse_len: f64) -> Vec<Block> {
        vec![
            Block { tool: 0, plans: vec![island(0, 0, sparse_len)], ..Default::default() },
            Block { tool: 1, plans: vec![island(1, 1, 5.0)], ..Default::default() },
        ]
    }

    #[test]
    fn matrix_volume_and_fallback() {
        let p = purge("0, 100, 250, 0", 15.0);
        assert_eq!(p.flush_volume(0, 1), 100.0);
        assert_eq!(p.flush_volume(1, 0), 250.0);
        assert_eq!(p.flush_volume(1, 1), 0.0);
        let none = purge("", 15.0);
        assert_eq!(none.flush_volume(0, 1), 45.0);
        let doubled = PurgeParams { multiplier: 2.0, ..purge("0 100 250 0", 15.0) };
        assert_eq!(doubled.flush_volume(0, 1), 200.0);
    }

    #[test]
    fn purge_into_infill_reduces_tower_but_keeps_minimum() {
        let p = purge("0, 200, 200, 0", 15.0);
        let into = FlushInto { infill: true, ..Default::default() };
        let g = info(into);
        // Dużo wypełnienia: wieża dostaje tylko minimum.
        let mut blocks = two_blocks(300.0);
        plan_layer(&mut blocks, Some(0), &ctx(&p, &g));
        assert!(blocks[1].change && !blocks[0].change);
        assert_eq!(blocks[1].tower, 15.0);
        assert!(blocks[1].wiped >= 185.0);
        assert_eq!(blocks[1].wipe.len(), 1);
        assert!(roles(&blocks[1].wipe[0]).all(|r| r == Role::SparseInfill));
        // Ściany obiektu zostają w swoim bloku (wydrukowane przed zmianą).
        assert!(roles(&blocks[0].plans[0]).all(|r| r == Role::OuterWall));
        // Wypełnienie wyspy drukowanej nowym filamentem nie jest brane (jej ściany są po zmianie).
        assert!(roles(&blocks[1].plans[0]).any(|r| r == Role::SparseInfill));
    }

    #[test]
    fn small_matrix_entry_is_not_raised_to_minimum() {
        let g = info(FlushInto::default());
        for (m, want) in [("0, 5, 5, 0", 5.0), ("0, 0, 0, 0", 0.0), ("0, 40, 40, 0", 40.0)] {
            let p = purge(m, 15.0);
            let mut blocks = two_blocks(5.0);
            plan_layer(&mut blocks, Some(0), &ctx(&p, &g));
            assert!(blocks[1].change);
            assert_eq!(blocks[1].tower, want, "{m}");
        }
        // Z płukaniem w wypełnienie: wieża nie mniej niż min(minimum, całość).
        let p = purge("0, 10, 10, 0", 15.0);
        let on = info(FlushInto { infill: true, ..Default::default() });
        let mut blocks = two_blocks(300.0);
        plan_layer(&mut blocks, Some(0), &ctx(&p, &on));
        assert_eq!(blocks[1].tower, 10.0);
        assert!(blocks[1].wipe.is_empty());
    }

    #[test]
    fn wiped_volume_counts_flow_with_margin() {
        let g = info(FlushInto { infill: true, ..Default::default() });
        let p = purge("0, 2000, 2000, 0", 15.0);
        let mut full = two_blocks(5.0);
        plan_layer(&mut full, Some(0), &ctx(&p, &g));
        let thin = PurgeParams { flow_ratio: vec![1.0, 0.8], ..p.clone() };
        let mut blocks = two_blocks(5.0);
        plan_layer(&mut blocks, Some(0), &ctx(&thin, &g));
        assert!((blocks[1].wiped - full[1].wiped * 0.8).abs() < 1e-6);
        // Liczone mniej niż geometria (zapas) – płukanie nie wychodzi za krótkie.
        let geometric = volume(&full[1].wipe[0], 0.2);
        assert!(full[1].wiped < geometric && full[1].wiped >= geometric * 0.85);
        assert!((blocks[1].tower + blocks[1].wiped - 2000.0).abs() < 1e-6);
    }

    #[test]
    fn infill_waits_for_walls_painted_in_another_filament() {
        // Wyspa obiektu 0: wypełnienie i ściana wewnętrzna filamentem 1 (blok 0), ściana
        // zewnętrzna pomalowana filamentem 2 – drukowana dopiero po zmianie (blok 1).
        let p = purge("0, 200, 200, 0", 15.0);
        let g = info(FlushInto { infill: true, ..Default::default() });
        let inner = IslandPlan {
            ordered_lines: vec![lines(Role::InnerWall, 1, 10.0), lines(Role::SparseInfill, 10, 300.0)],
            extruder: Some(0),
            group: 0,
            ..Default::default()
        };
        let outer = IslandPlan {
            ordered_lines: vec![lines(Role::OuterWall, 1, 10.0)],
            extruder: Some(1),
            group: 0,
            ..Default::default()
        };
        let mut blocks = vec![
            Block { tool: 0, plans: vec![inner], ..Default::default() },
            Block { tool: 1, plans: vec![outer, island(1, 1, 5.0)], ..Default::default() },
        ];
        plan_layer(&mut blocks, Some(0), &ctx(&p, &g));
        assert!(blocks[1].wipe.is_empty());
        assert_eq!(blocks[1].tower, 200.0);
        // Ściana zewnętrzna wcześniej (filament 1 przed zmianą na 2) – wypełnienie można wziąć.
        let inner = IslandPlan {
            ordered_lines: vec![lines(Role::OuterWall, 1, 10.0), lines(Role::SparseInfill, 10, 300.0)],
            extruder: Some(0),
            group: 0,
            ..Default::default()
        };
        let mut blocks = vec![
            Block { tool: 0, plans: vec![inner], ..Default::default() },
            Block { tool: 1, plans: vec![island(1, 1, 5.0)], ..Default::default() },
        ];
        plan_layer(&mut blocks, Some(0), &ctx(&p, &g));
        assert_eq!(blocks[1].wipe.len(), 1);
    }

    #[test]
    fn falls_back_to_tower_when_infill_is_too_small() {
        let p = purge("0, 200, 200, 0", 15.0);
        let g = info(FlushInto { infill: true, ..Default::default() });
        let mut blocks = two_blocks(5.0);
        plan_layer(&mut blocks, Some(0), &ctx(&p, &g));
        let wiped = blocks[1].wiped;
        assert!(wiped > 0.0 && wiped < 185.0);
        assert!((blocks[1].tower + wiped - 200.0).abs() < 1e-6, "{} {}", blocks[1].tower, wiped);
    }

    #[test]
    fn no_wipe_without_option_tower_or_with_soluble() {
        let p = purge("0, 200, 200, 0", 15.0);
        let off = info(FlushInto::default());
        let mut blocks = two_blocks(40.0);
        plan_layer(&mut blocks, Some(0), &ctx(&p, &off));
        assert_eq!(blocks[1].tower, 200.0);
        assert!(blocks[1].wipe.is_empty());

        let on = info(FlushInto { infill: true, ..Default::default() });
        let mut blocks = two_blocks(40.0);
        plan_layer(&mut blocks, Some(0), &LayerCtx { tower: false, ..ctx(&p, &on) });
        assert!(blocks[1].wipe.is_empty());

        let sol = PurgeParams { soluble: vec![false, true], ..p.clone() };
        let mut blocks = two_blocks(40.0);
        plan_layer(&mut blocks, Some(0), &ctx(&sol, &on));
        assert!(blocks[1].wipe.is_empty());
        assert_eq!(blocks[1].tower, 200.0);
    }

    #[test]
    fn sacrificial_object_is_taken_whole() {
        let p = purge("0, 200, 200, 0", 15.0);
        let g = |gi: usize| GroupInfo { into: FlushInto { objects: gi == 2, ..Default::default() }, wall_loops: 2 };
        let mut blocks = two_blocks(5.0);
        blocks[0].plans.push(island(2, 0, 40.0));
        plan_layer(&mut blocks, Some(0), &ctx(&p, &g));
        assert_eq!(blocks[1].wipe.len(), 1);
        assert_eq!(blocks[1].wipe[0].group, 2);
        assert!(roles(&blocks[1].wipe[0]).any(|r| r == Role::OuterWall));
        assert_eq!(blocks[0].plans.len(), 1);
    }

    #[test]
    fn bambu_flush_is_matrix_minus_wiped_and_tower_primes() {
        let p = PurgeParams { mode: PurgeMode::Bambu, ..purge("0, 200, 200, 0", 15.0) };
        let g = info(FlushInto { infill: true, ..Default::default() });
        let mut blocks = two_blocks(5.0);
        plan_layer(&mut blocks, Some(0), &ctx(&p, &g));
        let b = &blocks[1];
        assert!(b.wiped > 0.0);
        assert!((b.flush + b.wiped - 200.0).abs() < 1e-6);
        assert_eq!(b.tower, 45.0);
    }

    #[test]
    fn separate_nozzles_only_prime() {
        let p = PurgeParams { mode: PurgeMode::MultiNozzle, ..purge("0, 200, 200, 0", 15.0) };
        let g = info(FlushInto { infill: true, ..Default::default() });
        let mut blocks = two_blocks(40.0);
        plan_layer(&mut blocks, Some(0), &ctx(&p, &g));
        assert_eq!(blocks[1].tower, 45.0);
        assert!(blocks[1].wipe.is_empty() && blocks[1].flush == 0.0);
    }

    #[test]
    fn purge_outside_tower_goes_to_printer_without_wiping() {
        // Orca `purge_in_prime_tower` = 0: cała objętość z macierzy w G-code zmiany, na wieży
        // `prime_volume`, nic w obiekty; `grab_length` 10 mm zmniejsza płukanie o 24 mm³.
        let p = PurgeParams { mode: PurgeMode::Printer, grab: vec![0.0, 10.0], ..purge("0, 200, 200, 0", 15.0) };
        let g = info(FlushInto { infill: true, ..Default::default() });
        let mut blocks = two_blocks(40.0);
        plan_layer(&mut blocks, Some(0), &ctx(&p, &g));
        let b = &blocks[1];
        assert!(b.wipe.is_empty() && b.wiped == 0.0);
        assert!((b.flush - 176.0).abs() < 1e-9, "{}", b.flush);
        assert_eq!(b.tower, 45.0);
    }

    #[test]
    fn type1_tower_primes_with_filament_prime_volume() {
        // Orca wieża typu 1: na wieży `filament_prime_volume` nowego filamentu.
        let p = PurgeParams { mode: PurgeMode::Bambu, prime: vec![30.0, 60.0], ..purge("0, 200, 200, 0", 15.0) };
        let g = info(FlushInto::default());
        let mut blocks = two_blocks(5.0);
        plan_layer(&mut blocks, Some(0), &ctx(&p, &g));
        assert_eq!(blocks[1].tower, 60.0);
        assert!((blocks[1].flush - 200.0).abs() < 1e-9);
    }

    #[test]
    fn support_filament_is_not_wiped_into_objects() {
        // Orca `filament_is_support`: jak filament rozpuszczalny – bez płukania w obiekty.
        let p = PurgeParams { support: vec![false, true], ..purge("0, 200, 200, 0", 15.0) };
        let g = info(FlushInto { infill: true, ..Default::default() });
        let mut blocks = two_blocks(40.0);
        plan_layer(&mut blocks, Some(0), &ctx(&p, &g));
        assert!(blocks[1].wipe.is_empty());
        assert_eq!(blocks[1].tower, 200.0);
    }

    #[test]
    fn interface_features_add_tower_purge() {
        // Orca `enable_tower_interface_features`: + `filament_tower_interface_purge_volume` × pole.
        let p = PurgeParams { tower_extra: vec![5.0, 48.0], ..purge("0, 200, 200, 0", 15.0) };
        let g = info(FlushInto::default());
        let mut blocks = two_blocks(5.0);
        plan_layer(&mut blocks, Some(0), &ctx(&p, &g));
        assert_eq!(blocks[1].tower, 248.0);
    }
}
