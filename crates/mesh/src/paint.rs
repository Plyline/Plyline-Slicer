// SPDX-License-Identifier: AGPL-3.0-or-later
//! Malowanie trójkątów siatki: szew i podpory (wymuszone / zablokowane) oraz kolory
//! (filamenty, malowanie wielomateriałowe).
//!
//! Stan jak `EnforcerBlockerType` w PrusaSlicerze: 0 – brak, 1 – wymuszone (enforcer),
//! 2 – zablokowane (blocker); w kanale kolorów 0 = filament obiektu, n = filament n. Trójkąt może być malowany w całości albo podzielony na
//! mniejsze (pędzel dzieli trójkąty przecinane przez brzeg okręgu) – wtedy jego stan to
//! drzewo podziału [`Tree`] o geometrii jak `TriangleSelector` PrusaSlicera. W 3MF zapisywany
//! jako tekst `TriangleSelector` (atrybuty `slic3rpe:custom_supports` / `slic3rpe:custom_seam`
//! PrusaSlicera i `paint_supports` / `paint_seam` OrcaSlicera / Bambu Studio; kolory –
//! `slic3rpe:mmu_segmentation` / `paint_color`), więc podział przenosi się między programami
//! w obie strony. Stany powyżej 2 mają zapis rozszerzony: półbajt `0b1100`, potem tyle półbajtów
//! `0b1111`, ile pełnych 15 mieści się w `stan − 3`, i reszta (jak `TriangleSelector::serialize`
//! w Bambu Studio; dla stanów do 32 to ten sam zapis co w OrcaSlicerze: `0b1111` i `stan − 18`,
//! do 16 – co w PrusaSlicerze).

use crate::TriangleMesh;
use core_geom::Vec3;
use std::collections::BTreeMap;

/// Brak malowania.
pub const NONE: u8 = 0;
/// Wymuszone (szew tutaj / podpory tutaj).
pub const ENFORCER: u8 = 1;
/// Zablokowane (bez szwu / bez podpór).
pub const BLOCKER: u8 = 2;

/// Największy stan koloru (numer filamentu) możliwy do zapisania (Bambu Studio
/// `MAX_FILAMENT_COUNT`: 32 filamenty fizyczne + 64 mieszane).
pub const MAX_STATE: u8 = 96;

/// Największa głębokość drzewa podziału przy odczycie (ochrona przed uszkodzonym plikiem).
const MAX_DEPTH: usize = 48;

/// Drzewo podziału trójkąta (jak `TriangleSelector::Triangle` PrusaSlicera).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tree {
    /// Niepodzielony (pod)trójkąt w danym stanie.
    Leaf(u8),
    /// Podział: `sides` – liczba dzielonych boków (1–3, dzieci: `sides + 1`),
    /// `special` – bok dzielony (1) albo zachowany (2), dla 3 zawsze 0.
    Split { sides: u8, special: u8, children: Vec<Tree> },
}

/// Środek odcinka.
fn mid(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0, (a.z + b.z) / 2.0)
}

/// Trójkąty-dzieci podziału jak w `TriangleSelector::perform_split` (kolejność dzieci ta sama).
pub fn split_children(tri: [Vec3; 3], sides: u8, special: u8) -> Vec<[Vec3; 3]> {
    let s = special as usize % 3;
    let (a, b, c) = (tri[s], tri[(s + 1) % 3], tri[(s + 2) % 3]);
    match sides {
        1 => {
            let m = mid(c, b);
            vec![[a, b, m], [m, c, a]]
        }
        2 => {
            let (mab, mac) = (mid(b, a), mid(a, c));
            vec![[a, mab, mac], [mab, b, mac], [b, c, mac]]
        }
        3 => {
            let (mab, mbc, mca) = (mid(b, a), mid(c, b), mid(a, c));
            vec![[a, mab, mca], [mab, b, mbc], [mbc, c, mca], [mab, mbc, mca]]
        }
        _ => vec![tri],
    }
}

impl Tree {
    /// Odczytuje tekst `TriangleSelector` (cyfry szesnastkowe, pierwszy półbajt to ostatni znak).
    /// Stany powyżej 2 (numery filamentów z malowania kolorów) stają się [`NONE`].
    /// `None` dla pustego albo uszkodzonego tekstu.
    pub fn parse(text: &str) -> Option<Tree> {
        Self::parse_with(text, false)
    }

