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
//! Wysokość z profilu obiektu jest przycinana do `min_layer_height` … `max_layer_height`
//! z ustawień tego obiektu (jego zmiany nałożone na ustawienia płyty).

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

/// Najcieńsza warstwa, jaką przyjmuje planowanie warstw (cieńsze wracają do `layer_height`,
/// patrz [`crate::slice::layer_specs_with`]).
pub const MIN_LAYER: f64 = 0.011;

/// Najcieńsza i najgrubsza warstwa drukarki (`min_layer_height`, `max_layer_height`);
/// brakujące lub błędne wartości zastępuje rozsądnymi granicami wokół `layer_height`.
/// Minimum nie schodzi poniżej [`MIN_LAYER`].
pub fn limits(cfg: &ResolvedConfig, layer_height: f64) -> (f64, f64) {
    let min = cfg.f64("min_layer_height").filter(|v| *v > 0.0).unwrap_or(0.05).max(MIN_LAYER);
    let max = cfg.f64("max_layer_height").filter(|v| *v > 0.0).unwrap_or(layer_height.max(min));
    (min, max.max(min))
}

/// Obiekt z profilem: dół i góra we współrzędnych płyty, profil i granice wysokości warstwy
/// z ustawień obiektu ([`limits`]).
pub(crate) struct ObjectProfile {
    pub z0: f64,
    pub z1: f64,
    pub profile: Vec<f64>,
    pub min: f64,
    pub max: f64,
}

/// Warstwy obiektów z profilem.
pub(crate) struct Profiles {
    objects: Vec<ObjectProfile>,
}

impl Profiles {
    pub(crate) fn new(objects: Vec<ObjectProfile>) -> Profiles {
        Profiles { objects: objects.into_iter().filter(|o| !o.profile.is_empty()).collect() }
    }

    pub(crate) fn overlaps(&self, from: f64, to: f64) -> bool {
        self.objects.iter().any(|o| o.z0 < to && o.z1 > from)
    }

    /// Grubość warstwy zaczynającej się na wysokości `z` płyty, jeśli `z` leży w obiekcie
    /// z profilem. Wysokość brana jest w środku warstwy (jak w PrusaSlicerze).
    pub(crate) fn at(&self, z: f64) -> Option<f64> {
        let mut best: Option<f64> = None;
        for o in &self.objects {
            if z < o.z0 - 1e-9 || z >= o.z1 {
                continue;
            }
            let Some(h) = height_at(&o.profile, z - o.z0) else { continue };
            let h = height_at(&o.profile, z - o.z0 + h.clamp(o.min, o.max) / 2.0).unwrap_or(h).clamp(o.min, o.max);
            best = Some(best.map_or(h, |b| b.min(h)));
        }
        best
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
    // Obiekt cieńszy niż najcieńsza możliwa warstwa nie ma czego profilować.
    let positive = |v: f64| v.is_finite() && v > 0.0;
    if !top.is_finite() || top < MIN_LAYER || !positive(layer_height) || !positive(first_layer_height) {
        return Vec::new();
    }
    let mut m = mesh.clone();
    m.translate(core_geom::Vec3::new(0.0, 0.0, -bb.min.z));
    let ad = Adaptive::new(&m, layer_height, p);
    let first = first_layer_height.clamp(MIN_LAYER, top);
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

    /// Konfiguracja z podanymi liczbami (bez presetów).
    pub(crate) fn cfg(vals: &[(&str, f64)]) -> ResolvedConfig {
        use config::{Entry, Layer, Resolved, Source, Value};
        ResolvedConfig {
            extruders: 1,
            entries: vals
                .iter()
                .map(|(k, v)| {
                    let source = Source { layer: Layer::Default, preset: None };
                    (k.to_string(), Entry::Global(Resolved { value: Value::Float(*v), source, formula: None }))
                })
                .collect(),
            diagnostics: Vec::new(),
        }
    }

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
        let obj = |z0: f64, z1: f64, profile: Vec<f64>, min: f64, max: f64| ObjectProfile { z0, z1, profile, min, max };
        let pr =
            Profiles::new(vec![obj(0.0, 10.0, vec![0.0, 0.05], 0.08, 0.3), obj(0.0, 5.0, vec![0.0, 0.5], 0.08, 0.3)]);
        // Najcieńsza z obu, przycięta do minimum drukarki.
        assert_eq!(pr.at(1.0), Some(0.08));
        // Każdy obiekt przycinany swoimi granicami: drugi pozwala na 0,06.
        let pr =
            Profiles::new(vec![obj(0.0, 10.0, vec![0.0, 0.05], 0.08, 0.3), obj(0.0, 5.0, vec![0.0, 0.05], 0.06, 0.3)]);
        assert_eq!(pr.at(1.0), Some(0.06));
        assert_eq!(pr.at(6.0), Some(0.08), "powyżej drugiego obiektu – granice pierwszego");
        let pr = Profiles::new(vec![obj(2.0, 10.0, vec![0.0, 0.5], 0.08, 0.3)]);
        assert_eq!(pr.at(1.0), None, "poniżej obiektu");
        assert_eq!(pr.at(3.0), Some(0.3), "przycięte do maksimum drukarki");
        assert_eq!(pr.at(10.0), None, "powyżej obiektu");
    }

    #[test]
    fn limits_never_go_below_the_layer_planner_minimum() {
        let (min, _) = limits(&cfg(&[("min_layer_height", 0.01)]), 0.2);
        assert!(min >= MIN_LAYER);
        // Warstwa o tej grubości przechodzi przez planowanie warstw (nie wraca do layer_height).
        let specs = crate::slice::layer_specs_with(0.2, 0.2, 1.0, |_| Some(min));
        assert!((specs[1].height - min).abs() < 1e-9, "{:?}", specs[1]);
    }

    #[test]
    fn adaptive_profile_of_a_paper_thin_object_is_empty() {
        let m = TriangleMesh {
            vertices: vec![
                core_geom::Vec3::new(0.0, 0.0, 0.0),
                core_geom::Vec3::new(10.0, 0.0, 0.0),
                core_geom::Vec3::new(0.0, 10.0, 0.005),
            ],
            triangles: vec![[0, 1, 2]],
        };
        let p = AdaptiveParams { quality: 0.5, min_height: 0.05, max_height: 0.3 };
        assert!(adaptive_profile(&m, 0.2, 0.2, &p).is_empty());
    }

    #[test]
    fn simplify_keeps_corners() {
        let pts = [(0.0, 0.1), (1.0, 0.1), (2.0, 0.1), (3.0, 0.2), (4.0, 0.3), (5.0, 0.3)];
        assert_eq!(simplify(&pts, 1e-6), vec![0.0, 0.1, 2.0, 0.1, 4.0, 0.3, 5.0, 0.3]);
    }
}
