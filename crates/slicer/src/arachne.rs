// SPDX-License-Identifier: AGPL-3.0-or-later
//! Generator obwodów o zmiennej szerokości – Arachne (jak `wall_generator = arachne` w Orce,
//! `perimeter_generator = arachne` w PrusaSlicerze 2.5+ i ściany w Curze 5).
//!
//! Zamiast stałych przesunięć konturu liczba linii i ich szerokość zależą od lokalnej grubości
//! wyspy: wąski fragment dostaje mniej, szerszych (albo węższych) linii, które razem wypełniają
//! całą jego grubość – bez szczelin i bez osobnego „gap fill”.
//!
//! Etapy (dla każdej wyspy):
//! 1. Wyspa zwężona o `(w − odstęp) / 2`: dalej wszystko liczone jest w odstępach linii
//!    (jak w PrusaSlicerze; szerokość linii = odstęp + h·(1 − π/4)).
//! 2. Szkielet: brzeg próbkowany co ~0,2 mm, ograniczona triangulacja Delaunaya (`spade`);
//!    środki okręgów opisanych na trójkątach to węzły osi środkowej (dual triangulacji ≈ diagram
//!    Woronoja brzegu), a odcinki od węzła do wierzchołków trójkąta to „żebra” trapezoidyzacji
//!    szkieletowej. Odległości liczone są do odcinków brzegu (rzut na odcinek), nie do próbek,
//!    więc położenie linii nie zależy od gęstości próbkowania.
//! 3. Grubość w węźle = suma odległości do brzegu po obu stronach. Węzeł jest „centralny”, gdy
//!    kierunki do brzegu są prawie przeciwne (kąt ≥ 180° − `wall_transition_angle`) – tylko tam
//!    liczba linii wynika z grubości (z histerezą `wall_transition_filter_deviation`, a przejścia
//!    między liczbami linii są rozmyte na długości `wall_transition_length`). Węzły niecentralne
//!    (narożniki) dziedziczą rozkład linii z sąsiada o większej grubości – linie obiegają narożnik
//!    w stałej odległości od brzegu (ostry narożnik jak przy przesunięciu „miter”).
//! 4. Rozkład linii (BeadingStrategy jak w Curze/PrusaSlicerze): rozdzielenie grubości
//!    (`distributed`, `wall_distribution_count`), zewnętrzna linia o własnej szerokości
//!    (`redistribute`), poszerzanie najwęższych (`widening`: `min_feature_size` → `min_bead_width`)
//!    i ograniczenie do `wall_loops` linii z każdej strony (`limited`; reszta to wypełnienie).
//! 5. Linie boczne: obchodząc brzeg, na każdym żebrze punkt linii `k` leży w odległości
//!    `loc_k` od brzegu; ciągi punktów to pętle albo (gdzie linii brakuje) linie otwarte.
//!    Linia środkowa (nieparzysta liczba linii) biegnie po osi szkieletu.

use crate::medial::{self, VarLine};
use crate::params::{Params, spacing};
use crate::regions::IslandWalls;
use core_geom::clip::{self, Join};
use core_geom::{ExPolygon, Point, Polygon, Polyline, SCALE, scaled};
use spade::handles::{FixedFaceHandle, FixedVertexHandle, InnerTag};
use spade::{ConstrainedDelaunayTriangulation, Point2, PositionInTriangulation, Triangulation};
use std::collections::{BinaryHeap, HashSet};
use std::f64::consts::PI;

/// Ustawienia generatora Arachne (nazwy jak w OrcaSlicerze); długości w mm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArachneParams {
    /// Średnica dyszy [mm] (progi dzielenia / dodawania linii środkowej).
    pub nozzle: f64,
    /// `wall_transition_angle` [°]: ostrzejsze zbieżne krawędzie dostają przejścia liczby linii.
    pub transition_angle: f64,
    /// `wall_transition_length` [mm]: długość przejścia między liczbami linii.
    pub transition_length: f64,
    /// `wall_transition_filter_deviation` [mm]: dopuszczalna odchyłka grubości bez przejścia.
    pub filter_deviation: f64,
    /// `wall_distribution_count`: na ile środkowych linii rozkłada się różnica grubości.
    pub distribution_count: usize,
    /// `min_bead_width` [mm]: najwęższa linia (węższe miejsca dostają linię tej szerokości).
    pub min_bead_width: f64,
    /// `min_feature_size` [mm]: cieńsze fragmenty nie są drukowane.
    pub min_feature_size: f64,
    /// `initial_layer_min_bead_width` [mm]: `min_bead_width` pierwszej warstwy.
    pub first_layer_min_bead_width: f64,
    /// `min_length_factor`: otwarte linie krótsze niż ta wielokrotność odstępu linii nie są
    /// drukowane (na pierwszej warstwie 0,5 – jak w Orce na warstwie dolnej i górnej).
    pub min_length_factor: f64,
}

impl Default for ArachneParams {
    /// Domyślne wartości Orki dla dyszy 0,4 mm.
    fn default() -> Self {
        ArachneParams {
            nozzle: 0.4,
            transition_angle: 10.0,
            transition_length: 0.4,
            filter_deviation: 0.1,
            distribution_count: 1,
            min_bead_width: 0.34,
            min_feature_size: 0.1,
            first_layer_min_bead_width: 0.34,
            min_length_factor: 0.5,
        }
    }
}

/// Linia obwodu Arachne: `inset` 0 = zewnętrzny.
#[derive(Debug, Clone, PartialEq)]
pub struct WallLine {
    pub inset: usize,
    pub line: VarLine,
    pub closed: bool,
}

/// Tolerancja „stałej” szerokości linii [mm]: pętla o szerokościach w tej tolerancji drukuje się
/// jak zwykły obwód (jedna ścieżka zamknięta, szew szalowy, fuzzy skin).
pub const CONSTANT_WIDTH_TOL: f64 = 0.005;

// ---------------------------------------------------------------------------------------------
// Rozkład linii (BeadingStrategy).

/// Linia z jednej strony osi: położenie od brzegu i szerokość (w odstępach). Linia środkowa
/// (`center`) ma `width` równe połowie szerokości – druga połowa należy do drugiej strony.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Entry {
    loc: f64,
    width: f64,
    center: bool,
}

/// Rozkład linii w odstępach (Cura: Distributed + Redistribute + Widening + Limited).
#[derive(Debug, Clone)]
struct Strategy {
    /// Odstęp linii zewnętrznej i wewnętrznych.
    s0: f64,
    s1: f64,
    /// Najwięcej linii w poprzek (2 · liczba obwodów).
    max: usize,
    /// Cieńsze fragmenty nie dostają linii.
    min_input: f64,
    /// Najwęższa linia.
    min_output: f64,
    /// Próg podziału linii środkowej (nieparzysta liczba) i dodania nowej (parzysta), ułamek odstępu.
    split: f64,
    add: f64,
    /// 1 / promień rozkładu² (`wall_distribution_count`).
    inv_r2: f64,
}

impl Strategy {
    fn new(s0: f64, s1: f64, walls: usize, min_input: f64, min_output: f64, ap: &ArachneParams) -> Self {
        // PrusaSlicer (WallToolPaths): progi z `min_bead_width` względem dyszy.
        let ratio = if ap.nozzle > 0.0 { ap.min_bead_width / ap.nozzle } else { 0.85 };
        let r = ap.distribution_count.max(1);
        Strategy {
            s0,
            s1,
            max: 2 * walls,
            min_input,
            min_output,
            split: (2.0 * ratio - 1.0).clamp(0.01, 0.99),
            add: ratio.clamp(0.01, 0.99),
            inv_r2: if r >= 2 { 1.0 / ((r - 1) as f64).powi(2) } else { 1.0 },
        }
    }

    fn dist_count(&self, t: f64, w: f64) -> usize {
        if t <= 0.0 {
            return 0;
        }
        let naive = (t / w + 1e-9).floor() as usize;
        let rem = t - naive as f64 * w;
        let thr = w * if naive % 2 == 1 { self.split } else { self.add };
        naive + usize::from(rem >= thr - 1e-9)
    }

    /// Liczba linii w poprzek fragmentu o grubości `t`; `max + 1` = obwody i wypełnienie.
    fn optimal_count(&self, t: f64) -> usize {
        if t < self.min_input {
            return 0;
        }
        let c = if t < 2.0 * self.s0 {
            self.dist_count(t, self.s0)
        } else {
            2 + self.dist_count(t - 2.0 * self.s0, self.s1)
        };
        c.max(1).min(self.max + 1)
    }

    fn optimal_thickness(&self, c: usize) -> f64 {
        match c {
            0 => 0.0,
            1 => self.s0,
            _ => 2.0 * self.s0 + (c - 2) as f64 * self.s1,
        }
    }

    /// Grubość, od której liczba linii przekracza `c`.
    fn transition(&self, c: usize) -> f64 {
        match c {
            0 => self.min_input,
            1 => self.s0 * (1.0 + self.split),
            _ => {
                let k = c - 2;
                2.0 * self.s0 + k as f64 * self.s1 + self.s1 * if k % 2 == 1 { self.split } else { self.add }
            }
        }
    }

    /// Szerokości i położenia (od brzegu) wszystkich `count` linii.
    fn full(&self, t: f64, count: usize) -> (Vec<f64>, Vec<f64>) {
        if count == 0 {
            return (Vec::new(), Vec::new());
        }
        if count > self.max {
            // Obwody w nominalnych miejscach od obu brzegów, reszta to wypełnienie.
            let topt = self.optimal_thickness(self.max);
            let (w, mut l) = self.unlimited(topt, self.max);
            let half = self.max.div_ceil(2);
            for x in l.iter_mut().skip(half) {
                *x = t - (topt - *x);
            }
            return (w, l);
        }
        self.unlimited(t, count)
    }

    fn unlimited(&self, t: f64, c: usize) -> (Vec<f64>, Vec<f64>) {
        if c == 1 || t < self.s0 {
            return (vec![t.max(self.min_output)], vec![t / 2.0]);
        }
        if c == 2 {
            return (vec![t / 2.0; 2], vec![t / 4.0, 0.75 * t]);
        }
        let k = c - 2;
        let inner = t - 2.0 * self.s0;
        let widths: Vec<f64> = if inner < 0.5 * self.s1 * k as f64 {
            vec![t / c as f64; c]
        } else {
            let mut w = vec![self.s0];
            w.extend(self.distributed(inner, k, self.s1));
            w.push(self.s0);
            w
        };
        let mut locs = Vec::with_capacity(c);
        let mut edge = 0.0;
        for w in &widths {
            locs.push(edge + w / 2.0);
            edge += w;
        }
        (widths, locs)
    }