    /// Jak [`Tree::parse`], ale z zachowaniem stanów rozszerzonych (kanał kolorów).
    pub fn parse_color(text: &str) -> Option<Tree> {
        Self::parse_with(text, true)
    }

    fn parse_with(text: &str, extended: bool) -> Option<Tree> {
        let nibbles: Vec<u8> =
            text.trim().chars().rev().map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?;
        let mut pos = 0;
        let tree = Self::read(&nibbles, &mut pos, 0, extended)?;
        Some(tree.simplified())
    }

    fn read(nibbles: &[u8], pos: &mut usize, depth: usize, extended: bool) -> Option<Tree> {
        if depth > MAX_DEPTH {
            return None;
        }
        let code = *nibbles.get(*pos)?;
        *pos += 1;
        let sides = code & 0b11;
        if sides == 0 {
            let state = if code & 0b1100 == 0b1100 {
                // Każdy półbajt 0b1111 dodaje 15; numer kończy pierwszy inny półbajt, który musi
                // istnieć (ucięty tekst = uszkodzony).
                let mut n: u32 = 3;
                loop {
                    let next = *nibbles.get(*pos)?;
                    *pos += 1;
                    n += next as u32;
                    if next != 0b1111 {
                        break;
                    }
                    if n > u8::MAX as u32 {
                        return None;
                    }
                }
                let n = u8::try_from(n).ok()?;
                if extended { n } else { NONE }
            } else {
                code >> 2
            };
            return Some(Tree::Leaf(state));
        }
        let special = if sides == 3 { 0 } else { code >> 2 };
        if special == 3 {
            return None;
        }
        // Dzieci zapisane od ostatniego (zgodność z PrusaSlicerem 2.3.1).
        let mut children: Vec<Tree> =
            (0..=sides).map(|_| Self::read(nibbles, pos, depth + 1, extended)).collect::<Option<_>>()?;
        children.reverse();
        Some(Tree::Split { sides, special, children })
    }

    /// Tekst `TriangleSelector` drzewa.
    pub fn encode(&self) -> String {
        fn write(t: &Tree, out: &mut Vec<u8>) {
            match t {
                Tree::Leaf(s) if *s <= 2 => out.push(s << 2),
                // Stany rozszerzone: znacznik 0b1100 i numer w kolejnych półbajtach.
                Tree::Leaf(s) => {
                    let mut n = (*s).min(MAX_STATE) - 3;
                    out.push(0b1100);
                    while n >= 15 {
                        out.push(0b1111);
                        n -= 15;
                    }
                    out.push(n);
                }
                Tree::Split { sides, special, children } => {
                    out.push(sides | (if *sides == 3 { 0 } else { special << 2 }));
                    for c in children.iter().rev() {
                        write(c, out);
                    }
                }
            }
        }
        let mut nibbles = Vec::new();
        write(self, &mut nibbles);
        nibbles.iter().rev().map(|&n| char::from_digit(n as u32, 16).unwrap_or('0').to_ascii_uppercase()).collect()
    }

    /// Podział, którego wszystkie dzieci mają ten sam stan, staje się liściem.
    pub fn simplified(self) -> Tree {
        match self {
            Tree::Split { sides, special, children } => {
                let children: Vec<Tree> = children.into_iter().map(Tree::simplified).collect();
                if let Some(&Tree::Leaf(first)) = children.first()
                    && children.iter().all(|c| *c == Tree::Leaf(first))
                {
                    return Tree::Leaf(first);
                }
                Tree::Split { sides, special, children }
            }
            leaf => leaf,
        }
    }

    /// Dopisuje stany liści do `out`.
    pub fn collect_states(&self, out: &mut Vec<u8>) {
        match self {
            Tree::Leaf(s) => out.push(*s),
            Tree::Split { children, .. } => children.iter().for_each(|c| c.collect_states(out)),
        }
    }

    /// Czy jakaś część trójkąta jest pomalowana.
    pub fn has_paint(&self) -> bool {
        match self {
            Tree::Leaf(s) => *s != NONE,
            Tree::Split { children, .. } => children.iter().any(Tree::has_paint),
        }
    }

