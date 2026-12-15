// SPDX-License-Identifier: AGPL-3.0-or-later
//! Zmienna wysokość warstw: grubość warstwy dobierana do nachylenia powierzchni modelu.
//!
//! Schodek na pochylonej ścianie ma wysokość (odchyłkę od prawdziwej powierzchni)
//! w przybliżeniu `h · |n_z|`, gdzie `n_z` to pionowa składowa normalnej ściany.
//! Dla zadanej dopuszczalnej odchyłki `c` warstwa może mieć grubość `c / |n_z|`:
//! na ścianach pionowych największą, na łagodnych skosach i kopułach najmniejszą.
//! Ściany dokładnie poziome (płaskie góry i spody) nie wymuszają cienkich warstw.
//!
//! Wysokość jest liczona w przedziałach co [`BIN`] mm. W każdym przedziale ścianki „głosują”
//! wagą równą długości konturu, który tną (pole w przedziale × sin nachylenia), a przedział
//! dostaje grubość, której wymaga co najmniej [`SHARE`] obwodu – drobne fazki, zaokrąglenia
//! czy napisy na dużym modelu nie zmuszają całej płyty do cienkich warstw. Profil jest potem
//! wygładzany (jak w PrusaSlicerze: jądro Gaussa o promieniu kilku warstw), ale nigdzie nie
//! przekracza dozwolonej grubości o więcej niż [`TOLERANCE`]. Kolejna warstwa bierze
//! najmniejszą dozwoloną w całym swoim przedziale (patrzy w przód, więc cienknie przed
//! skosem, a nie dopiero na nim), a przyrost między warstwami jest ograniczony ([`GROWTH`]).

use mesh::TriangleMesh;
use std::cell::Cell;

const BIN: f64 = 0.02;
/// Największy względny przyrost grubości między kolejnymi warstwami.
const GROWTH: f64 = 1.3;
/// Najmniejsza część obwodu przekroju (w danym przedziale wysokości), której nachylenie
/// decyduje o grubości warstwy. Mniejsze detale są pomijane.
const SHARE: f64 = 0.1;
/// O ile (względnie) wygładzony profil może przekroczyć grubość dozwoloną przez powierzchnię.
const TOLERANCE: f64 = 0.1;
/// Promień wygładzania profilu w warstwach o bazowej wysokości.
const SMOOTH_LAYERS: f64 = 5.0;
/// Liczba klas grubości w histogramie przedziału.
const CLASSES: usize = 64;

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
    ///
    /// Odchyłka (wysokość schodka) zmienia się jak w PrusaSlicerze odcinkami liniowo: przy jakości
    /// 0 równa największej grubości (skosy prawie nie cienieją), przy 50% `0.7 · lh`, przy 100%
    /// `0.3 · lh`. Najgrubsza warstwa to `max_layer_height` drukarki aż do jakości 80%, potem
    /// maleje do `lh` przy 100%.
    pub fn limits(&self, lh: f64) -> (f64, f64, f64) {
        let q = self.quality.clamp(0.0, 1.0);
        // Powyżej 0,01 mm: cieńsze warstwy planowanie warstw odrzuca (wróciłoby do `lh`).
        let min = self.min_height.min(lh).max(0.011);
        let max_printer = self.max_height.max(lh);
        let max = if q <= 0.8 { max_printer } else { max_printer + (lh - max_printer) * (q - 0.8) / 0.2 };
        let (c0, c50, c100) = (max_printer, 0.7 * lh, 0.3 * lh);
        let cusp = if q <= 0.5 { c0 + (c50 - c0) * 2.0 * q } else { c50 + (c100 - c50) * (2.0 * q - 1.0) };
        (min, max.max(min), cusp.max(1e-3))
    }
}

impl Adaptive {
    pub fn new(mesh: &TriangleMesh, lh: f64, p: &AdaptiveParams) -> Adaptive {
        Self::for_objects(&[mesh], lh, p)
    }

