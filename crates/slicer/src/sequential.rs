// SPDX-License-Identifier: AGPL-3.0-or-later
//! Druk po obiekcie (`print_sequence = by_object`, PrusaSlicer `complete_objects`): każdy obiekt
//! cięty osobno, z własnymi warstwami (pierwsza warstwa, skirt, brim, tratwa, podpory) i drukowany
//! w całości przed następnym.
//!
//! Kontrola kolizji jak OrcaSlicer (`Print::sequential_print_clearance_valid`):
//! - otoczki wypukłe obiektów – poszerzone o brim i tratwę obiektu (Orca bierze sam model) –
//!   powiększone o połowę promienia głowicy
//!   (`extruder_clearance_radius`) i odstęp skirtu obiektu nie mogą na siebie zachodzić; gdy
//!   wszystkie obiekty są niższe niż dysza (`nozzle_height`), wystarczy odstęp czubka dyszy;
//! - obiekt wyższy niż odległość dyszy od pokrywy (`extruder_clearance_height_to_lid`) musi być
//!   drukowany ostatni; obiekt wyższy niż odległość od prowadnicy osi X
//!   (`extruder_clearance_height_to_rod`) – po wszystkich obiektach, nad którymi przesuwa się
//!   prowadnica, kiedy jest drukowany (zakresy Y się pokrywają). Kolejność to lista obiektów,
//!   zmieniana tylko wtedy, gdy wymaga tego ta reguła (jak w Orce, z ostrzeżeniem);
//! - wysokość: tylko ostatni obiekt może sięgać do wysokości drukarki, pozostałe – do pokrywy,
//!   a gdy prowadnica przejeżdża nad późniejszym obiektem – do prowadnicy.

use crate::params::{Brim, Params, spacing};
use config::ResolvedConfig;
use core_geom::clip::{self, Join};
use core_geom::{ExPolygon, Point, Polygon, convex_hull, scaled, unscaled};
use mesh::TriangleMesh;

/// Średnica czubka dyszy przy obiektach niższych niż dysza (Orca `MAX_OUTER_NOZZLE_DIAMETER`).
const NOZZLE_TIP: f64 = 4.0;

/// Wymiary głowicy i ustawienia skirtu potrzebne do kontroli kolizji.
#[derive(Debug, Clone, PartialEq)]
pub struct Clearance {
    /// Promień głowicy wokół dyszy [mm] (`extruder_clearance_radius`).
    pub radius: f64,
    /// Odległość czubka dyszy od prowadnicy osi X [mm] (`extruder_clearance_height_to_rod`).
    pub height_to_rod: f64,
    /// Odległość czubka dyszy od pokrywy / karetki [mm] (`extruder_clearance_height_to_lid`).
    pub height_to_lid: f64,
    /// Odległość pozioma dyszy od dalszej krawędzi prowadnicy [mm] (`extruder_clearance_dist_to_rod`).
    pub dist_to_rod: f64,
    /// Wysokość czubka dyszy [mm] (`nozzle_height`).
    pub nozzle_height: f64,
    /// Wysokość druku drukarki [mm] (`max_print_height`).
    pub printable_height: f64,
    /// Skirt wokół każdego obiektu (`skirt_type = perobject`).
    pub skirt_per_object: bool,
    pub skirt_loops: usize,
    pub skirt_distance: f64,
    pub skirt_height: usize,
    pub draft_shield: bool,
    /// Szerokość i odstęp linii skirtu (pierwsza warstwa) [mm].
    pub skirt_width: f64,
    pub skirt_spacing: f64,
    /// Największa wysokość warstwy [mm] (do wysokości skirtu).
    pub max_layer_height: f64,
    /// Grubość tratwy z odstępem: obiekty stoją tyle nad stołem [mm].
    pub raft_lift: f64,
}

impl Clearance {
    /// Ustawienia druku po obiekcie; `None` przy druku warstwami.
    pub fn from_config(cfg: &ResolvedConfig) -> Option<Clearance> {
        let seq = cfg.get("print_sequence").and_then(|v| v.as_str().map(|s| s == "by_object")).unwrap_or(false);
        if !seq {
            return None;
        }
        Some(Clearance::from_params(cfg, &Params::from_config(cfg)))
    }

