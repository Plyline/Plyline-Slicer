// SPDX-License-Identifier: AGPL-3.0-or-later
//! Podpory zwykłe (siatkowe).
//!
//! 1. Nawis: część warstwy wystająca poza warstwę niżej dalej niż h / tan(próg) (przy progu 0°
//!    – dalej niż część szerokości linii, `support_threshold_overlap`).
//! 2. Obszar podpór rośnie od nawisu w dół (z odstępem Z od góry) aż do stołu
//!    albo do modelu (z odstępem Z od dołu); zawsze z odstępem XY od modelu.
//!    Styl „grid” (domyślny w Orca / PrusaSlicerze) zaokrągla obszar do bloków siatki.
//! 3. Kilka warstw tuż pod nawisem to gęsty interfejs, niżej rzadka podstawa; nad modelem,
//!    na którym podpora stoi, opcjonalny dolny interfejs.
//!
//! Malowanie na modelu: obszar wymuszenia dodaje nawisy niezależnie od kąta (wystarczy,
//! że warstwa wystaje poza niższą), obszar blokady usuwa nawisy – pod nim podpór nie ma.
//!
//! Filtry nawisów jak w Orca (`SupportMaterial.cpp`): mosty bez podpór (`bridge_no_support`;
//! krótsze niż `max_bridge_length` – `TreeSupport::detect_overhangs`),
//! drobne nawisy pomijane (`support_remove_small_overhang`), tylko miejsca krytyczne
//! (`support_critical_regions_only`).

use crate::infill;
use crate::paint::LayerPaint;
use crate::params::{InterfacePattern, Params, SupportBasePattern, SupportParams, SupportStyle, spacing};
use crate::plan::{IslandPlan, LineGroup};
use crate::slice::LayerSpec;
use crate::toolpath::Role;
use core_geom::clip::{self, Join};
use core_geom::{Coord, ExPolygon, Point, Polygon, Polyline, convex_hull, rotate, scaled};
use rayon::prelude::*;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

#[derive(Debug, Default, Clone)]
pub struct SupportLayer {
    pub base: Vec<ExPolygon>,
    /// Gęsty interfejs pod modelem (górny).
    pub interface: Vec<ExPolygon>,
    /// Dolny interfejs: gęste warstwy nad modelem, na którym podpora stoi.
    pub bottom: Vec<ExPolygon>,
    /// Część `interface` stykająca się z modelem (górna warstwa styku): pętla obwiedni,
    /// prasowanie.
    pub contact: Vec<ExPolygon>,
    /// Linie drzewek błyskawicy w podstawie (`support_base_pattern = lightning`).
    pub lightning: Vec<Polyline>,
}

impl SupportLayer {
    pub fn is_empty(&self) -> bool {
        self.base.is_empty() && self.interface.is_empty() && self.bottom.is_empty()
    }

    pub fn footprint(&self) -> Vec<ExPolygon> {
        let mut all = self.base.clone();
        all.extend(self.interface.iter().cloned());
        all.extend(self.bottom.iter().cloned());
        clip::union(&all)
    }
}

/// Liczba warstw odpowiadająca odstępowi `dist` (0 mm = brak odstępu).
pub(crate) fn gap_layers(dist: f64, layer_height: f64) -> usize {
    if dist <= 1e-6 { 0 } else { ((dist / layer_height) - 0.01).ceil().max(1.0) as usize }
}

/// Obwiednia (prostokąt) wielokątów – do szybkiego odrzucania par bez wspólnej części.
fn bbox(a: &[ExPolygon]) -> Option<(Point, Point)> {
    let b = core_geom::BoundingBox2::from_points(a.iter().flat_map(|e| e.contour.points.iter().copied()))?;
    Some((b.min, b.max))
}

fn bbox_overlap(a: Option<(Point, Point)>, b: Option<(Point, Point)>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.0.x <= b.1.x && b.0.x <= a.1.x && a.0.y <= b.1.y && b.0.y <= a.1.y,
        _ => false,
    }
}

/// Obszary warstwy niżej do rozpoznawania miejsc krytycznych (liczone raz na warstwę z nawisami).
struct Below {
    /// Warstwa niżej poszerzona o pół linii: nawis jej niedotykający to ostry „ogon” (wyspa
    /// zaczynająca się w powietrzu, Orca `sharp_tails`).
    tail: Vec<ExPolygon>,
    /// Warstwa niżej poszerzona o 3 mm: nawis wychodzący poza nią to długi wysięg (Orca
    /// `cantilevers`).
    cantilever: Vec<ExPolygon>,
}

impl Below {
    fn new(below: &[ExPolygon], fw: f64) -> Self {
        Below {
            tail: clip::offset(below, scaled(0.5 * fw), Join::Miter),
            cantilever: clip::offset(below, scaled(3.0), Join::Miter),
        }
    }

    /// Czy nawis jest krytyczny (ostry ogon albo długi wysięg).
    fn critical(&self, over: &ExPolygon) -> bool {
        let one = std::slice::from_ref(over);
        clip::intersection(one, &self.tail).is_empty() || !clip::difference(one, &self.cantilever).is_empty()
    }
}