    /// Wywołuje `f` dla każdego liścia: jego trójkąt (podział trójkąta `tri`) i stan.
    pub fn for_each_leaf(&self, tri: [Vec3; 3], f: &mut impl FnMut([Vec3; 3], u8)) {
        match self {
            Tree::Leaf(s) => f(tri, *s),
            Tree::Split { sides, special, children } => {
                for (c, t) in children.iter().zip(split_children(tri, *sides, *special)) {
                    c.for_each_leaf(t, f);
                }
            }
        }
    }

    /// Stan w punkcie `p` leżącym na trójkącie `tri` (liść, którego trójkąt zawiera `p`).
    pub fn state_at(&self, tri: [Vec3; 3], p: Vec3) -> u8 {
        match self {
            Tree::Leaf(s) => *s,
            Tree::Split { sides, special, children } => {
                let kids = split_children(tri, *sides, *special);
                // Dziecko z najmniejszą „ujemnością” współrzędnych barycentrycznych.
                let best = kids
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (i, barycentric(*t, p).iter().copied().fold(f64::INFINITY, f64::min)))
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map_or(0, |(i, _)| i);
                children[best].state_at(kids[best], p)
            }
        }
    }
}

/// Współrzędne barycentryczne punktu `p` (rzutowanego na płaszczyznę trójkąta).
fn barycentric(t: [Vec3; 3], p: Vec3) -> [f64; 3] {
    let sub = |a: Vec3, b: Vec3| Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z);
    let dot = |a: Vec3, b: Vec3| a.x * b.x + a.y * b.y + a.z * b.z;
    let (v0, v1, v2) = (sub(t[1], t[0]), sub(t[2], t[0]), sub(p, t[0]));
    let (d00, d01, d11, d20, d21) = (dot(v0, v0), dot(v0, v1), dot(v1, v1), dot(v2, v0), dot(v2, v1));
    let den = d00 * d11 - d01 * d01;
    if den.abs() < 1e-30 {
        return [1.0, 0.0, 0.0];
    }
    let v = (d11 * d20 - d01 * d21) / den;
    let w = (d00 * d21 - d01 * d20) / den;
    [1.0 - v - w, v, w]
}

/// Rodzaj malowania.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Seam,
    Support,
    /// Kolory: stan = numer filamentu (1 = pierwszy), 0 = filament obiektu.
    Color,
}

/// Pomalowane trójkąty jednej siatki; indeks = numer trójkąta w `TriangleMesh::triangles`.
/// `seam` / `support` / `color` – stany całych trójkątów (wektory mogą być krótsze niż liczba trójkątów,
/// brakujące = [`NONE`]); `*_split` – trójkąty podzielone pędzlem (ich stan w wektorze jest
/// wtedy pomijany).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FacetPaint {
    pub seam: Vec<u8>,
    pub support: Vec<u8>,
    pub seam_split: BTreeMap<usize, Tree>,
    pub support_split: BTreeMap<usize, Tree>,
    /// Kolory (numery filamentów) całych trójkątów i trójkąty podzielone.
    pub color: Vec<u8>,
    pub color_split: BTreeMap<usize, Tree>,
}

impl FacetPaint {
    pub fn is_empty(&self) -> bool {
        !self.has_seam_or_support() && !self.has_color()
    }

    /// Czy pomalowano szew albo podpory (bez kolorów).
    pub fn has_seam_or_support(&self) -> bool {
        self.seam.iter().any(|&s| s != NONE)
            || self.support.iter().any(|&s| s != NONE)
            || self.seam_split.values().chain(self.support_split.values()).any(Tree::has_paint)
    }

    /// Czy jakiś trójkąt ma pomalowany kolor.
    pub fn has_color(&self) -> bool {
        self.color.iter().any(|&s| s != NONE) || self.color_split.values().any(Tree::has_paint)
    }