    fn from_params(cfg: &ResolvedConfig, p: &Params) -> Clearance {
        let f = |k: &str, default: f64| cfg.f64(k).unwrap_or(default).max(0.0);
        let nozzle = Some(f("nozzle_diameter", 0.4)).filter(|d| *d > 0.0).unwrap_or(0.4);
        let max_layer = Some(f("max_layer_height", 0.0)).filter(|h| *h > 0.0).unwrap_or(0.75 * nozzle);
        let raft = p.adhesion.raft;
        Clearance {
            radius: f("extruder_clearance_radius", 40.0),
            height_to_rod: f("extruder_clearance_height_to_rod", 40.0),
            height_to_lid: f("extruder_clearance_height_to_lid", 120.0),
            dist_to_rod: f("extruder_clearance_dist_to_rod", 40.0),
            nozzle_height: f("nozzle_height", 2.5),
            printable_height: p.max_height,
            skirt_per_object: p.adhesion.skirt_per_object,
            skirt_loops: p.skirt_loops,
            skirt_distance: p.skirt_distance.max(0.0),
            skirt_height: p.adhesion.skirt_height.max(1),
            draft_shield: p.adhesion.draft_shield,
            skirt_width: p.first_layer_width,
            skirt_spacing: spacing(p.first_layer_width, p.first_layer_height),
            max_layer_height: max_layer,
            raft_lift: raft.map_or(0.0, |r| r.heights(p.first_layer_height).iter().sum::<f64>() + r.contact_distance),
        }
    }

    /// Skirt (albo osłona) sięga prowadnicy – prowadnica może wtedy zahaczyć cały obrys obiektu.
    fn skirt_reaches_rod(&self) -> bool {
        self.draft_shield
            || (self.skirt_loops > 0 && self.skirt_height as f64 * self.max_layer_height > self.height_to_rod)
    }

    /// Odstęp skirtu obiektu doliczany do odstępu obiektów [mm] (Orca `Print::object_skirt_offset`).
    fn skirt_offset(&self, all_short: bool) -> f64 {
        if !self.skirt_per_object || self.skirt_loops == 0 {
            return 0.0;
        }
        let width = self.skirt_width + (self.skirt_loops - 1) as f64 * self.skirt_spacing;
        // Tratwa jest już w obrysie obiektu (`margin`) – skirt leży za nią.
        let border = self.skirt_distance + width;
        if all_short {
            // Same skirty nie mogą na siebie zachodzić – niskie obiekty nie zderzą się z głowicą.
            border * 2.0
        } else if self.draft_shield || self.skirt_height as f64 * self.max_layer_height > self.nozzle_height {
            // Osłona albo skirt wyższy niż dysza – nie może go zahaczyć głowica.
            self.skirt_distance + self.skirt_width * 0.75
        } else if border > self.radius / 2.0 {
            (border / 2.0).max(border - self.radius / 2.0)
        } else {
            border / 2.0
        }
    }
}

/// O ile pierwsza warstwa obiektu wystaje poza jego model [mm]: brim zewnętrzny (z odstępem)
/// albo tratwa (z poszerzeniem pierwszej warstwy) – według ustawień obiektu.
pub fn margin(p: &Params) -> f64 {
    match p.adhesion.raft {
        Some(r) => (r.expansion + if r.layers > 1 { r.first_layer_expansion } else { 0.0 }).max(0.0),
        None if matches!(p.brim, Brim::Outer | Brim::Both | Brim::Ears) => {
            (p.brim_width + p.adhesion.brim_gap).max(0.0)
        }
        None => 0.0,
    }
}

/// Obiekt płyty do kontroli kolizji.
#[derive(Debug, Clone)]
pub struct Item {
    pub name: String,
    /// Otoczka wypukła rzutu obiektu na stół.
    hull: Polygon,
    /// Wysokość wierzchu nad stołem (z tratwą) [mm].
    pub height: f64,
    /// Zakres Y [mm] części obiektu nad prowadnicą (`None` – obiekt jej nie sięga).
    above_rod: Option<(f64, f64)>,
}