/// Bez podpór pod mostami: część nawisu między co najmniej dwoma oparciami na warstwie niżej
/// (otoczka wypukła oparć) jest drukowana jak most; zostają wysunięte poza oparcia brzegi
/// (jak Orca `remove_bridges_from_contacts`: most usuwany, podparte tylko wolne krawędzie).
/// `max_len` – usuwane tylko mosty, których obwiednia jest w obu kierunkach krótsza (Orca
/// `PrintObject::remove_bridges_from_contacts` z `max_bridge_length`, bez dzielenia długich mostów:
/// dłuższe zostają podparte w całości).
fn remove_bridges(over: Vec<ExPolygon>, below: &[ExPolygon], fw: f64, max_len: Option<f64>) -> Vec<ExPolygon> {
    let mut out = Vec::new();
    for e in over {
        let grown = clip::offset(std::slice::from_ref(&e), scaled(fw), Join::Miter);
        let anchors = clip::intersection(&grown, below);
        if anchors.len() < 2 {
            out.push(e);
            continue;
        }
        let hull = convex_hull(anchors.iter().flat_map(|a| a.contour.points.iter().copied()));
        if hull.points.len() < 3 {
            out.push(e);
            continue;
        }
        let mut hull = vec![ExPolygon { contour: hull, holes: Vec::new() }];
        if let Some(max) = max_len {
            // Części mostu (nawisu między oparciami) dłuższe niż `max_len` zostają podparte.
            hull = clip::intersection(std::slice::from_ref(&e), &hull)
                .into_iter()
                .filter(|piece| oriented_size(piece).is_some_and(|(w, h)| w < max && h < max))
                .collect();
        }
        out.extend(clip::opening(&clip::difference(std::slice::from_ref(&e), &hull), scaled(0.5 * fw)));
    }
    out
}

