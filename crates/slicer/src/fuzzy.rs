// SPDX-License-Identifier: AGPL-3.0-or-later
//! Fuzzy skin: ściana zewnętrzna dostaje gęste punkty przesunięte losowo w bok
//! (chropowata, matowa powierzchnia). Losowość deterministyczna – ziarno z numeru warstwy
//! i pętli, więc ten sam model daje ten sam G-code.
//!
//! Jak w OrcaSlicerze (`Feature/FuzzySkin/FuzzySkin.cpp`) przesunięcie może pochodzić z szumu
//! spójnego (`fuzzy_skin_noise_type`: Perlin, Billow, Ridged Multifractal, Voronoi – algorytmy
//! biblioteki libnoise) liczonego w punkcie (x, y, z) [mm] z częstotliwością 1 / `fuzzy_skin_scale`;
//! a z Arachne zamiast przesunięcia może zmieniać szerokość linii (`fuzzy_skin_mode`).

use crate::medial::VarLine;
use crate::params::{FuzzyMode, FuzzyNoise, FuzzyParams};
use core_geom::{Point, Polygon, scaled};
use std::sync::LazyLock;

/// Generator SplitMix64 – liczby z [0, 1).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Ziarno pętli: warstwa i numer pętli w warstwie.
pub fn seed(layer: usize, loop_no: usize) -> u64 {
    (layer as u64).wrapping_mul(0x2545_F491_4F6C_DD1D) ^ (loop_no as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5EED
}

/// Pętla z punktami co ¾…1¼ `point_distance`, każdy przesunięty prostopadle do krawędzi
/// o wartość z [−`thickness`, +`thickness`] (jak w PrusaSlicerze/Orca): losową albo z szumu
/// w punkcie na wysokości `z` [mm].
pub fn fuzz(poly: &Polygon, f: &FuzzyParams, seed: u64, z: f64) -> Polygon {
    match fuzz_points(&poly.points, f, seed, z) {
        Some(pts) => Polygon::new(pts.into_iter().map(|q| q.moved).collect()),
        None => poly.clone(),
    }
}

/// Jak [`fuzz`] dla pętli o zmiennej szerokości (Arachne): szerokości w punktach
/// interpolowane wzdłuż krawędzi. Tryby `extrusion` / `combined` (Orca `fuzzy_extrusion_line`)
/// zmieniają szerokość o wartość szumu – nie mniej niż `layer_height` × (1 − π/4) × 1,05.
pub fn fuzz_var(line: &VarLine, f: &FuzzyParams, seed: u64, z: f64, layer_height: f64) -> VarLine {
    let n = line.points.len();
    let min_w = layer_height * (1.0 - std::f64::consts::FRAC_PI_4) * 1.05;
    match fuzz_points(&line.points, f, seed, z).filter(|_| line.widths.len() == n) {
        Some(pts) => {
            let (points, widths) = pts
                .into_iter()
                .map(|q| {
                    let w = line.widths[q.edge] + (line.widths[(q.edge + 1) % n] - line.widths[q.edge]) * q.t;
                    match f.mode {
                        FuzzyMode::Displacement => (q.moved, w),
                        // Orca `FuzzySkin.cpp`: max(w + r + min_w, min_w) (stały dodatek min_w jak
                        // w Orce); górna granica – szerokość + grubość skóry.
                        FuzzyMode::Extrusion => (q.base, (w + q.r + min_w).clamp(min_w, w + f.thickness + min_w)),
                        FuzzyMode::Combined => {
                            let rad = (w + q.r + min_w).clamp(min_w, w + f.thickness + min_w);
                            let shift = scaled((rad - w) / 2.0) as f64;
                            let p = Point::new(
                                (q.base.x as f64 + q.normal.0 * shift).round() as i64,
                                (q.base.y as f64 + q.normal.1 * shift).round() as i64,
                            );
                            (p, rad)
                        }
                    }
                })
                .unzip();
            VarLine { points, widths }
        }
        None => line.clone(),
    }
}

/// Punkt fuzzy skin: na krawędzi `edge` w ułamku `t`, przesunięty o `r` [mm] wzdłuż normalnej.
struct FuzzPoint {
    base: Point,
    moved: Point,
    edge: usize,
    t: f64,
    r: f64,
    normal: (f64, f64),
}

/// Punkty pętli fuzzy skin; `None` – bez zmian.
fn fuzz_points(points: &[Point], f: &FuzzyParams, seed: u64, z: f64) -> Option<Vec<FuzzPoint>> {
    let n = points.len();
    if n < 3 || f.thickness <= 0.0 {
        return None;
    }
    let mut rng = Rng(seed);
    let min_dist = scaled(f.point_distance * 0.75) as f64;
    let range = scaled(f.point_distance * 0.5) as f64;
    let thick = scaled(f.thickness) as f64;
    let mut out = Vec::new();
    let mut left = rng.next() * min_dist / 2.0;
    for i in 0..n {
        let (a, b) = (points[i], points[(i + 1) % n]);
        let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
        let len = dx.hypot(dy);
        if len <= 0.0 {
            continue;
        }
        let (nx, ny) = (-dy / len, dx / len);
        let mut d = left;
        while d < len {
            let t = d / len;
            let (bx, by) = (a.x as f64 + dx * t, a.y as f64 + dy * t);
            let v = match f.noise {
                FuzzyNoise::Classic => rng.next() * 2.0 - 1.0,
                kind => noise(kind, f, core_geom::unscaled(bx as i64), core_geom::unscaled(by as i64), z),
            };
            let r = v * thick;
            out.push(FuzzPoint {
                base: Point::new(bx.round() as i64, by.round() as i64),
                moved: Point::new((bx + nx * r).round() as i64, (by + ny * r).round() as i64),
                edge: i,
                t,
                r: v * f.thickness,
                normal: (nx, ny),
            });
            d += min_dist + rng.next() * range;
        }
        left = d - len;
    }
    (out.len() >= 3).then_some(out)
}

/// Wartość szumu spójnego w punkcie (x, y, z) [mm] (Orca `get_noise_module`: częstotliwość
/// 1 / `fuzzy_skin_scale`, ziarno 0, jakość „standard”).
pub fn noise(kind: FuzzyNoise, f: &FuzzyParams, x: f64, y: f64, z: f64) -> f64 {
    let freq = 1.0 / f.scale.max(1e-6);
    let (x, y, z) = (x * freq, y * freq, z * freq);
    // Wynik zawsze w [-1, 1] (przesunięcie punktu najwyżej o grubość skóry).
    let v = match kind {
        FuzzyNoise::Classic => 0.0,
        FuzzyNoise::Perlin => octaves(x, y, z, f.octaves, f.persistence, |n| n),
        // libnoise `Billow`: 2|n| − 1 w każdej oktawie, na końcu + 0,5.
        FuzzyNoise::Billow => octaves(x, y, z, f.octaves, f.persistence, |n| 2.0 * n.abs() - 1.0) + 0.5,
        FuzzyNoise::Ridged => ridged(x, y, z, f.octaves),
        FuzzyNoise::Voronoi => voronoi(x, y, z),
    };
    v.clamp(-1.0, 1.0)
}

/// Suma oktaw szumu gradientowego (libnoise `Perlin::GetValue`, lakunarność 2), podzielona
/// przez sumę amplitud – przy `persistence` 1 i wielu oktawach libnoise wychodzi daleko poza
/// [-1, 1].
fn octaves(mut x: f64, mut y: f64, mut z: f64, count: usize, persistence: f64, shape: impl Fn(f64) -> f64) -> f64 {
    let (mut value, mut amp, mut sum) = (0.0, 1.0, 0.0);
    for octave in 0..count.max(1) {
        value += shape(gradient_coherent(int32_range(x), int32_range(y), int32_range(z), octave as i32)) * amp;
        sum += amp;
        x *= 2.0;
        y *= 2.0;
        z *= 2.0;
        amp *= persistence;
    }
    if sum > 1.0 { value / sum } else { value }
}

/// libnoise `RidgedMulti::GetValue` (przesunięcie 1, wzmocnienie 2, wagi widmowe f^−1).
fn ridged(mut x: f64, mut y: f64, mut z: f64, count: usize) -> f64 {
    let (mut value, mut weight, mut freq) = (0.0, 1.0, 1.0);
    for octave in 0..count.max(1) {
        let mut signal = 1.0 - gradient_coherent(int32_range(x), int32_range(y), int32_range(z), octave as i32).abs();
        signal = signal * signal * weight;
        weight = (signal * 2.0).clamp(0.0, 1.0);
        value += signal / freq;
        freq *= 2.0;
        x *= 2.0;
        y *= 2.0;
        z *= 2.0;
    }
    value * 1.25 - 1.0
}

/// libnoise `Voronoi::GetValue` (przesunięcie 1, bez odległości): wartość komórki najbliższego
/// punktu bazowego.
fn voronoi(x: f64, y: f64, z: f64) -> f64 {
    let (xi, yi, zi) = (floor_i(x), floor_i(y), floor_i(z));
    let mut best = (f64::MAX, (0.0, 0.0, 0.0));
    for zc in zi - 2..=zi + 2 {
        for yc in yi - 2..=yi + 2 {
            for xc in xi - 2..=xi + 2 {
                let p = (
                    xc as f64 + value_noise(xc, yc, zc, 0),
                    yc as f64 + value_noise(xc, yc, zc, 1),
                    zc as f64 + value_noise(xc, yc, zc, 2),
                );
                let d = (p.0 - x).powi(2) + (p.1 - y).powi(2) + (p.2 - z).powi(2);
                if d < best.0 {
                    best = (d, p);
                }
            }
        }
    }
    let c = best.1;
    value_noise(c.0.floor() as i32, c.1.floor() as i32, c.2.floor() as i32, 0)
}

/// Część całkowita jak w libnoise (`x > 0 ? (int)x : (int)x − 1`).
fn floor_i(v: f64) -> i32 {
    if v > 0.0 { v as i32 } else { v as i32 - 1 }
}

/// libnoise `MakeInt32Range`: współrzędna sprowadzona do zakresu, w którym działa szum.
fn int32_range(n: f64) -> f64 {
    const R: f64 = 1_073_741_824.0;
    if n >= R {
        (2.0 * n).rem_euclid(R) - R
    } else if n <= -R {
        (2.0 * n).rem_euclid(R) + R
    } else {
        n
    }
}

/// libnoise `GradientCoherentNoise3D` (jakość „standard”: krzywa S trzeciego stopnia).
fn gradient_coherent(x: f64, y: f64, z: f64, seed: i32) -> f64 {
    let (x0, y0, z0) = (floor_i(x), floor_i(y), floor_i(z));
    let s = |v: f64| v * v * (3.0 - 2.0 * v);
    let (xs, ys, zs) = (s(x - x0 as f64), s(y - y0 as f64), s(z - z0 as f64));
    let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let g = |ix: i32, iy: i32, iz: i32| gradient(x, y, z, ix, iy, iz, seed);
    let iy0 = lerp(lerp(g(x0, y0, z0), g(x0 + 1, y0, z0), xs), lerp(g(x0, y0 + 1, z0), g(x0 + 1, y0 + 1, z0), xs), ys);
    let iy1 = lerp(
        lerp(g(x0, y0, z0 + 1), g(x0 + 1, y0, z0 + 1), xs),
        lerp(g(x0, y0 + 1, z0 + 1), g(x0 + 1, y0 + 1, z0 + 1), xs),
        ys,
    );
    lerp(iy0, iy1, zs)
}

/// 256 wektorów jednostkowych gradientu. libnoise ma stałą tablicę `g_randomVectors`; tu
/// wektory z deterministycznego generatora – ten sam algorytm, inna (równie losowa) tekstura.
static GRADIENTS: LazyLock<[[f64; 3]; 256]> = LazyLock::new(|| {
    let mut rng = Rng(0x6E01_5E00);
    let mut out = [[0.0; 3]; 256];
    for v in out.iter_mut() {
        loop {
            let c = [rng.next() * 2.0 - 1.0, rng.next() * 2.0 - 1.0, rng.next() * 2.0 - 1.0];
            let l = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
            if l > 0.1 && l <= 1.0 {
                *v = [c[0] / l, c[1] / l, c[2] / l];
                break;
            }
        }
    }
    out
});

/// libnoise `GradientNoise3D` (stałe `NOISE_VERSION 2`).
fn gradient(fx: f64, fy: f64, fz: f64, ix: i32, iy: i32, iz: i32, seed: i32) -> f64 {
    let mut i = 1619i32
        .wrapping_mul(ix)
        .wrapping_add(31337i32.wrapping_mul(iy))
        .wrapping_add(6971i32.wrapping_mul(iz))
        .wrapping_add(1013i32.wrapping_mul(seed)) as u32;
    i ^= i >> 8;
    let g = GRADIENTS[(i & 0xff) as usize];
    (g[0] * (fx - ix as f64) + g[1] * (fy - iy as f64) + g[2] * (fz - iz as f64)) * 2.12
}

/// libnoise `ValueNoise3D`: wartość z [−1, 1] w punkcie całkowitym.
fn value_noise(x: i32, y: i32, z: i32, seed: i32) -> f64 {
    let mut n = 1619i32
        .wrapping_mul(x)
        .wrapping_add(31337i32.wrapping_mul(y))
        .wrapping_add(6971i32.wrapping_mul(z))
        .wrapping_add(1013i32.wrapping_mul(seed))
        & 0x7fff_ffff;
    n ^= n >> 13;
    let v = n.wrapping_mul(n.wrapping_mul(n).wrapping_mul(60493).wrapping_add(19_990_303)).wrapping_add(1_376_312_589)
        & 0x7fff_ffff;
    1.0 - v as f64 / 1_073_741_824.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::FuzzyKind;

    fn square() -> Polygon {
        Polygon::new(vec![
            Point::from_mm(0.0, 0.0),
            Point::from_mm(10.0, 0.0),
            Point::from_mm(10.0, 10.0),
            Point::from_mm(0.0, 10.0),
        ])
    }

    #[test]
    fn deterministic_dense_and_bounded() {
        let f = FuzzyParams::classic(FuzzyKind::External, 0.3, 0.8, false);
        let a = fuzz(&square(), &f, seed(3, 1), 0.6);
        assert_eq!(a, fuzz(&square(), &f, seed(3, 1), 0.6));
        assert_ne!(a, fuzz(&square(), &f, seed(4, 1), 0.6));
        // ~40 mm obwodu, punkty co 0,6–1,0 mm.
        assert!((40..=70).contains(&a.points.len()), "{}", a.points.len());
        // Każdy punkt najwyżej `thickness` od krawędzi kwadratu, orientacja zachowana.
        for p in &a.points {
            let (x, y) = (core_geom::unscaled(p.x), core_geom::unscaled(p.y));
            let d = x.min(10.0 - x).abs().min(y.min(10.0 - y).abs());
            assert!(d <= 0.3 + 1e-6, "{x},{y}");
        }
        assert!(a.is_ccw());
        // Niektóre punkty wychodzą na zewnątrz, inne do środka.
        let out = a.points.iter().filter(|p| p.y < 0 || p.x < 0).count();
        assert!(out > 0);
    }

    #[test]
    fn zero_thickness_keeps_polygon() {
        let f = FuzzyParams::classic(FuzzyKind::All, 0.0, 0.8, false);
        assert_eq!(fuzz(&square(), &f, 1, 0.2), square());
    }

    #[test]
    fn variable_width_loop_interpolates_widths() {
        let f = FuzzyParams::classic(FuzzyKind::External, 0.3, 0.8, false);
        let sq = square();
        let line = VarLine { points: sq.points.clone(), widths: vec![0.4, 0.6, 0.6, 0.4] };
        let out = fuzz_var(&line, &f, 7, 0.4, 0.2);
        assert_eq!(out.points.len(), out.widths.len());
        assert!(out.points.len() > 30);
        // Te same punkty co zwykły fuzzy skin pętli; szerokości w zakresie wejścia.
        assert_eq!(out.points, fuzz(&sq, &f, 7, 0.4).points);
        assert!(out.widths.iter().all(|&w| (0.4 - 1e-9..=0.6 + 1e-9).contains(&w)));
        assert!(out.widths.iter().any(|&w| w > 0.45 && w < 0.55));
    }

    fn noisy(noise: FuzzyNoise) -> FuzzyParams {
        FuzzyParams { noise, scale: 2.0, ..FuzzyParams::classic(FuzzyKind::External, 0.3, 0.5, false) }
    }

    /// Szum spójny: bliskie punkty mają podobne przesunięcia, wartości ograniczone, każdy rodzaj inny.
    #[test]
    fn coherent_noise_is_smooth_bounded_and_distinct() {
        let kinds = [FuzzyNoise::Perlin, FuzzyNoise::Billow, FuzzyNoise::Ridged, FuzzyNoise::Voronoi];
        let mut samples = Vec::new();
        for kind in kinds {
            let f = noisy(kind);
            let vals: Vec<f64> = (0..400).map(|i| noise(kind, &f, i as f64 * 0.05, 3.3, 1.7)).collect();
            assert!(vals.iter().all(|v| v.abs() <= 1.0), "{kind:?}");
            // Wiele oktaw z pełną persystencją – dalej w [-1, 1].
            let loud = FuzzyParams { octaves: 10, persistence: 1.0, ..f };
            assert!((0..400).all(|i| noise(kind, &loud, i as f64 * 0.05, 3.3, 1.7).abs() <= 1.0), "{kind:?}");
            // Gładkość: sąsiednie próbki (0,05 mm przy wzorze 2 mm) blisko siebie (Voronoi – łaty
            // o stałej wartości z nagłymi skokami między komórkami).
            let jumps = vals.windows(2).filter(|w| (w[1] - w[0]).abs() > 0.3).count();
            assert!(jumps < 20, "{kind:?}: {jumps}");
            let spread = vals.iter().cloned().fold(f64::MIN, f64::max) - vals.iter().cloned().fold(f64::MAX, f64::min);
            assert!(spread > 0.2, "{kind:?}: {spread}");
            samples.push(vals);
        }
        for i in 0..samples.len() {
            for j in i + 1..samples.len() {
                assert_ne!(samples[i], samples[j]);
            }
        }
        // Voronoi: kawałkami stała.
        let flat = samples[3].windows(2).filter(|w| w[0] == w[1]).count();
        assert!(flat > 300, "{flat}");
    }

    #[test]
    fn noise_fuzz_is_deterministic_and_bounded() {
        let f = noisy(FuzzyNoise::Perlin);
        let a = fuzz(&square(), &f, 9, 1.0);
        assert_eq!(a, fuzz(&square(), &f, 9, 1.0));
        assert_ne!(a, fuzz(&square(), &f, 9, 3.0));
        // Szum znormalizowany do [−1, 1]: przesunięcie najwyżej o grubość skóry.
        for p in &a.points {
            let (x, y) = (core_geom::unscaled(p.x), core_geom::unscaled(p.y));
            let d = x.min(10.0 - x).abs().min(y.min(10.0 - y).abs());
            assert!(d <= f.thickness + 1e-3, "{x},{y}");
        }
    }

    /// Tryb `extrusion`: punkty na linii, zmienia się szerokość; `combined`: oba.
    #[test]
    fn extrusion_mode_changes_width_not_position() {
        let base = noisy(FuzzyNoise::Perlin);
        let sq = square();
        let line = VarLine { points: sq.points.clone(), widths: vec![0.45; 4] };
        let ext = fuzz_var(&line, &FuzzyParams { mode: FuzzyMode::Extrusion, ..base }, 3, 0.4, 0.2);
        for p in &ext.points {
            let (x, y) = (core_geom::unscaled(p.x), core_geom::unscaled(p.y));
            let d = x.min(10.0 - x).abs().min(y.min(10.0 - y).abs());
            assert!(d < 1e-5, "{x},{y}");
        }
        let min_w = 0.2 * (1.0 - std::f64::consts::FRAC_PI_4) * 1.05;
        assert!(ext.widths.iter().all(|&w| w >= min_w - 1e-12));
        assert!(ext.widths.iter().all(|&w| w <= 0.45 + base.thickness + min_w + 1e-12));
        assert!(ext.widths.iter().any(|&w| (w - 0.45).abs() > 0.02));
        let comb = fuzz_var(&line, &FuzzyParams { mode: FuzzyMode::Combined, ..base }, 3, 0.4, 0.2);
        assert_eq!(comb.widths, ext.widths);
        assert_ne!(comb.points, ext.points);
    }
}