impl Item {
    /// Obiekt z siatki we współrzędnych drukarki (stoi na stole albo na tratwie `c.raft_lift`);
    /// `margin` – brim albo tratwa wokół modelu [mm] (patrz [`margin`]).
    pub fn new(name: &str, mesh: &TriangleMesh, c: &Clearance, margin: f64) -> Item {
        let mut hull = convex_hull(mesh.vertices.iter().map(|v| Point::from_mm(v.x, v.y)));
        if margin > 0.0 && hull.points.len() >= 3 {
            let grown =
                clip::offset(&[ExPolygon { contour: hull.clone(), holes: Vec::new() }], scaled(margin), Join::Round);
            hull = convex_hull(grown.iter().flat_map(|e| e.contour.points.iter().copied()));
        }
        let z0 = mesh.bounding_box().map_or(0.0, |b| b.min.z);
        let height = mesh.bounding_box().map_or(0.0, |b| b.max.z - z0) + c.raft_lift;
        // Jak Orca: trójkąt z wierzchołkiem nad prowadnicą wnosi wszystkie trzy wierzchołki.
        let rod_z = c.height_to_rod - c.raft_lift;
        let above_rod = (height > c.height_to_rod)
            .then(|| {
                let mut range: Option<(f64, f64)> = None;
                for t in &mesh.triangles {
                    let v = t.map(|i| mesh.vertices[i as usize]);
                    if v.iter().all(|p| p.z - z0 <= rod_z) {
                        continue;
                    }
                    for p in v {
                        let r = range.get_or_insert((p.y, p.y));
                        r.0 = r.0.min(p.y);
                        r.1 = r.1.max(p.y);
                    }
                }
                range
            })
            .flatten();
        Item { name: name.to_string(), hull, height, above_rod }
    }
}

/// Wynik kontroli: kolejność druku (indeksy w liście obiektów), błędy kolizji i ostrzeżenia.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub order: Vec<usize>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// Obiekt po powiększeniu o odstęp głowicy.
struct Footprint {
    inflated: Vec<ExPolygon>,
    /// Zakres Y obrysu powiększonego [mm].
    y: (f64, f64),
    /// Zakres Y, w którym prowadnica może zahaczyć obiekt, gdy drukowany jest późniejszy [mm].
    rod: (f64, f64),
}

fn overlap(a: (f64, f64), b: (f64, f64)) -> bool {
    a.1.min(b.1) - a.0.max(b.0) > 0.0
}

