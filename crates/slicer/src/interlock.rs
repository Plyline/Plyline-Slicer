// SPDX-License-Identifier: AGPL-3.0-or-later
//! Struktura zazębiająca między filamentami (jak „Interlocking structure” w Curze,
//! `interlocking_beam` w OrcaSlicerze).
//!
//! Gdzie stykają się obszary dwóch różnych filamentów, przy wspólnej granicy powstaje siatka
//! komórek o boku 2 × szerokość belki, obrócona o `orientation`. Każda komórka zajmuje
//! `2 × beam_layers` warstw: w pierwszej połowie belki biegną wzdłuż jednej osi siatki,
//! w drugiej – wzdłuż drugiej. W komórce połowa szerokości należy do filamentu A, połowa do B,
//! więc belki obu materiałów przeplatają się przez granicę i wiążą je mechanicznie.
//! Komórki leżą najwyżej `depth` komórek od granicy i co najmniej `avoidance` komórek od
//! powierzchni modelu (w XY i w Z), żeby struktura nie była widoczna z zewnątrz.
//! Obszar przekazywany jest między regionami: suma obu warstw się nie zmienia.

use core_geom::clip::{self, Join};
use core_geom::{ExPolygon, Point, Polygon, rotate, scaled};

/// Ustawienia struktury zazębiającej.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InterlockParams {
    /// Szerokość belki [mm]; komórka ma bok dwóch belek.
    pub beam_width: f64,
    /// Obrót siatki [stopnie].
    pub orientation: f64,
    /// Liczba warstw jednej belki (kierunek zmienia się co tyle warstw).
    pub beam_layers: usize,
    /// Zasięg od granicy materiałów [komórki].
    pub depth: usize,
    /// Odstęp od powierzchni modelu [komórki].
    pub avoidance: usize,
}

/// Wycinki komórek należące do dwóch materiałów na jednej warstwie.
fn beams(cells: &[(i64, i64)], dim: usize, cell: f64, angle: f64) -> [Vec<ExPolygon>; 2] {
    // Punkty siatki w połówkach komórki – wspólne krawędzie dają identyczne współrzędne.
    let half = scaled(cell / 2.0) as f64;
    let pt = |u: i64, v: i64| rotate(Point::new((u as f64 * half) as i64, (v as f64 * half) as i64), angle);
    let rect = |u0: i64, v0: i64, u1: i64, v1: i64| ExPolygon {
        contour: Polygon::new(vec![pt(u0, v0), pt(u1, v0), pt(u1, v1), pt(u0, v1)]),
        holes: Vec::new(),
    };
    let mut out = [Vec::new(), Vec::new()];
    for &(i, j) in cells {
        let (u, v) = (2 * i, 2 * j);
        for (m, part) in out.iter_mut().enumerate() {
            let m = m as i64;
            part.push(if dim == 0 { rect(u + m, v, u + m + 1, v + 2) } else { rect(u, v + m, u + 2, v + m + 1) });
        }
    }
    out.map(|p| if p.is_empty() { p } else { clip::union(&p) })
}

/// Komórki siatki (obróconej o `angle`), których narożniki i środek leżą w `allowed`.
fn cells_in(allowed: &[ExPolygon], cell: f64, angle: f64) -> Vec<(i64, i64)> {
    let pts: Vec<Point> = allowed.iter().flat_map(|e| e.contour.points.iter().map(|p| rotate(*p, -angle))).collect();
    let Some(bb) = core_geom::BoundingBox2::from_points(pts) else {
        return Vec::new();
    };
    let c = scaled(cell) as f64;
    let inside = |x: f64, y: f64| {
        let p = rotate(Point::new(x as i64, y as i64), angle);
        allowed.iter().any(|e| e.contains(p))
    };
    let (i0, i1) = ((bb.min.x as f64 / c).floor() as i64, (bb.max.x as f64 / c).ceil() as i64);
    let (j0, j1) = ((bb.min.y as f64 / c).floor() as i64, (bb.max.y as f64 / c).ceil() as i64);
    let mut out = Vec::new();
    for i in i0..i1 {
        for j in j0..j1 {
            let (x, y) = (i as f64 * c, j as f64 * c);
            let corners = [(x, y), (x + c, y), (x + c, y + c), (x, y + c), (x + c / 2.0, y + c / 2.0)];
            if corners.iter().all(|&(px, py)| inside(px, py)) {
                out.push((i, j));
            }
        }
    }
    out
}