    /// Profil dla kilku obiektów na płycie: każdy obiekt liczony osobno (udział skosu w konturze
    /// jego własnego przekroju), w każdym przedziale wysokości obowiązuje najcieńsza warstwa.
    /// Mały skośny obiekt obok dużego pudełka nie ginie więc w progu udziału całej płyty.
    pub fn for_objects(meshes: &[&TriangleMesh], lh: f64, p: &AdaptiveParams) -> Adaptive {
        let (min, max, _) = p.limits(lh);
        let top = meshes.iter().flat_map(|m| m.vertices.iter()).map(|v| v.z).fold(0.0_f64, f64::max);
        let n = (top / BIN).ceil() as usize + 2;
        let prev = Cell::new(f64::INFINITY);
        if max - min < 1e-9 {
            return Adaptive { allowed: vec![max; n], min, max, prev };
        }
        let mut raw = vec![max; n];
        for m in meshes {
            for (r, o) in raw.iter_mut().zip(raw_profile(m, n, lh, p)) {
                *r = r.min(o);
            }
        }
        let allowed = smooth(&raw, SMOOTH_LAYERS * lh / BIN)
            .into_iter()
            .zip(&raw)
            .map(|(s, r)| s.min(r * (1.0 + TOLERANCE)).clamp(min, max))
            .collect();
        Adaptive { allowed, min, max, prev }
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

/// Wygładzenie profilu jądrem Gaussa o promieniu `radius` przedziałów (σ = promień / 2);
/// na końcach wagi są normalizowane do części jądra mieszczącej się w profilu.
fn smooth(v: &[f64], radius: f64) -> Vec<f64> {
    let r = radius.ceil().max(0.0) as usize;
    if r == 0 || v.is_empty() {
        return v.to_vec();
    }
    let sigma = radius / 2.0;
    let kernel: Vec<f64> = (0..=r).map(|d| (-(d as f64).powi(2) / (2.0 * sigma * sigma)).exp()).collect();
    (0..v.len())
        .map(|i| {
            let lo = i.saturating_sub(r);
            let hi = (i + r).min(v.len() - 1);
            let (mut s, mut w) = (0.0, 0.0);
            for (j, x) in v.iter().enumerate().take(hi + 1).skip(lo) {
                let k = kernel[i.abs_diff(j)];
                s += k * x;
                w += k;
            }
            s / w
        })
        .collect()
}

/// Surowy (niewygładzony) profil dozwolonej grubości jednego obiektu w `n` przedziałach.
fn raw_profile(mesh: &TriangleMesh, n: usize, lh: f64, p: &AdaptiveParams) -> Vec<f64> {
    let (min, max, cusp) = p.limits(lh);
    // Histogram w każdym przedziale: długość konturu wymagającego danej klasy grubości.
    let step = (max - min) / (CLASSES - 1) as f64;
    // Epsilon: `max` po zaokrągleniach ma trafić do najwyższej klasy, a nie tuż pod nią.
    let class = |h: f64| (((h - min) / step + 1e-9).floor().max(0.0) as usize).min(CLASSES - 1);
    let mut hist = vec![0.0_f64; n * CLASSES];
    let mut total = vec![0.0_f64; n];
    for t in &mesh.triangles {
        let [a, b, c] = t.map(|i| mesh.vertices[i as usize]);
        let nrm = (b - a).cross(c - a);
        let len = nrm.length();
        if len < 1e-12 {
            continue;
        }
        let nz = (nrm.z / len).abs();
        if nz > 0.9999 {
            continue;
        }
        // Pole × sin nachylenia = długość konturu × wysokość ścianki.
        let weight = 0.5 * len * (1.0 - nz * nz).sqrt();
        let k = if nz < 1e-3 { CLASSES - 1 } else { class((cusp / nz).clamp(min, max)) };
        // Część poniżej stołu się nie liczy (waga proporcjonalnie do części nad stołem).
        let (lo_z, hi_z) = (a.z.min(b.z).min(c.z), a.z.max(b.z).max(c.z));
        if hi_z <= 0.0 {
            continue;
        }
        let weight = if lo_z < 0.0 { weight * hi_z / (hi_z - lo_z) } else { weight };
        let z0 = lo_z.max(0.0);
        let z1 = hi_z;
        let i0 = ((z0 / BIN).floor() as usize).min(n - 1);
        let i1 = ((z1 / BIN).floor() as usize).min(n - 1);
        let dz = z1 - z0;
        for i in i0..=i1 {
            let share = if i0 == i1 || dz < 1e-12 {
                1.0
            } else {
                let lo = z0.max(i as f64 * BIN);
                let hi = z1.min((i + 1) as f64 * BIN);
                (hi - lo).max(0.0) / dz
            };
            hist[i * CLASSES + k] += weight * share;
            total[i] += weight * share;
        }
    }
    (0..n)
        .map(|i| {
            if total[i] <= 1e-12 {
                return max;
            }
            let limit = SHARE * total[i];
            let mut cum = 0.0;
            for (k, w) in hist[i * CLASSES..(i + 1) * CLASSES].iter().enumerate() {
                cum += w;
                if cum > limit {
                    return if k == CLASSES - 1 { max } else { min + k as f64 * step };
                }
            }
            max
        })
        .collect()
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

    /// Ścięty ostrosłup o podstawie kwadratowej (środek `c`, połowa boku `a` na wysokości `z0`
    /// i `b` na `z1`), z podstawami. `a == b` daje prostopadłościan, `b == 0` – ostrosłup.
    fn frustum(m: &mut TriangleMesh, c: (f64, f64), a: f64, b: f64, z0: f64, z1: f64) {
        let base = m.vertices.len() as u32;
        let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        for (s, z) in [(a, z0), (b, z1)] {
            for (dx, dy) in corners {
                m.vertices.push(Vec3::new(c.0 + dx * s, c.1 + dy * s, z));
            }
        }
        for i in 0..4u32 {
            let j = (i + 1) % 4;
            m.triangles.push([base + i, base + j, base + 4 + j]);
            m.triangles.push([base + i, base + 4 + j, base + 4 + i]);
        }
        m.triangles.extend([[base, base + 2, base + 1], [base, base + 3, base + 2]]);
        m.triangles.extend([[base + 4, base + 5, base + 6], [base + 4, base + 6, base + 7]]);
    }

    const P: AdaptiveParams = AdaptiveParams { quality: 0.5, min_height: 0.08, max_height: 0.3 };

    /// Warstwy od `z` do `top` (pierwsza zaczyna od największej grubości).
    fn layers(ad: &Adaptive, z: f64, top: f64, max: f64) -> Vec<(f64, f64)> {
        ad.set_prev(max);
        let mut z = z;
        let mut hs = Vec::new();
        while z < top {
            let h = ad.next(z);
            hs.push((z, h));
            z += h;
        }
        hs
    }

    #[test]
    fn quality_maps_to_cusp_and_max() {
        let at = |q: f64| AdaptiveParams { quality: q, ..P }.limits(0.24);
        // 50%: schodek ~0.17 mm, warstwy do max_layer_height drukarki.
        let (min, max, cusp) = at(0.5);
        assert!((0.15..=0.18).contains(&cusp), "{cusp}");
        assert_eq!((min, max), (0.08, 0.3));
        // Do 80% najgrubsza warstwa się nie zmienia, potem maleje do layer_height.
        assert_eq!(at(0.8).1, 0.3);
        assert!(at(0.9).1 < 0.3 && at(0.9).1 > 0.24);
        assert!((at(1.0).1 - 0.24).abs() < 1e-12);
        // Wyższa jakość – mniejszy schodek; 0% – skosy prawie nie cienieją.
        assert!(at(1.0).2 < at(0.75).2 && at(0.75).2 < cusp && cusp < at(0.25).2);
        assert!(at(0.0).2 >= 0.3 - 1e-12);
    }

    #[test]
    fn thin_near_top_thick_at_equator() {
        let mut m = dome(20.0);
        let ad = Adaptive::new(&m, 0.2, &P);
        let (min, max, cusp) = P.limits(0.2);
        let hs = layers(&ad, 0.2, 20.0, max);
        for &(_, h) in &hs {
            assert!(h >= min - 1e-9 && h <= max + 1e-9);
        }
        let at = |zz: f64| hs.iter().find(|(z, _)| *z >= zz).unwrap().1;
        // Przy równiku ściana prawie pionowa – grubo; pod szczytem – cienko (schodek ≈ cusp).
        assert!(at(1.0) > 0.25, "{}", at(1.0));
        assert!(at(19.0) < cusp * 1.15, "{}", at(19.0));
        assert!(at(19.0) < at(15.0) && at(15.0) < at(8.0), "{} {} {}", at(19.0), at(15.0), at(8.0));
        // Łagodne zmiany.
        for w in hs.windows(2) {
            assert!(w[1].1 <= w[0].1 * GROWTH + 1e-9);
        }
        // Cienki pionowy słupek obok (mała część obwodu) nie zmienia warstw na kopule.
        frustum(&mut m, (40.0, 0.0), 2.0, 2.0, 0.0, 20.0);
        let hs2 = layers(&Adaptive::new(&m, 0.2, &P), 0.2, 20.0, max);
        let at2 = |zz: f64| hs2.iter().find(|(z, _)| *z >= zz).unwrap().1;
        assert!((at2(15.0) - at(15.0)).abs() < 0.01, "{} {}", at2(15.0), at(15.0));
    }

    #[test]
    fn vertical_box_uses_max() {
        let mut m = TriangleMesh::default();
        frustum(&mut m, (5.0, 5.0), 5.0, 5.0, 0.0, 10.0);
        let ad = Adaptive::new(&m, 0.2, &P);
        let (_, max, _) = P.limits(0.2);
        ad.set_prev(max);
        assert!((ad.next(5.0) - max).abs() < 1e-9);
    }

    #[test]
    fn cone_gets_constant_height_from_slope() {
        // Ostrosłup 45°: schodek h·cos45° = cusp, więc h ≈ cusp·√2 na całej wysokości.
        let mut m = TriangleMesh::default();
        frustum(&mut m, (0.0, 0.0), 10.0, 0.0, 0.0, 10.0);
        let ad = Adaptive::new(&m, 0.24, &P);
        let (_, max, cusp) = P.limits(0.24);
        let want = cusp * std::f64::consts::SQRT_2;
        assert!(want < max - 0.03);
        let hs = layers(&ad, 0.2, 10.0, max);
        for &(z, h) in hs.iter().filter(|(z, _)| (2.0..9.0).contains(z)) {
            assert!(h <= want * (1.0 + TOLERANCE) + 1e-9 && h >= want * 0.9, "z {z}: {h} vs {want}");
        }
    }

    #[test]
    fn tiny_features_do_not_thin_the_plate() {
        // Prostopadłościan 40×40×10 i mały ostrosłup 45° (2×2 mm, jak fazka czy napis) obok.
        let mut m = TriangleMesh::default();
        frustum(&mut m, (20.0, 20.0), 20.0, 20.0, 0.0, 10.0);
        frustum(&mut m, (50.0, 20.0), 1.0, 0.0, 4.0, 5.0);
        let ad = Adaptive::new(&m, 0.24, &P);
        let (_, max, _) = P.limits(0.24);
        for (z, h) in layers(&ad, 0.2, 10.0, max) {
            assert!((h - max).abs() < 1e-9, "z {z}: {h}");
        }
        // Ten sam ostrosłup, ale jako cała powierzchnia na tej wysokości – cienkie warstwy.
        let mut alone = TriangleMesh::default();
        frustum(&mut alone, (20.0, 20.0), 20.0, 20.0, 0.0, 4.0);
        frustum(&mut alone, (20.0, 20.0), 1.0, 0.0, 4.0, 5.0);
        let ad = Adaptive::new(&alone, 0.24, &P);
        let hs = layers(&ad, 0.2, 5.0, max);
        assert!(hs.iter().any(|&(z, h)| z > 4.0 && h < max - 0.03), "{hs:?}");
    }

    #[test]
    fn small_sloped_object_next_to_a_tall_box_keeps_thin_layers() {
        // Osobny mały ostrosłup 45° obok wysokiego pudełka: liczony jako własny obiekt.
        let mut boxm = TriangleMesh::default();
        frustum(&mut boxm, (20.0, 20.0), 20.0, 20.0, 0.0, 20.0);
        let mut cone = TriangleMesh::default();
        frustum(&mut cone, (60.0, 20.0), 3.0, 0.0, 0.0, 3.0);
        let ad = Adaptive::for_objects(&[&boxm, &cone], 0.24, &P);
        let (_, max, _) = P.limits(0.24);
        let hs = layers(&ad, 0.2, 20.0, max);
        assert!(hs.iter().filter(|(z, _)| (0.5..2.5).contains(z)).all(|&(_, h)| h < max - 0.03), "{hs:?}");
        assert!(hs.iter().filter(|(z, _)| *z > 6.0).all(|&(_, h)| (h - max).abs() < 1e-9), "{hs:?}");
    }

    #[test]
    fn geometry_below_the_bed_is_ignored() {
        // Ostrosłup zanurzony w stole: liczy się tylko część nad z = 0 (pionowe pudełko obok).
        let mut m = TriangleMesh::default();
        frustum(&mut m, (20.0, 20.0), 20.0, 20.0, 0.0, 10.0);
        frustum(&mut m, (60.0, 20.0), 40.0, 0.0, -40.0, 0.0);
        let ad = Adaptive::new(&m, 0.24, &P);
        let (_, max, _) = P.limits(0.24);
        assert!(layers(&ad, 0.2, 10.0, max).iter().all(|&(_, h)| (h - max).abs() < 1e-9));
    }

    #[test]
    fn chamfer_around_the_whole_top_is_followed_smoothly() {
        // Prostopadłościan 40×40 z fazką 45° na całym obwodzie u góry (9..10 mm).
        let mut m = TriangleMesh::default();
        frustum(&mut m, (20.0, 20.0), 20.0, 20.0, 0.0, 9.0);
        frustum(&mut m, (20.0, 20.0), 20.0, 19.0, 9.0, 10.0);
        let ad = Adaptive::new(&m, 0.24, &P);
        let (_, max, cusp) = P.limits(0.24);
        let need = cusp * std::f64::consts::SQRT_2;
        let hs = layers(&ad, 0.2, 10.0, max);
        // Daleko od fazki: najgrubsze warstwy.
        assert!(hs.iter().filter(|(z, _)| *z < 7.0).all(|(_, h)| (h - max).abs() < 1e-9));
        // Na fazce: nie grubiej niż wymaga skos (z tolerancją wygładzania).
        for &(z, h) in hs.iter().filter(|(z, _)| *z >= 9.0) {
            assert!(h <= need * (1.0 + TOLERANCE) + 1e-9, "z {z}: {h}");
        }
        // Wygładzanie: warstwy cienieją już przed fazką, stopniowo.
        assert!(hs.iter().any(|&(z, h)| (8.0..9.0).contains(&(z + h)) && h < max - 1e-3), "{hs:?}");
        for w in hs.windows(2) {
            assert!(w[1].1 <= w[0].1 * GROWTH + 1e-9 && w[1].1 >= w[0].1 * 0.75 - 1e-9, "{w:?}");
        }
    }

    #[test]
    fn smoothing_keeps_constant_profiles() {
        let v = vec![0.3; 50];
        assert!(smooth(&v, 10.0).iter().all(|x| (x - 0.3).abs() < 1e-12));
        let step: Vec<f64> = (0..100).map(|i| if i < 50 { 0.3 } else { 0.1 }).collect();
        let s = smooth(&step, 10.0);
        assert!(s.windows(2).all(|w| w[1] <= w[0] + 1e-12));
        assert!((s[0] - 0.3).abs() < 1e-9 && (s[99] - 0.1).abs() < 1e-9);
    }
}