/// Wymiary [mm] najmniejszego prostokąta obejmującego (obróconego wzdłuż krawędzi otoczki):
/// długość mostu niezależnie od jego kierunku. Orca porównuje obwiednię osiową, która dla mostu
/// ukośnego zaniża rozpiętość.
fn oriented_size(e: &ExPolygon) -> Option<(f64, f64)> {
    let hull = convex_hull(e.contour.points.iter().copied());
    let pts: Vec<(f64, f64)> =
        hull.points.iter().map(|p| (core_geom::unscaled(p.x), core_geom::unscaled(p.y))).collect();
    if pts.len() < 3 {
        return None;
    }
    let mut best: Option<(f64, f64)> = None;
    for k in 0..pts.len() {
        let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
        let len = (b.0 - a.0).hypot(b.1 - a.1);
        if len < 1e-9 {
            continue;
        }
        let (ux, uy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
        let (mut u0, mut u1, mut v0, mut v1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for p in &pts {
            let (u, v) = (p.0 * ux + p.1 * uy, -p.0 * uy + p.1 * ux);
            (u0, u1, v0, v1) = (u0.min(u), u1.max(u), v0.min(v), v1.max(v));
        }
        let (w, h) = (u1 - u0, v1 - v0);
        if best.is_none_or(|(bw, bh)| w * h < bw * bh) {
            best = Some((w.max(h), w.min(h)));
        }
    }
    best
}

/// Pomija drobne nawisy (Orca `support_remove_small_overhang`): nawisy kolejnych warstw, które
/// się stykają (poszerzone o linię), tworzą grupę; grupa, której suma po zwężeniu o linię jest
/// nigdzie nie szersza niż dwie linie (największe wpisane koło), nie dostaje podpór – chyba że
/// to ostry ogon albo długi wysięg (`keep`). Orca sprawdza tu wymiary obwiedni osiowej; wpisana
/// szerokość odrzuca też ukośne wąskie paski.
fn remove_small(over: &mut [Vec<ExPolygon>], keep: &mut [Vec<bool>], fw: f64) {
    struct Comp {
        dil: Vec<ExPolygon>,
        bb: Option<(Point, Point)>,
        keep: bool,
    }
    let per_layer: Vec<Vec<Comp>> = over
        .par_iter()
        .zip(keep.par_iter())
        .map(|(layer, k)| {
            layer
                .iter()
                .zip(k)
                .map(|(e, &keep)| {
                    let dil = clip::offset(std::slice::from_ref(e), scaled(fw), Join::Miter);
                    Comp { bb: bbox(&dil), dil, keep }
                })
                .collect()
        })
        .collect();
    let mut first_of: Vec<usize> = Vec::with_capacity(over.len() + 1);
    let mut total = 0;
    for l in &per_layer {
        first_of.push(total);
        total += l.len();
    }
    first_of.push(total);
    if total == 0 {
        return;
    }
    let comps: Vec<Comp> = per_layer.into_iter().flatten().collect();
    // Styki między sąsiednimi warstwami (równolegle), potem scalanie grup.
    let links: Vec<(usize, usize)> = (1..over.len())
        .into_par_iter()
        .flat_map_iter(|i| {
            let mut l = Vec::new();
            for a in first_of[i]..first_of[i + 1] {
                for b in first_of[i - 1]..first_of[i] {
                    if bbox_overlap(comps[a].bb, comps[b].bb)
                        && !clip::intersection(&comps[a].dil, &comps[b].dil).is_empty()
                    {
                        l.push((a, b));
                    }
                }
            }
            l
        })
        .collect();
    let mut parent: Vec<usize> = (0..total).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for (a, b) in links {
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        parent[ra] = rb;
    }
    let mut groups: std::collections::HashMap<usize, Vec<usize>> = Default::default();
    for i in 0..total {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    let groups: Vec<Vec<usize>> = groups.into_values().filter(|m| !m.iter().any(|&i| comps[i].keep)).collect();
    let small: Vec<bool> = groups
        .par_iter()
        .map(|members| {
            let all: Vec<ExPolygon> = members.iter().flat_map(|&m| comps[m].dil.iter().cloned()).collect();
            // Zwężenie o linię (powrót do nawisu) i jeszcze o linię: nic nie zostaje, gdy
            // nawis nigdzie nie ma dwóch linii szerokości.
            clip::offset(&clip::union(&all), -scaled(2.0 * fw), Join::Miter).is_empty()
        })
        .collect();
    let mut removed = vec![false; total];
    for (members, small) in groups.iter().zip(small) {
        if small {
            for &m in members {
                removed[m] = true;
            }
        }
    }
    for (i, (layer, k)) in over.iter_mut().zip(keep.iter_mut()).enumerate() {
        let first = first_of[i];
        let mut j = 0;
        layer.retain(|_| {
            let keep = !removed[first + j];
            j += 1;
            keep
        });
        let mut j = 0;
        k.retain(|_| {
            let keep = !removed[first + j];
            j += 1;
            keep
        });
    }
}

/// Nawisy każdej warstwy (warstwa 0 leży na stole – brak nawisów). `manual_only` wyłącza
/// wykrywanie automatyczne – zostają tylko nawisy z malowania (`paint`, może być puste).
pub fn overhangs(
    slices: &[Vec<ExPolygon>],
    specs: &[LayerSpec],
    p: &Params,
    sp: &SupportParams,
    paint: &[LayerPaint],
) -> Vec<Vec<ExPolygon>> {
    let angle = sp.threshold_angle.clamp(0.0, 90.0);
    let n = slices.len();
    let mut out = vec![Vec::new(); n];
    // Tylko szum numeryczny: wąskie paski na łagodnych skosach muszą zostać.
    let sliver = scaled(0.02);
    let fw = if p.outer_wall_width > 0.0 { p.outer_wall_width } else { sp.width };
    if !sp.manual_only {
        // Nawisy z flagą „krytyczny” (ostry ogon / długi wysięg); obszary warstwy niżej liczone
        // tylko dla warstw z nawisami, równolegle.
        let need_flags = sp.critical_only || sp.remove_small;
        let mut found: Vec<(Vec<ExPolygon>, Vec<bool>)> = (0..n)
            .into_par_iter()
            .map(|i| {
                if i == 0 {
                    return (Vec::new(), Vec::new());
                }
                let below = &slices[i - 1];
                let allow = if i < sp.enforce_layers {
                    0
                } else if angle > 0.0 {
                    scaled(specs[i].height / angle.to_radians().tan().max(1e-6))
                } else {
                    // Próg z nakładania: wystarczy, że ta część szerokości linii leży na warstwie niżej.
                    scaled(fw * (1.0 - sp.overlap))
                };
                let grown = if allow > 0 { clip::offset(below, allow, Join::Miter) } else { below.clone() };
                let mut over = clip::opening(&clip::difference(&slices[i], &grown), sliver);
                if over.is_empty() {
                    return (Vec::new(), Vec::new());
                }
                // Orca: zwykłe podpory – `bridge_no_support` (`SupportMaterial::detect_overhangs`);
                // drzewa – `max_bridge_length` (`TreeSupport::detect_overhangs`). Przy drzewach
                // bez `max_bridge_length` zostaje `bridge_no_support` (dawne zachowanie Plyline).
                match (sp.tree.is_some(), sp.max_bridge_length) {
                    (true, Some(max)) => over = remove_bridges(over, below, fw, Some(max)),
                    _ if sp.bridge_no_support => over = remove_bridges(over, below, fw, None),
                    _ => {}
                }
                let mut flags = if need_flags && !over.is_empty() {
                    let b = Below::new(below, fw);
                    over.iter().map(|e| b.critical(e)).collect()
                } else {
                    vec![false; over.len()]
                };
                if sp.critical_only {
                    let mut k = flags.iter();
                    over.retain(|_| *k.next().unwrap_or(&false));
                    flags = vec![true; over.len()];
                }
                (over, flags)
            })
            .collect();
        let (mut over, mut flags): (Vec<Vec<ExPolygon>>, Vec<Vec<bool>>) = found.drain(..).unzip();
        if sp.remove_small {
            remove_small(&mut over, &mut flags, fw);
        }
        out = over;
        if sp.expansion.abs() > 1e-6 {
            out.par_iter_mut().enumerate().for_each(|(i, o)| {
                if o.is_empty() {
                    return;
                }
                *o = if sp.expansion > 0.0 {
                    clip::intersection(&clip::offset(o, scaled(sp.expansion), Join::Miter), &slices[i])
                } else {
                    clip::offset(o, scaled(sp.expansion), Join::Miter)
                };
            });
        }
    }
    for i in 1..n {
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

/// Styl „grid”: obszar zaokrąglony do bloków globalnej siatki o boku `cell` (obróconej o
/// `angle`), jak rasteryzacja Orca / PrusaSlicer `SupportGridPattern`: w każdym pasie siatki
/// części obszaru rozszerzone do pełnych bloków.
fn grid_snap(area: &[ExPolygon], cell: Coord, angle: f64) -> Vec<ExPolygon> {
    if area.is_empty() || cell <= 0 {
        return Vec::new();
    }
    let rot = |e: &ExPolygon, a: f64| ExPolygon {
        contour: Polygon::new(e.contour.points.iter().map(|&q| rotate(q, a)).collect()),
        holes: e.holes.iter().map(|h| Polygon::new(h.points.iter().map(|&q| rotate(q, a)).collect())).collect(),
    };
    let local: Vec<ExPolygon> = area.iter().map(|e| rot(e, -angle)).collect();
    let Some((lo, hi)) = bbox(&local) else { return Vec::new() };
    let rect = |x0: Coord, y0: Coord, x1: Coord, y1: Coord| ExPolygon {
        contour: Polygon::new(vec![Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)]),
        holes: Vec::new(),
    };
    // Każdy pas tnie tylko wielokąty, których obwiednia go przecina (równolegle po pasach).
    let boxes: Vec<Option<(Point, Point)>> = local.iter().map(|e| bbox(std::slice::from_ref(e))).collect();
    let first_row = lo.y.div_euclid(cell);
    let rows = ((hi.y - first_row * cell) + cell - 1).div_euclid(cell).max(0);
    let cells: Vec<ExPolygon> = (0..rows)
        .into_par_iter()
        .flat_map_iter(|r| {
            let y = (first_row + r) * cell;
            let hit: Vec<ExPolygon> = local
                .iter()
                .zip(&boxes)
                .filter(|(_, b)| b.is_some_and(|(a, b)| a.y < y + cell && b.y > y))
                .map(|(e, _)| e.clone())
                .collect();
            let mut out = Vec::new();
            if hit.is_empty() {
                return out;
            }
            let Some((hl, hh)) = bbox(&hit) else { return out };
            let band = vec![rect(hl.x - cell, y, hh.x + cell, y + cell)];
            for piece in clip::intersection(&hit, &band) {
                if let Some((a, b)) = bbox(std::slice::from_ref(&piece)) {
                    let x0 = a.x.div_euclid(cell) * cell;
                    let x1 = (b.x + cell - 1).div_euclid(cell) * cell;
                    out.push(rect(x0, y, x1.max(x0 + cell), y + cell));
                }
            }
            out
        })
        .collect();
    clip::union(&cells).iter().map(|e| rot(e, angle)).collect()
}

/// Najmniejszy blok siatki stylu „grid” [mm].
const GRID_MIN_CELL_MM: f64 = 1.0;

pub fn generate(slices: &[Vec<ExPolygon>], specs: &[LayerSpec], p: &Params, paint: &[LayerPaint]) -> Vec<SupportLayer> {
    let n = slices.len();
    let Some(sp) = &p.support else {
        return vec![SupportLayer::default(); n];
    };
    let mut layers = if let Some(tree) = &sp.tree {
        crate::tree::generate(slices, specs, p, sp, tree, paint)
    } else {
        let over = overhangs(slices, specs, p, sp, paint);
        normal(slices, p, sp, &over)
    };
    bottom_interfaces(&mut layers, slices, p, sp);
    layers
}

/// Zwykłe podpory pod nawisami `over` (każdej warstwy).
pub(crate) fn normal(
    slices: &[Vec<ExPolygon>],
    p: &Params,
    sp: &SupportParams,
    over: &[Vec<ExPolygon>],
) -> Vec<SupportLayer> {
    let n = slices.len();
    let top_gap = gap_layers(sp.top_z, p.layer_height);
    let bottom_gap = gap_layers(sp.bottom_z, p.layer_height);
    let xy = scaled(sp.xy_distance);
    let xy0 = scaled(sp.first_layer_gap.unwrap_or(sp.xy_distance));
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
    let mut blocked_at: Vec<Vec<ExPolygon>> = vec![Vec::new(); n];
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
        let mut blocked = clip::offset(&slices[k], if k == 0 { xy0 } else { xy }, Join::Miter);
        for j in 1..=bottom_gap.min(k) {
            blocked.extend(slices[k - j].iter().cloned());
        }
        if sp.plate_only {
            blocked.extend(clip::offset(&below_all[k], xy, Join::Miter));
        }
        let blocked = clip::union(&blocked);
        area[k] = clip::difference(&proj, &blocked);
        blocked_at[k] = blocked;
    }
    if sp.style == SupportStyle::Grid {
        // Blok siatki: odstęp linii podstawy, nie mniej niż 1 mm (inaczej bardzo wiele pasów).
        let cell = scaled(sp.base_spacing + spacing(sp.width, p.layer_height)).max(scaled(GRID_MIN_CELL_MM));
        let angle = sp.angle.to_radians();
        area.par_iter_mut().zip(blocked_at.par_iter()).for_each(|(a, blocked)| {
            if a.is_empty() {
                return;
            }
            let snapped = clip::difference(&grid_snap(a, cell, angle), blocked);
            // Bloki odcięte od podpór (np. po drugiej stronie ściany) odpadają.
            let orig = std::mem::take(a);
            *a = snapped
                .into_iter()
                .filter(|e| !clip::intersection(std::slice::from_ref(e), &orig).is_empty())
                .collect();
        });
    }
    area.par_iter_mut().for_each(|a| *a = clip::opening(a, clean));
    // Pierwsza warstwa na stole poszerzona (Orca `raft_first_layer_expansion` bez tratwy):
    // krokami, żeby nie przeciekła przez ściany modelu.
    if sp.first_layer_expansion > 1e-6 && p.adhesion.raft.is_none() && n > 0 && !area[0].is_empty() {
        let steps = ((sp.first_layer_expansion / sp.width.max(0.1)).ceil() as usize).max(5);
        let step = scaled(sp.first_layer_expansion / steps as f64);
        let trim = clip::offset(&slices[0], xy0, Join::Miter);
        for _ in 0..steps {
            area[0] = clip::difference(&clip::offset(&area[0], step, Join::Round), &trim);
        }
    }

    (0..n)
        .into_par_iter()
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
                return SupportLayer { base: area[k].clone(), ..Default::default() };
            }
            let grow = |a: &[ExPolygon]| clip::offset(&clip::union(a), scaled(sp.width), Join::Miter);
            let interface = clip::intersection(&area[k], &grow(&contact));
            let top = over.get(k + 1 + top_gap).map(|o| grow(o)).unwrap_or_default();
            let contact = if top.is_empty() { Vec::new() } else { clip::intersection(&interface, &top) };
            let base = clip::opening(&clip::difference(&area[k], &interface), clean);
            SupportLayer { base, interface, contact, ..Default::default() }
        })
        .collect()
}

