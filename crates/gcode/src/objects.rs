// SPDX-License-Identifier: AGPL-3.0-or-later
//! Etykiety obiektów w G-code: definicje `EXCLUDE_OBJECT_DEFINE` (Klipper – anulowanie
//! obiektów, KAMP: adaptacyjna siatka stołu i Smart Park) oraz przypisanie ścieżek do obiektów.

use mesh::TriangleMesh;
use slicer::Role;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjectInfo {
    pub name: String,
    /// Wypukły obrys rzutu obiektu na stół [mm], przeciwnie do ruchu wskazówek zegara.
    pub polygon: Vec<[f64; 2]>,
}

impl ObjectInfo {
    /// Obiekt z siatki we współrzędnych drukarki.
    pub fn from_mesh(name: &str, mesh: &TriangleMesh) -> ObjectInfo {
        let hull = convex_hull(mesh.vertices.iter().map(|v| [v.x, v.y]).collect());
        ObjectInfo { name: name.to_string(), polygon: simplify(hull, MAX_POINTS) }
    }

    pub fn center(&self) -> [f64; 2] {
        let n = self.polygon.len().max(1) as f64;
        let (sx, sy) = self.polygon.iter().fold((0.0, 0.0), |a, p| (a.0 + p[0], a.1 + p[1]));
        [sx / n, sy / n]
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        let n = self.polygon.len();
        if n < 3 {
            return false;
        }
        // Wypukły CCW: punkt po lewej stronie każdej krawędzi (z tolerancją 0.5 mm na szerokość linii).
        (0..n).all(|i| {
            let (a, b) = (self.polygon[i], self.polygon[(i + 1) % n]);
            let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
            let len = (ex * ex + ey * ey).sqrt().max(1e-9);
            (ex * (y - a[1]) - ey * (x - a[0])) / len >= -0.5
        })
    }
}

/// Maks. liczba wierzchołków obrysu w `EXCLUDE_OBJECT_DEFINE` (krótkie linie G-code).
const MAX_POINTS: usize = 32;

/// Upraszcza wielokąt wypukły (Visvalingam): usuwa wierzchołki o najmniejszym trójkącie,
/// a na koniec odsuwa obrys o tyle, ile mógł się skurczyć, żeby nadal obejmował obiekt.
fn simplify(mut poly: Vec<[f64; 2]>, max: usize) -> Vec<[f64; 2]> {
    if poly.len() <= max {
        return poly;
    }
    let tri =
        |a: [f64; 2], b: [f64; 2], c: [f64; 2]| ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs();
    let mut shrink = 0f64;
    while poly.len() > max {
        let n = poly.len();
        let (i, _) = (0..n)
            .map(|i| (i, tri(poly[(i + n - 1) % n], poly[i], poly[(i + 1) % n])))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((0, 0.0));
        let (a, b, c) = (poly[(i + n - 1) % n], poly[i], poly[(i + 1) % n]);
        let base = ((c[0] - a[0]).powi(2) + (c[1] - a[1]).powi(2)).sqrt().max(1e-9);
        shrink = shrink.max(tri(a, b, c) / base);
        poly.remove(i);
    }
    // Odsunięcie od środka o `shrink` (dla wielokąta wypukłego wystarcza do objęcia usuniętych punktów).
    let n = poly.len() as f64;
    let c = poly.iter().fold([0.0, 0.0], |s, p| [s[0] + p[0] / n, s[1] + p[1] / n]);
    poly.iter()
        .map(|p| {
            let (dx, dy) = (p[0] - c[0], p[1] - c[1]);
            let l = (dx * dx + dy * dy).sqrt().max(1e-9);
            [p[0] + dx / l * shrink, p[1] + dy / l * shrink]
        })
        .collect()
}

