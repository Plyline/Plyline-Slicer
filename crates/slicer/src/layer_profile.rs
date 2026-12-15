// SPDX-License-Identifier: AGPL-3.0-or-later
//! Ręczna zmienna wysokość warstw obiektu („Variable layer height” jak w PrusaSlicerze / Orca).
//!
//! Profil to płaska lista par `[z0, h0, z1, h1, …]` (format `layer_height_profile`
//! PrusaSlicera): wysokość warstwy `h` na wysokości `z` liczonej od dołu obiektu.
//! Między punktami wysokość jest interpolowana liniowo, poniżej pierwszego i powyżej
//! ostatniego punktu – stała.
//!
//! Pierwszeństwo przy cięciu (warstwy są wspólne dla całej płyty): pierwsza warstwa ma
//! zawsze `initial_layer_print_height`; w zakresie wysokości obiektu z profilem warstwy
//! idą za profilem (przy kilku obiektach z profilem – najcieńsza z nich), przed zakresami
//! wysokości z inną wysokością warstwy, zmienną wysokością automatyczną i `layer_height`.
//! Wynik jest zawsze przycinany do `min_layer_height` … `max_layer_height` drukarki.

use crate::adaptive::{Adaptive, AdaptiveParams};
use config::ResolvedConfig;
use mesh::TriangleMesh;

/// Poprawiony profil: pary o skończonych wartościach, `h > 0`, `z ≥ 0`, rosnąco po `z`
/// (dla powtórzonego `z` zostaje ostatnia para). Pusty, jeśli nie ma żadnej pary.
pub fn sanitize(raw: &[f64]) -> Vec<f64> {
    let mut pairs: Vec<(f64, f64)> = raw
        .chunks_exact(2)
        .map(|c| (c[0], c[1]))
        .filter(|(z, h)| z.is_finite() && h.is_finite() && *h > 0.0 && *z >= 0.0)
        .collect();
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<f64> = Vec::with_capacity(pairs.len() * 2);
    for (z, h) in pairs {
        let n = out.len();
        if n >= 2 && (out[n - 2] - z).abs() < 1e-9 {
            out[n - 1] = h;
        } else {
            out.extend([z, h]);
        }
    }
    out
}

/// Wysokość warstwy na wysokości `z` (od dołu obiektu) wg profilu; `None` dla pustego profilu.
pub fn height_at(profile: &[f64], z: f64) -> Option<f64> {
    let n = profile.len() / 2;
    if n == 0 {
        return None;
    }
    if z <= profile[0] {
        return Some(profile[1]);
    }
    for i in 1..n {
        let (z1, h1) = (profile[2 * i], profile[2 * i + 1]);
        if z < z1 {
            let (z0, h0) = (profile[2 * i - 2], profile[2 * i - 1]);
            let t = if z1 - z0 > 1e-12 { (z - z0) / (z1 - z0) } else { 1.0 };
            return Some(h0 + (h1 - h0) * t);
        }
    }
    Some(profile[2 * n - 1])
}

/// Najcieńsza i najgrubsza warstwa drukarki (`min_layer_height`, `max_layer_height`);
/// brakujące lub błędne wartości zastępuje rozsądnymi granicami wokół `layer_height`.
pub fn limits(cfg: &ResolvedConfig, layer_height: f64) -> (f64, f64) {
    let min = cfg.f64("min_layer_height").filter(|v| *v > 0.0).unwrap_or(0.05).max(0.01);
    let max = cfg.f64("max_layer_height").filter(|v| *v > 0.0).unwrap_or(layer_height.max(min));
    (min, max.max(min))
}

/// Warstwy obiektów z profilem: dla każdego obiektu (dół, góra) we współrzędnych płyty i profil.
pub(crate) struct Profiles {
    objects: Vec<(f64, f64, Vec<f64>)>,
    min: f64,
    max: f64,
}

impl Profiles {
    pub(crate) fn new(objects: Vec<(f64, f64, Vec<f64>)>, min: f64, max: f64) -> Profiles {
        Profiles { objects: objects.into_iter().filter(|o| !o.2.is_empty()).collect(), min, max }
    }

    /// Grubość warstwy zaczynającej się na wysokości `z` płyty, jeśli `z` leży w obiekcie
    /// z profilem. Wysokość brana jest w środku warstwy (jak w PrusaSlicerze).
    pub(crate) fn at(&self, z: f64) -> Option<f64> {
        let mut best: Option<f64> = None;
        for (z0, z1, p) in &self.objects {
            if z < *z0 - 1e-9 || z >= *z1 {
                continue;
            }
            let Some(h) = height_at(p, z - z0) else { continue };
            let h = height_at(p, z - z0 + h.clamp(self.min, self.max) / 2.0).unwrap_or(h);
            best = Some(best.map_or(h, |b| b.min(h)));
        }
        best.map(|h| h.clamp(self.min, self.max))
    }
}