    /// Numery filamentów użyte w malowaniu kolorów (rosnąco, bez 0).
    pub fn colors(&self) -> Vec<u8> {
        let mut out: Vec<u8> = self.color.iter().copied().filter(|&s| s != NONE).collect();
        for t in self.color_split.values() {
            t.collect_states(&mut out);
        }
        out.retain(|&s| s != NONE);
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn seam(&self, tri: usize) -> u8 {
        self.seam.get(tri).copied().unwrap_or(NONE)
    }

    pub fn support(&self, tri: usize) -> u8 {
        self.support.get(tri).copied().unwrap_or(NONE)
    }

    /// Ustawia stan całego trójkąta (wydłuża wektor w razie potrzeby).
    pub fn set(list: &mut Vec<u8>, tri: usize, state: u8) {
        if tri >= list.len() {
            if state == NONE {
                return;
            }
            list.resize(tri + 1, NONE);
        }
        list[tri] = state;
    }

    fn parts(&mut self, ch: Channel) -> (&mut Vec<u8>, &mut BTreeMap<usize, Tree>) {
        match ch {
            Channel::Seam => (&mut self.seam, &mut self.seam_split),
            Channel::Support => (&mut self.support, &mut self.support_split),
            Channel::Color => (&mut self.color, &mut self.color_split),
        }
    }

    fn parts_ref(&self, ch: Channel) -> (&Vec<u8>, &BTreeMap<usize, Tree>) {
        match ch {
            Channel::Seam => (&self.seam, &self.seam_split),
            Channel::Support => (&self.support, &self.support_split),
            Channel::Color => (&self.color, &self.color_split),
        }
    }

    /// Drzewo trójkąta (całe trójkąty jako liść); `None`, gdy nic na nim nie pomalowano.
    pub fn tree(&self, ch: Channel, tri: usize) -> Option<Tree> {
        let (list, split) = self.parts_ref(ch);
        match split.get(&tri) {
            Some(t) => t.has_paint().then(|| t.clone()),
            None => {
                let s = list.get(tri).copied().unwrap_or(NONE);
                (s != NONE).then_some(Tree::Leaf(s))
            }
        }
    }

    /// Ustawia drzewo trójkąta (liść = stan całego trójkąta).
    pub fn set_tree(&mut self, ch: Channel, tri: usize, tree: Tree) {
        let (list, split) = self.parts(ch);
        match tree.simplified() {
            Tree::Leaf(s) => {
                split.remove(&tri);
                Self::set(list, tri, s);
            }
            t => {
                Self::set(list, tri, NONE);
                split.insert(tri, t);
            }
        }
    }

    /// Pomalowane (pod)trójkąty w stanie `state` (współrzędne z siatki `mesh`).
    pub fn painted(&self, ch: Channel, mesh: &TriangleMesh, state: u8) -> Vec<[Vec3; 3]> {
        let (list, split) = self.parts_ref(ch);
        let n = mesh.triangles.len();
        let mut out: Vec<[Vec3; 3]> = list
            .iter()
            .enumerate()
            .filter(|&(i, &s)| s == state && i < n && !split.contains_key(&i))
            .map(|(i, _)| mesh.triangle(i))
            .collect();
        for (&i, t) in split.iter().filter(|&(&i, _)| i < n) {
            t.for_each_leaf(mesh.triangle(i), &mut |tri, s| {
                if s == state {
                    out.push(tri);
                }
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(t: [Vec3; 3]) -> f64 {
        let (a, b) = (
            Vec3::new(t[1].x - t[0].x, t[1].y - t[0].y, t[1].z - t[0].z),
            Vec3::new(t[2].x - t[0].x, t[2].y - t[0].y, t[2].z - t[0].z),
        );
        let c = Vec3::new(a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x);
        (c.x * c.x + c.y * c.y + c.z * c.z).sqrt() / 2.0
    }

    const TRI: [Vec3; 3] =
        [Vec3 { x: 0.0, y: 0.0, z: 0.0 }, Vec3 { x: 8.0, y: 0.0, z: 0.0 }, Vec3 { x: 0.0, y: 8.0, z: 0.0 }];

    fn painted_area(t: &Tree, state: u8) -> f64 {
        let mut a = 0.0;
        t.for_each_leaf(TRI, &mut |tri, s| {
            if s == state {
                a += area(tri);
            }
        });
        a
    }

    #[test]
    fn whole_triangles() {
        assert_eq!(Tree::parse("4"), Some(Tree::Leaf(ENFORCER)));
        assert_eq!(Tree::parse("8"), Some(Tree::Leaf(BLOCKER)));
        assert_eq!(Tree::parse("0"), Some(Tree::Leaf(NONE)));
        assert_eq!(Tree::parse(""), None);
        assert_eq!(Tree::parse("xyz"), None);
        assert_eq!(Tree::Leaf(ENFORCER).encode(), "4");
        assert_eq!(Tree::Leaf(BLOCKER).encode(), "8");
        // Stan filamentu 4 (0b1100 + 1) – pomijany.
        assert_eq!(Tree::parse("1C"), Some(Tree::Leaf(NONE)));
    }

    #[test]
    fn split_tree_roundtrip_and_geometry() {
        // Podział na 4 (kod 3), dzieci zapisane od ostatniego: brak, enforcer, enforcer, blocker
        // → dzieci 0..3: blocker, enforcer, enforcer, brak. Strumień: 3, 0, 4, 4, 8.
        let t = Tree::parse("84403").unwrap();
        let Tree::Split { sides: 3, ref children, .. } = t else { panic!("{t:?}") };
        assert_eq!(children, &[Tree::Leaf(BLOCKER), Tree::Leaf(ENFORCER), Tree::Leaf(ENFORCER), Tree::Leaf(NONE)]);
        assert_eq!(t.encode(), "84403");
        // Każde dziecko podziału na 4 to ćwiartka pola.
        let whole = area(TRI);
        assert!((painted_area(&t, ENFORCER) - whole / 2.0).abs() < 1e-9);
        assert!((painted_area(&t, BLOCKER) - whole / 4.0).abs() < 1e-9);
        // Dziecko 0 leży przy wierzchołku 0, dziecko 3 w środku.
        assert_eq!(t.state_at(TRI, Vec3::new(0.5, 0.5, 0.0)), BLOCKER);
        assert_eq!(t.state_at(TRI, Vec3::new(7.0, 0.5, 0.0)), ENFORCER);
        assert_eq!(t.state_at(TRI, Vec3::new(2.5, 2.5, 0.0)), NONE);
    }

    #[test]
    fn one_and_two_side_splits_cover_triangle() {
        for (sides, special) in [(1, 0), (1, 1), (1, 2), (2, 0), (2, 1), (2, 2), (3, 0)] {
            let kids = split_children(TRI, sides, special);
            assert_eq!(kids.len(), sides as usize + 1);
            let sum: f64 = kids.iter().map(|&k| area(k)).sum();
            assert!((sum - area(TRI)).abs() < 1e-9, "{sides} {special}");
            // Zapis i odczyt zachowują rodzaj podziału.
            let t = Tree::Split {
                sides,
                special,
                children: (0..=sides).map(|i| Tree::Leaf(if i == 0 { ENFORCER } else { NONE })).collect(),
            };
            assert_eq!(Tree::parse(&t.encode()), Some(t));
        }
        // Podział jednego boku: bok naprzeciw wierzchołka `special` przecięty w połowie.
        let k = split_children(TRI, 1, 0);
        assert_eq!(k[0][2], Vec3::new(4.0, 4.0, 0.0));
    }

    #[test]
    fn nested_split_and_simplify() {
        // Dziecko 0 podzielone dalej na 4 enforcery → upraszcza się do liścia.
        let t = Tree::Split {
            sides: 3,
            special: 0,
            children: vec![
                Tree::Split { sides: 3, special: 0, children: vec![Tree::Leaf(ENFORCER); 4] },
                Tree::Leaf(NONE),
                Tree::Leaf(NONE),
                Tree::Split {
                    sides: 3,
                    special: 0,
                    children: vec![Tree::Leaf(ENFORCER), Tree::Leaf(NONE), Tree::Leaf(NONE), Tree::Leaf(NONE)],
                },
            ],
        };
        let back = Tree::parse(&t.encode()).unwrap();
        let Tree::Split { ref children, .. } = back else { panic!() };
        assert_eq!(children[0], Tree::Leaf(ENFORCER));
        assert!((painted_area(&back, ENFORCER) - area(TRI) * (0.25 + 1.0 / 16.0)).abs() < 1e-9);
        assert_eq!(
            Tree::Split { sides: 2, special: 1, children: vec![Tree::Leaf(BLOCKER); 3] }.simplified(),
            Tree::Leaf(BLOCKER)
        );
        // Uszkodzone: za mało danych, bok specjalny 3.
        assert_eq!(Tree::parse("43"), None);
        assert_eq!(Tree::parse("000D"), None);
    }

    #[test]
    fn facet_paint_trees_and_lookup() {
        let mesh = TriangleMesh::from_triangle_soup([TRI, [TRI[1], Vec3::new(8.0, 8.0, 0.0), TRI[2]]]);
        let mut p = FacetPaint::default();
        assert!(p.is_empty());
        p.set_tree(Channel::Support, 1, Tree::Leaf(BLOCKER));
        p.set_tree(Channel::Support, 0, Tree::parse("84403").unwrap());
        assert_eq!(p.support, vec![0, BLOCKER]);
        assert_eq!(p.support_split.len(), 1);
        assert_eq!(p.tree(Channel::Support, 1), Some(Tree::Leaf(BLOCKER)));
        assert_eq!(p.tree(Channel::Seam, 0), None);
        let on = p.painted(Channel::Support, &mesh, ENFORCER);
        assert_eq!(on.len(), 2);
        let off = p.painted(Channel::Support, &mesh, BLOCKER);
        assert_eq!(off.len(), 2);
        // Ustawienie liścia usuwa podział.
        p.set_tree(Channel::Support, 0, Tree::Leaf(NONE));
        assert!(p.support_split.is_empty());
        p.set_tree(Channel::Support, 1, Tree::Leaf(NONE));
        assert!(p.is_empty());
    }

    #[test]
    fn truncated_extended_state_is_rejected() {
        // „C” = liść ze stanem rozszerzonym, „F” = numer w kolejnym półbajcie, którego brak.
        assert_eq!(Tree::parse("FC"), None);
        // Bez zachowania stanów rozszerzonych („parse”) stan 3 to brak malowania.
        assert_eq!(Tree::parse(&Tree::Leaf(3).encode()), Some(Tree::Leaf(NONE)));
    }

    #[test]
    fn extended_color_states_roundtrip() {
        // Stan 3: znacznik 0b1100 (C) i 3 − 3 = 0 → strumień C, 0 → tekst „0C”.
        assert_eq!(Tree::Leaf(3).encode(), "0C");
        assert_eq!(Tree::Leaf(4).encode(), "1C");
        // Stan 18: C, F, 0 → „0FC”.
        assert_eq!(Tree::Leaf(18).encode(), "0FC");
        for s in [0u8, 1, 2, 3, 5, 16, 17, 18, 25, 32, 33, 47, 48, 63, 64, 96] {
            assert_eq!(Tree::parse_color(&Tree::Leaf(s).encode()), Some(Tree::Leaf(s)), "{s}");
        }
        // Stan 33 = 3 + 15 + 15 + 0: C, F, F, 0 (Bambu Studio); 32 = 3 + 15 + 14: C, F, E
        // (OrcaSlicer: F i 32 − 18).
        assert_eq!(Tree::Leaf(33).encode(), "0FFC");
        assert_eq!(Tree::Leaf(32).encode(), "EFC");
        assert_eq!(Tree::Leaf(47).encode(), "EFFC");
        assert_eq!(Tree::Leaf(48).encode(), "0FFFC");
        assert_eq!(Tree::parse_color("0FFFC"), Some(Tree::Leaf(48)));
        // Za długi ciąg 0b1111 (stan > 255) – uszkodzony.
        assert_eq!(Tree::parse_color(&format!("0{}C", "F".repeat(20))), None);
        let t = Tree::Split {
            sides: 3,
            special: 0,
            children: vec![Tree::Leaf(4), Tree::Leaf(NONE), Tree::Leaf(1), Tree::Leaf(20)],
        };
        assert_eq!(Tree::parse_color(&t.encode()), Some(t.clone()));
        let mut states = Vec::new();
        t.collect_states(&mut states);
        assert_eq!(states, vec![4, 0, 1, 20]);
        let mut p = FacetPaint::default();
        p.set_tree(Channel::Color, 3, t);
        p.set_tree(Channel::Color, 0, Tree::Leaf(2));
        assert!(p.has_color() && !p.is_empty());
        // Same kolory: bez przenoszenia szwu / podpór na warstwy.
        assert!(!p.has_seam_or_support());
        p.set_tree(Channel::Seam, 1, Tree::Leaf(ENFORCER));
        assert!(p.has_seam_or_support());
        p.set_tree(Channel::Seam, 1, Tree::Leaf(NONE));
        assert_eq!(p.colors(), vec![1, 2, 4, 20]);
        assert_eq!(p.color, vec![2]);
    }
}