/// Otoczka wypukła (monotone chain), CCW, bez punktów współliniowych.
pub fn convex_hull(mut pts: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut hull: Vec<[f64; 2]> = Vec::with_capacity(pts.len() * 2);
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &[f64; 2]>> =
            if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in iter {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 1e-12 {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    hull
}

/// Upraszcza obrys zamknięty algorytmem Douglasa–Peuckera z tolerancją `tol` [mm] (Orca
/// `exclude_object_tolerance`, `Print::export_gcode`: `douglas_peucker` na otoczce obiektu do
/// `EXCLUDE_OBJECT_DEFINE`). Zostają co najmniej 3 wierzchołki.
pub fn simplify_tolerance(poly: &[[f64; 2]], tol: f64) -> Vec<[f64; 2]> {
    if tol <= 0.0 || poly.len() <= 3 {
        return poly.to_vec();
    }
    fn dist(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
        let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
        let l2 = ex * ex + ey * ey;
        if l2 < 1e-18 {
            return (p[0] - a[0]).hypot(p[1] - a[1]);
        }
        let t = (((p[0] - a[0]) * ex + (p[1] - a[1]) * ey) / l2).clamp(0.0, 1.0);
        (p[0] - a[0] - t * ex).hypot(p[1] - a[1] - t * ey)
    }
    fn dp(pts: &[[f64; 2]], tol: f64, keep: &mut [bool], off: usize) {
        if pts.len() < 3 {
            return;
        }
        let (a, b) = (pts[0], pts[pts.len() - 1]);
        let (k, d) =
            (1..pts.len() - 1).map(|k| (k, dist(pts[k], a, b))).max_by(|x, y| x.1.total_cmp(&y.1)).unwrap_or((0, 0.0));
        if d > tol {
            keep[off + k] = true;
            dp(&pts[..=k], tol, keep, off);
            dp(&pts[k..], tol, keep, off + k);
        }
    }
    // Podział w wierzchołku najdalszym od pierwszego – dwie łamane.
    let n = poly.len();
    let far = (1..n)
        .max_by(|&x, &y| {
            let d = |i: usize| (poly[i][0] - poly[0][0]).hypot(poly[i][1] - poly[0][1]);
            d(x).total_cmp(&d(y))
        })
        .unwrap_or(1);
    let mut keep = vec![false; n + 1];
    keep[0] = true;
    keep[far] = true;
    let closed: Vec<[f64; 2]> = poly.iter().copied().chain(std::iter::once(poly[0])).collect();
    dp(&closed[..=far], tol, &mut keep, 0);
    dp(&closed[far..], tol, &mut keep, far);
    let out: Vec<[f64; 2]> = (0..n).filter(|&i| keep[i]).map(|i| poly[i]).collect();
    if out.len() >= 3 { out } else { poly.to_vec() }
}

/// Nazwy bezpieczne dla G-code (bez spacji i znaków specjalnych) i unikalne.
pub fn unique_names(objects: &[ObjectInfo]) -> Vec<ObjectInfo> {
    let mut used = std::collections::HashSet::new();
    objects
        .iter()
        .filter(|o| o.polygon.len() >= 3)
        .map(|o| {
            let mut base: String = o
                .name
                .chars()
                .map(|c| match c {
                    // Polskie litery bez ogonków (czytelne nazwy przy anulowaniu obiektów).
                    'ą' => 'a',
                    'ć' => 'c',
                    'ę' => 'e',
                    'ł' => 'l',
                    'ń' => 'n',
                    'ó' => 'o',
                    'ś' => 's',
                    'ź' | 'ż' => 'z',
                    'Ą' => 'A',
                    'Ć' => 'C',
                    'Ę' => 'E',
                    'Ł' => 'L',
                    'Ń' => 'N',
                    'Ó' => 'O',
                    'Ś' => 'S',
                    'Ź' | 'Ż' => 'Z',
                    c if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') => c,
                    _ => '_',
                })
                .collect();
            if base.is_empty() {
                base = "object".into();
            }
            let mut name = base.clone();
            let mut k = 2;
            while !used.insert(name.clone()) {
                name = format!("{base}_{k}");
                k += 1;
            }
            ObjectInfo { name, polygon: o.polygon.clone() }
        })
        .collect()
}

/// `EXCLUDE_OBJECT_DEFINE NAME=… CENTER=x,y POLYGON=[[x,y],…]`.
pub fn exclude_define(o: &ObjectInfo) -> String {
    let c = o.center();
    let poly: Vec<String> = o.polygon.iter().map(|p| format!("[{:.3},{:.3}]", p[0], p[1])).collect();
    format!("EXCLUDE_OBJECT_DEFINE NAME={} CENTER={:.3},{:.3} POLYGON=[{}]", o.name, c[0], c[1], poly.join(","))
}

/// Obiekt, do którego należy ścieżka zaczynająca się w (x, y). Skirt i brim są wspólne;
/// podpory poza obrysem obiektów też (drukują się zawsze).
pub fn object_of(objects: &[ObjectInfo], role: Role, x: f64, y: f64) -> Option<usize> {
    if matches!(role, Role::Skirt | Role::Brim | Role::WipeTower) {
        return None;
    }
    if let Some(i) = objects.iter().position(|o| o.contains(x, y)) {
        return Some(i);
    }
    if matches!(role, Role::Support | Role::SupportInterface) {
        return None;
    }
    // Ścieżka modelu tuż poza obrysem (zaokrąglenia) – najbliższy środek.
    objects
        .iter()
        .enumerate()
        .min_by(|a, b| {
            let d = |o: &ObjectInfo| {
                let c = o.center();
                (c[0] - x).powi(2) + (c[1] - y).powi(2)
            };
            d(a.1).total_cmp(&d(b.1))
        })
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    #[test]
    fn tolerance_drops_nearly_collinear_points() {
        // Kwadrat z punktami 0.05 mm od krawędzi – przy 0.1 mm znikają, przy 0.01 mm zostają.
        let poly = [[0.0, 0.0], [5.0, -0.05], [10.0, 0.0], [10.0, 10.0], [5.0, 10.05], [0.0, 10.0]];
        let out = super::simplify_tolerance(&poly, 0.1);
        assert_eq!(out, vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
        assert_eq!(super::simplify_tolerance(&poly, 0.01).len(), 6);
        assert_eq!(super::simplify_tolerance(&poly, 0.0).len(), 6);
    }

    use super::*;

    #[test]
    fn hull_of_square_with_inner_points() {
        let h = convex_hull(vec![[0., 0.], [10., 0.], [10., 10.], [0., 10.], [5., 5.], [5., 0.], [2., 3.]]);
        assert_eq!(h, vec![[0., 0.], [10., 0.], [10., 10.], [0., 10.]]);
    }

    #[test]
    fn round_hull_is_simplified_and_still_covers() {
        let circle: Vec<[f64; 2]> = (0..200)
            .map(|i| {
                let a = i as f64 / 200.0 * std::f64::consts::TAU;
                [50.0 + 10.0 * a.cos(), 50.0 + 10.0 * a.sin()]
            })
            .collect();
        let s = simplify(convex_hull(circle.clone()), MAX_POINTS);
        assert_eq!(s.len(), MAX_POINTS);
        let o = ObjectInfo { name: "c".into(), polygon: s };
        assert!(circle.iter().all(|p| o.contains(p[0], p[1])));
    }

    #[test]
    fn names_are_sanitized_and_unique() {
        let sq = vec![[0., 0.], [1., 0.], [1., 1.]];
        let o = |n: &str| ObjectInfo { name: n.into(), polygon: sq.clone() };
        let u = unique_names(&[o("Benchy v2.stl"), o("Benchy v2.stl"), o("")]);
        let names: Vec<&str> = u.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["Benchy_v2.stl", "Benchy_v2.stl_2", "object"]);
    }

    #[test]
    fn define_line_and_assignment() {
        let a = ObjectInfo { name: "a".into(), polygon: vec![[0., 0.], [10., 0.], [10., 10.], [0., 10.]] };
        let b = ObjectInfo { name: "b".into(), polygon: vec![[20., 0.], [30., 0.], [30., 10.], [20., 10.]] };
        assert_eq!(
            exclude_define(&a),
            "EXCLUDE_OBJECT_DEFINE NAME=a CENTER=5.000,5.000 POLYGON=[[0.000,0.000],[10.000,0.000],[10.000,10.000],[0.000,10.000]]"
        );
        let objs = [a, b];
        assert_eq!(object_of(&objs, Role::OuterWall, 25.0, 5.0), Some(1));
        assert_eq!(object_of(&objs, Role::OuterWall, 10.3, 5.0), Some(0));
        assert_eq!(object_of(&objs, Role::Skirt, 5.0, 5.0), None);
        assert_eq!(object_of(&objs, Role::Support, 15.0, 5.0), None);
    }
}