/// Zazębia regiony (grupy) o różnych filamentach. `slices[g][li]` – obszar grupy `g` na warstwie
/// `li`; `tool(g, li)` – filament grupy na warstwie. Zmienia tylko pary grup, które stykają się
/// i mają różne filamenty; suma obszarów każdej warstwy się nie zmienia.
pub fn apply(slices: &mut [Vec<Vec<ExPolygon>>], tool: &dyn Fn(usize, usize) -> usize, ip: &InterlockParams) {
    let g = slices.len();
    let n = slices.first().map_or(0, Vec::len);
    if g < 2 || n == 0 || ip.beam_width <= 0.0 || ip.beam_layers == 0 || ip.depth == 0 {
        return;
    }
    let cell = 2.0 * ip.beam_width;
    let angle = ip.orientation.to_radians();
    let depth = scaled(ip.depth as f64 * cell);
    let avoid = scaled(ip.avoidance as f64 * cell);
    let cell_layers = 2 * ip.beam_layers;
    let pad = ip.avoidance * cell_layers;
    // Pas dotykający się z odstępem zaokrągleń (sąsiednie obiekty rzadko stykają się co do nm).
    let touch = scaled(0.01);
    for a in 0..g {
        for b in a + 1..g {
            if (0..n).all(|li| tool(a, li) == tool(b, li)) {
                continue;
            }
            // Wnętrze sumy z odstępem od powierzchni (XY) na każdej warstwie.
            let inner: Vec<Vec<ExPolygon>> = (0..n)
                .map(|li| {
                    if slices[a][li].is_empty() || slices[b][li].is_empty() {
                        return Vec::new();
                    }
                    let u = clip::union(&[slices[a][li].clone(), slices[b][li].clone()].concat());
                    // Zamknięcie szczeliny między stykającymi się obszarami.
                    let u = clip::offset(&clip::offset(&u, touch, Join::Miter), -touch, Join::Miter);
                    if avoid > 0 { clip::offset(&u, -avoid, Join::Miter) } else { u }
                })
                .collect();
            let mut l0 = 0;
            while l0 + cell_layers <= n {
                let l1 = l0 + cell_layers;
                let range = l0..l1;
                l0 = l1;
                // Odstęp od powierzchni w Z: warstwy poniżej i powyżej też muszą mieć wnętrze.
                if range.start < pad || range.end + pad > n {
                    continue;
                }
                if range.clone().any(|li| tool(a, li) == tool(b, li)) {
                    continue;
                }
                let mut allowed: Option<Vec<ExPolygon>> = None;
                for li in range.start - pad..range.end + pad {
                    let cur = allowed.take().unwrap_or_else(|| inner[li].clone());
                    let mut next = clip::intersection(&cur, &inner[li]);
                    if range.contains(&li) {
                        let band = clip::intersection(
                            &clip::offset(&slices[a][li], depth, Join::Miter),
                            &clip::offset(&slices[b][li], depth, Join::Miter),
                        );
                        next = clip::intersection(&next, &band);
                    }
                    if next.is_empty() {
                        break;
                    }
                    allowed = Some(next);
                }
                let Some(allowed) = allowed.filter(|x| !x.is_empty()) else {
                    continue;
                };
                let cells = cells_in(&allowed, cell, angle);
                if cells.is_empty() {
                    continue;
                }
                let by_dim = [beams(&cells, 0, cell, angle), beams(&cells, 1, cell, angle)];
                for li in range {
                    let [own_a, own_b] = &by_dim[((li % cell_layers) / ip.beam_layers) % 2];
                    let na = clip::union(&[clip::difference(&slices[a][li], own_b), own_a.clone()].concat());
                    let nb = clip::union(&[clip::difference(&slices[b][li], own_a), own_b.clone()].concat());
                    slices[a][li] = na;
                    slices[b][li] = nb;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<ExPolygon> {
        let p = |x: f64, y: f64| Point::new(scaled(x), scaled(y));
        vec![ExPolygon { contour: Polygon::new(vec![p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)]), holes: Vec::new() }]
    }

    fn params() -> InterlockParams {
        InterlockParams { beam_width: 0.8, orientation: 22.5, beam_layers: 2, depth: 2, avoidance: 2 }
    }

    /// Dwie stykające się kostki 20 × 20 mm (x 0–20 i 20–40), `n` warstw.
    fn boxes(n: usize) -> Vec<Vec<Vec<ExPolygon>>> {
        vec![vec![rect(0.0, 0.0, 20.0, 20.0); n], vec![rect(20.0, 0.0, 40.0, 20.0); n]]
    }

    fn area(s: &[ExPolygon]) -> f64 {
        clip::area_mm2(s)
    }

    #[test]
    fn beams_cross_the_boundary_and_swap_direction() {
        let n = 40;
        let mut s = boxes(n);
        apply(&mut s, &|g, _| g, &params());
        let (left, right) = (rect(0.0, 0.0, 20.0, 20.0), rect(20.0, 0.0, 40.0, 20.0));
        let mut changed = 0;
        for li in 0..n {
            // Suma i pole warstwy bez zmian, obszary się nie nakładają.
            let total = area(&s[0][li]) + area(&s[1][li]);
            assert!((total - 800.0).abs() < 0.01, "warstwa {li}: {total}");
            assert!(area(&clip::intersection(&s[0][li], &s[1][li])) < 0.01);
            let a_in_b = area(&clip::intersection(&s[0][li], &right));
            let b_in_a = area(&clip::intersection(&s[1][li], &left));
            if a_in_b > 0.1 {
                // Materiał wchodzi w obie strony granicy, a pole każdego regionu zostaje podobne.
                assert!(b_in_a > 0.1, "warstwa {li}");
                changed += 1;
            }
            // Powierzchnia zewnętrzna nietknięta: pas 3.2 mm przy brzegu należy do właściciela.
            assert!(area(&clip::intersection(&s[0][li], &rect(20.0, 0.0, 40.0, 3.0))) < 1e-3);
            assert!(area(&clip::intersection(&s[1][li], &rect(0.0, 17.0, 20.0, 20.0))) < 1e-3);
        }
        assert!(changed > 0);
        // Pierwsze i ostatnie warstwy (odstęp w Z = 2 komórki po 4 warstwy) bez zmian.
        for li in (0..8).chain(n - 8..n) {
            assert!((area(&s[0][li]) - 400.0).abs() < 1e-3, "warstwa {li}");
        }
        // Kierunek belek zmienia się co 2 warstwy: obszar A po prawej różni się między grupami.
        let part = |li: usize| clip::intersection(&s[0][li], &right);
        assert!(area(&clip::difference(&part(8), &part(9))) < 1e-3, "te same warstwy grupy");
        assert!(area(&clip::difference(&part(8), &part(10))) > 0.1, "zmiana kierunku");
        // Belki przechodzą przez granicę: część A po prawej sięga dalej niż pół komórki.
        let bb = core_geom::BoundingBox2::from_points(part(8).iter().flat_map(|e| e.contour.points.clone())).unwrap();
        assert!(core_geom::unscaled(bb.max.x) > 21.0);
    }

    #[test]
    fn same_filament_or_disjoint_is_unchanged() {
        let n = 40;
        let orig = boxes(n);
        let mut s = orig.clone();
        apply(&mut s, &|_, _| 0, &params());
        assert_eq!(s, orig);
        // Kostki oddalone o 5 mm – brak wspólnej granicy.
        let far = vec![vec![rect(0.0, 0.0, 20.0, 20.0); n], vec![rect(25.0, 0.0, 45.0, 20.0); n]];
        let mut s = far.clone();
        apply(&mut s, &|g, _| g, &params());
        assert_eq!(s, far);
        // Jedna grupa.
        let mut one = vec![orig[0].clone()];
        apply(&mut one, &|g, _| g, &params());
        assert_eq!(one[0], orig[0]);
    }
}