/// Dolny interfejs: najniższe warstwy podpory stojącej na modelu
/// (`support_interface_bottom_layers`) – część podstawy, pod którą (za odstępem Z od dołu) jest
/// model.
pub(crate) fn bottom_interfaces(
    layers: &mut [SupportLayer],
    slices: &[Vec<ExPolygon>],
    p: &Params,
    sp: &SupportParams,
) {
    let count = sp.bottom_interface_layers;
    if count == 0 {
        return;
    }
    let bottom_gap = gap_layers(sp.bottom_z, p.layer_height);
    let clean = scaled(sp.width / 2.0);
    layers.par_iter_mut().enumerate().for_each(|(k, l)| {
        if l.base.is_empty() {
            return;
        }
        let mut model: Vec<ExPolygon> = Vec::new();
        for j in 0..count {
            if let Some(i) = k.checked_sub(bottom_gap + 1 + j) {
                model.extend(slices[i].iter().cloned());
            }
        }
        if model.is_empty() {
            return;
        }
        let bottom = clip::opening(&clip::intersection(&l.base, &clip::union(&model)), clean);
        if bottom.is_empty() {
            return;
        }
        l.base = clip::opening(&clip::difference(&l.base, &bottom), clean);
        l.bottom = bottom;
    });
}

/// Kierunek linii styku (Orca `SupportParameters::support_interface_angle`).
fn interface_angle(sp: &SupportParams, li: usize) -> f64 {
    let base = sp.angle.to_radians();
    let iface = base + FRAC_PI_2;
    match sp.interface_pattern {
        InterfacePattern::Rectilinear if sp.style == SupportStyle::Snug && sp.tree.is_none() => iface - FRAC_PI_4,
        InterfacePattern::Interlaced => iface + if li % 2 == 1 { FRAC_PI_4 } else { -FRAC_PI_4 },
        InterfacePattern::Grid => base,
        _ => iface,
    }
}

