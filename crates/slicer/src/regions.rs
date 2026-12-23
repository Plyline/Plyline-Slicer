// SPDX-License-Identifier: AGPL-3.0-or-later
//! Obwody i podział wnętrza na powierzchnie: rzadkie wypełnienie, pełne,
//! górne i mosty.

use crate::medial::{self, VarLine};
use crate::params::{Params, spacing};
use crate::slice::LayerSpec;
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
    /// Obwody generatora Arachne, których nie da się wydrukować jak zwykłe pętle stałej szerokości
    /// (zmienna szerokość, linie otwarte, linie środkowe); pętle stałej szerokości są w `walls`.
    pub var_walls: Vec<crate::arachne::WallLine>,
}

/// Powierzchnie do wypełnienia w jednej wyspie.
#[derive(Debug, Clone, Default)]
pub struct IslandSurfaces {
    pub sparse: Vec<ExPolygon>,
    pub solid: Vec<ExPolygon>,
    pub top: Vec<ExPolygon>,
    /// Most zewnętrzny: nad pustką (warstwą niżej nie ma modelu), z zakotwieniem.
    pub bridge: Vec<ExPolygon>,
    /// Most wewnętrzny: pełne wypełnienie leżące na rzadkim wypełnieniu warstwy niżej.
    pub internal_bridge: Vec<ExPolygon>,
    /// Druga warstwa mostu wewnętrznego nad mostem wewnętrznym warstwy niżej
    /// (`enable_extra_bridge_layer`) – w poprzek jego kierunku.
    pub internal_bridge_second: Vec<ExPolygon>,
    /// Most wewnętrzny warstwy niżej pod [`Self::internal_bridge_second`] (do jego kierunku).
    pub internal_bridge_base: Vec<ExPolygon>,
    /// Wypełnienie stopniowane: podział `sparse` i `combined` według gęstości – indeks `k`
    /// to gęstość / 2^k (pusty = cała gęstość wszędzie).
    pub density_levels: Vec<Vec<ExPolygon>>,
    /// Rzadkie wypełnienie kilku warstw drukowane w tej warstwie jedną linią o wysokości
    /// `combined_height` (łączenie wypełnienia).
    pub combined: Vec<ExPolygon>,
    pub combined_height: f64,
    /// Numer grupy łączonych warstw (naprzemienny kierunek linii).
    pub combined_group: usize,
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
    if let Some(ap) = &p.walls_ext.arachne
        && p.wall_loops > 0
        && !brick
        && !p.spiral
        && !exposed_top(island, p, layer_height, first_layer, upper)
        && let Some(w) = crate::arachne::make_walls(island, p, ap, layer_height, first_layer)
    {
        return w;
    }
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

/// Czy wyspa ma odsłoniętą górną powierzchnię z `only_one_wall_top` (wtedy obwody klasyczne).
fn exposed_top(island: &ExPolygon, p: &Params, h: f64, first_layer: bool, upper: Option<&[ExPolygon]>) -> bool {
    let (Some(min_w), Some(upper)) = (p.walls_ext.one_wall_top, upper) else {
        return false;
    };
    if p.wall_loops < 2 || first_layer {
        return false;
    }
    let outer = clip::offset(std::slice::from_ref(island), -scaled(p.outer_wall_width / 2.0), Join::Miter);
    let inner_edge = clip::offset(&outer, -scaled(spacing(p.outer_wall_width, h) / 2.0), Join::Miter);
    !clip::opening(&clip::difference(&inner_edge, upper), scaled(min_w / 2.0)).is_empty()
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
    // Orca `precise_outer_wall` (tylko kolejność inner/outer): odstęp ściany zewnętrznej od
    // pierwszej wewnętrznej z szerokości linii, nie z odstępu – wewnętrzna nie wypycha
    // zewnętrznej poza wymiar (`PerimeterGenerator`, `ext_perimeter_spacing2`).
    let first_step = if p.details.precise_outer_wall && p.wall_sequence == crate::params::WallSequence::InnerOuter {
        outer_w / 2.0 + inner_w / 2.0
    } else {
        outer_s / 2.0 + inner_s / 2.0
    };
    for k in 1..n {
        let step = if k == 1 { first_step } else { inner_s };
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

/// Dzieli obszary wypełnienia wszystkich warstw na powierzchnie (warstwy o wysokości
/// `p.layer_height`); patrz [`classify_layers`].
pub fn classify(walls: &[Vec<IslandWalls>], p: &Params) -> Vec<Vec<IslandSurfaces>> {
    let specs: Vec<LayerSpec> = (0..walls.len())
        .map(|i| LayerSpec {
            z: (i + 1) as f64 * p.layer_height,
            height: p.layer_height,
            slice_z: (i as f64 + 0.5) * p.layer_height,
        })
        .collect();
    classify_layers(walls, &specs, p)
}

/// Zasięg powłok warstwy `li`: ile warstw powyżej i poniżej musi ją przykrywać. Co najmniej
/// `top_layers` / `bottom_layers`, a przy `top_shell_thickness` / `bottom_shell_thickness`
/// tyle, by powłoka (od powierzchni do tej warstwy włącznie) była nie cieńsza niż zadana
/// grubość (jak w Orce: przy cienkich warstwach powłoka dostaje kolejne warstwy).
fn shell_reach(specs: &[LayerSpec], li: usize, p: &Params) -> (usize, usize) {
    let n = specs.len();
    let eps = 1e-6;
    let (top_t, bottom_t) = (p.infill_opts.top_shell_thickness, p.infill_opts.bottom_shell_thickness);
    // Jak w Orce: niezerowa grubość działa także przy zerowej liczbie warstw.
    let mut up = p.top_layers;
    if top_t > 0.0 {
        // Warstwa li leży w powłoce powierzchni odsłoniętej nad warstwą t (brak modelu w t + 1),
        // gdy z(t) − z(li) < grubość (jak w Orce) – wtedy sprawdzamy też warstwę t + 1.
        while li + up < n && specs[li + up].z - specs[li].z < top_t - eps {
            up += 1;
        }
    }
    let mut down = p.bottom_layers;
    if bottom_t > 0.0 {
        // Dolna powierzchnia warstwy b (pod nią pustka): li w powłoce, gdy dół(li) − dół(b) < grubość.
        // Dla b = 0 kolejny krok wychodzi pod stół – warstwa jest pełna.
        let bottom = |i: usize| specs[i].z - specs[i].height;
        while down <= li && bottom(li) - bottom(li - down) < bottom_t - eps {
            down += 1;
        }
    }
    (up, down)
}

/// Dzieli obszary wypełnienia wszystkich warstw na powierzchnie.
///
/// Rzadkie wypełnienie = obszar, który leży wewnątrz modelu także w warstwach powłok
/// powyżej i poniżej ([`shell_reach`]; powłoki poziome). Z `ensure_vertical_shells` –
/// wewnątrz obszaru wypełnienia tych warstw, czyli także poza ich obwodami: na skosach
/// i stopniach, gdzie obwody sąsiednich warstw nie przykrywają wnętrza, powstaje pełny pas.
/// Pas jest regularyzowany jak w PrusaSlicerze: fragmenty węższe niż ok. 2/3 linii (różnice
/// zaokrągleń, prawie pionowe ściany) i drobne okruchy są pomijane – obwody i tak je
/// pokrywają, a dałyby tylko zygzaki z odcinków krótszych niż milimetr. Obszary rzadkie
/// mniejsze niż `solid_threshold_area` też są pełne. Reszta pełnego dzieli się na górną
/// (odsłoniętą od góry), most zewnętrzny (bez podparcia od dołu, poza pierwszą warstwą;
/// poszerzony o zakotwienie `bridge.anchor` na podparciu), most wewnętrzny (szeroka pełna
/// powierzchnia na rzadkim wypełnieniu warstwy niżej, [`internal_bridges`]) i wewnętrzną pełną.
pub fn classify_layers(walls: &[Vec<IslandWalls>], specs: &[LayerSpec], p: &Params) -> Vec<Vec<IslandSurfaces>> {
    classify_layers_in(walls, specs, p, None)
}

/// Jak [`classify_layers`] dla części obiektu (region koloru malowania): `outline` – kontury
/// całego obiektu w warstwach. Powierzchnie górne, dolne i powłoki wynikają z całego obiektu,
/// a nie z granic regionu (sąsiedni region innego filamentu to wnętrze, nie powierzchnia).
pub fn classify_layers_in(
    walls: &[Vec<IslandWalls>],
    specs: &[LayerSpec],
    p: &Params,
    outline: Option<&[Vec<ExPolygon>]>,
) -> Vec<Vec<IslandSurfaces>> {
    let n = walls.len();
    let own: Vec<Vec<ExPolygon>> = walls.iter().map(|l| l.iter().map(|w| w.island.clone()).collect()).collect();
    let fill: Vec<Vec<ExPolygon>> = walls
        .par_iter()
        .enumerate()
        .map(|(li, l)| {
            let f = l.iter().flat_map(|w| w.fill_area.clone());
            match outline.and_then(|o| o.get(li)) {
                // Obszar innych regionów obiektu liczy się jak wypełnienie (dla powłok pionowych).
                Some(o) => clip::union(&f.chain(clip::difference(o, &own[li])).collect::<Vec<_>>()),
                None => clip::union(&f.collect::<Vec<_>>()),
            }
        })
        .collect();
    let islands: Vec<Vec<ExPolygon>> = match outline {
        Some(o) if o.len() == n => o.to_vec(),
        _ => own,
    };
    let empty: Vec<ExPolygon> = Vec::new();
    let s_mm = spacing(p.infill_width, p.layer_height);
    let infill_s = scaled(s_mm);
    let vertical = p.infill_opts.ensure_vertical_shells;
    let threshold = p.infill_opts.solid_threshold_area;
    let sparse_layers: Vec<Vec<ExPolygon>> = (0..n)
        .into_par_iter()
        .map(|li| {
            let (up, down) = if specs.len() == n { shell_reach(specs, li, p) } else { (p.top_layers, p.bottom_layers) };
            let range = || {
                (1..=up)
                    .map(move |k| li.checked_add(k).filter(|&j| j < n))
                    .chain((1..=down).map(move |k| li.checked_sub(k)))
            };
            let nb_islands: Vec<&Vec<ExPolygon>> = range().map(|j| j.map_or(&empty, |j| &islands[j])).collect();
            // Powłoki poziome: wnętrze, nad i pod którym w zasięgu powłok jest model.
            let horizontal = intersect_all(fill[li].clone(), &nb_islands);
            let core = if vertical {
                // Powłoki pionowe: także obwody sąsiednich warstw ograniczają rzadkie wypełnienie.
                // Pierwsza warstwa ma inne obwody (szersze linie, kompensacja stopy słonia) – nie jest
                // skosem modelu, więc nie wyznacza pasa.
                let nb_fill: Vec<&Vec<ExPolygon>> = range().flatten().filter(|&j| j > 0).map(|j| &fill[j]).collect();
                let core_v = intersect_all(horizontal.clone(), &nb_fill);
                // Pas pod / nad obwodami skosu lub stopnia (PrusaSlicer `discover_vertical_shells`):
                // węższy niż 0,65 linii pomijamy – obwody go pokrywają; drobne okruchy też.
                let mut band = clip::opening(&clip::difference(&horizontal, &core_v), scaled(0.325 * s_mm));
                band.retain(|e| clip::area_mm2(std::slice::from_ref(e)) >= 1.5 * s_mm);
                if band.is_empty() {
                    horizontal
                } else {
                    let mut core = clip::difference(&horizontal, &band);
                    // Nie rozcinaj podstawy pod stopką, gdy między pełnymi pasami nie
                    // mieści się nawet jeden rozstaw rzadkich linii po odsunięciu od brzegu.
                    if up > 0 && p.sparse_density > 0.0 {
                        let inset = (0.5 - p.infill_overlap).max(0.0);
                        let half =
                            scaled(((0.5 / p.sparse_density + inset) * s_mm).min(crate::NARROW_SOLID_HALF_WIDTH));
                        core.retain(|e| {
                            if !crate::infill::is_narrow(e, half) {
                                return true;
                            }
                            // Przy obwodzie samego słupka zachowaj zadane wypełnienie.
                            let rim = clip::offset(std::slice::from_ref(e), infill_s / 2, Join::Miter);
                            !clip::difference(&rim, &horizontal).is_empty()
                        });
                    }
                    core
                }
            } else {
                horizontal
            };
            // Wąskie paski rzadkiego wypełnienia (węższe niż 1,2 linii) i tak by się nie
            // wydrukowały – idą do pełnego.
            let mut sparse = clip::opening(&core, scaled(0.6 * s_mm));
            // Próg pola już tu: warstwa wyżej nad małym (pełnym) obszarem nie jest mostem wewnętrznym.
            if threshold > 0.0 {
                sparse.retain(|e| clip::area_mm2(std::slice::from_ref(e)) >= threshold);
            }
            sparse
        })
        .collect();
    // Przy 0% wypełnienia pod pełną warstwą jest pustka między ścianami – to most zewnętrzny.
    let hollow = p.sparse_density <= 0.0;

    (0..n)
        .into_par_iter()
        .map(|li| {
            let sparse_layer = &sparse_layers[li];
            let above = islands.get(li + 1).unwrap_or(&empty);
            let exposed_top = clip::difference(&fill[li], above);
            // Obszar bez podparcia, poszerzony o zakotwienie na podporach (jak w PrusaSlicer),
            // z pominięciem drobnych resztek węższych niż linia.
            // Drobne otwory (węższe niż linia) zostają pominięte, ale każda dziura, przez którą
            // przechodzi choć jedna linia, dostaje most – także mały otwór.
            let (exposed_bottom, over_sparse) = if li == 0 {
                (Vec::new(), Vec::new())
            } else {
                let mut below = islands[li - 1].clone();
                if hollow {
                    below = clip::difference(&below, &sparse_layers[li - 1]);
                }
                let raw = clip::opening(&clip::difference(&fill[li], &below), infill_s / 2);
                let exposed = clip::offset(&raw, scaled(p.bridge.anchor), Join::Miter);
                let over = if hollow {
                    Vec::new()
                } else {
                    clip::opening(&clip::intersection(&fill[li], &sparse_layers[li - 1]), infill_s / 2)
                };
                (exposed, over)
            };

            walls[li]
                .iter()
                .map(|w| {
                    if w.fill_area.is_empty() {
                        return IslandSurfaces::default();
                    }
                    let mut sparse = clip::intersection(&w.fill_area, sparse_layer);
                    // Zakotwienie mostu ma pierwszeństwo przed rzadkim wypełnieniem: linie mostu
                    // wchodzą na podparcie (np. słupek wypełniony rzadko) na pełną długość.
                    if !exposed_bottom.is_empty() && !sparse.is_empty() {
                        let anchors = clip::intersection(&sparse, &exposed_bottom);
                        if !anchors.is_empty() {
                            sparse = clip::opening(&clip::difference(&sparse, &anchors), infill_s / 2);
                        }
                    }
                    if threshold > 0.0 {
                        // Małe obszary (np. smukła kolumna) są pełne – rzadkie wypełnienie by ich nie usztywniło.
                        sparse.retain(|e| clip::area_mm2(std::slice::from_ref(e)) >= threshold);
                    }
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
                    // Pierwsza pełna warstwa nad rzadkim wypełnieniem: most wewnętrzny.
                    let internal_bridge = if over_sparse.is_empty() || solid.is_empty() {
                        Vec::new()
                    } else {
                        internal_bridges(&clip::intersection(&solid, &over_sparse), s_mm, p.details.bridge_filter)
                    };
                    let solid =
                        if internal_bridge.is_empty() { solid } else { clip::difference(&solid, &internal_bridge) };
                    IslandSurfaces { sparse, solid, top, bridge, internal_bridge, ..Default::default() }
                })
                .collect()
        })
        .collect()
}

/// Pierwsza warstwa nad otworem z pogłębieniem (Orca `counterbore_hole_bridging`,
/// `PerimeterGenerator::process_no_bridge`, przeniesione z SuperSlicera). Zwraca obszar wyspy
/// drukowany jako wypełnienie (a nad pustką – most) zamiast obwodów: obwody powstają tylko
/// wokół części podpartej. `Partial` – obszar nad pustką z zakotwieniem, bez pasa przy
/// otworze (otwór zostaje otwarty); `Sacrificial` – wypukłe pogłębienia, a ich niepodparte
/// otwory zamknięte (warstwa do przewiercenia). `None`, gdy wyspa nie ma otworu, którego
/// ściana wisi w powietrzu (Orca wymaga tylko otworu w wyspie i mostu – zawężenie, żeby nie
/// zmieniać obwodów zwykłych nawisów).
pub fn counterbore_region(island: &ExPolygon, below: &[ExPolygon], p: &Params) -> Option<Vec<ExPolygon>> {
    use crate::params::Counterbore;
    let mode = p.details.counterbore;
    if mode == Counterbore::None || island.holes.is_empty() || below.is_empty() {
        return None;
    }
    let me = std::slice::from_ref(island);
    let ps = scaled(spacing(p.inner_wall_width, p.layer_height));
    let ext = scaled(p.outer_wall_width);
    // Orca: min(BRIDGE_INFILL_MARGIN = 1 mm, odstęp obwodów, szerokość obwodu zewnętrznego).
    let anchor = ps.min(ext).min(scaled(1.0));
    let unsupported = clip::opening(&clip::difference(me, below), ps / 2);
    if unsupported.is_empty() {
        return None;
    }
    // Otwory, których ściana (pół linii obwodu zewnętrznego) nie leży na warstwie niżej.
    let hanging_hole = |hole: &Polygon| {
        let mut c = hole.clone();
        if !c.is_ccw() {
            c.reverse();
        }
        let area = vec![ExPolygon { contour: c, holes: Vec::new() }];
        let band = clip::intersection(&clip::difference(&clip::offset(&area, ext / 2, Join::Miter), &area), me);
        !band.is_empty() && clip::intersection(&band, below).is_empty()
    };
    // Tylko spójne części obszaru bez podparcia przy wiszących otworach (pogłębienie); inne nawisy
    // wyspy (kołnierz, wysięg) zachowują obwody.
    let hole_zone: Vec<ExPolygon> = island
        .holes
        .iter()
        .filter(|h| hanging_hole(h))
        .map(|h| {
            let mut c = h.clone();
            if !c.is_ccw() {
                c.reverse();
            }
            ExPolygon { contour: c, holes: Vec::new() }
        })
        .collect();
    if hole_zone.is_empty() {
        return None;
    }
    let hole_zone = clip::offset(&hole_zone, ext, Join::Miter);
    let unsupported: Vec<ExPolygon> = unsupported
        .into_iter()
        .filter(|e| !clip::intersection(std::slice::from_ref(e), &hole_zone).is_empty())
        .collect();
    if unsupported.is_empty() {
        return None;
    }
    let region = match mode {
        Counterbore::Partial => {
            let remaining = clip::difference(me, &unsupported);
            let anchors = clip::intersection(&remaining, &clip::offset(&unsupported, anchor, Join::Miter));
            let r = clip::union(&[unsupported, anchors].concat());
            clip::intersection(&clip::opening(&r, anchor), me)
        }
        Counterbore::Sacrificial => {
            // Tylko wypukłe pogłębienia (Orca: kontur bez wklęsłych wierzchołków po uproszczeniu).
            let pieces: Vec<ExPolygon> = clip::offset(&unsupported, -ps, Join::Miter)
                .into_iter()
                .filter(|e| {
                    let hull = core_geom::convex_hull(e.contour.points.iter().copied());
                    e.contour.area_mm2().abs() >= 0.97 * hull.area_mm2().abs()
                })
                .collect();
            if pieces.is_empty() {
                return None;
            }
            let grown = clip::intersection(me, &clip::offset(&pieces, ps + anchor, Join::Miter));
            // Niepodparte otwory w obszarze – zamknięte (wypełnione).
            let closed: Vec<ExPolygon> = island
                .holes
                .iter()
                .filter(|h| hanging_hole(h))
                .map(|h| {
                    let mut c = h.clone();
                    if !c.is_ccw() {
                        c.reverse();
                    }
                    ExPolygon { contour: c, holes: Vec::new() }
                })
                .filter(|h| {
                    !clip::intersection(&clip::offset(std::slice::from_ref(h), ext, Join::Miter), &grown).is_empty()
                })
                .collect();
            clip::union(&[grown, closed].concat())
        }
        Counterbore::None => return None,
    };
    (!region.is_empty()).then_some(region)
}

/// Dodatkowa warstwa mostów (Orca `enable_extra_bridge_layer`, `PrintObject::detect_surfaces_type`
/// i `bridge_over_infill`): wnętrze warstwy nad mostem zewnętrznym też staje się mostem (bez
/// pasów węższych niż pas ścian – zewnętrzna + wewnętrzne – i bez wysp przy górnej powierzchni),
/// a pełne / rzadkie wypełnienie nad mostem wewnętrznym – drugim mostem wewnętrznym w poprzek
/// pierwszego. Mosty liczone z warstw przed zmianą (druga warstwa nie dostaje trzeciej).
pub fn extra_bridge_layers(surfaces: &mut [Vec<IslandSurfaces>], p: &Params) {
    let eb = p.details.extra_bridge;
    let n = surfaces.len();
    if n < 2 || !(eb.external || eb.internal) {
        return;
    }
    let union_of = |layer: &[IslandSurfaces], f: fn(&IslandSurfaces) -> &Vec<ExPolygon>| {
        clip::union(&layer.iter().flat_map(|s| f(s).iter().cloned()).collect::<Vec<_>>())
    };
    if eb.external {
        let band = scaled(p.outer_wall_width + p.inner_wall_width * p.wall_loops.saturating_sub(1) as f64);
        let bridges: Vec<Vec<ExPolygon>> = surfaces.iter().map(|l| union_of(l, |s| &s.bridge)).collect();
        for li in 0..n - 1 {
            if bridges[li].is_empty() {
                continue;
            }
            let top = union_of(&surfaces[li + 1], |s| &s.top);
            let top_band = if top.is_empty() { top } else { clip::offset(&top, band, Join::Miter) };
            for s in surfaces[li + 1].iter_mut() {
                let inner = clip::union(&[s.sparse.clone(), s.solid.clone(), s.internal_bridge.clone()].concat());
                if inner.is_empty() {
                    continue;
                }
                let mut overlap = clip::opening(&clip::intersection(&inner, &bridges[li]), band);
                if !top_band.is_empty() && !overlap.is_empty() {
                    overlap = clip::difference(&overlap, &top_band);
                }
                if overlap.is_empty() {
                    continue;
                }
                s.sparse = clip::difference(&s.sparse, &overlap);
                s.solid = clip::difference(&s.solid, &overlap);
                s.internal_bridge = clip::difference(&s.internal_bridge, &overlap);
                s.bridge = clip::union(&[std::mem::take(&mut s.bridge), clip::intersection(&inner, &overlap)].concat());
            }
        }
    }
    if eb.internal {
        let d = scaled(p.solid_width);
        let bridges: Vec<Vec<ExPolygon>> = surfaces
            .iter()
            .map(|l| {
                let ib = union_of(l, |s| &s.internal_bridge);
                if ib.is_empty() { ib } else { clip::opening(&ib, d) }
            })
            .collect();
        for li in 0..n - 1 {
            if bridges[li].is_empty() {
                continue;
            }
            for s in surfaces[li + 1].iter_mut() {
                let mut found = Vec::new();
                for part in [&mut s.sparse, &mut s.solid] {
                    if part.is_empty() {
                        continue;
                    }
                    let overlap = clip::opening(&clip::intersection(part, &bridges[li]), d);
                    if !overlap.is_empty() {
                        *part = clip::difference(part, &overlap);
                        found.extend(overlap);
                    }
                }
                if !found.is_empty() {
                    s.internal_bridge_base =
                        clip::intersection(&bridges[li], &clip::offset(&found, scaled(p.solid_width), Join::Miter));
                    s.internal_bridge_second =
                        clip::union(&[std::mem::take(&mut s.internal_bridge_second), found].concat());
                }
            }
        }
    }
}

/// Most wewnętrzny z pełnego wypełnienia leżącego na rzadkim wypełnieniu warstwy niżej:
/// tylko tam, gdzie linie naprawdę wiszą nad komórkami wypełnienia – obszar szerszy niż trzy
/// linie i większy niż kilka ich kwadratów (jak filtr małych mostów wewnętrznych w Orce).
/// Wąskie pasy (np. przesuwająca się z każdą warstwą granica powłoki na skosie) są oparte
/// z boku na pełnym wypełnieniu warstwy niżej i drukują się jako zwykłe pełne – inaczej
/// dawały co warstwę pas krótkich linii mostu z nawrotami co 0,4 mm.
/// Filtr ustawia Orca `dont_filter_internal_bridges`: `limited` – słabszy (szersze niż półtorej
/// linii, większe niż cztery kwadraty), `nofilter` – każdy pas szerszy niż linia.
fn internal_bridges(candidate: &[ExPolygon], s_mm: f64, filter: crate::params::BridgeFilter) -> Vec<ExPolygon> {
    use crate::params::BridgeFilter;
    let (half_width, squares) = match filter {
        BridgeFilter::Filter => (1.5, 16.0),
        BridgeFilter::Limited => (0.75, 4.0),
        BridgeFilter::None => (0.5, 0.0),
    };
    let mut out = clip::opening(candidate, scaled(half_width * s_mm));
    let min_area = squares * s_mm * s_mm;
    out.retain(|e| clip::area_mm2(std::slice::from_ref(e)) >= min_area);
    out
}

/// Stopniowanie gęstości i łączenie warstw rzadkiego wypełnienia (po `classify`).
/// `specs` – wysokości warstw.
pub fn refine_infill(surfaces: &mut [Vec<IslandSurfaces>], specs: &[LayerSpec], p: &Params) {
    let o = p.infill_opts;
    if p.sparse_density <= 0.0 || surfaces.len() != specs.len() {
        return;
    }
    // Dodatkowe pełne warstwy (Orca `extra_solid_infills`): rzadkie wypełnienie tych warstw
    // staje się pełnym.
    if let Some(extra) = &p.details.extra_solid {
        for (li, layer) in surfaces.iter_mut().enumerate() {
            if !extra.is_solid(li) {
                continue;
            }
            for s in layer.iter_mut().filter(|s| !s.sparse.is_empty()) {
                let sparse = std::mem::take(&mut s.sparse);
                s.solid = clip::union(&[std::mem::take(&mut s.solid), sparse].concat());
            }
        }
    }
    if o.gradual_steps > 0 && o.gradual_step_height > 0.0 {
        gradual(surfaces, specs, p);
    }
    if let Some(max_h) = o.combine_max_height {
        combine(surfaces, specs, max_h, p);
    }
}

fn layer_sparse(layer: &[IslandSurfaces]) -> Vec<ExPolygon> {
    clip::union(&layer.iter().flat_map(|s| s.sparse.iter().cloned()).collect::<Vec<_>>())
}

/// Wypełnienie stopniowane (jak w Curze): pełna gęstość do `gradual_step_height` pod górną
/// powierzchnią (końcem rzadkiego wypełnienia od góry), niżej co stopień o połowę mniej –
/// najrzadsze (gęstość / 2^kroki) najgłębiej.
fn gradual(surfaces: &mut [Vec<IslandSurfaces>], specs: &[LayerSpec], p: &Params) {
    let n = surfaces.len();
    let steps = p.infill_opts.gradual_steps;
    let step_h = p.infill_opts.gradual_step_height;
    let s = scaled(spacing(p.infill_width, p.layer_height));
    let sparse: Vec<Vec<ExPolygon>> = surfaces.par_iter().map(|l| layer_sparse(l)).collect();
    surfaces.par_iter_mut().enumerate().for_each(|(li, layer)| {
        if sparse[li].is_empty() {
            return;
        }
        // deep[k-1]: część rzadkiego obszaru, nad którą przez k stopni jest dalej rzadkie wypełnienie.
        let mut deep: Vec<Vec<ExPolygon>> = Vec::with_capacity(steps);
        let mut acc = sparse[li].clone();
        let mut j = li + 1;
        for k in 1..=steps {
            let reach = specs[li].z + k as f64 * step_h + 1e-6;
            while !acc.is_empty() && (j == li + 1 || (j < n && specs[j].z <= reach)) {
                acc = if j < n { clip::intersection(&acc, &sparse[j]) } else { Vec::new() };
                j += 1;
            }
            deep.push(acc.clone());
        }
        if deep[0].is_empty() {
            return;
        }
        for surf in layer.iter_mut() {
            if surf.sparse.is_empty() {
                continue;
            }
            let mut levels: Vec<Vec<ExPolygon>> = Vec::with_capacity(steps + 1);
            let mut rest = surf.sparse.clone();
            for d in &deep {
                let deeper = clip::intersection(&rest, d);
                levels.push(clip::difference(&rest, &deeper));
                rest = deeper;
            }
            levels.push(rest);
            // Paski rzadszych stopni węższe niż linia dołączamy do gęstszego.
            for k in (1..levels.len()).rev() {
                let kept = clip::opening(&levels[k], s);
                let thin = clip::difference(&levels[k], &kept);
                if !thin.is_empty() {
                    levels[k - 1] = clip::union(&[std::mem::take(&mut levels[k - 1]), thin].concat());
                }
                levels[k] = kept;
            }
            if levels.iter().skip(1).any(|l| !l.is_empty()) {
                surf.density_levels = levels;
            }
        }
    });
}

/// Łączenie wypełnienia: kolejne warstwy grupowane, póki suma ich wysokości nie przekracza
/// `max_h`; część rzadkiego obszaru wspólna dla całej grupy jest drukowana raz, w najwyższej
/// warstwie grupy, linią o wysokości całej grupy. Reszta – w każdej warstwie osobno.
fn combine(surfaces: &mut [Vec<IslandSurfaces>], specs: &[LayerSpec], max_h: f64, p: &Params) {
    let n = surfaces.len();
    let s = scaled(spacing(p.infill_width, p.layer_height));
    // Grupy od drugiej warstwy (pierwsza i tak jest pełna).
    let mut groups: Vec<std::ops::Range<usize>> = Vec::new();
    let mut start = 1;
    let mut sum = 0.0;
    for (li, spec) in specs.iter().enumerate().skip(1) {
        if li > start && sum + spec.height > max_h + 1e-6 {
            groups.push(start..li);
            start = li;
            sum = 0.0;
        }
        sum += spec.height;
    }
    if start < n {
        groups.push(start..n);
    }
    for (gi, g) in groups.into_iter().enumerate() {
        if g.len() < 2 {
            continue;
        }
        let mut common = layer_sparse(&surfaces[g.start]);
        for li in g.clone().skip(1) {
            if common.is_empty() {
                break;
            }
            common = clip::intersection(&common, &layer_sparse(&surfaces[li]));
        }
        let common = clip::opening(&common, s / 2);
        if common.is_empty() {
            continue;
        }
        let height: f64 = g.clone().map(|li| specs[li].height).sum();
        let top = g.end - 1;
        for li in g {
            for surf in surfaces[li].iter_mut() {
                if surf.sparse.is_empty() {
                    continue;
                }
                if li == top {
                    surf.combined = clip::intersection(&surf.sparse, &common);
                    if !surf.combined.is_empty() {
                        surf.combined_height = height;
                        surf.combined_group = gi;
                    }
                }
                surf.sparse = clip::difference(&surf.sparse, &common);
            }
        }
    }
}

/// Odstęp osi linii w jednostkach całkowitych.
pub fn scaled_spacing(w: f64, h: f64) -> Coord {
    scaled(spacing(w, h))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::params::*;
    use crate::slice::LayerSpec;
    use core_geom::Point;

    pub fn params() -> Params {
        Params {
            layer_height: 0.2,
            first_layer_height: 0.2,
            first_layer_width: 0.5,
            outer_wall_width: 0.45,
            inner_wall_width: 0.45,
            infill_width: 0.45,
            solid_width: 0.45,
            top_width: 0.45,
            wall_loops: 2,
            wall_sequence: WallSequence::InnerOuter,
            top_layers: 3,
            bottom_layers: 3,
            sparse_density: 0.15,
            sparse_pattern: crate::params::SparsePattern::Grid,
            top_pattern: SolidPattern::Lines,
            bottom_pattern: SolidPattern::Lines,
            infill_angle: 45.0,
            infill_overlap: 0.15,
            infill_anchor: (400.0, true),
            infill_anchor_max: (20.0, false),
            seam: Seam::Aligned,
            resolution: 0.0125,
            elephant_foot: 0.0,
            polyhole: None,
            shrink_xy: 1.0,
            shrink_z: 1.0,
            contour_comp: 0.0,
            hole_comp: 0.0,
            roof_raise: 0.0,
            skirt_loops: 1,
            skirt_distance: 3.0,
            brim: Brim::None,
            brim_width: 0.0,
            adhesion: Default::default(),
            bed_x: 220.0,
            bed_y: 220.0,
            bed_center_origin: false,
            bed_circle: false,
            bed_exclude: Vec::new(),
            wrapping_exclude: Vec::new(),
            max_height: 250.0,
            support: None,
            bridge: BridgeParams::default(),
            brick_layers: false,
            spiral: false,
            adaptive: None,
            horizontal_hole_layers: false,
            travel: Default::default(),
            gcode: Default::default(),
            thin_walls: true,
            gap_fill: true,
            ironing: None,
            extruders: 1,
            tools: Default::default(),
            tower: None,
            purge: Default::default(),
            flush_into: Default::default(),
            interlock: None,
            mmu: Default::default(),
            infill_opts: Default::default(),
            walls_ext: Default::default(),
            details: Default::default(),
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

    fn centered(size: f64, c: f64) -> ExPolygon {
        let (a, b) = (c - size / 2.0, c + size / 2.0);
        ExPolygon {
            contour: Polygon::new(vec![
                Point::from_mm(a, a),
                Point::from_mm(b, a),
                Point::from_mm(b, b),
                Point::from_mm(a, b),
            ]),
            holes: vec![],
        }
    }

    fn opts(o: InfillOpts) -> Params {
        Params { infill_opts: o, ..params() }
    }

    /// Ścięta piramida: każda warstwa o 0,15 mm węższa z każdej strony.
    fn sloped(p: &Params) -> Vec<Vec<IslandWalls>> {
        (0..30).map(|i| vec![make_walls(&centered(30.0 - 0.3 * i as f64, 20.0), p, 0.2, i == 0, false)]).collect()
    }

    #[test]
    fn vertical_shells_add_solid_on_slopes() {
        let on = opts(InfillOpts { ensure_vertical_shells: true, ..Default::default() });
        let off = opts(InfillOpts::default());
        let s_on = classify(&sloped(&on), &on);
        let s_off = classify(&sloped(&off), &off);
        for li in 8..20 {
            // Bez opcji: obwody wyższych warstw nie zasłaniają wnętrza – całe wnętrze rzadkie.
            assert!(s_off[li][0].solid.is_empty(), "warstwa {li}: {}", clip::area_mm2(&s_off[li][0].solid));
            // Z opcją: pełny pas przy krawędzi, co najmniej na szerokość linii.
            let band = clip::area_mm2(&s_on[li][0].solid);
            let perimeter = 4.0 * (30.0 - 0.3 * li as f64 - 1.8);
            assert!(band / perimeter > 0.4, "warstwa {li}: pas {:.3} mm", band / perimeter);
            assert!(!s_on[li][0].sparse.is_empty());
        }
        // Pionowe ściany (kostka): bez zmian względem wyłączonej opcji.
        let cube: Vec<Vec<IslandWalls>> =
            (0..12).map(|i| vec![make_walls(&square(20.0), &on, 0.2, i == 0, false)]).collect();
        let a = classify(&cube, &on);
        let b = classify(&cube, &off);
        for li in 4..8 {
            let d = clip::area_mm2(&a[li][0].sparse) - clip::area_mm2(&b[li][0].sparse);
            assert!(d.abs() < 2.0, "warstwa {li}: różnica {d}");
        }
    }

    #[test]
    fn first_layer_footprint_makes_no_solid_band_above() {
        // Pierwsza warstwa: szersze linie i kompensacja stopy słonia (0,4 mm) – mniejszy obszar
        // wypełnienia, ale to nie skos modelu: warstwy nad powłoką dolną bez pełnego pasa.
        let p =
            Params { elephant_foot: 0.4, ..opts(InfillOpts { ensure_vertical_shells: true, ..Default::default() }) };
        let walls: Vec<Vec<IslandWalls>> = (0..12)
            .map(|i| {
                let isl = if i == 0 { centered(20.0 - 0.8, 10.0) } else { square(20.0) };
                vec![make_walls(&isl, &p, 0.2, i == 0, false)]
            })
            .collect();
        let s = classify(&walls, &p);
        let reference = clip::area_mm2(&s[6][0].sparse);
        for (li, l) in s.iter().enumerate().take(6).skip(p.bottom_layers) {
            let solid = clip::area_mm2(&l[0].solid) + clip::area_mm2(&l[0].internal_bridge);
            assert!(solid < 0.5, "warstwa {li}: pełne {solid:.2} mm²");
            assert!((clip::area_mm2(&l[0].sparse) - reference).abs() < 0.5, "warstwa {li}");
        }
    }

    #[test]
    fn small_sparse_regions_become_solid() {
        let layer = |p: &Params, i: usize| {
            vec![
                make_walls(&square(20.0), p, 0.2, i == 0, false),
                make_walls(&centered(4.0, 40.0), p, 0.2, i == 0, false),
            ]
        };
        let thr = opts(InfillOpts { solid_threshold_area: 15.0, ..Default::default() });
        let none = opts(InfillOpts::default());
        let a = classify(&(0..12).map(|i| layer(&thr, i)).collect::<Vec<_>>(), &thr);
        let b = classify(&(0..12).map(|i| layer(&none, i)).collect::<Vec<_>>(), &none);
        // Kolumna 4×4 mm: wnętrze ~5 mm² < 15 mm² – pełne; duża kostka bez zmian.
        assert!(!b[6][1].sparse.is_empty());
        assert!(a[6][1].sparse.is_empty());
        let area = clip::area_mm2(&a[6][1].solid);
        assert!((area - clip::area_mm2(&b[6][1].sparse)).abs() < 1e-6 && area > 3.0);
        assert!((clip::area_mm2(&a[6][0].sparse) - clip::area_mm2(&b[6][0].sparse)).abs() < 1e-6);
    }

    /// Ścięty ostrosłup o lekko pochylonych ścianach: obrys cofa się o `step` mm na warstwę.
    fn drafted(p: &Params, n: usize, step: f64) -> Vec<Vec<IslandWalls>> {
        (0..n).map(|i| vec![make_walls(&centered(30.0 - 2.0 * step * i as f64, 20.0), p, 0.2, i == 0, false)]).collect()
    }

    #[test]
    fn nearly_vertical_walls_get_no_solid_slivers() {
        // 0,045 mm na warstwę × 5 warstw górnych = pas ~0,22 mm (< 0,65 linii): obwody go pokrywają,
        // a jako pełne wypełnienie dawałby zygzak z odcinków krótszych niż milimetr.
        let on = Params { top_layers: 5, ..opts(InfillOpts { ensure_vertical_shells: true, ..Default::default() }) };
        let s = classify(&drafted(&on, 40, 0.045), &on);
        for (li, l) in s.iter().enumerate().take(30).skip(8) {
            let solid = clip::area_mm2(&l[0].solid) + clip::area_mm2(&l[0].internal_bridge);
            assert!(solid < 0.5, "warstwa {li}: pełne {solid:.3} mm²");
        }
        // Wyraźny skos (0,15 mm na warstwę): pas zostaje.
        let s = classify(&drafted(&on, 40, 0.15), &on);
        for (li, l) in s.iter().enumerate().take(30).skip(8) {
            assert!(clip::area_mm2(&l[0].solid) > 10.0, "warstwa {li}");
        }
    }

    /// Obszar, który według powłok poziomych musi być pełny: wnętrze warstwy, nad którym
    /// w `up` warstwach lub pod którym w `down` warstwach brakuje modelu.
    fn must_be_solid(walls: &[Vec<IslandWalls>], li: usize, up: usize, down: usize) -> Vec<ExPolygon> {
        let n = walls.len();
        let fill: Vec<ExPolygon> = walls[li].iter().flat_map(|w| w.fill_area.clone()).collect();
        let mut covered = fill.clone();
        for j in (li + 1..=li + up).map(Some).chain((1..=down).map(|k| li.checked_sub(k))) {
            let isl: Vec<ExPolygon> = match j {
                Some(j) if j < n => walls[j].iter().map(|w| w.island.clone()).collect(),
                _ => Vec::new(),
            };
            covered = clip::intersection(&covered, &isl);
        }
        clip::difference(&fill, &covered)
    }

    #[test]
    fn top_and_bottom_shells_stay_closed() {
        // Ostrosłup schodkowy i kostka: wszystko w zasięgu powłok poziomych jest pełne
        // (górna, pełna, most) – żadna dziura z rzadkim wypełnieniem.
        for (step, n) in [(0.045, 40), (0.15, 40), (0.6, 20)] {
            let p = Params { top_layers: 5, ..opts(InfillOpts { ensure_vertical_shells: true, ..Default::default() }) };
            let walls = drafted(&p, n, step);
            let s = classify(&walls, &p);
            for (li, l) in s.iter().enumerate() {
                let need = must_be_solid(&walls, li, p.top_layers, p.bottom_layers);
                let holes = clip::area_mm2(&clip::intersection(&need, &l[0].sparse));
                assert!(holes < 1e-3, "krok {step}, warstwa {li}: rzadkie w powłoce {holes:.4} mm²");
                let solid: Vec<ExPolygon> =
                    [l[0].solid.clone(), l[0].top.clone(), l[0].bridge.clone(), l[0].internal_bridge.clone()].concat();
                let missing = clip::area_mm2(&clip::difference(&need, &solid));
                assert!(missing < 1e-3, "krok {step}, warstwa {li}: niepełne {missing:.4} mm²");
            }
        }
    }

    #[test]
    fn shell_thickness_adds_layers_when_layers_are_thin() {
        let count_solid = |p: &Params, h: f64| -> (usize, usize) {
            let (s, _) = cube_layers_classified(p, 60, h);
            let solid = |li: usize| s[li][0].sparse.is_empty();
            let top = (0..60).rev().take_while(|&li| solid(li)).count();
            let bottom = (0..60).take_while(|&li| solid(li)).count();
            (top, bottom)
        };
        let p = Params { top_layers: 3, bottom_layers: 3, ..params() };
        assert_eq!(count_solid(&p, 0.1), (3, 3));
        let thick = opts(InfillOpts { top_shell_thickness: 0.8, bottom_shell_thickness: 0.5, ..Default::default() });
        let thick = Params { top_layers: 3, bottom_layers: 3, ..thick };
        // 0,1 mm: 8 warstw u góry (0,8 mm), 5 u dołu (0,5 mm).
        assert_eq!(count_solid(&thick, 0.1), (8, 5));
        // 0,3 mm: liczba warstw wystarcza (0,9 mm ≥ 0,8 mm) – bez zmian.
        assert_eq!(count_solid(&thick, 0.3), (3, 3));
        // Jak w Orce: sama grubość (bez liczby warstw) też daje powłoki.
        let only = Params { top_layers: 0, bottom_layers: 0, ..thick };
        assert_eq!(count_solid(&only, 0.1), (8, 5));
    }

    #[test]
    fn internal_bridge_only_over_wide_areas() {
        let p = opts(InfillOpts { ensure_vertical_shells: true, ..Default::default() });
        // Kostka: pierwsza pełna warstwa pod górą leży na rzadkim wypełnieniu – most wewnętrzny.
        let (s, _) = cube_layers_classified(&p, 30, 0.2);
        let with_bridge: Vec<usize> = (0..30).filter(|&li| !s[li][0].internal_bridge.is_empty()).collect();
        assert_eq!(with_bridge, vec![27]);
        assert!(clip::area_mm2(&s[27][0].internal_bridge) > 200.0);
        // Dach o łagodnym spadku: granica powłoki przesuwa się co warstwę o ~0,6 mm – wąski pas
        // nad rzadkim wypełnieniem, oparty z boku na pełnym; to nie most.
        let walls: Vec<Vec<IslandWalls>> = (0..40)
            .map(|i| {
                let size = if i < 15 { 30.0 } else { 30.0 - 1.2 * (i - 15) as f64 };
                vec![make_walls(&centered(size, 20.0), &p, 0.2, i == 0, false)]
            })
            .collect();
        let s = classify(&walls, &p);
        let rings = (16..34).filter(|&li| !s[li][0].internal_bridge.is_empty()).count();
        assert!(rings <= 1, "mosty wewnętrzne na {rings} warstwach dachu");
    }

    fn cube_layers(p: &Params, n: usize, h: f64) -> (Vec<Vec<IslandSurfaces>>, Vec<LayerSpec>) {
        let walls: Vec<Vec<IslandWalls>> =
            (0..n).map(|i| vec![make_walls(&square(20.0), p, h, i == 0, false)]).collect();
        let specs =
            (0..n).map(|i| LayerSpec { z: (i + 1) as f64 * h, height: h, slice_z: (i as f64 + 0.5) * h }).collect();
        (classify(&walls, p), specs)
    }

    fn cube_layers_classified(p: &Params, n: usize, h: f64) -> (Vec<Vec<IslandSurfaces>>, Vec<LayerSpec>) {
        let walls: Vec<Vec<IslandWalls>> =
            (0..n).map(|i| vec![make_walls(&square(20.0), p, h, i == 0, false)]).collect();
        let specs: Vec<LayerSpec> =
            (0..n).map(|i| LayerSpec { z: (i + 1) as f64 * h, height: h, slice_z: (i as f64 + 0.5) * h }).collect();
        (classify_layers(&walls, &specs, p), specs)
    }

    #[test]
    fn gradual_infill_densest_near_top() {
        let p = opts(InfillOpts { gradual_steps: 2, gradual_step_height: 1.0, ..Default::default() });
        let (mut s, specs) = cube_layers(&p, 40, 0.2);
        refine_infill(&mut s, &specs, &p);
        // Pełne powłoki górne: warstwy 37–39; rzadkie do 36.
        let level = |li: usize| -> usize {
            let l = &s[li][0].density_levels;
            if l.is_empty() {
                return 0;
            }
            (0..l.len()).find(|&k| !l[k].is_empty() && clip::area_mm2(&l[k]) > 100.0).unwrap()
        };
        assert_eq!(level(36), 0);
        assert_eq!(level(33), 0, "do 1 mm pod górą pełna gęstość");
        assert_eq!(level(30), 1);
        assert_eq!(level(10), 2, "najgłębiej gęstość / 4");
        // Stopnie dzielą cały obszar rzadki.
        let total: f64 = s[10][0].density_levels.iter().map(|l| clip::area_mm2(l)).sum();
        assert!((total - clip::area_mm2(&s[10][0].sparse)).abs() < 1.0);
    }

    #[test]
    fn combined_infill_every_nth_layer() {
        let p = opts(InfillOpts { combine_max_height: Some(0.3), ..Default::default() });
        let (plain, _) = cube_layers(&p, 30, 0.1);
        let (mut s, specs) = cube_layers(&p, 30, 0.1);
        refine_infill(&mut s, &specs, &p);
        // Grupy po 3 warstwy od warstwy 1: 1–3, 4–6, … – łączone w ostatniej warstwie grupy.
        for li in 4..=24 {
            let surf = &s[li][0];
            let base = clip::area_mm2(&plain[li][0].sparse);
            if li % 3 == 0 {
                assert!((surf.combined_height - 0.3).abs() < 1e-9, "warstwa {li}");
                assert!((clip::area_mm2(&surf.combined) - base).abs() < 0.02 * base, "warstwa {li}");
            } else {
                assert!(surf.combined.is_empty(), "warstwa {li}");
            }
            assert!(clip::area_mm2(&surf.sparse) < 0.02 * base, "warstwa {li}: zostało rzadkie");
        }
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> ExPolygon {
        ExPolygon {
            contour: Polygon::new(vec![
                Point::from_mm(x0, y0),
                Point::from_mm(x1, y0),
                Point::from_mm(x1, y1),
                Point::from_mm(x0, y1),
            ]),
            holes: vec![],
        }
    }

    fn with_hole(outer: ExPolygon, hole: ExPolygon) -> ExPolygon {
        let mut h = hole.contour;
        h.reverse();
        ExPolygon { contour: outer.contour, holes: vec![h] }
    }

    #[test]
    fn extra_bridge_layer_over_external_bridges() {
        // Dwa słupki (5 warstw), nad nimi płyta: warstwa 5 to most zewnętrzny.
        let layers = |p: &Params| -> Vec<Vec<IslandSurfaces>> {
            let walls: Vec<Vec<IslandWalls>> = (0..14)
                .map(|i| {
                    if i < 5 {
                        vec![
                            make_walls(&rect(0.0, 0.0, 4.0, 20.0), p, 0.2, i == 0, false),
                            make_walls(&rect(26.0, 0.0, 30.0, 20.0), p, 0.2, i == 0, false),
                        ]
                    } else {
                        vec![make_walls(&rect(0.0, 0.0, 30.0, 20.0), p, 0.2, false, false)]
                    }
                })
                .collect();
            let mut s = classify(&walls, p);
            extra_bridge_layers(&mut s, p);
            s
        };
        let base = params();
        let off = layers(&base);
        assert!(clip::area_mm2(&off[5][0].bridge) > 200.0);
        assert!(off[6][0].bridge.is_empty());
        let mut p = params();
        p.details.extra_bridge = ExtraBridge { external: true, internal: false };
        let on = layers(&p);
        let second = clip::area_mm2(&on[6][0].bridge);
        assert!(second > 200.0, "druga warstwa mostu: {second:.1} mm²");
        // Tylko jedna dodatkowa warstwa.
        assert!(on[7][0].bridge.is_empty());
        assert!(clip::intersection(&on[6][0].bridge, &on[6][0].sparse).is_empty());
    }

    #[test]
    fn extra_bridge_layer_over_internal_bridges() {
        let base = opts(InfillOpts { ensure_vertical_shells: true, ..Default::default() });
        let (mut off, _) = cube_layers_classified(&base, 30, 0.2);
        extra_bridge_layers(&mut off, &base);
        assert!(!off[27][0].internal_bridge.is_empty() && off[28][0].internal_bridge.is_empty());
        let mut p = base.clone();
        p.details.extra_bridge = ExtraBridge { external: false, internal: true };
        let (mut on, _) = cube_layers_classified(&p, 30, 0.2);
        extra_bridge_layers(&mut on, &p);
        // Druga warstwa osobno (własny kierunek); pierwsze mosty bez zmian.
        assert!(clip::area_mm2(&on[28][0].internal_bridge_second) > 200.0);
        assert!(on[28][0].internal_bridge.is_empty() && !on[28][0].internal_bridge_base.is_empty());
        assert!(on[27][0].internal_bridge_second.is_empty());
        assert!(
            (clip::area_mm2(&on[27][0].internal_bridge) - clip::area_mm2(&off[27][0].internal_bridge)).abs() < 1e-6
        );
        assert!(on[29][0].internal_bridge_second.is_empty());
    }

    #[test]
    fn counterbore_region_modes() {
        // Warstwa nad pogłębieniem: wyspa 20×20 z otworem 3×3, warstwa niżej z otworem 10×10.
        let island = with_hole(rect(0.0, 0.0, 20.0, 20.0), rect(8.5, 8.5, 11.5, 11.5));
        let below = vec![with_hole(rect(0.0, 0.0, 20.0, 20.0), rect(5.0, 5.0, 15.0, 15.0))];
        let mut p = params();
        assert!(counterbore_region(&island, &below, &p).is_none());
        p.details.counterbore = Counterbore::Partial;
        let partial = counterbore_region(&island, &below, &p).expect("most nad pogłębieniem");
        let a = clip::area_mm2(&partial);
        // Pierścień 100 − 9 = 91 mm² plus zakotwienie; otwór zostaje otwarty.
        assert!(a > 91.0 && a < 130.0, "{a}");
        assert!(clip::intersection(&partial, &[rect(9.0, 9.0, 11.0, 11.0)]).is_empty());
        p.details.counterbore = Counterbore::Sacrificial;
        let sacrificial = counterbore_region(&island, &below, &p).expect("warstwa do przewiercenia");
        // Otwór zamknięty.
        assert!(clip::area_mm2(&clip::intersection(&sacrificial, &[rect(9.0, 9.0, 11.0, 11.0)])) > 3.9);
        // Kołnierz wystający poza warstwę niżej (osobny nawis) zachowuje obwody.
        let flanged = with_hole(rect(0.0, 0.0, 30.0, 20.0), rect(8.5, 8.5, 11.5, 11.5));
        for mode in [Counterbore::Partial, Counterbore::Sacrificial] {
            p.details.counterbore = mode;
            let r = counterbore_region(&flanged, &below, &p).expect("pogłębienie");
            assert!(
                clip::intersection(&r, &[rect(22.0, 0.0, 30.0, 20.0)]).is_empty(),
                "{mode:?}: kołnierz bez obwodów"
            );
        }
        // Otwór podparty (ten sam pod spodem) – bez zmian.
        let same = vec![island.clone()];
        assert!(counterbore_region(&island, &same, &p).is_none());
    }
}
