// SPDX-License-Identifier: AGPL-3.0-or-later
//! Zmienna wysokość warstw: grubość warstwy dobierana do nachylenia powierzchni modelu.
//!
//! Schodek na pochylonej ścianie ma wysokość (odchyłkę od prawdziwej powierzchni)
//! w przybliżeniu `h · |n_z|`, gdzie `n_z` to pionowa składowa normalnej ściany.
//! Dla zadanej dopuszczalnej odchyłki `c` warstwa może mieć grubość `c / |n_z|`:
//! na ścianach pionowych największą, na łagodnych skosach i kopułach najmniejszą.
//! Ściany dokładnie poziome (płaskie góry i spody) nie wymuszają cienkich warstw.
//! Wysokość jest liczona w przedziałach co [`BIN`] mm, a kolejna warstwa bierze
//! najmniejszą dozwoloną w całym swoim przedziale (patrzy w przód, więc cienknie
//! przed skosem, a nie dopiero na nim). Przyrost między warstwami jest ograniczony,
//! żeby zmiana była łagodna.

use mesh::TriangleMesh;
use std::cell::Cell;

const BIN: f64 = 0.02;
/// Największy względny przyrost grubości między kolejnymi warstwami.
const GROWTH: f64 = 1.3;

pub struct Adaptive {
    /// Dozwolona grubość warstwy w każdym przedziale wysokości.
    allowed: Vec<f64>,
    min: f64,
    max: f64,
    prev: Cell<f64>,
}

/// Parametry z ustawień: jakość 0..1 (1 = najcieńsze warstwy), zakres grubości drukarki
/// i bazowa wysokość warstwy procesu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdaptiveParams {
    pub quality: f64,
    pub min_height: f64,
    pub max_height: f64,
}

impl AdaptiveParams {
    /// Granice dla bazowej wysokości warstwy `lh`: (najcieńsza, najgrubsza, dopuszczalna odchyłka).
    pub fn limits(&self, lh: f64) -> (f64, f64, f64) {
        let q = self.quality.clamp(0.0, 1.0);
        let min = self.min_height.min(lh).max(0.01);
        let max_printer = self.max_height.max(lh);
        // Przy najwyższej jakości warstwy nie grubieją ponad bazową wysokość.
        let max = max_printer + (lh - max_printer) * q;
        let cusp = lh * (0.6 + (0.2 - 0.6) * q);
        (min, max.max(min), cusp)
    }
}

impl Adaptive {
    pub fn new(mesh: &TriangleMesh, lh: f64, p: &AdaptiveParams) -> Adaptive {
        let (min, max, cusp) = p.limits(lh);
        let top = mesh.vertices.iter().map(|v| v.z).fold(0.0_f64, f64::max);
        let n = (top / BIN).ceil() as usize + 2;
        let mut allowed = vec![max; n];
        for t in &mesh.triangles {
            let [a, b, c] = t.map(|i| mesh.vertices[i as usize]);
            let nrm = (b - a).cross(c - a);
            let len = nrm.length();
            if len < 1e-12 {
                continue;
            }
            let nz = (nrm.z / len).abs();
            if !(1e-3..=0.999).contains(&nz) {
                continue;
            }
            let h = (cusp / nz).clamp(min, max);
            let z0 = a.z.min(b.z).min(c.z).max(0.0);
            let z1 = a.z.max(b.z).max(c.z).max(0.0);
            let i0 = (z0 / BIN).floor() as usize;
            let i1 = ((z1 / BIN).ceil() as usize).min(n - 1);
            for slot in &mut allowed[i0.min(n - 1)..=i1] {
                if h < *slot {
                    *slot = h;
                }
            }
        }
        Adaptive { allowed, min, max, prev: Cell::new(f64::INFINITY) }
    }

    fn allowed_in(&self, z0: f64, z1: f64) -> f64 {
        let n = self.allowed.len();
        let i0 = ((z0 / BIN).floor().max(0.0) as usize).min(n - 1);
        let i1 = ((z1 / BIN).ceil().max(0.0) as usize).min(n - 1);
        self.allowed[i0..=i1].iter().copied().fold(self.max, f64::min)
    }

    /// Grubość warstwy zaczynającej się na wysokości `z`.
    pub fn next(&self, z: f64) -> f64 {
        let mut h = self.max.min(self.prev.get() * GROWTH).max(self.min);
        for _ in 0..6 {
            let a = self.allowed_in(z, z + h);
            if a >= h - 1e-9 {
                break;
            }
            h = a.max(self.min);
        }
        self.prev.set(h);
        h
    }

    /// Zaczyna od nowa (po warstwie o grubości `h` narzuconej z zewnątrz).
    pub fn set_prev(&self, h: f64) {
        self.prev.set(h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_geom::Vec3;

    /// Półkula o promieniu r leżąca płaskim spodem na stole.
    fn dome(r: f64) -> TriangleMesh {
        let (nu, nv) = (48usize, 24usize);
        let mut m = TriangleMesh::default();
        for j in 0..=nv {
            let phi = std::f64::consts::FRAC_PI_2 * j as f64 / nv as f64; // 0 = równik
            for i in 0..nu {
                let th = std::f64::consts::TAU * i as f64 / nu as f64;
                m.vertices.push(Vec3::new(r * phi.cos() * th.cos(), r * phi.cos() * th.sin(), r * phi.sin()));
            }
        }
        for j in 0..nv {
            for i in 0..nu {
                let a = (j * nu + i) as u32;
                let b = (j * nu + (i + 1) % nu) as u32;
                let c = a + nu as u32;
                let d = b + nu as u32;
                m.triangles.push([a, b, d]);
                m.triangles.push([a, d, c]);
            }
        }
        m
    }

    #[test]
    fn thin_near_top_thick_at_equator() {
        let m = dome(20.0);
        let p = AdaptiveParams { quality: 0.5, min_height: 0.08, max_height: 0.3 };
        let ad = Adaptive::new(&m, 0.2, &p);
        let (min, max, _) = p.limits(0.2);
        let mut z = 0.2;
        let mut hs = Vec::new();
        while z < 20.0 {
            let h = ad.next(z);
            assert!(h >= min - 1e-9 && h <= max + 1e-9);
            hs.push((z, h));
            z += h;
        }
        let at = |zz: f64| hs.iter().find(|(z, _)| *z >= zz).unwrap().1;
        // Przy równiku ściana prawie pionowa – grubo; pod szczytem – cienko.
        assert!(at(1.0) > 0.2, "{}", at(1.0));
        assert!(at(19.0) < 0.12, "{}", at(19.0));
        // Łagodne zmiany.
        for w in hs.windows(2) {
            assert!(w[1].1 <= w[0].1 * GROWTH + 1e-9);
        }
    }

    #[test]
    fn vertical_box_uses_max() {
        // Prostopadłościan 10×10×10 (same ściany pionowe i poziome).
        let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let vertices = vec![
            v(0., 0., 0.),
            v(10., 0., 0.),
            v(10., 10., 0.),
            v(0., 10., 0.),
            v(0., 0., 10.),
            v(10., 0., 10.),
            v(10., 10., 10.),
            v(0., 10., 10.),
        ];
        let triangles = vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        let m = TriangleMesh { vertices, triangles };
        let p = AdaptiveParams { quality: 0.5, min_height: 0.08, max_height: 0.3 };
        let ad = Adaptive::new(&m, 0.2, &p);
        let (_, max, _) = p.limits(0.2);
        ad.set_prev(max);
        assert!((ad.next(5.0) - max).abs() < 1e-9);
    }
}