/// Linie w obszarze `region` co `gap` (oś–oś) pod kątem `angle` jako grupa monotoniczna.
fn line_group(region: &[ExPolygon], role: Role, w: f64, s: f64, gap: f64, angle: f64) -> Option<LineGroup> {
    let lines = infill::lines(region, scaled(gap), angle, 0);
    if lines.is_empty() {
        return None;
    }
    let link_area = clip::offset(region, scaled(s / 4.0), Join::Miter);
    Some(LineGroup {
        monotonic: true,
        role,
        width: w,
        lines,
        link_area,
        max_link_mm: (2.0 * gap).min(15.0),
        edges: Vec::new(),
    })
}

/// Obwody obszaru (od zewnątrz), `count` pętli; zwraca obszar w środku.
fn walls(plan: &mut IslandPlan, role: Role, w: f64, s: f64, region: Vec<ExPolygon>, count: usize) -> Vec<ExPolygon> {
    let mut region = region;
    for _ in 0..count {
        if region.is_empty() {
            break;
        }
        let edge: Vec<Polygon> =
            region.iter().flat_map(|e| std::iter::once(e.contour.clone()).chain(e.holes.iter().cloned())).collect();
        plan.loops.push((role, w, edge));
        region = clip::offset(&region, -scaled(s), Join::Miter);
    }
    region
}

/// Gęsta warstwa styku (górna albo dolna) wzorem `pattern`.
#[allow(clippy::too_many_arguments)]
fn dense(
    plan: &mut IslandPlan,
    area: &[ExPolygon],
    loop_area: &[ExPolygon],
    sp: &SupportParams,
    w: f64,
    s: f64,
    gap: f64,
    li: usize,
) {
    if area.is_empty() {
        return;
    }
    let role = Role::SupportInterface;
    let mut region = clip::offset(area, -scaled(w / 2.0), Join::Miter);
    // Pętla obwiedni górnej warstwy styku (`support_interface_loop_pattern`).
    if sp.interface_loops && !loop_area.is_empty() {
        let lp = clip::intersection(&region, &clip::offset(loop_area, -scaled(w / 2.0), Join::Miter));
        if !lp.is_empty() {
            let inner = walls(plan, role, w, s, lp.clone(), 1);
            region = clip::union(&[clip::difference(&region, &lp), inner].concat());
        }
    }
    let axis = s + gap;
    match sp.interface_pattern {
        InterfacePattern::Concentric => {
            let loops = infill::concentric(&clip::offset(&region, scaled(s / 2.0), Join::Miter), scaled(axis));
            if !loops.is_empty() {
                plan.loops.push((role, w, loops));
            }
        }
        InterfacePattern::Grid => {
            // Siatka: dwa kierunki, każdy o połowie gęstości.
            let a = interface_angle(sp, li);
            for angle in [a, a + FRAC_PI_2] {
                plan.ordered_lines.extend(line_group(&region, role, w, s, 2.0 * axis, angle));
            }
        }
        _ => plan.ordered_lines.extend(line_group(&region, role, w, s, axis, interface_angle(sp, li))),
    }
}