/// Kolejność druku i kolizje obiektów (w kolejności listy obiektów).
pub fn plan(items: &[Item], c: &Clearance) -> Plan {
    let n = items.len();
    let mut out = Plan::default();
    let all_short = items.iter().all(|it| it.height < c.nozzle_height);
    let skirt = c.skirt_offset(all_short);
    // Lekko mniejszy odstęp (0,1 mm): obiekty ułożone dokładnie w odstępie głowicy przechodzą.
    let dist = if all_short { NOZZLE_TIP.max(skirt) / 2.0 - 0.1 } else { 0.5 * c.radius + skirt - 0.1 };
    let grow = 0.5 * c.radius + skirt;
    let mut feet: Vec<Footprint> = Vec::with_capacity(n);
    for it in items {
        let base = ExPolygon { contour: it.hull.clone(), holes: Vec::new() };
        let inflated = if it.hull.points.len() >= 3 {
            clip::offset(&[base], scaled(dist.max(0.0)), Join::Round)
        } else {
            Vec::new()
        };
        if feet.iter().any(|f| !clip::intersection(&f.inflated, &inflated).is_empty()) {
            out.errors.push(i18n::tr!(
                "{name} is too close to other objects – the print head (clearance radius {r} mm) would hit them when printing object by object",
                name = it.name,
                r = format!("{:.0}", c.radius)
            ));
        }
        let ys = inflated.iter().flat_map(|e| &e.contour.points).map(|p| unscaled(p.y));
        let y = ys.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
        let y = if y.0 <= y.1 { y } else { (0.0, 0.0) };
        // Obrys obiektu bez odstępu głowicy (jak Orca: prostokąt powiększony z powrotem pomniejszony).
        let foot = (y.0 + grow, y.1 - grow);
        let rod = match it.above_rod {
            Some((y0, y1)) if !c.skirt_reaches_rod() => {
                // Prowadnica sięga `dist_to_rod` od dyszy, a obrys innego obiektu jest powiększony
                // tylko o połowę promienia – zakres poszerzony o różnicę (nie dalej niż obrys).
                let extra = (c.dist_to_rod - 0.5 * c.radius).max(0.0);
                ((y0 + 0.1 - extra).max(foot.0), (y1 - 0.1 + extra).min(foot.1))
            }
            _ => foot,
        };
        feet.push(Footprint { inflated, y, rod });
    }

    // Kolejność: obiekt sięgający prowadnicy po wszystkich, nad którymi przejeżdża prowadnica
    // w czasie jego druku; obiekt wyższy niż pokrywa – ostatni. Bez rozwiązania – kolejność listy.
    let overlaps_in_y = |a: usize, b: usize| items[a].above_rod.is_some() && overlap(feet[a].rod, feet[b].y);
    let must_be_last: Vec<usize> = (0..n).filter(|&i| items[i].height > c.height_to_lid).collect();
    let mut solved: Option<Vec<usize>> = None;
    if must_be_last.len() <= 1 {
        let last = must_be_last.first().copied();
        let mut after: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut indegree = vec![0usize; n];
        let mut feasible = true;
        'outer: for a in 0..n {
            if Some(a) == last || items[a].above_rod.is_none() {
                continue;
            }
            for b in (0..n).filter(|&b| b != a && overlaps_in_y(a, b)) {
                if Some(b) == last {
                    feasible = false;
                    break 'outer;
                }
                after[b].push(a);
                indegree[a] += 1;
            }
        }
        if feasible {
            let mut ready: Vec<usize> = (0..n).filter(|&i| Some(i) != last && indegree[i] == 0).collect();
            let mut order = Vec::with_capacity(n);
            while !ready.is_empty() {
                let cur = ready.remove(0);
                order.push(cur);
                for &next in &after[cur] {
                    indegree[next] -= 1;
                    if indegree[next] == 0 {
                        let at = ready.partition_point(|&r| r < next);
                        ready.insert(at, next);
                    }
                }
            }
            order.extend(last);
            if order.len() == n {
                solved = Some(order);
            }
        }
    }
    let order = solved.unwrap_or_else(|| (0..n).collect());
    for (k, &i) in order.iter().enumerate() {
        if k > i {
            out.warnings.push(i18n::tr!(
                "{name} is printed later than its place in the object list, to avoid a collision",
                name = items[i].name
            ));
        }
    }

    // Wysokości: ostatni – do wysokości drukarki, inne – do pokrywy, a gdy prowadnica przejeżdża
    // nad późniejszym obiektem – do prowadnicy.
    for (k, &i) in order.iter().enumerate() {
        let mut limit = if k + 1 == n { c.printable_height } else { c.height_to_lid };
        if order[k + 1..].iter().any(|&j| overlap(feet[i].rod, feet[j].y)) {
            limit = c.height_to_rod;
        }
        if limit < items[i].height - 1e-6 {
            out.errors.push(i18n::tr!(
                "{name} is too tall ({h} mm) to print object by object – only the last object may be taller than the extruder clearance height ({limit} mm)",
                name = items[i].name,
                h = format!("{:.1}", items[i].height),
                limit = format!("{:.1}", limit)
            ));
        }
    }
    out.order = order;
    out
}