/// Profil z automatycznej zmiennej wysokości warstw ([`Adaptive`]) dla siatki obiektu
/// stojącego na stole: punkt na dole każdej warstwy. Kolejne punkty o tej samej wysokości
/// (np. pionowe ściany) są łączone.
pub fn adaptive_profile(
    mesh: &TriangleMesh,
    layer_height: f64,
    first_layer_height: f64,
    p: &AdaptiveParams,
) -> Vec<f64> {
    let Some(bb) = mesh.bounding_box() else { return Vec::new() };
    let top = bb.max.z - bb.min.z;
    if top <= 0.0 || layer_height <= 0.0 {
        return Vec::new();
    }
    let mut m = mesh.clone();
    m.translate(core_geom::Vec3::new(0.0, 0.0, -bb.min.z));
    let ad = Adaptive::new(&m, layer_height, p);
    let first = first_layer_height.clamp(0.01, top);
    ad.set_prev(first);
    let mut pts: Vec<(f64, f64)> = Vec::new();
    let mut z = first;
    while z < top - 1e-9 {
        let h = ad.next(z);
        if h <= 1e-6 {
            break;
        }
        pts.push((z, h));
        z += h;
    }
    if pts.is_empty() {
        return Vec::new();
    }
    // Profil od z = 0 (pierwsza warstwa i tak ma stałą wysokość).
    pts.insert(0, (0.0, pts[0].1));
    simplify(&pts, 1e-4)
}

/// Usuwa punkty leżące (z tolerancją `tol` mm) na prostej między sąsiadami.
pub fn simplify(pts: &[(f64, f64)], tol: f64) -> Vec<f64> {
    let mut keep: Vec<(f64, f64)> = Vec::with_capacity(pts.len());
    for (i, &p) in pts.iter().enumerate() {
        if i + 1 < pts.len()
            && let Some(&a) = keep.last()
        {
            let b = pts[i + 1];
            let t = if b.0 - a.0 > 1e-12 { (p.0 - a.0) / (b.0 - a.0) } else { 0.0 };
            if (a.1 + (b.1 - a.1) * t - p.1).abs() <= tol {
                continue;
            }
        }
        keep.push(p);
    }
    keep.into_iter().flat_map(|(z, h)| [z, h]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_and_extends_ends() {
        let p = [0.0, 0.1, 10.0, 0.3];
        assert_eq!(height_at(&p, -1.0), Some(0.1));
        assert!((height_at(&p, 5.0).unwrap() - 0.2).abs() < 1e-12);
        assert_eq!(height_at(&p, 20.0), Some(0.3));
        assert_eq!(height_at(&[], 1.0), None);
    }

    #[test]
    fn sanitize_sorts_and_drops_bad_pairs() {
        let p = sanitize(&[5.0, 0.2, 0.0, 0.1, 3.0, -1.0, f64::NAN, 0.2, 5.0, 0.25, 7.0]);
        assert_eq!(p, vec![0.0, 0.1, 5.0, 0.25]);
    }

    #[test]
    fn profiles_take_thinnest_and_clamp() {
        let pr = Profiles::new(vec![(0.0, 10.0, vec![0.0, 0.05]), (0.0, 5.0, vec![0.0, 0.5])], 0.08, 0.3);
        // Najcieńsza z obu, przycięta do minimum drukarki.
        assert_eq!(pr.at(1.0), Some(0.08));
        let pr = Profiles::new(vec![(2.0, 10.0, vec![0.0, 0.5])], 0.08, 0.3);
        assert_eq!(pr.at(1.0), None, "poniżej obiektu");
        assert_eq!(pr.at(3.0), Some(0.3), "przycięte do maksimum drukarki");
        assert_eq!(pr.at(10.0), None, "powyżej obiektu");
    }

    #[test]
    fn simplify_keeps_corners() {
        let pts = [(0.0, 0.1), (1.0, 0.1), (2.0, 0.1), (3.0, 0.2), (4.0, 0.3), (5.0, 0.3)];
        assert_eq!(simplify(&pts, 1e-6), vec![0.0, 0.1, 2.0, 0.1, 4.0, 0.3, 5.0, 0.3]);
    }
}