/// Ścieżki podpór jednej warstwy jako „wyspa” do ustalenia kolejności.
pub fn plan_layer(layer: &SupportLayer, p: &Params, li: usize, height: f64) -> Option<IslandPlan> {
    let sp = p.support.as_ref()?;
    if layer.is_empty() {
        return None;
    }
    // Pierwsza warstwa na stole: gęsty „kołnierz” z obwodem (Orca: `raft_first_layer_density`,
    // linie prostopadle do podstawy).
    let flange = li == 0;
    let w = if flange { p.first_layer_width } else { sp.width };
    let s = spacing(w, height);
    let base_angle = sp.angle.to_radians();
    let mut plan = IslandPlan::default();

    dense(&mut plan, &layer.interface, &layer.contact, sp, w, s, sp.interface_spacing, li);
    dense(&mut plan, &layer.bottom, &[], sp, w, s, sp.bottom_interface_spacing, li);

    if !layer.base.is_empty() {
        let role = Role::Support;
        let region = clip::offset(&layer.base, -scaled(w / 2.0), Join::Miter);
        if flange {
            let inner = walls(&mut plan, role, w, s, region, 1);
            let gap = s / sp.first_layer_density.max(0.05);
            plan.ordered_lines.extend(line_group(&inner, role, w, s, gap, base_angle + FRAC_PI_2));
        } else {
            // Obwody: drzewa – co najmniej jeden (2 w grubych pniach przy „auto”), zwykłe –
            // tylko gdy ustawione (Orca `with_sheath`).
            let tree = sp.tree.is_some();
            // Pętle kolejnych obwodów wszystkich gałęzi razem (kolejność wg najbliższej).
            let mut rings: Vec<Vec<Polygon>> = Vec::new();
            let mut inner = Vec::new();
            for e in region {
                let count = match sp.wall_count {
                    0 if tree => {
                        // Orca: podwójna ściana w gałęziach o polu ponad π·(2,5 mm)².
                        if clip::area_mm2(std::slice::from_ref(&e)) > PI * 2.5 * 2.5 { 2 } else { 1 }
                    }
                    0 if matches!(sp.base_pattern, SupportBasePattern::Hollow | SupportBasePattern::Lightning) => 1,
                    c => c,
                };
                let mut tmp = IslandPlan::default();
                inner.extend(walls(&mut tmp, role, w, s, vec![e], count));
                for (k, (_, _, edge)) in tmp.loops.into_iter().enumerate() {
                    if rings.len() <= k {
                        rings.push(Vec::new());
                    }
                    rings[k].extend(edge);
                }
            }
            for edge in rings {
                plan.loops.push((role, w, edge));
            }
            let axis = s + sp.base_spacing;
            match sp.base_pattern {
                SupportBasePattern::Hollow => {}
                SupportBasePattern::Lightning => {
                    // Orca `TreeSupport`: drzewka przycięte do podstawy zwężonej o odstęp linii,
                    // linie krótsze niż 1 mm pominięte.
                    let area = clip::offset(&layer.base, -scaled(w / 2.0 + s), Join::Miter);
                    let lines: Vec<Polyline> = clip::clip_polylines(&layer.lightning, &area)
                        .into_iter()
                        .filter(|l| l.length_mm() >= 1.0)
                        .collect();
                    if !lines.is_empty() {
                        plan.free_lines.push((role, w, lines));
                    }
                }
                SupportBasePattern::Rectilinear => {
                    plan.ordered_lines.extend(line_group(&inner, role, w, s, axis, base_angle));
                }
                SupportBasePattern::RectilinearGrid => {
                    let angle = if li % 2 == 1 { base_angle + FRAC_PI_2 } else { base_angle };
                    plan.ordered_lines.extend(line_group(&inner, role, w, s, axis, angle));
                }
                SupportBasePattern::Honeycomb => {
                    let density = (s / axis).clamp(0.01, 1.0);
                    let side = 4.0 / (1.5 * 3f64.sqrt()) * s / density;
                    let lines = infill::honeycomb(&inner, side, w);
                    if !lines.is_empty() {
                        plan.free_lines.push((role, w, lines));
                    }
                }
            }
        }
    }

    // Prasowanie górnej warstwy styku (`support_ironing`), drukowane na końcu warstwy podpór.
    if let Some(ir) = sp.ironing
        && !layer.contact.is_empty()
    {
        // Jako ostatnie linie wyspy (`free_lines` drukowane są na końcu).
        let region = clip::offset(&layer.contact, -scaled(sp.width / 2.0), Join::Miter);
        let lines: Vec<Polyline> = if ir.concentric {
            infill::concentric(&clip::offset(&region, scaled(ir.spacing / 2.0), Join::Miter), scaled(ir.spacing))
                .into_iter()
                .map(|mut l| {
                    if let Some(&first) = l.points.first() {
                        l.points.push(first);
                    }
                    Polyline::new(l.points)
                })
                .collect()
        } else {
            infill::lines(&region, scaled(ir.spacing), interface_angle(sp, li), 0)
        };
        if !lines.is_empty() {
            plan.free_lines.push((Role::Ironing, sp.width, lines));
            plan.ironing_flow = Some(ir.flow);
        }
    }
    plan.anchor = layer.footprint().first().and_then(|e| e.contour.points.first().copied()).unwrap_or_default();
    (!plan.ordered_lines.is_empty() || !plan.loops.is_empty() || !plan.free_lines.is_empty()).then_some(plan)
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
            ..Default::default()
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
        let over = overhangs(&slices, &specs, &p, p.support.as_ref().unwrap(), &[]);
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
        // Tylko malowanie (podpory wyłączone – `manual_only`) daje te same podpory.
        p.support = Some(SupportParams { manual_only: true, ..sp(false) });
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

    fn with(f: impl FnOnce(&mut SupportParams)) -> Params {
        let mut p = crate::regions::tests::params();
        let mut sp = sp(false);
        f(&mut sp);
        p.support = Some(sp);
        p
    }

    /// Styl „grid” zaokrągla obszar do bloków siatki – nie mniej niż „snug”, bez wchodzenia w model.
    #[test]
    fn grid_style_rounds_out_area() {
        let (slices, specs) = mushroom();
        let snug = generate(&slices, &specs, &with(|_| {}), &[]);
        let grid = generate(&slices, &specs, &with(|s| s.style = SupportStyle::Grid), &[]);
        let (a_snug, a_grid) = (clip::area_mm2(&snug[5].footprint()), clip::area_mm2(&grid[5].footprint()));
        assert!(a_grid >= a_snug - 0.5, "grid {a_grid} < snug {a_snug}");
        for (k, l) in grid.iter().enumerate() {
            assert!(clip::intersection(&l.footprint(), &slices[k]).is_empty());
        }
    }

    /// Płyta między dwoma słupkami to most – bez podpór przy `bridge_no_support`.
    #[test]
    fn bridges_are_not_supported() {
        let specs = layer_specs(0.2, 0.2, 11.0);
        let slices: Vec<Vec<ExPolygon>> = specs
            .iter()
            .map(|s| {
                if s.z > 10.0 + 1e-9 {
                    let p = |x: f64, y: f64| Point::new(scaled(x), scaled(y));
                    clip::union_polygons(&[Polygon::new(vec![
                        p(37.0, 47.0),
                        p(63.0, 47.0),
                        p(63.0, 53.0),
                        p(37.0, 53.0),
                    ])])
                } else {
                    clip::union(&[square(40.0, 50.0, 3.0), square(60.0, 50.0, 3.0)].concat())
                }
            })
            .collect();
        let cap = specs.iter().position(|s| s.z > 10.0 + 1e-9).unwrap();
        let p = with(|_| {});
        assert!(!overhangs(&slices, &specs, &p, p.support.as_ref().unwrap(), &[])[cap].is_empty());
        let p = with(|s| s.bridge_no_support = true);
        let over = overhangs(&slices, &specs, &p, p.support.as_ref().unwrap(), &[]);
        assert!(clip::area_mm2(&over[cap]) < 1.0, "most podparty: {}", clip::area_mm2(&over[cap]));
        // `max_bridge_length`: most ~14 mm między słupkami – bez podpór przy limicie 20 mm,
        // podparty przy 10 mm (jak Orca: dłuższe mosty w całości).
        // Tylko podpory drzewiaste (Orca `TreeSupport::detect_overhangs`).
        let tree = |s: &mut SupportParams| s.tree = Some(Default::default());
        let p = with(|s| {
            tree(s);
            s.max_bridge_length = Some(20.0);
        });
        let over = overhangs(&slices, &specs, &p, p.support.as_ref().unwrap(), &[]);
        assert!(clip::area_mm2(&over[cap]) < 1.0, "krótki most podparty: {}", clip::area_mm2(&over[cap]));
        let p = with(|s| {
            tree(s);
            s.max_bridge_length = Some(10.0);
        });
        let over = overhangs(&slices, &specs, &p, p.support.as_ref().unwrap(), &[]);
        assert!(clip::area_mm2(&over[cap]) > 20.0, "długi most bez podpór: {}", clip::area_mm2(&over[cap]));
        // Zwykłe podpory: `max_bridge_length` nie działa (Orca – tylko `bridge_no_support`).
        let p = with(|s| s.max_bridge_length = Some(20.0));
        let over = overhangs(&slices, &specs, &p, p.support.as_ref().unwrap(), &[]);
        assert!(clip::area_mm2(&over[cap]) > 20.0, "zwykłe podpory: {}", clip::area_mm2(&over[cap]));
    }

    /// Wąska półka (węższa niż dwie linie) jest pomijana przy `support_remove_small_overhang`.
    #[test]
    fn small_overhangs_are_ignored() {
        let specs = layer_specs(0.2, 0.2, 12.0);
        let slices: Vec<Vec<ExPolygon>> = specs
            .iter()
            .map(|s| {
                if s.z > 10.0 + 1e-9 {
                    let p = |x: f64, y: f64| Point::new(scaled(x), scaled(y));
                    clip::union_polygons(&[Polygon::new(vec![
                        p(45.0, 45.0),
                        p(55.6, 45.0),
                        p(55.6, 55.0),
                        p(45.0, 55.0),
                    ])])
                } else {
                    square(50.0, 50.0, 5.0)
                }
            })
            .collect();
        let cap = specs.iter().position(|s| s.z > 10.0 + 1e-9).unwrap();
        let p = with(|_| {});
        assert!(!overhangs(&slices, &specs, &p, p.support.as_ref().unwrap(), &[])[cap].is_empty());
        let p = with(|s| s.remove_small = true);
        assert!(overhangs(&slices, &specs, &p, p.support.as_ref().unwrap(), &[]).iter().all(|o| o.is_empty()));
        // Duży nawis zostaje.
        let (slices, specs) = mushroom();
        let cap = specs.iter().position(|s| s.z > 10.0 + 1e-9).unwrap();
        assert!(!overhangs(&slices, &specs, &p, p.support.as_ref().unwrap(), &[])[cap].is_empty());
    }

    /// Próg 0°: podparte miejsca, gdzie warstwa leży na niższej mniej niż połową linii.
    #[test]
    fn zero_threshold_uses_overlap() {
        let specs = layer_specs(0.2, 0.2, 6.0);
        // Krok 0,3 mm na warstwę – więcej niż połowa linii 0,45 mm.
        let slices: Vec<Vec<ExPolygon>> =
            specs.iter().enumerate().map(|(i, _)| square(50.0, 50.0, 2.0 + 0.3 * i as f64)).collect();
        let p = with(|s| {
            s.threshold_angle = 0.0;
            s.overlap = 0.5;
        });
        let over = overhangs(&slices, &specs, &p, p.support.as_ref().unwrap(), &[]);
        assert!(over.iter().skip(1).all(|o| !o.is_empty()));
        // Krok 0,15 mm – ściana opiera się na niższej w ponad połowie.
        let slices: Vec<Vec<ExPolygon>> =
            specs.iter().enumerate().map(|(i, _)| square(50.0, 50.0, 2.0 + 0.15 * i as f64)).collect();
        assert!(overhangs(&slices, &specs, &p, p.support.as_ref().unwrap(), &[]).iter().all(|o| o.is_empty()));
    }

    /// Dolny interfejs nad modelem, na którym stoi podpora; pierwsza warstwa – gęsty kołnierz
    /// z obwodem, poszerzony.
    #[test]
    fn bottom_interface_and_first_layer_flange() {
        let specs = layer_specs(0.2, 0.2, 13.0);
        let slices: Vec<Vec<ExPolygon>> = specs
            .iter()
            .map(|s| {
                if s.z > 10.0 + 1e-9 {
                    square(50.0, 50.0, 15.0)
                } else if s.z <= 2.0 + 1e-9 {
                    clip::union(&[square(50.0, 50.0, 5.0), square(40.0, 50.0, 3.0)].concat())
                } else {
                    square(50.0, 50.0, 5.0)
                }
            })
            .collect();
        let p = with(|s| {
            s.bottom_interface_layers = 2;
            s.first_layer_expansion = 2.0;
            s.first_layer_density = 0.9;
        });
        let sup = generate(&slices, &specs, &p, &[]);
        let top_of_block = specs.iter().position(|s| s.z > 2.0 + 1e-9).unwrap();
        // Nad klockiem (za odstępem Z od dołu) dwie warstwy dolnego interfejsu, wyżej podstawa.
        let probe = square(40.0, 50.0, 1.0);
        let hits = |a: &[ExPolygon]| !clip::intersection(a, &probe).is_empty();
        assert!(hits(&sup[top_of_block + 1].bottom) && hits(&sup[top_of_block + 2].bottom));
        assert!(!hits(&sup[top_of_block + 3].bottom) && hits(&sup[top_of_block + 3].base));
        // Pierwsza warstwa poszerzona (ale nie w model) i z obwodem.
        let (a0, a1) = (clip::area_mm2(&sup[0].footprint()), clip::area_mm2(&sup[1].footprint()));
        assert!(a0 > a1 + 50.0, "pierwsza warstwa {a0} vs {a1}");
        assert!(clip::intersection(&sup[0].footprint(), &slices[0]).is_empty());
        let plan = plan_layer(&sup[0], &p, 0, 0.2).unwrap();
        assert!(!plan.loops.is_empty() && plan.loops.iter().all(|l| l.1 == p.first_layer_width));
    }

    /// Prasowanie górnej warstwy styku i pętla obwiedni.
    #[test]
    fn interface_ironing_and_loop() {
        let (slices, specs) = mushroom();
        let p = with(|s| {
            s.ironing = Some(crate::params::SupportIroning { spacing: 0.1, flow: 1.0, concentric: false });
            s.interface_loops = true;
        });
        let sup = generate(&slices, &specs, &p, &[]);
        let cap = specs.iter().position(|s| s.z > 10.0 + 1e-9).unwrap();
        let top = &sup[cap - 2];
        assert!(!top.contact.is_empty());
        assert!(sup[cap - 3].contact.is_empty());
        let plan = plan_layer(top, &p, cap - 2, 0.2).unwrap();
        assert!(plan.free_lines.iter().any(|(r, _, l)| *r == Role::Ironing && !l.is_empty()));
        assert!(plan.loops.iter().any(|(r, _, _)| *r == Role::SupportInterface));
        assert_eq!(plan.ironing_flow, Some(1.0));
    }

    /// Ukośny wąski pasek nawisu (obwiednia osiowa duża) też jest drobny – liczy się wpisana
    /// szerokość.
    #[test]
    fn slanted_sliver_is_small() {
        let specs = layer_specs(0.2, 0.2, 12.0);
        let p = |x: f64, y: f64| Point::new(scaled(x), scaled(y));
        // Słupek 10×10 i na nim ten sam słupek z ukośną półką 0,6 mm wzdłuż przekątnej.
        let ledge =
            clip::union_polygons(&[Polygon::new(vec![p(45.0, 45.4), p(45.4, 45.0), p(55.6, 55.2), p(55.2, 55.6)])]);
        let slices: Vec<Vec<ExPolygon>> = specs
            .iter()
            .map(|s| {
                let base = square(50.0, 50.0, 5.0);
                if s.z > 10.0 + 1e-9 { clip::union(&[base, ledge.clone()].concat()) } else { base }
            })
            .collect();
        let cap = specs.iter().position(|s| s.z > 10.0 + 1e-9).unwrap();
        let p0 = with(|_| {});
        let raw = overhangs(&slices, &specs, &p0, p0.support.as_ref().unwrap(), &[]);
        assert!(!raw[cap].is_empty());
        let p1 = with(|s| s.remove_small = true);
        assert!(overhangs(&slices, &specs, &p1, p1.support.as_ref().unwrap(), &[]).iter().all(|o| o.is_empty()));
    }

    #[test]
    fn support_ironing_flow_is_relative_to_object_ironing() {
        use crate::params::support_ironing_multiplier as m;
        // G-code mnoży linie prasowania przez przepływ prasowania obiektu.
        for (support, object) in [(10.0, 15.0), (10.0, 0.5), (20.0, 100.0)] {
            assert!((m(support, object) * object - support).abs() < 1e-9);
        }
    }

    #[test]
    fn bridge_span_ignores_direction() {
        // Pas 12 × 2 mm obrócony o 45°: obwiednia osiowa ~9,9 × 9,9 mm, rozpiętość 12 mm.
        let (c, s) = (std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2);
        let p = |x: f64, y: f64| Point::new(scaled(50.0 + x * c - y * s), scaled(50.0 + x * s + y * c));
        let e = ExPolygon {
            contour: Polygon::new(vec![p(0.0, 0.0), p(12.0, 0.0), p(12.0, 2.0), p(0.0, 2.0)]),
            holes: Vec::new(),
        };
        let (w, h) = oriented_size(&e).unwrap();
        assert!((w - 12.0).abs() < 0.01 && (h - 2.0).abs() < 0.01, "{w} × {h}");
        let (a, b) = bbox(std::slice::from_ref(&e)).unwrap();
        assert!(core_geom::unscaled(b.x - a.x) < 10.0, "obwiednia osiowa zaniża");
    }
}