/// Kontrola kolizji obiektów płyty (nazwa, siatka we współrzędnych drukarki, ustawienia
/// obiektu – `None` = płyty) przy druku po obiekcie; `None` przy druku warstwami.
pub fn check(objects: &[(&str, &TriangleMesh, Option<&ResolvedConfig>)], cfg: &ResolvedConfig) -> Option<Plan> {
    let c = Clearance::from_config(cfg)?;
    let plate = margin(&Params::from_config(cfg));
    let items: Vec<Item> = objects
        .iter()
        .filter(|(_, m, _)| !m.is_empty())
        .map(|(name, m, oc)| Item::new(name, m, &c, oc.map_or(plate, |oc| margin(&Params::from_config(oc)))))
        .collect();
    Some(plan(&items, &c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_geom::Vec3;

    fn clearance() -> Clearance {
        Clearance {
            radius: 40.0,
            height_to_rod: 30.0,
            height_to_lid: 100.0,
            dist_to_rod: 20.0,
            nozzle_height: 2.5,
            printable_height: 250.0,
            skirt_per_object: false,
            skirt_loops: 0,
            skirt_distance: 3.0,
            skirt_height: 1,
            draft_shield: false,
            skirt_width: 0.5,
            skirt_spacing: 0.45,
            max_layer_height: 0.3,
            raft_lift: 0.0,
        }
    }

    fn cube(name: &str, x: f64, y: f64, size: f64, h: f64, c: &Clearance) -> Item {
        let m = mesh::primitives::cuboid(Vec3::new(x - size / 2.0, y - size / 2.0, 0.0), Vec3::new(size, size, h));
        Item::new(name, &m, c, 0.0)
    }

    #[test]
    fn far_objects_keep_list_order() {
        let c = clearance();
        let items = [cube("A", 50.0, 50.0, 10.0, 10.0, &c), cube("B", 150.0, 50.0, 10.0, 10.0, &c)];
        let plan = plan(&items, &c);
        assert_eq!(plan.order, vec![0, 1]);
        assert!(plan.errors.is_empty() && plan.warnings.is_empty(), "{plan:?}");
    }

    #[test]
    fn close_objects_collide() {
        let c = clearance();
        // 30 mm między obrysami < promień 40 mm.
        let items = [cube("A", 50.0, 50.0, 10.0, 10.0, &c), cube("B", 90.0, 50.0, 10.0, 10.0, &c)];
        let plan = plan(&items, &c);
        assert_eq!(plan.errors.len(), 1);
        assert!(plan.errors[0].contains('B'), "{:?}", plan.errors);
        // Wszystkie niższe niż dysza – wystarczy odstęp czubka dyszy.
        let low = [cube("A", 50.0, 50.0, 10.0, 2.0, &c), cube("B", 90.0, 50.0, 10.0, 2.0, &c)];
        assert!(super::plan(&low, &c).errors.is_empty());
    }

    #[test]
    fn tall_object_is_moved_last_or_rejected() {
        let c = clearance();
        // Wysoki A (ponad prowadnicą) w tym samym pasie Y co B – drukowany po B.
        let items = [cube("A", 50.0, 50.0, 10.0, 50.0, &c), cube("B", 150.0, 50.0, 10.0, 10.0, &c)];
        let p = plan(&items, &c);
        assert_eq!(p.order, vec![1, 0]);
        assert!(p.errors.is_empty(), "{p:?}");
        assert_eq!(p.warnings.len(), 1);
        // Dwa wysokie obiekty w jednym pasie Y – jeden z nich nie może być ostatni.
        let items = [cube("A", 50.0, 50.0, 10.0, 50.0, &c), cube("B", 150.0, 50.0, 10.0, 50.0, &c)];
        let p = plan(&items, &c);
        assert_eq!(p.errors.len(), 1, "{p:?}");
        assert!(p.errors[0].contains("too tall"));
        // Różne pasy Y: prowadnica nie przejeżdża nad drugim – obu wolno do pokrywy.
        let items = [cube("A", 50.0, 50.0, 10.0, 50.0, &c), cube("B", 150.0, 150.0, 10.0, 50.0, &c)];
        assert!(plan(&items, &c).errors.is_empty());
        // Wyższy niż pokrywa – tylko jeden, ostatni.
        let items = [cube("A", 50.0, 50.0, 10.0, 120.0, &c), cube("B", 150.0, 150.0, 10.0, 10.0, &c)];
        assert_eq!(plan(&items, &c).order, vec![1, 0]);
        let items = [cube("A", 50.0, 50.0, 10.0, 120.0, &c), cube("B", 150.0, 150.0, 10.0, 120.0, &c)];
        assert!(!plan(&items, &c).errors.is_empty());
    }

    #[test]
    fn brim_and_raft_widen_the_footprint() {
        let c = clearance();
        let m = |x: f64| mesh::primitives::cuboid(Vec3::new(x - 5.0, 45.0, 0.0), Vec3::new(10.0, 10.0, 10.0));
        let (a, b) = (m(50.0), m(101.0));
        // 41 mm między modelami – bez brimu mieści się w promieniu 40 mm, z brimem 5 mm już nie.
        assert!(plan(&[Item::new("A", &a, &c, 0.0), Item::new("B", &b, &c, 0.0)], &c).errors.is_empty());
        let p = plan(&[Item::new("A", &a, &c, 5.0), Item::new("B", &b, &c, 0.0)], &c);
        assert_eq!(p.errors.len(), 1, "{p:?}");
    }

    #[test]
    fn per_object_skirt_widens_the_gap() {
        let mut c = clearance();
        let items = [cube("A", 50.0, 50.0, 10.0, 10.0, &c), cube("B", 101.0, 50.0, 10.0, 10.0, &c)];
        assert!(plan(&items, &c).errors.is_empty());
        c.skirt_per_object = true;
        c.skirt_loops = 2;
        assert!(!plan(&items, &c).errors.is_empty());
    }
}