    /// Różnica grubości rozdzielona na środkowe linie (Cura `DistributedBeadingStrategy`).
    fn distributed(&self, t: f64, c: usize, w: f64) -> Vec<f64> {
        let extra = t - c as f64 * w;
        let middle = (c as f64 - 1.0) / 2.0;
        let weights: Vec<f64> = (0..c).map(|i| (1.0 - self.inv_r2 * (i as f64 - middle).powi(2)).max(0.0)).collect();
        let total: f64 = weights.iter().sum::<f64>().max(1e-12);
        weights.iter().map(|q| w + extra * q / total).collect()
    }

    /// Linie z jednej strony osi (od brzegu), z linią środkową na końcu.
    fn half(&self, t: f64, count: usize) -> Vec<Entry> {
        let (w, l) = self.full(t, count);
        let n = l.len();
        let mut out: Vec<Entry> = (0..n / 2).map(|i| Entry { loc: l[i], width: w[i], center: false }).collect();
        if n % 2 == 1 {
            out.push(Entry { loc: t / 2.0, width: w[n / 2] / 2.0, center: true });
        }
        out
    }
}

/// Rozkład w strefie przejścia: `a` z wagą `wa`, `b` z wagą `1 − wa`. Brakującą linię zastępuje
/// linia zerowej szerokości na osi – nowa linia środkowa wyrasta z zera, a dwie zbiegające się
/// linie boczne zlewają się w środkową (ich krawędzie są liniowe w `loc` i `width`, więc razem
/// zawsze wypełniają całą grubość).
fn mix(a: &[Entry], wa: f64, b: &[Entry], t: f64) -> Vec<Entry> {
    let virt = Entry { loc: t / 2.0, width: 0.0, center: true };
    (0..a.len().max(b.len()))
        .map(|k| {
            let ea = a.get(k).copied().unwrap_or(virt);
            let eb = b.get(k).copied().unwrap_or(virt);
            Entry {
                loc: wa * ea.loc + (1.0 - wa) * eb.loc,
                width: wa * ea.width + (1.0 - wa) * eb.width,
                center: ea.center && eb.center,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Geometria brzegu i szkielet.

type P2 = [f64; 2];

fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn add(a: P2, b: P2) -> P2 {
    [a[0] + b[0], a[1] + b[1]]
}
fn mul(a: P2, s: f64) -> P2 {
    [a[0] * s, a[1] * s]
}
fn dot(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn norm(a: P2) -> f64 {
    a[0].hypot(a[1])
}

/// Odcinek brzegu (materiał po lewej stronie).
struct Seg {
    a: P2,
    b: P2,
    len: f64,
    dir: P2,
    /// Normalna do wnętrza.
    n: P2,
    /// Wierzchołek początkowy / końcowy jest wklęsły (kąt wewnętrzny > 180°).
    reflex_a: bool,
    reflex_b: bool,
    /// Pierwszy odcinek pierścienia i liczba odcinków.
    ring: (u32, u32),
}

struct Sample {
    /// Odcinek, na którym leży próbka (dla wierzchołka – wychodzący).
    seg: u32,
    /// Odcinek wchodzący, gdy próbka jest wierzchołkiem wielokąta.
    seg_in: Option<u32>,
}

/// Rzut węzła szkieletu na brzeg przy próbce.
#[derive(Debug, Clone, Copy)]
struct Foot {
    q: P2,
    /// Kierunek od brzegu do wnętrza.
    n: P2,
    /// Odległość ze znakiem (ujemna: węzeł po złej stronie odcinka).
    r: f64,
    /// Odcinek (punkt w jego wnętrzu albo na przedłużeniu); `None` – wierzchołek wklęsły.
    seg: Option<u32>,
}

struct Node {
    face: FixedFaceHandle<InnerTag>,
    verts: [u32; 3],
    feet: [Option<Foot>; 3],
    /// Grubość w węźle (odstępy).
    t: f64,
    central: bool,
    /// Trójkąt zdegenerowany (wszystkie próbki po jednej stronie) – pomijany.
    ignore: bool,
}

/// Surowa linia (mm, szerokości w odstępach).
struct RawLine {
    inset: usize,
    pts: Vec<P2>,
    widths: Vec<f64>,
    closed: bool,
}

/// Punkt linii na żebrze.
#[derive(Clone, Copy)]
struct Junction {
    p: P2,
    /// Szerokość (odstęp) i odległość od brzegu.
    w: f64,
    loc: f64,
    /// Odcinek brzegu, od którego liczona jest odległość; `None` – wierzchołek wklęsły.
    seg: Option<u32>,
}

#[derive(Clone, Copy)]
enum Item {
    J(Junction),
    /// Żebro bez punktu (trójkąt zdegenerowany, brak rzutu) – linia biegnie dalej.
    Pass,
    /// Linia leży za osią szkieletu (narożnik) – biegnie dalej po drugiej stronie.
    Beyond,
    /// Brak linii (za mało linii w tym miejscu) – przerwa.
    Absent,
}

struct Skeleton<'a> {
    st: &'a Strategy,
    segs: Vec<Seg>,
    samples: Vec<Sample>,
    /// Zakresy próbek pierścieni (początek, liczba).
    rings: Vec<(usize, usize)>,
    nodes: Vec<Node>,
    adj: Vec<Vec<u32>>,
}

impl Skeleton<'_> {
    fn foot_on_seg(&self, g: u32, v: P2) -> Foot {
        let s = &self.segs[g as usize];
        let along = dot(sub(v, s.a), s.dir);
        let radial = |o: P2| -> Option<Foot> {
            let d = sub(v, o);
            let r = norm(d);
            (r > 1e-9).then(|| Foot { q: o, n: mul(d, 1.0 / r), r, seg: None })
        };
        if along < 0.0 && s.reflex_a {
            if let Some(f) = radial(s.a) {
                return f;
            }
        }
        if along > s.len && s.reflex_b {
            if let Some(f) = radial(s.b) {
                return f;
            }
        }
        let q = add(s.a, mul(s.dir, along));
        Foot { q, n: s.n, r: dot(sub(v, q), s.n), seg: Some(g) }
    }

    fn foot(&self, si: usize, v: P2) -> Foot {
        let s = &self.samples[si];
        let f = self.foot_on_seg(s.seg, v);
        match s.seg_in {
            Some(g) => {
                let h = self.foot_on_seg(g, v);
                if h.r.abs() < f.r.abs() { h } else { f }
            }
            None => f,
        }
    }
}

/// Szkielet i linie jednej wyspy (już zwężonej). `None` – triangulacja się nie udała.
fn island_lines(ex: &ExPolygon, st: &Strategy, ap: &ArachneParams, step: f64) -> Option<Vec<RawLine>> {
    // Pierścienie w mm, bez powtórzonych wierzchołków.
    let mut rings_mm: Vec<Vec<P2>> = Vec::new();
    for ring in std::iter::once(&ex.contour).chain(&ex.holes) {
        let mut pts: Vec<P2> = Vec::with_capacity(ring.points.len());
        for p in &ring.points {
            let q = [p.x as f64 / SCALE, p.y as f64 / SCALE];
            if pts.last() != Some(&q) {
                pts.push(q);
            }
        }
        while pts.len() > 1 && pts.first() == pts.last() {
            pts.pop();
        }
        if pts.len() >= 3 {
            rings_mm.push(pts);
        } else if rings_mm.is_empty() {
            return Some(Vec::new());
        }
    }
    if rings_mm.is_empty() {
        return Some(Vec::new());
    }

    let mut segs = Vec::new();
    let mut samples = Vec::new();
    let mut positions: Vec<Point2<f64>> = Vec::new();
    let mut edges: Vec<[usize; 2]> = Vec::new();
    let mut rings = Vec::new();
    for pts in &rings_mm {
        let m = pts.len();
        let base = segs.len() as u32;
        let dirs: Vec<P2> = (0..m)
            .map(|e| {
                let d = sub(pts[(e + 1) % m], pts[e]);
                mul(d, 1.0 / norm(d).max(1e-12))
            })
            .collect();
        for e in 0..m {
            let (a, b) = (pts[e], pts[(e + 1) % m]);
            let dir = dirs[e];
            segs.push(Seg {
                a,
                b,
                len: norm(sub(b, a)),
                dir,
                n: [-dir[1], dir[0]],
                reflex_a: cross(dirs[(e + m - 1) % m], dir) < 0.0,
                reflex_b: cross(dir, dirs[(e + 1) % m]) < 0.0,
                ring: (base, m as u32),
            });
        }
        let start = samples.len();
        for e in 0..m {
            let g = base + e as u32;
            let s = &segs[g as usize];
            let k = ((s.len / step).ceil() as usize).max(1);
            samples.push(Sample { seg: g, seg_in: Some(base + ((e + m - 1) % m) as u32) });
            positions.push(Point2::new(s.a[0], s.a[1]));
            for i in 1..k {
                let p = add(s.a, mul(sub(s.b, s.a), i as f64 / k as f64));
                samples.push(Sample { seg: g, seg_in: None });
                positions.push(Point2::new(p[0], p[1]));
            }
        }
        let count = samples.len() - start;
        for i in 0..count {
            edges.push([start + i, start + (i + 1) % count]);
        }
        rings.push((start, count));
    }
    // Powtórzone punkty (stykające się pierścienie) – triangulacja przenumerowałaby wierzchołki.
    let mut seen = HashSet::with_capacity(positions.len());
    if !positions.iter().all(|p| seen.insert((p.x.to_bits(), p.y.to_bits()))) {
        return None;
    }
    let mut conflict = false;
    let cdt: ConstrainedDelaunayTriangulation<Point2<f64>> =
        ConstrainedDelaunayTriangulation::try_bulk_load_cdt(positions, edges, |_| conflict = true).ok()?;
    if conflict || cdt.num_vertices() != samples.len() {
        return None;
    }

    let mut sk = Skeleton { st, segs, samples, rings, nodes: Vec::new(), adj: Vec::new() };
    let mut node_of: Vec<u32> = vec![u32::MAX; cdt.num_all_faces()];
    let vh = FixedVertexHandle::from_index;

    // Obejście brzegu: dla każdej próbki wachlarz trójkątów po stronie materiału, od krawędzi
    // z poprzednią próbką do krawędzi z następną.
    let mut walks: Vec<Vec<(u32, u32)>> = Vec::with_capacity(sk.rings.len());
    for ri in 0..sk.rings.len() {
        let (start, count) = sk.rings[ri];
        let mut walk = Vec::new();
        for j in 0..count {
            let (gj, gn, gp) = (start + j, start + (j + 1) % count, start + (j + count - 1) % count);
            let a = cdt.get_edge_from_neighbors(vh(gj), vh(gn))?;
            let mut fan = Vec::new();
            let mut e = a;
            let mut done = false;
            for _ in 0..4096 {
                if e.to().fix().index() == gp {
                    done = true;
                    break;
                }
                let f = e.face().as_inner()?;
                let fi = f.fix().index();
                if node_of[fi] == u32::MAX {
                    node_of[fi] = sk.nodes.len() as u32;
                    let verts = f.vertices().map(|v| v.fix().index() as u32);
                    let c = f.circumcenter();
                    sk.nodes.push(Node {
                        face: f.fix(),
                        verts,
                        feet: [None; 3],
                        t: 0.0,
                        central: false,
                        ignore: false,
                    });
                    let id = sk.nodes.len() - 1;
                    let v = [c.x, c.y];
                    let feet = verts.map(|s| sk.foot(s as usize, v));
                    sk.nodes[id].feet = feet.map(Some);
                }
                fan.push(node_of[fi]);
                e = e.ccw();
            }
            if !done {
                return None;
            }
            fan.reverse();
            walk.extend(fan.into_iter().map(|x| (gj as u32, x)));
        }
        walks.push(walk);
    }

    // Grubość, centralność, sąsiedztwo.
    let cos_central = (PI - ap.transition_angle.to_radians()).cos();
    let cos_ignore = 20f64.to_radians().cos();
    // Węzeł poza materiałem: środek okręgu opisanego na trójkącie „drzazdze” (rzadkie próbki
    // małej, poszarpanej wyspy) leży daleko za brzegiem – jego grubość nie ma sensu, a linie
    // poprowadzone przez niego biegłyby w powietrzu.
    let inside = |f: FixedFaceHandle<InnerTag>| node_of[f.index()] != u32::MAX;
    let outside: Vec<bool> = sk
        .nodes
        .iter()
        .map(|nd| {
            let c = cdt.face(nd.face).circumcenter();
            if !c.x.is_finite() || !c.y.is_finite() {
                return true;
            }
            match cdt.locate(c) {
                PositionInTriangulation::OnFace(f) => !inside(f),
                PositionInTriangulation::OnEdge(e) => {
                    let e = cdt.directed_edge(e);
                    ![e.face(), e.rev().face()].iter().any(|f| f.as_inner().is_some_and(|f| inside(f.fix())))
                }
                PositionInTriangulation::OnVertex(_) => false,
                _ => true,
            }
        })
        .collect();
    for (nd, out) in sk.nodes.iter_mut().zip(outside) {
        let feet: Vec<Foot> = nd.feet.iter().flatten().copied().collect();
        let (mut rmin, mut rmax) = (f64::MAX, f64::MIN);
        let mut min_cos = 1.0f64;
        for (i, f) in feet.iter().enumerate() {
            rmin = rmin.min(f.r);
            rmax = rmax.max(f.r);
            for g in &feet[i + 1..] {
                min_cos = min_cos.min(dot(f.n, g.n));
            }
        }
        nd.t = (rmin + rmax).max(0.0);
        nd.ignore = out || feet.len() < 2 || min_cos > cos_ignore || !nd.t.is_finite();
        nd.central = !nd.ignore && min_cos <= cos_central;
        if nd.ignore {
            nd.feet = [None; 3];
        }
    }
    sk.adj = vec![Vec::new(); sk.nodes.len()];
    for i in 0..sk.nodes.len() {
        if sk.nodes[i].ignore {
            continue;
        }
        let f = cdt.face(sk.nodes[i].face);
        for e in f.adjacent_edges() {
            if e.as_undirected().is_constraint_edge() {
                continue;
            }
            if let Some(g) = e.rev().face().as_inner() {
                let j = node_of[g.fix().index()];
                if j != u32::MAX && !sk.nodes[j as usize].ignore && j as usize > i {
                    sk.adj[i].push(j);
                    sk.adj[j as usize].push(i as u32);
                }
            }
        }
    }
    let pos = |nd: &Node| -> P2 {
        let c = cdt.face(nd.face).circumcenter();
        [c.x, c.y]
    };
    let npos: Vec<P2> = sk.nodes.iter().map(pos).collect();

    let (entries, src) = assign_beadings(&sk, &npos, ap);
    Some(trace_lines(&sk, &walks, &entries, &src))
}

/// Rozkład linii każdego węzła: `entries[src[x]]` dla węzła `x`.
fn assign_beadings(sk: &Skeleton, npos: &[P2], ap: &ArachneParams) -> (Vec<Vec<Entry>>, Vec<u32>) {
    let st = sk.st;
    let n = sk.nodes.len();
    let max = st.max;
    let mut count = vec![usize::MAX; n];
    // Liczba linii w węzłach centralnych z histerezą (od najgrubszych w głąb składowych).
    let mut order: Vec<usize> = (0..n).filter(|&i| sk.nodes[i].central).collect();
    order.sort_by(|&a, &b| sk.nodes[b].t.total_cmp(&sk.nodes[a].t));
    let dev = ap.filter_deviation.max(0.0);
    let mut queue = std::collections::VecDeque::new();
    for &root in &order {
        if count[root] != usize::MAX {
            continue;
        }
        count[root] = st.optimal_count(sk.nodes[root].t);
        queue.push_back(root);
        while let Some(cur) = queue.pop_front() {
            for &g in &sk.adj[cur] {
                let g = g as usize;
                if !sk.nodes[g].central || count[g] != usize::MAX {
                    continue;
                }
                let t = sk.nodes[g].t;
                let c0 = st.optimal_count(t);
                count[g] = if c0 == 0 || c0 > max || count[cur] > max {
                    c0
                } else {
                    let lo = st.optimal_count((t - dev).max(0.0)).min(max);
                    let hi = st.optimal_count(t + dev).min(max);
                    count[cur].clamp(lo, hi)
                };
                queue.push_back(g);
            }
        }
    }

    // Strefy przejść: odległość (po osi) od zmiany liczby linii i liczba po drugiej stronie.
    let half_len = ap.transition_length.max(0.0) / 2.0;
    let mut zone: Vec<Option<(f64, usize)>> = vec![None; n];
    if half_len > 0.0 {
        let mut heap = BinaryHeap::new();
        let key = |d: f64| std::cmp::Reverse(d.to_bits());
        for &a in &order {
            for &b in &sk.adj[a] {
                let b = b as usize;
                if !sk.nodes[b].central || count[a] == count[b] || count[a] > max || count[b] > max {
                    continue;
                }
                let d = norm(sub(npos[a], npos[b])) / 2.0;
                if zone[a].is_none_or(|z| d < z.0) {
                    zone[a] = Some((d, count[b]));
                    heap.push((key(d), a));
                }
            }
        }
        while let Some((std::cmp::Reverse(bits), a)) = heap.pop() {
            let (d, other) = zone[a].unwrap();
            if d.to_bits() != bits || d >= half_len {
                continue;
            }
            for &b in &sk.adj[a] {
                let b = b as usize;
                if !sk.nodes[b].central || count[b] != count[a] {
                    continue;
                }
                let nd = d + norm(sub(npos[a], npos[b]));
                if nd < half_len && zone[b].is_none_or(|z| nd < z.0) {
                    zone[b] = Some((nd, other));
                    heap.push((key(nd), b));
                }
            }
        }
    }

    let mut entries: Vec<Vec<Entry>> = vec![Vec::new(); n];
    let mut src: Vec<u32> = vec![u32::MAX; n];
    for &x in &order {
        let t = sk.nodes[x].t;
        let own = st.half(t, count[x]);
        entries[x] = match zone[x] {
            Some((d, other)) if half_len > 0.0 => {
                let w = 0.5 + 0.5 * (d / half_len).min(1.0);
                mix(&own, w, &st.half(t, other), t)
            }
            _ => own,
        };
        src[x] = x as u32;
    }
    // Węzły niecentralne: rozkład sąsiada o największej grubości (nie mniejszej niż własna).
    let mut rest: Vec<usize> = (0..n).filter(|&i| !sk.nodes[i].central && !sk.nodes[i].ignore).collect();
    rest.sort_by(|&a, &b| sk.nodes[b].t.total_cmp(&sk.nodes[a].t));
    // Własny rozkład węzła niecentralnego (np. rozwidlenie cienkich kresek): z dolną granicą
    // tolerancji – rozwidlenie nieco grubsze niż kreski nie dostaje dodatkowej linii.
    let own_count = |t: f64| match st.optimal_count((t - dev).max(0.0)) {
        0 => st.optimal_count(t),
        c => c,
    };
    // Węzły o (prawie) równej grubości (współokręgowe próbki) czekają na sąsiadów – płaskie
    // maksimum dostaje jeden własny rozkład.
    let eps = 1e-6;
    let upstream = |x: usize, src: &[u32]| {
        let t = sk.nodes[x].t;
        sk.adj[x]
            .iter()
            .map(|&g| g as usize)
            .filter(|&g| src[g] != u32::MAX && sk.nodes[g].t >= t - eps)
            .max_by(|&a, &b| sk.nodes[a].t.total_cmp(&sk.nodes[b].t))
    };
    let mut deferred = Vec::new();
    for x in rest {
        let t = sk.nodes[x].t;
        if let Some(g) = upstream(x, &src) {
            src[x] = src[g];
        } else if sk.adj[x].iter().any(|&g| src[g as usize] == u32::MAX && sk.nodes[g as usize].t >= t - eps) {
            deferred.push(x);
        } else {
            entries[x] = st.half(t, own_count(t));
            src[x] = x as u32;
        }
    }
    while !deferred.is_empty() {
        let mut progress = false;
        for &x in &deferred {
            if src[x] == u32::MAX
                && let Some(g) = upstream(x, &src)
            {
                src[x] = src[g];
                progress = true;
            }
        }
        deferred.retain(|&x| src[x] == u32::MAX);
        if !progress && let Some(&x) = deferred.iter().max_by(|&&a, &&b| sk.nodes[a].t.total_cmp(&sk.nodes[b].t)) {
            let t = sk.nodes[x].t;
            entries[x] = st.half(t, own_count(t));
            src[x] = x as u32;
        }
    }
    // Niżej położone węzły, które czekały na płaskie maksimum, już mają rozkład; pozostałe
    // (przetwarzane przed nim) – ponownie od góry.
    let mut again: Vec<usize> = (0..n).filter(|&i| !sk.nodes[i].central && !sk.nodes[i].ignore).collect();
    again.sort_by(|&a, &b| sk.nodes[b].t.total_cmp(&sk.nodes[a].t));
    for x in again {
        if src[x] as usize == x
            && let Some(g) = upstream(x, &src).filter(|&g| sk.nodes[g].t > sk.nodes[x].t + eps)
        {
            src[x] = src[g];
        }
    }
    (entries, src)
}

/// Przecięcie prostych przesuniętych odcinków brzegu w narożniku wypukłym (ostry narożnik linii).
fn miter(p1: P2, g1: u32, p2: P2, g2: u32, segs: &[Seg]) -> Option<P2> {
    let (d1, d2) = (segs[g1 as usize].dir, segs[g2 as usize].dir);
    let c = cross(d1, d2);
    // Tylko narożnik wypukły: przy wklęsłym (głębokie wcięcie) proste przecinają się po drugiej
    // stronie materiału.
    if c < 0.035 {
        return None;
    }
    // p1 + s·d1 = p2 + u·d2
    let w = sub(p2, p1);
    let s = cross(w, d2) / c;
    let u = cross(w, d1) / c;
    let gap = norm(w);
    (s > 1e-5 && u < -1e-5 && s - u <= 3.0 * gap + 1e-6).then(|| add(p1, mul(d1, s)))
}

/// Punkty między dwoma kolejnymi punktami linii leżącymi przy różnych odcinkach brzegu:
/// przesunięte wierzchołki brzegu między nimi (narożnik ostry, wklęsły – fazowany łukiem),
/// a gdy linia przeszła za osią (`beyond`) – przecięcie prostych obu odcinków.
fn bridge(a: &Junction, b: &Junction, beyond: bool, segs: &[Seg]) -> Vec<(P2, f64)> {
    let (Some(g1), Some(g2)) = (a.seg, b.seg) else {
        return Vec::new();
    };
    if g1 == g2 {
        return Vec::new();
    }
    let corner = || miter(a.p, g1, b.p, g2, segs).map(|x| vec![(x, a.w.max(b.w))]).unwrap_or_default();
    let (base, m) = segs[g1 as usize].ring;
    if beyond || segs[g2 as usize].ring.0 != base {
        return corner();
    }
    let steps = ((g2 - base) + m - (g1 - base)) % m;
    if steps == 0 || steps > 64 {
        return Vec::new();
    }
    let mut out: Vec<(P2, f64)> = Vec::new();
    let mut prev = a.p;
    for i in 0..steps {
        let sa = &segs[(base + (g1 - base + i) % m) as usize];
        let sb = &segs[(base + (g1 - base + i + 1) % m) as usize];
        let f = (i + 1) as f64 / (steps + 1) as f64;
        let loc = a.loc + (b.loc - a.loc) * f;
        let w = a.w + (b.w - a.w) * f;
        let v = sb.a;
        let c = cross(sa.dir, sb.dir);
        let bis = add(sa.n, sb.n);
        let pts: Vec<P2> = if c > 0.035 {
            vec![add(v, mul(bis, loc / (1.0 + dot(sa.n, sb.n))))]
        } else if c < -0.035 {
            vec![add(v, mul(sa.n, loc)), add(v, mul(bis, loc / norm(bis).max(1e-12))), add(v, mul(sb.n, loc))]
        } else {
            vec![add(v, mul(bis, loc / norm(bis).max(1e-12)))]
        };
        for x in pts {
            // Bez cofania się wzdłuż brzegu.
            if dot(sub(x, prev), add(sa.dir, sb.dir)) > 1e-6 {
                out.push((x, w));
                prev = x;
            }
        }
    }
    while out.last().is_some_and(|(x, _)| dot(sub(b.p, *x), segs[g2 as usize].dir) < -1e-6) {
        out.pop();
    }
    out
}

/// Punkty i szerokości części linii.
type Part = (Vec<P2>, Vec<f64>);

/// Ciągi punktów jednej linii z obejścia pierścienia: (części, czy zamknięta).
fn trace(items: &[Item], segs: &[Seg]) -> (Vec<Part>, bool) {
    let n = items.len();
    if !items.iter().any(|i| matches!(i, Item::J(..))) {
        return (Vec::new(), false);
    }
    let closed = !items.iter().any(|i| matches!(i, Item::Absent));
    let start = if closed { 0 } else { (items.iter().position(|i| matches!(i, Item::Absent)).unwrap() + 1) % n };
    let mut out = Vec::new();
    let mut cur: (Vec<P2>, Vec<f64>) = (Vec::new(), Vec::new());
    let mut last: Option<Junction> = None;
    let mut first: Option<Junction> = None;
    let mut beyond = false;
    let put = |cur: &mut (Vec<P2>, Vec<f64>), p: P2, w: f64| {
        if cur.0.last().is_none_or(|q| norm(sub(*q, p)) > 1e-5) {
            cur.0.push(p);
            cur.1.push(w);
        }
    };
    for k in 0..n {
        match items[(start + k) % n] {
            Item::J(j) => {
                if let Some(l) = last {
                    for (x, w) in bridge(&l, &j, beyond, segs) {
                        put(&mut cur, x, w);
                    }
                }
                put(&mut cur, j.p, j.w);
                first.get_or_insert(j);
                last = Some(j);
                beyond = false;
            }
            Item::Pass => {}
            Item::Beyond => beyond = true,
            Item::Absent => {
                if cur.0.len() >= 2 {
                    out.push(std::mem::take(&mut cur));
                }
                cur = (Vec::new(), Vec::new());
                last = None;
                beyond = false;
            }
        }
    }
    if closed {
        // Domknięcie pętli (narożnik między końcem a początkiem).
        if let (Some(l), Some(f)) = (last, first) {
            for (x, w) in bridge(&l, &f, beyond, segs) {
                put(&mut cur, x, w);
            }
        }
        while cur.0.len() > 1 && norm(sub(cur.0[0], *cur.0.last().unwrap())) <= 1e-5 {
            cur.0.pop();
            cur.1.pop();
        }
        if cur.0.len() >= 3 {
            out.push(cur);
        }
        return (out, true);
    }
    if cur.0.len() >= 2 {
        out.push(cur);
    }
    (out, false)
}

fn trace_lines(sk: &Skeleton, walks: &[Vec<(u32, u32)>], entries: &[Vec<Entry>], src: &[u32]) -> Vec<RawLine> {
    let mut out = Vec::new();
    let kmax = entries.iter().map(Vec::len).max().unwrap_or(0);
    // Linie boczne.
    for walk in walks {
        for k in 0..kmax {
            let items: Vec<Item> = walk
                .iter()
                .map(|&(s, x)| {
                    let nd = &sk.nodes[x as usize];
                    if nd.ignore || src[x as usize] == u32::MAX {
                        return Item::Pass;
                    }
                    let e = &entries[src[x as usize] as usize];
                    let Some(en) = e.get(k).filter(|en| !en.center) else {
                        return Item::Absent;
                    };
                    let slot = nd.verts.iter().position(|&v| v == s);
                    let Some(f) = slot.and_then(|i| nd.feet[i]) else {
                        return Item::Pass;
                    };
                    if en.loc > nd.t / 2.0 + 1e-6 {
                        return Item::Beyond;
                    }
                    Item::J(Junction { p: add(f.q, mul(f.n, en.loc)), w: en.width, loc: en.loc, seg: f.seg })
                })
                .collect();
            let (parts, closed) = trace(&items, &sk.segs);
            for (pts, widths) in parts {
                out.push(RawLine { inset: k, pts, widths, closed });
            }
        }
    }

    // Linia środkowa: węzły z linią środkową na osi.
    let n = sk.nodes.len();
    let mut center: Vec<Option<(P2, f64, usize)>> = vec![None; n];
    for x in 0..n {
        let nd = &sk.nodes[x];
        if nd.ignore || src[x] == u32::MAX {
            continue;
        }
        let e = &entries[src[x] as usize];
        let Some(c) = e.last().filter(|c| c.center && c.width > 0.0) else {
            continue;
        };
        if src[x] as usize != x && nd.t < 2.0 * c.loc - c.width {
            continue;
        }
        let Some(f) = nd.feet.iter().flatten().min_by(|a, b| a.r.abs().total_cmp(&b.r.abs())) else {
            continue;
        };
        center[x] = Some((add(f.q, mul(f.n, nd.t / 2.0)), 2.0 * c.width, e.len() - 1));
    }
    let deg = |i: usize| sk.adj[i].iter().filter(|&&j| center[j as usize].is_some()).count();
    let mut used_edge: HashSet<(u32, u32)> = HashSet::new();
    let mut chains: Vec<(Vec<usize>, bool)> = Vec::new();
    let next_of = |cur: usize, prev: usize| -> Option<usize> {
        sk.adj[cur].iter().map(|&j| j as usize).find(|&j| j != prev && center[j].is_some())
    };
    for s in 0..n {
        if center[s].is_none() || deg(s) == 2 {
            continue;
        }
        if deg(s) == 0 {
            continue;
        }
        for &j in &sk.adj[s] {
            let j = j as usize;
            if center[j].is_none() || used_edge.contains(&(s.min(j) as u32, s.max(j) as u32)) {
                continue;
            }
            let mut chain = vec![s, j];
            used_edge.insert((s.min(j) as u32, s.max(j) as u32));
            let (mut prev, mut cur) = (s, j);
            while deg(cur) == 2 {
                let Some(nx) = next_of(cur, prev) else { break };
                if !used_edge.insert((cur.min(nx) as u32, cur.max(nx) as u32)) {
                    break;
                }
                chain.push(nx);
                prev = cur;
                cur = nx;
            }
            chains.push((chain, false));
        }
    }
    // Pętle (wszystkie węzły stopnia 2).
    for s in 0..n {
        if center.get(s).is_none_or(|c| c.is_none()) || deg(s) != 2 {
            continue;
        }
        let Some(j) = next_of(s, usize::MAX) else { continue };
        if used_edge.contains(&(s.min(j) as u32, s.max(j) as u32)) {
            continue;
        }
        used_edge.insert((s.min(j) as u32, s.max(j) as u32));
        let mut chain = vec![s, j];
        let (mut prev, mut cur) = (s, j);
        while let Some(nx) = next_of(cur, prev) {
            if !used_edge.insert((cur.min(nx) as u32, cur.max(nx) as u32)) || nx == s {
                break;
            }
            chain.push(nx);
            prev = cur;
            cur = nx;
        }
        chains.push((chain, true));
    }
    for (chain, closed) in chains {
        let mut pts: Vec<P2> = Vec::with_capacity(chain.len());
        let mut widths = Vec::with_capacity(chain.len());
        for &i in &chain {
            let (p, w, _) = center[i].unwrap();
            if pts.last().is_none_or(|q: &P2| norm(sub(*q, p)) > 1e-5) {
                pts.push(p);
                widths.push(w);
            }
        }
        let inset = chain.iter().map(|&i| center[i].unwrap().2).min().unwrap_or(0);
        if pts.len() >= 2 {
            let closed = closed && pts.len() >= 3;
            out.push(RawLine { inset, pts, widths, closed });
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Wynik: linie w jednostkach całkowitych, szerokości linii, łączenie, uproszczenie.

/// Punkt w jednostkach całkowitych; współrzędne muszą być skończone (`wall_lines` odrzuca
/// linie z NaN wcześniej – rzutowanie zamieniłoby NaN na 0).
fn to_point(p: P2) -> Point {
    debug_assert!(p[0].is_finite() && p[1].is_finite());
    Point::new((p[0] * SCALE).round() as i64, (p[1] * SCALE).round() as i64)
}

/// Upraszcza linię: odcinki, których punkty odchylają się od cięciwy o mniej niż `tol` mm, a
/// szerokość zmienia się w nich o mniej niż `wtol`, stają się jednym odcinkiem o średniej
/// (ważonej długością) szerokości – ta sama objętość. Przy zmianie szerokości wierzchołek jest
/// podwojony (jak w [`medial::simplify`]), więc szerokość jest stała na każdym odcinku.
/// Pętla: punkt startu powtórzony na końcu, potem usunięty.
fn simplify_line(pts: &[P2], widths: &[f64], closed: bool, tol: f64, wtol: f64) -> (Vec<P2>, Vec<f64>) {
    let mut p: Vec<P2> = pts.to_vec();
    let mut w: Vec<f64> = widths.to_vec();
    if closed {
        p.push(p[0]);
        w.push(w[0]);
    }
    let n = p.len();
    let mut out_p = vec![p[0]];
    let mut out_w: Vec<f64> = Vec::new();
    let mut i = 0;
    while i + 1 < n {
        let mut j = i + 1;
        let (mut lo, mut hi) = (w[i].min(w[j]), w[i].max(w[j]));
        while j + 1 < n && j - i < 400 {
            let c = j + 1;
            let (nlo, nhi) = (lo.min(w[c]), hi.max(w[c]));
            if nhi - nlo > wtol {
                break;
            }
            let d = sub(p[c], p[i]);
            let len = norm(d);
            let ok = (i + 1..c).all(|m| {
                let q = sub(p[m], p[i]);
                if len < 1e-9 { norm(q) <= tol } else { (cross(d, q) / len).abs() <= tol && dot(q, d) >= -tol }
            });
            if !ok {
                break;
            }
            (lo, hi) = (nlo, nhi);
            j = c;
        }
        let (mut sw, mut sl) = (0.0, 0.0);
        for m in i..j {
            let l = norm(sub(p[m + 1], p[m]));
            sw += l * (w[m] + w[m + 1]) / 2.0;
            sl += l;
        }
        let mean = if sl > 0.0 { sw / sl } else { (w[i] + w[j]) / 2.0 };
        out_w.push(mean);
        out_p.push(p[j]);
        i = j;
    }
    // Wierzchołki z szerokościami: podwojony przy zmianie szerokości.
    let mut rp = vec![out_p[0]];
    let mut rw = vec![out_w.first().copied().unwrap_or(w[0])];
    for (k, &mw) in out_w.iter().enumerate() {
        if k > 0 && (mw - out_w[k - 1]).abs() > 1e-9 {
            rp.push(out_p[k]);
            rw.push(mw);
        }
        rp.push(out_p[k + 1]);
        rw.push(mw);
    }
    if closed {
        rp.pop();
        rw.pop();
        while rp.len() > 1 && rp.last() == rp.first() {
            rp.pop();
            rw.pop();
        }
        // Punkt startu w środku prostego odcinka o stałej szerokości – zbędny.
        let n = rp.len();
        if n >= 4 && (rw[n - 1] - rw[0]).abs() < 1e-9 && (rw[1] - rw[0]).abs() < 1e-9 {
            let (a, b, c) = (rp[n - 1], rp[0], rp[1]);
            let d = sub(c, a);
            let len = norm(d);
            if len > 1e-9
                && (cross(d, sub(b, a)) / len).abs() <= tol
                && dot(sub(b, a), d) > 0.0
                && dot(sub(c, b), d) > 0.0
            {
                rp.remove(0);
                rw.remove(0);
            }
        }
    }
    (rp, rw)
}

/// Łączy linie otwartego obwodu, których końce się stykają (np. linia środkowa przechodząca
/// w boczną w przejściu liczby linii). Pary końców (tej samej głębokości, bliżej niż
/// `threshold`) z siatki kubełków, łączone od najbliższych; linia nie łączy się sama ze sobą.
/// Najkrótsza otwarta linia ściany [mm] (niezależnie od `min_length_factor`).
const MIN_OPEN_LINE: f64 = 0.01;

/// Zszycie otwartych linii, potem Orca `min_length_factor` (`WallToolPaths::removeSmallLines`,
/// po `stitchToolPaths` jak w Cura / Orca): otwarte linie krótsze niż `factor · s1` (końcówki
/// ścian, kolce) pomijane; ostatnia drukowana linia wyspy zostaje.
fn stitch_and_filter(lines: &mut Vec<WallLine>, s1: f64, factor: f64) {
    stitch(lines, s1);
    if factor <= 0.5 {
        return;
    }
    let min_open = factor * s1;
    let short = |l: &WallLine| !l.closed && l.line.length_mm() < min_open;
    if lines.iter().all(short) {
        if let Some(k) =
            (0..lines.len()).max_by(|&a, &b| lines[a].line.length_mm().total_cmp(&lines[b].line.length_mm()))
        {
            lines.swap(0, k);
            lines.truncate(1);
        }
    } else {
        lines.retain(|l| !short(l));
    }
}

fn stitch(lines: &mut Vec<WallLine>, threshold: f64) {
    let open: Vec<usize> = (0..lines.len()).filter(|&i| !lines[i].closed && lines[i].line.points.len() >= 2).collect();
    if open.len() < 2 || threshold <= 0.0 {
        return;
    }
    let cell = (threshold * SCALE).max(1.0);
    let thr2 = (threshold * SCALE).powi(2);
    // Koniec `e`: linia `open[e / 2]`, początek (parzyste) albo koniec (nieparzyste).
    let end = |e: usize| {
        let pts = &lines[open[e / 2]].line.points;
        if e % 2 == 0 { pts[0] } else { *pts.last().unwrap() }
    };
    let key = |p: Point| ((p.x as f64 / cell).floor() as i64, (p.y as f64 / cell).floor() as i64);
    let mut grid: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
    for e in 0..2 * open.len() {
        grid.entry(key(end(e))).or_default().push(e);
    }
    let d2 = |a: Point, b: Point| ((a.x - b.x) as f64).powi(2) + ((a.y - b.y) as f64).powi(2);
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for e in 0..2 * open.len() {
        let (p, (cx, cy)) = (end(e), key(end(e)));
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &f in grid.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    if f / 2 > e / 2 && lines[open[e / 2]].inset == lines[open[f / 2]].inset {
                        let d = d2(p, end(f));
                        if d <= thr2 {
                            pairs.push((d, e, f));
                        }
                    }
                }
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    // Łańcuchy (zbiory rozłączne) – bez pętli z samych linii otwartych.
    let n = open.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    let mut partner = vec![usize::MAX; 2 * n];
    for (_, e, f) in pairs {
        if partner[e] != usize::MAX || partner[f] != usize::MAX {
            continue;
        }
        let (re, rf) = (root(&mut parent, e / 2), root(&mut parent, f / 2));
        if re == rf {
            continue;
        }
        parent[re] = rf;
        partner[e] = f;
        partner[f] = e;
    }
    if partner.iter().all(|&p| p == usize::MAX) {
        return;
    }
    // Składanie łańcuchów od wolnego końca.
    let mut used = vec![false; n];
    let mut merged: Vec<VarLine> = Vec::new();
    let mut insets = Vec::new();
    for s in 0..n {
        if used[s] {
            continue;
        }
        let entry = if partner[2 * s] == usize::MAX {
            2 * s
        } else if partner[2 * s + 1] == usize::MAX {
            2 * s + 1
        } else {
            continue; // środek łańcucha – złożony od jego końca
        };
        let mut line = VarLine { points: Vec::new(), widths: Vec::new() };
        let mut e = entry;
        loop {
            let j = e / 2;
            used[j] = true;
            let src = &lines[open[j]].line;
            let (mut pts, mut ws) = (src.points.clone(), src.widths.clone());
            if e % 2 == 1 {
                pts.reverse();
                ws.reverse();
            }
            let skip = usize::from(line.points.last() == pts.first());
            line.points.extend_from_slice(&pts[skip..]);
            line.widths.extend_from_slice(&ws[skip..]);
            let exit = e ^ 1;
            match partner[exit] {
                usize::MAX => break,
                f => e = f,
            }
        }
        insets.push(lines[open[s]].inset);
        merged.push(line);
    }
    let mut out: Vec<WallLine> = lines.iter().filter(|l| l.closed || l.line.points.len() < 2).cloned().collect();
    out.extend(insets.into_iter().zip(merged).map(|(inset, line)| WallLine { inset, line, closed: false }));
    *lines = out;
}

/// Czy linie są poprawne: skończone szerokości w granicach `(0, max_w]` i całe (punkty
/// i odcinki) w wyspie powiększonej o `tol` mm.
fn lines_valid(island: &ExPolygon, lines: &[WallLine], max_w: f64, tol: f64) -> bool {
    if lines.iter().any(|l| l.line.widths.iter().any(|w| !w.is_finite() || *w <= 0.0 || *w > max_w)) {
        return false;
    }
    let region = clip::offset(std::slice::from_ref(island), scaled(tol), Join::Miter);
    let paths: Vec<Polyline> = lines
        .iter()
        .map(|l| {
            let mut pts = l.line.points.clone();
            if l.closed && !pts.is_empty() {
                pts.push(pts[0]);
            }
            Polyline::new(pts)
        })
        .collect();
    // Punkt startu każdej linii w wyspie (linia o zerowej długości nie ma odcinków).
    if paths.iter().any(|p| p.points.first().is_none_or(|q| !region.iter().any(|e| e.contains(*q)))) {
        return false;
    }
    let total: f64 = paths.iter().map(Polyline::length_mm).sum();
    let inside: f64 = clip::clip_polylines(&paths, &region).iter().map(Polyline::length_mm).sum();
    total - inside <= 1e-3 + 1e-6 * total
}

/// Obwody Arachne wyspy. Szerokości linii – szerokości ekstruzji [mm]. `None` – szkielet się
/// nie udał albo dał niepoprawne linie (obwody klasyczne).
pub fn wall_lines(
    island: &ExPolygon,
    outer_w: f64,
    inner_w: f64,
    height: f64,
    walls: usize,
    min_bead: f64,
    ap: &ArachneParams,
) -> Option<(Vec<WallLine>, Vec<ExPolygon>)> {
    let k = height * (1.0 - PI / 4.0);
    let (s0, s1) = (spacing(outer_w, height), spacing(inner_w, height));
    if !(s0 > 0.0 && s1 > 0.0) || walls == 0 {
        return None;
    }
    let ap_layer = ArachneParams { min_bead_width: min_bead, ..*ap };
    // `min_feature_size` = 0 drukowałby dowolnie cienkie drzazgi – wtedy pół odstępu linii.
    let min_input = if ap.min_feature_size > 0.0 { (ap.min_feature_size - k).max(1e-3) } else { 0.5 * s0 };
    let st = Strategy::new(s0, s1, walls, min_input, (min_bead - k).max(1e-3), &ap_layer);
    let shrunk = clip::offset(std::slice::from_ref(island), -scaled((outer_w - s0) / 2.0), Join::Miter);
    let step = (0.5 * s1).clamp(0.05, 0.25);
    let mut raw = Vec::new();
    for ex in &shrunk {
        raw.extend(island_lines(ex, &st, &ap_layer, step)?);
    }
    let finite = |p: &P2| p[0].is_finite() && p[1].is_finite();
    if raw.iter().any(|r| !r.pts.iter().all(finite) || !r.widths.iter().all(|w| w.is_finite())) {
        return None;
    }
    // Odcinki przed zszyciem: krótsze niż pół odstępu (domyślne `min_length_factor` Orki) albo
    // mniej; nigdy linie zerowej długości.
    let min_open0 = (ap.min_length_factor.min(0.5) * s1).max(MIN_OPEN_LINE);
    let mut lines: Vec<WallLine> = raw
        .into_iter()
        .filter_map(|r| {
            let (pts, widths) = simplify_line(&r.pts, &r.widths, r.closed, 0.01, 0.02);
            let mut line = VarLine { points: Vec::with_capacity(pts.len()), widths: Vec::with_capacity(pts.len()) };
            for (q, w) in pts.iter().zip(&widths) {
                let pt = to_point(*q);
                // Punkty bliższe niż 1 µm po zaokrągleniu – tylko przy zmianie szerokości.
                if line
                    .points
                    .last()
                    .is_some_and(|l| l.distance_to(pt) < 1000.0 && *line.widths.last().unwrap() == w + k)
                {
                    continue;
                }
                line.points.push(pt);
                line.widths.push(w + k);
            }
            let len = line.length_mm();
            let ok = if r.closed {
                line.points.len() >= 3 && len >= s1
            } else {
                line.points.len() >= 2 && len >= min_open0 && line.points[0] != *line.points.last().unwrap()
            };
            ok.then_some(WallLine { inset: r.inset, line, closed: r.closed })
        })
        .collect();
    stitch_and_filter(&mut lines, s1, ap.min_length_factor);
    // Ostatnia kontrola: linia w powietrzu (poza wyspą) albo z absurdalną szerokością – obwody
    // klasyczne zamiast błędnej ekstruzji.
    let max_w = 2.0 * outer_w.max(inner_w).max(min_bead) + k;
    if !lines_valid(island, &lines, max_w, outer_w / 2.0 + 0.01) {
        return None;
    }
    // Wypełnienie: tam, gdzie zostaje więcej niż obwody z obu stron (węższe paski pokrywają
    // poszerzone obwody).
    let max = 2 * walls;
    let depth = s0 + (walls - 1) as f64 * s1;
    let open_r = (st.transition(max) - st.optimal_thickness(max)) / 2.0;
    let fill = clip::opening(&clip::offset(&shrunk, -scaled(depth), Join::Miter), scaled(open_r.max(0.0)));
    Some((lines, fill))
}

/// Czy wyspa ma fragmenty węższe niż wszystkie obwody z obu stron i wypełnienie. Gdy nie ma,
/// Arachne daje dokładnie obwody klasyczne (stała szerokość, nominalne położenia) – liczymy je
/// zwykłymi przesunięciami, bez szkieletu.
pub fn needs_arachne(
    island: &ExPolygon,
    outer_w: f64,
    inner_w: f64,
    height: f64,
    walls: usize,
    min_bead: f64,
    ap: &ArachneParams,
) -> bool {
    let k = height * (1.0 - PI / 4.0);
    let (s0, s1) = (spacing(outer_w, height), spacing(inner_w, height));
    let ap_layer = ArachneParams { min_bead_width: min_bead, ..*ap };
    let st = Strategy::new(s0, s1, walls, 0.0, 0.0, &ap_layer);
    // Grubość (wyspy), od której mieszczą się wszystkie obwody i wypełnienie, z zapasem na
    // histerezę przejść.
    let full = st.transition(2 * walls) + k + ap.filter_deviation.max(0.0);
    let base = std::slice::from_ref(island);
    let opened = clip::opening(base, scaled(full / 2.0));
    !clip::opening(&clip::difference(base, &opened), scaled(0.01)).is_empty()
}

/// Wynik wyspy bez linii: za cienka (pomijana) tylko wtedy, gdy nie ma też wnętrza. Wnętrze
/// bez obwodów oznacza, że szkielet zgubił linie – `None`, obwody klasyczne zamiast znikającej
/// wyspy.
fn without_lines(island: &ExPolygon, fill: &[ExPolygon]) -> Option<IslandWalls> {
    fill.is_empty().then(|| IslandWalls { island: island.clone(), too_thin: true, ..Default::default() })
}

/// Obwody wyspy generatorem Arachne; `None` – nie udało się (obwody klasyczne).
pub fn make_walls(
    island: &ExPolygon,
    p: &Params,
    ap: &ArachneParams,
    height: f64,
    first_layer: bool,
) -> Option<IslandWalls> {
    let (outer_w, inner_w) =
        if first_layer { (p.first_layer_width, p.first_layer_width) } else { (p.outer_wall_width, p.inner_wall_width) };
    let min_bead = if first_layer { ap.first_layer_min_bead_width } else { ap.min_bead_width };
    let ap = &ArachneParams { min_length_factor: if first_layer { 0.5 } else { ap.min_length_factor }, ..*ap };
    let n = p.wall_loops;
    if !needs_arachne(island, outer_w, inner_w, height, n, min_bead, ap) {
        return None;
    }
    let (lines, fill) = wall_lines(island, outer_w, inner_w, height, n, min_bead, ap)?;
    if lines.is_empty() {
        return without_lines(island, &fill);
    }
    let mut out = IslandWalls { island: island.clone(), fill_area: fill, ..Default::default() };
    out.widths = (0..n).map(|d| if d == 0 { outer_w } else { inner_w }).collect();
    out.walls = vec![Vec::new(); n];
    for l in lines {
        let nominal = out.widths.get(l.inset).copied();
        let constant =
            l.closed && nominal.is_some_and(|w| l.line.widths.iter().all(|x| (x - w).abs() <= CONSTANT_WIDTH_TOL));
        if constant {
            let mut pts = l.line.points;
            pts.dedup();
            out.walls[l.inset].push(Polygon::new(pts));
        } else {
            out.var_walls.push(l);
        }
    }
    // Szczeliny: wąskie resztki wnętrza, w których nie mieści się linia wypełnienia.
    if p.gap_fill && !out.fill_area.is_empty() {
        let infill_s = spacing(p.infill_width, height);
        let covered = clip::opening(&out.fill_area, scaled(infill_s / 2.0));
        let min_gap = 0.25 * inner_w;
        let gaps = clip::opening(&clip::difference(&out.fill_area, &covered), scaled(min_gap / 2.0));
        for l in medial::centerlines(&gaps, 0.04) {
            for part in medial::split_by_width(&medial::decimate(&l, 0.05), min_gap, 2.0 * inner_w) {
                if part.length_mm() >= 2.0 * inner_w {
                    out.gaps.push(part);
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strat() -> Strategy {
        Strategy::new(0.4, 0.4, 2, 0.1, 0.34, &ArachneParams::default())
    }

    #[test]
    fn bead_counts_grow_with_thickness() {
        let st = strat();
        let counts: Vec<usize> =
            [0.05, 0.2, 0.4, 0.6, 0.7, 0.8, 1.1, 1.2, 1.5, 1.6, 2.5].iter().map(|&t| st.optimal_count(t)).collect();
        // Monotonicznie, z ograniczeniem do 2 · 2 linii (+1 = wypełnienie).
        assert!(counts.windows(2).all(|w| w[0] <= w[1]), "{counts:?}");
        assert_eq!(counts[0], 0);
        assert_eq!(counts[1], 1);
        assert_eq!(*counts.last().unwrap(), 5);
        // Progi przejść zgodne z liczbą linii.
        for c in 0..5 {
            let t = st.transition(c);
            assert_eq!(st.optimal_count(t - 1e-6), c, "c = {c}");
            assert!(st.optimal_count(t + 1e-6) > c, "c = {c}");
        }
    }

    #[test]
    fn beads_fill_the_thickness() {
        let st = strat();
        for &t in &[0.3, 0.5, 0.75, 0.9, 1.25, 1.45, 1.6] {
            let c = st.optimal_count(t);
            let (w, l) = st.full(t, c);
            if c <= st.max {
                let sum: f64 = w.iter().sum();
                assert!((sum - t.max(st.min_output)).abs() < 1e-9 || (c == 1 && sum >= t), "t = {t}: {w:?}");
                // Linie stykają się bez nakładania.
                for i in 1..l.len() {
                    assert!((l[i] - l[i - 1] - (w[i] + w[i - 1]) / 2.0).abs() < 1e-9);
                }
            }
            assert!(w.iter().all(|&x| x >= st.min_output - 1e-9), "t = {t}: {w:?}");
        }
        // Szeroko: obwody w nominalnych miejscach z obu stron.
        let (w, l) = st.full(5.0, 5);
        assert_eq!(w, vec![0.4; 4]);
        assert!((l[0] - 0.2).abs() < 1e-12 && (l[1] - 0.6).abs() < 1e-12);
        assert!((l[3] - 4.8).abs() < 1e-12 && (l[2] - 4.4).abs() < 1e-12);
    }

    #[test]
    fn mixing_keeps_coverage() {
        // Przejście 2 → 3 linie: krawędź wewnętrzna linii bocznych + linia środkowa = grubość.
        let st = strat();
        let t = st.transition(2);
        let (a, b) = (st.half(t, 2), st.half(t, 3));
        for w in [0.5, 0.7, 1.0] {
            let m = mix(&b, w, &a, t);
            let side = m[0].loc + m[0].width / 2.0;
            let center = 2.0 * m[1].width;
            assert!((2.0 * side + center - t).abs() < 1e-9, "w = {w}");
        }
    }
}

#[cfg(test)]
mod shape_tests {
    use super::*;

    pub(super) const H: f64 = 0.2;
    pub(super) const W: f64 = 0.45;

    pub(super) fn poly(pts: &[(f64, f64)]) -> ExPolygon {
        let mut c = Polygon::new(pts.iter().map(|&(x, y)| Point::from_mm(x, y)).collect());
        if !c.is_ccw() {
            c.reverse();
        }
        ExPolygon { contour: c, holes: Vec::new() }
    }

    pub(super) fn rect(w: f64, h: f64) -> ExPolygon {
        poly(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)])
    }

    pub(super) fn run(ex: &ExPolygon, walls: usize) -> (Vec<WallLine>, Vec<ExPolygon>) {
        wall_lines(ex, W, W, H, walls, 0.85 * 0.4, &ArachneParams::default()).expect("triangulacja")
    }

    /// Pasy linii (bez zaokrąglonych końców) jako wielokąty: (suma pól, pole sumy, pokrycie wyspy).
    pub(super) fn coverage(ex: &ExPolygon, lines: &[WallLine], fill: &[ExPolygon]) -> (f64, f64, f64) {
        let k = H * (1.0 - PI / 4.0);
        let mut quads = Vec::new();
        let mut sum = 0.0;
        for l in lines {
            let n = l.line.points.len();
            let segs = if l.closed { n } else { n - 1 };
            for i in 0..segs {
                let (a, b) = (l.line.points[i], l.line.points[(i + 1) % n]);
                let w = (l.line.widths[i] + l.line.widths[(i + 1) % n]) / 2.0 - k;
                let len = a.distance_to(b);
                if len <= 0.0 {
                    continue;
                }
                let (dx, dy) = ((b.x - a.x) as f64 / len, (b.y - a.y) as f64 / len);
                let h = scaled(w / 2.0) as f64;
                let (nx, ny) = (-dy * h, dx * h);
                let q = |p: Point, s: f64| Point::new(p.x + (nx * s) as i64, p.y + (ny * s) as i64);
                let mut c = Polygon::new(vec![q(a, -1.0), q(b, -1.0), q(b, 1.0), q(a, 1.0)]);
                if !c.is_ccw() {
                    c.reverse();
                }
                sum += len / SCALE * w;
                quads.push(ExPolygon { contour: c, holes: Vec::new() });
            }
        }
        quads.extend(fill.iter().cloned());
        sum += clip::area_mm2(fill);
        let union = clip::union(&quads);
        let k2 = scaled(k / 2.0);
        let target = clip::offset(std::slice::from_ref(ex), -k2, Join::Miter);
        let covered = clip::area_mm2(&clip::intersection(&union, &target)) / clip::area_mm2(&target).max(1e-9);
        (sum, clip::area_mm2(&union), covered)
    }

    /// Linie przecinające prostą x = `x` (liczba linii w poprzek klina).
    fn crossings(lines: &[WallLine], x: f64) -> usize {
        let xs = scaled(x);
        lines
            .iter()
            .map(|l| {
                let n = l.line.points.len();
                let segs = if l.closed { n } else { n - 1 };
                (0..segs)
                    .filter(|&i| {
                        let (a, b) = (l.line.points[i], l.line.points[(i + 1) % n]);
                        (a.x < xs) != (b.x < xs)
                    })
                    .count()
            })
            .sum()
    }

    fn check_quality(name: &str, ex: &ExPolygon, lines: &[WallLine], fill: &[ExPolygon], min_cover: f64) {
        let (sum, union, cover) = coverage(ex, lines, fill);
        assert!(cover >= min_cover, "{name}: pokrycie {cover:.3}");
        // Nakładanie się linii (poza nieuniknionymi stykami na zakrętach) – kilka procent.
        assert!((sum - union) / sum <= 0.05, "{name}: nakładanie {:.3}", (sum - union) / sum);
        let grown = clip::offset(std::slice::from_ref(ex), scaled(0.01), Join::Miter);
        for l in lines {
            for p in &l.line.points {
                assert!(grown.iter().any(|e| e.contains(*p)), "{name}: punkt {p:?} poza wyspą");
            }
        }
    }

    #[test]
    fn square_gets_two_constant_loops_like_classic() {
        let (lines, fill) = run(&rect(20.0, 20.0), 2);
        assert_eq!(lines.len(), 2);
        let k = H * (1.0 - PI / 4.0);
        let s = W - k;
        for l in &lines {
            assert!(l.closed);
            assert!(l.line.widths.iter().all(|w| (w - W).abs() < 1e-9), "{:?}", l.line.widths);
            // Prostokąt: 4 narożniki w nominalnej odległości od brzegu.
            let d = if l.inset == 0 { W / 2.0 } else { W / 2.0 + s };
            let mut pts = l.line.points.clone();
            pts.dedup();
            assert_eq!(pts.len(), 4, "{pts:?}");
            for p in pts {
                for c in [p.x, p.y] {
                    let c = c as f64 / SCALE;
                    assert!((c - d).abs() < 2e-3 || (c - (20.0 - d)).abs() < 2e-3, "{c} vs {d}");
                }
            }
        }
        // Wnętrze jak w obwodach klasycznych: krawędź wewnętrzna drugiego obwodu.
        let edge = W / 2.0 + s + s / 2.0;
        assert!((clip::area_mm2(&fill) - (20.0 - 2.0 * edge).powi(2)).abs() < 0.05, "{}", clip::area_mm2(&fill));
    }

    #[test]
    fn thin_walls_are_filled_with_matching_beads() {
        let k = H * (1.0 - PI / 4.0);
        // 0,5 mm: jedna linia środkowa o szerokości ściany.
        let ex = rect(10.0, 0.5);
        let (lines, fill) = run(&ex, 2);
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].closed);
        assert!(lines[0].line.widths.iter().all(|w| (w - 0.5).abs() < 0.01), "{:?}", lines[0].line.widths);
        assert!(lines[0].line.length_mm() > 9.0);
        check_quality("0,5", &ex, &lines, &fill, 0.94);
        // 0,8 i 1,2 mm: dwie linie (jedna pętla) dzielące grubość po połowie.
        for t in [0.8, 1.2] {
            let ex = rect(10.0, t);
            let (lines, fill) = run(&ex, 2);
            assert_eq!(lines.len(), 1, "{t}");
            assert!(lines[0].closed);
            let want = (t - k) / 2.0 + k;
            assert!(lines[0].line.widths.iter().all(|w| (w - want).abs() < 0.01), "{t}: {:?}", lines[0].line.widths);
            assert!(fill.is_empty());
            check_quality(&format!("{t}"), &ex, &lines, &fill, 0.95);
        }
        // Za cienkie (poniżej `min_feature_size`) – nic.
        assert!(run(&rect(10.0, 0.08), 2).0.is_empty());
    }

    #[test]
    fn min_length_factor_drops_short_open_lines() {
        // 2 × 1,3 mm: pętla i krótka (ok. 0,7 mm) linia środkowa.
        let lines = |factor: f64| {
            let ap = ArachneParams { min_length_factor: factor, ..ArachneParams::default() };
            let (lines, _) = wall_lines(&rect(2.0, 1.3), W, W, H, 2, 0.85 * 0.4, &ap).expect("triangulacja");
            (lines.iter().filter(|l| l.closed).count(), lines.iter().filter(|l| !l.closed).count())
        };
        assert_eq!(lines(0.5), (1, 1));
        // Próg 3 × odstęp linii (ok. 1,2 mm): linia środkowa znika, pętla zostaje.
        assert_eq!(lines(3.0), (1, 0));
        // Sama krótka linia (pas 1,5 × 0,5 mm): ostatnia drukowana linia zostaje.
        let ap = ArachneParams { min_length_factor: 25.0, ..ArachneParams::default() };
        let (only, _) = wall_lines(&rect(1.5, 0.5), W, W, H, 2, 0.85 * 0.4, &ap).expect("triangulacja");
        assert_eq!(only.len(), 1);
    }

    #[test]
    fn min_length_factor_applies_after_stitching() {
        // Ściana rozbita na trzy kawałki po 0,5 mm (koniec przy początku następnego): po zszyciu
        // 1,5 mm – zostaje przy progu 2 × 0,4 mm; pojedynczy kawałek 0,5 mm obok – usunięty.
        let piece = |x0: f64, x1: f64| WallLine {
            inset: 1,
            line: VarLine { points: vec![Point::from_mm(x0, 0.0), Point::from_mm(x1, 0.0)], widths: vec![0.45, 0.45] },
            closed: false,
        };
        let mut lines = vec![piece(0.0, 0.5), piece(0.5, 1.0), piece(1.0, 1.5), piece(5.0, 5.5)];
        stitch_and_filter(&mut lines, 0.4, 2.0);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!((lines[0].line.length_mm() - 1.5).abs() < 1e-6);
        // Współczynnik ≤ 0,5: bez filtra.
        let mut lines = vec![piece(0.0, 0.5), piece(5.0, 5.1)];
        stitch_and_filter(&mut lines, 0.4, 0.0);
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn wedge_transitions_between_bead_counts() {
        // Klin 0 → 3 mm na 20 mm: liczba linii w poprzek rośnie od 1 do 4 (2 obwody z każdej strony).
        let ex = poly(&[(0.0, 0.0), (20.0, -1.5), (20.0, 1.5)]);
        let (lines, fill) = run(&ex, 2);
        let counts: Vec<usize> = (1..20).map(|x| crossings(&lines, x as f64)).collect();
        assert!(counts.windows(2).all(|w| w[0] <= w[1]), "{counts:?}");
        assert_eq!(crossings(&lines, 0.4), 0); // 0,06 mm – poniżej `min_feature_size`
        assert_eq!(counts[0], 1, "{counts:?}");
        assert!(counts.contains(&1) && counts.contains(&2) && counts.contains(&3) && counts.contains(&4), "{counts:?}");
        // Szerokości w granicach strategii (min_bead … ok. 1,5 × linia).
        for l in &lines {
            assert!(l.line.widths.iter().all(|&w| (0.1..0.75).contains(&w)), "{:?}", l.line.widths);
        }
        // Za grubym końcem wnętrze dostaje wypełnienie.
        assert!(!fill.is_empty());
        check_quality("klin", &ex, &lines, &fill, 0.97);
    }

    #[test]
    fn letter_like_shapes_are_covered() {
        // „E” z kresek 0,6 mm i „O” – pierścień 0,9 mm.
        let e = poly(&[
            (0.0, 0.0),
            (4.0, 0.0),
            (4.0, 0.6),
            (0.6, 0.6),
            (0.6, 2.7),
            (3.0, 2.7),
            (3.0, 3.3),
            (0.6, 3.3),
            (0.6, 5.4),
            (4.0, 5.4),
            (4.0, 6.0),
            (0.0, 6.0),
        ]);
        let (lines, fill) = run(&e, 2);
        check_quality("E", &e, &lines, &fill, 0.9);
        let circle = |r: f64, n: usize| {
            poly(
                &(0..n)
                    .map(|i| {
                        let a = i as f64 / n as f64 * 2.0 * PI;
                        (r * a.cos(), r * a.sin())
                    })
                    .collect::<Vec<_>>(),
            )
        };
        let mut o = circle(3.0, 90);
        let mut hole = circle(2.1, 70).contour;
        hole.reverse();
        o.holes.push(hole);
        let (lines, fill) = run(&o, 2);
        // Dwie pętle (zewnętrzna i przy otworze), szerokość ok. połowy pierścienia.
        assert_eq!(lines.iter().filter(|l| l.closed).count(), 2, "{}", lines.len());
        check_quality("O", &o, &lines, &fill, 0.95);
    }

    #[test]
    fn circle_loops_follow_the_offset_curve() {
        let n = 200;
        let ex = poly(
            &(0..n)
                .map(|i| {
                    let a = i as f64 / n as f64 * 2.0 * PI;
                    (10.0 * a.cos(), 10.0 * a.sin())
                })
                .collect::<Vec<_>>(),
        );
        let (lines, _) = run(&ex, 2);
        assert_eq!(lines.len(), 2);
        let inr = 10.0 * (PI / n as f64).cos();
        for l in &lines {
            let want = inr - if l.inset == 0 { W / 2.0 } else { W / 2.0 + W - H * (1.0 - PI / 4.0) };
            for p in &l.line.points {
                let r = (p.x as f64).hypot(p.y as f64) / SCALE;
                assert!((r - want).abs() < 0.015, "{r} vs {want}");
            }
        }
    }

    /// Długość linii poza wyspą powiększoną o `seg_tol` mm; wszystkie punkty muszą leżeć
    /// w wyspie powiększonej o `pt_tol` mm.
    fn outside_len(ex: &ExPolygon, lines: &[WallLine], pt_tol: f64, seg_tol: f64) -> f64 {
        let near = clip::offset(std::slice::from_ref(ex), scaled(pt_tol), Join::Miter);
        let region = clip::offset(std::slice::from_ref(ex), scaled(seg_tol), Join::Miter);
        let paths: Vec<Polyline> = lines
            .iter()
            .map(|l| {
                let mut p = l.line.points.clone();
                if l.closed {
                    p.push(p[0]);
                }
                Polyline::new(p)
            })
            .collect();
        for l in lines {
            for q in &l.line.points {
                assert!(near.iter().any(|e| e.contains(*q)), "punkt {q:?} poza wyspą");
            }
        }
        let total: f64 = paths.iter().map(Polyline::length_mm).sum();
        total - clip::clip_polylines(&paths, &region).iter().map(Polyline::length_mm).sum::<f64>()
    }

    #[test]
    fn spiky_outlines_do_not_extrude_through_air() {
        // Gwiazda 0,3 mm: trójkąty-drzazgi z odległymi środkami okręgów (linia 23 mm za wyspą).
        let star = poly(&[
            (0.246085, 0.0),
            (0.00665, 0.004274),
            (0.138285, 0.302803),
            (-0.005729, 0.039843),
            (-0.063247, 0.072991),
            (-0.235622, 0.069185),
            (-0.311704, -0.091525),
            (-0.18263, -0.210766),
            (-0.031419, -0.218521),
            (0.019791, -0.043337),
            (0.101276, -0.065086),
        ]);
        // Głębokie wcięcie: proste przesuniętych krawędzi przecinały się po drugiej stronie.
        let notch = poly(&[
            (0.021548, 0.0),
            (0.935975, 0.935975),
            (0.0, 2.766179),
            (-2.215448, 2.215448),
            (-0.7169, 0.0),
            (-1.01231, -1.01231),
            (0.0, -2.528745),
            (1.844206, -1.844206),
        ]);
        for ex in [star, notch] {
            if let Some((lines, _)) = wall_lines(&ex, W, W, H, 2, 0.34, &ArachneParams::default()) {
                assert!(outside_len(&ex, &lines, 0.02, 0.02) < 1e-3);
            }
        }
    }

    /// Generator LCG (powtarzalny).
    struct Lcg(u64);
    impl Lcg {
        fn f(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 33) as f64) / ((1u64 << 31) as f64)
        }
    }

    /// Losowe kształty: gwiazdy (ostre i łagodne), pierścienie z poszarpanym otworem, cienkie
    /// paski z zadziorami; skale 0,3–10 mm.
    fn random_shape(r: &mut Lcg, i: usize) -> ExPolygon {
        let scale = [0.3, 1.0, 3.0, 10.0][(i / 4) % 4];
        let circle = |r: &mut Lcg, n: usize, lo: f64, amp: f64| -> Vec<(f64, f64)> {
            (0..n)
                .map(|k| {
                    let a = k as f64 / n as f64 * 2.0 * PI;
                    let rad = scale * (lo + amp * r.f());
                    (rad * a.cos(), rad * a.sin())
                })
                .collect()
        };
        match i % 4 {
            0 => {
                let n = 5 + (r.f() * 80.0) as usize;
                poly(&circle(r, n, 0.0, 1.2))
            }
            1 => {
                let n = 5 + (r.f() * 80.0) as usize;
                poly(&circle(r, n, 0.7, 0.36))
            }
            2 => {
                let mut ex = poly(&circle(r, 40, 0.975, 0.05));
                let mut hole = poly(&circle(r, 20, 0.7, 0.2)).contour;
                hole.reverse();
                ex.holes.push(hole);
                ex
            }
            _ => {
                let (w, l) = (0.05 + r.f() * scale * 0.3, scale * 3.0);
                let mut j = || (r.f() - 0.5) * 0.1;
                poly(&[
                    (0.0, 0.0),
                    (l / 3.0, j()),
                    (2.0 * l / 3.0, j()),
                    (l, 0.0),
                    (l, w),
                    (l / 2.0, w + j()),
                    (0.0, w),
                ])
            }
        }
    }

    fn fuzz(count: usize, seed: u64) {
        let mut r = Lcg(seed);
        let ap = ArachneParams::default();
        for i in 0..count {
            let ex = random_shape(&mut r, i);
            let res = std::panic::catch_unwind(|| wall_lines(&ex, W, W, H, 2, 0.34, &ap));
            let Ok(res) = res else { panic!("panika dla kształtu {i}: {:?}", ex) };
            if let Some((lines, _)) = res {
                for l in &lines {
                    assert!(l.line.widths.iter().all(|w| w.is_finite() && *w > 0.0 && *w < 1.3), "{i}: {l:?}");
                }
                // Punkty przy wyspie; odcinki co najwyżej ścinają wcięcie w granicach kontroli
                // `wall_lines` (pół szerokości linii).
                let out = outside_len(&ex, &lines, 0.02, W / 2.0 + 0.01);
                assert!(out < 1e-3, "kształt {i}: {out} mm poza wyspą: {ex:?}");
            }
        }
    }

    #[test]
    fn random_shapes_stay_inside_island() {
        fuzz(1000, 777);
    }

    /// Pełny przebieg (kilkanaście sekund w trybie release): `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn random_shapes_stay_inside_island_large() {
        fuzz(20_000, 777);
        fuzz(5_000, 4242);
    }

    #[test]
    fn guard_rejects_lines_outside_or_with_bad_widths() {
        let ex = rect(10.0, 10.0);
        let line = |pts: &[(f64, f64)], w: f64| WallLine {
            inset: 0,
            line: VarLine {
                points: pts.iter().map(|&(x, y)| Point::from_mm(x, y)).collect(),
                widths: vec![w; pts.len()],
            },
            closed: false,
        };
        let ok = line(&[(1.0, 1.0), (9.0, 9.0)], 0.45);
        assert!(lines_valid(&ex, std::slice::from_ref(&ok), 1.0, 0.01));
        // Odcinek przez powietrze (oba końce w wyspie, środek poza – wcięcie nie istnieje
        // w prostokącie, więc koniec poza).
        assert!(!lines_valid(&ex, &[line(&[(1.0, 1.0), (30.0, 9.0)], 0.45)], 1.0, 0.01));
        assert!(!lines_valid(&ex, &[ok.clone(), line(&[(1.0, 1.0), (2.0, 2.0)], f64::NAN)], 1.0, 0.01));
        assert!(!lines_valid(&ex, &[line(&[(1.0, 1.0), (2.0, 2.0)], 5.0)], 1.0, 0.01));
        // Litera U: odcinek łączący ramiona przechodzi nad wcięciem.
        let u = poly(&[(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (4.0, 6.0), (4.0, 2.0), (2.0, 2.0), (2.0, 6.0), (0.0, 6.0)]);
        assert!(!lines_valid(&u, &[line(&[(1.0, 5.0), (5.0, 5.0)], 0.45)], 1.0, 0.01));
        assert!(lines_valid(&u, &[line(&[(1.0, 5.0), (1.0, 1.0), (5.0, 1.0), (5.0, 5.0)], 0.45)], 1.0, 0.01));
    }

    #[test]
    fn empty_lines_with_interior_fall_back_to_classic() {
        let ex = rect(10.0, 10.0);
        assert!(without_lines(&ex, &[]).is_some_and(|w| w.too_thin));
        assert!(without_lines(&ex, &[rect(5.0, 5.0)]).is_none());
    }

    #[test]
    fn stitch_joins_many_pieces_into_one_chain() {
        // 1000 kawałków jednej linii (pomieszane, część odwrócona) – ponad dawny limit 400.
        let n = 1000;
        let mut lines: Vec<WallLine> = (0..n)
            .map(|i| {
                let (a, b) = (Point::from_mm(i as f64 * 0.5, 0.0), Point::from_mm((i + 1) as f64 * 0.5, 0.0));
                let pts = if i % 3 == 0 { vec![b, a] } else { vec![a, b] };
                WallLine { inset: 1, line: VarLine { points: pts, widths: vec![0.45, 0.45] }, closed: false }
            })
            .collect();
        let mut r = Lcg(1);
        for i in (1..n).rev() {
            lines.swap(i, (r.f() * (i + 1) as f64) as usize % (i + 1));
        }
        // Linia innej głębokości i pętla zostają bez zmian.
        lines.push(WallLine {
            inset: 0,
            line: VarLine { points: vec![Point::from_mm(0.0, 0.0), Point::from_mm(0.0, 5.0)], widths: vec![0.45; 2] },
            closed: false,
        });
        lines.push(WallLine { inset: 1, line: lines[0].line.clone(), closed: true });
        let t = std::time::Instant::now();
        stitch(&mut lines, 0.4);
        assert!(t.elapsed().as_secs_f64() < 2.0);
        assert_eq!(lines.len(), 3);
        let chain = lines.iter().find(|l| l.inset == 1 && !l.closed).unwrap();
        assert_eq!(chain.line.points.len(), n + 1);
        assert!((chain.line.length_mm() - n as f64 * 0.5).abs() < 1e-6);
        assert_eq!(chain.line.widths.len(), chain.line.points.len());
    }

    #[test]
    fn zero_min_feature_size_skips_slivers() {
        let ap = ArachneParams { min_feature_size: 0.0, ..ArachneParams::default() };
        let (lines, _) = wall_lines(&rect(10.0, 0.1), W, W, H, 2, 0.34, &ap).unwrap();
        assert!(lines.is_empty());
        let (lines, _) = wall_lines(&rect(10.0, 0.5), W, W, H, 2, 0.34, &ap).unwrap();
        assert_eq!(lines.len(), 1);
    }
}
