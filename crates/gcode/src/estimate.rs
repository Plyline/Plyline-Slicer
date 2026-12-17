// SPDX-License-Identifier: AGPL-3.0-or-later
//! Estymacja czasu druku: planer ruchu z przyspieszeniami i przejściami wstecz/wprzód.
//! Złącza ruchów jak w Marlinie (jerk na osiach) albo jak w Klipperze
//! (`square_corner_velocity` – odchylenie złącza, `minimum_cruise_ratio`).

/// Ruch po prostej: przemieszczenie [mm] i prędkość zadana [mm/s].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    pub dx: f64,
    pub dy: f64,
    pub dz: f64,
    pub de: f64,
    pub feed: f64,
    /// Przyspieszenie zadane dla tego ruchu [mm/s²].
    pub accel: f64,
    /// Jerk X/Y (Klipper: square corner velocity) zadany w G-code przed ruchem [mm/s];
    /// 0 – z limitów maszyny.
    pub jerk: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub max_speed: [f64; 4],
    pub max_accel: [f64; 4],
    pub jerk: [f64; 4],
    /// Planer Klippera zamiast jerku (None = Marlin).
    pub klipper: Option<KlipperLimits>,
}

/// Parametry planera Klippera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KlipperLimits {
    /// `square_corner_velocity` [mm/s].
    pub scv: f64,
    /// `minimum_cruise_ratio` (0..1): część ruchu w stałej prędkości przy wyliczaniu szczytu.
    pub min_cruise_ratio: f64,
}

struct Prepared {
    len: f64,
    unit: [f64; 4],
    v: f64,
    a: f64,
    jerk: f64,
}

fn prepare(b: &Block, lim: &Limits) -> Option<Prepared> {
    let d = [b.dx, b.dy, b.dz, b.de];
    let xyz = (b.dx * b.dx + b.dy * b.dy + b.dz * b.dz).sqrt();
    let len = if xyz > 1e-9 { xyz } else { b.de.abs() };
    if len < 1e-9 || b.feed <= 0.0 {
        return None;
    }
    let unit = d.map(|x| x / len);
    let mut v = b.feed;
    let mut a = if b.accel > 0.0 { b.accel } else { f64::MAX };
    if lim.klipper.is_some() && b.accel <= 0.0 && lim.max_accel[0] > 0.0 {
        // Bez M204 Klipper używa max_accel z konfiguracji.
        a = lim.max_accel[0];
    }
    if lim.klipper.is_some() && xyz > 1e-9 {
        // Klipper: prędkość XY ograniczona max_velocity (wypadkowa, nie na osiach); przyspieszenie
        // z M204 nie jest obcinane do konfiguracji; Z – max_z_velocity / max_z_accel.
        if lim.max_speed[0] > 0.0 {
            v = v.min(lim.max_speed[0]);
        }
        let uz = unit[2].abs();
        if uz > 1e-12 {
            if lim.max_speed[2] > 0.0 {
                v = v.min(lim.max_speed[2] / uz);
            }
            if lim.max_accel[2] > 0.0 {
                a = a.min(lim.max_accel[2] / uz);
            }
        }
    } else {
        for i in 0..4 {
            let u = unit[i].abs();
            if u > 1e-12 {
                if lim.max_speed[i] > 0.0 {
                    v = v.min(lim.max_speed[i] / u);
                }
                if lim.max_accel[i] > 0.0 {
                    a = a.min(lim.max_accel[i] / u);
                }
            }
        }
    }
    if a == f64::MAX {
        a = 1000.0;
    }
    Some(Prepared { len, unit, v, a, jerk: b.jerk })
}

/// Największa prędkość na złączu dwóch ruchów: Marlin – skok prędkości na każdej osi
/// nie przekracza jerku; Klipper – odchylenie złącza z `square_corner_velocity`.
fn junction(p: &Prepared, n: &Prepared, lim: &Limits) -> f64 {
    // Jerk z G-code (`M205 X Y` / `SQUARE_CORNER_VELOCITY`) obowiązuje od następnego ruchu.
    if let Some(k) = lim.klipper {
        let k = if n.jerk > 0.0 { KlipperLimits { scv: n.jerk, ..k } } else { k };
        return klipper_junction(p, n, k);
    }
    let mut jerk = lim.jerk;
    if n.jerk > 0.0 {
        jerk[0] = n.jerk;
        jerk[1] = n.jerk;
    }
    let mut vj = p.v.min(n.v);
    for i in 0..4 {
        let jump = (n.unit[i] - p.unit[i]).abs() * vj;
        if jump > jerk[i] && jump > 0.0 {
            vj *= jerk[i] / jump;
        }
    }
    vj
}

/// Złącze jak w `toolhead.py` Klippera (`Move.calc_junction`).
fn klipper_junction(p: &Prepared, n: &Prepared, k: KlipperLimits) -> f64 {
    let kin = |m: &Prepared| m.unit[0].abs() + m.unit[1].abs() + m.unit[2].abs() > 1e-9;
    if !kin(p) || !kin(n) {
        return 0.0;
    }
    let mut max_v2 = p.v.min(n.v).powi(2);
    // Kierunki XYZ (unit zawiera też E – normalizujemy samą część ruchu).
    let dir = |m: &Prepared| {
        let l = (m.unit[0].powi(2) + m.unit[1].powi(2) + m.unit[2].powi(2)).sqrt();
        [m.unit[0] / l, m.unit[1] / l, m.unit[2] / l]
    };
    let (a, b) = (dir(p), dir(n));
    let cos = -(a[0] * b[0] + a[1] * b[1] + a[2] * b[2]);
    let sin_d2 = (0.5 * (1.0 - cos)).max(0.0).sqrt();
    let cos_d2 = (0.5 * (1.0 + cos)).max(0.0).sqrt();
    let one_minus = 1.0 - sin_d2;
    if one_minus > 0.0 && cos_d2 > 0.0 {
        let r_jd = sin_d2 / one_minus;
        let jd = |m: &Prepared| k.scv * k.scv * (std::f64::consts::SQRT_2 - 1.0) / m.a;
        let quarter_tan = 0.25 * sin_d2 / cos_d2;
        let delta_v2 = |m: &Prepared| 2.0 * m.len * m.a;
        max_v2 = max_v2
            .min(r_jd * jd(n) * n.a)
            .min(r_jd * jd(p) * p.a)
            .min(delta_v2(n) * quarter_tan)
            .min(delta_v2(p) * quarter_tan);
    }
    max_v2.sqrt()
}

fn trapezoid(len: f64, v0: f64, v1: f64, vmax: f64, a: f64) -> f64 {
    let da = (vmax * vmax - v0 * v0) / (2.0 * a);
    let dd = (vmax * vmax - v1 * v1) / (2.0 * a);
    if da + dd <= len {
        (vmax - v0) / a + (vmax - v1) / a + (len - da - dd) / vmax
    } else {
        let vp = ((2.0 * a * len + v0 * v0 + v1 * v1) / 2.0).sqrt();
        ((vp - v0) / a + (vp - v1) / a).max(0.0)
    }
}

/// Czas każdego ruchu [s]. Na początku i końcu sekwencji dysza stoi.
pub fn block_times(blocks: &[Block], lim: &Limits) -> Vec<f64> {
    let prepared: Vec<Option<Prepared>> = blocks.iter().map(|b| prepare(b, lim)).collect();
    let idx: Vec<usize> = (0..blocks.len()).filter(|&i| prepared[i].is_some()).collect();
    let p = |k: usize| prepared[idx[k]].as_ref().unwrap();
    let n = idx.len();
    let mut times = vec![0.0; blocks.len()];
    if n == 0 {
        return times;
    }
    // entry[k] = prędkość na początku ruchu k; entry[n] = 0 (koniec).
    let mut entry = vec![0.0; n + 1];
    for (k, e) in entry.iter_mut().enumerate().take(n).skip(1) {
        *e = junction(p(k - 1), p(k), lim);
    }
    for k in (0..n).rev() {
        let reach = (entry[k + 1] * entry[k + 1] + 2.0 * p(k).a * p(k).len).sqrt();
        entry[k] = entry[k].min(reach);
    }
    for k in 0..n {
        let reach = (entry[k] * entry[k] + 2.0 * p(k).a * p(k).len).sqrt();
        entry[k + 1] = entry[k + 1].min(reach);
    }
    for k in 0..n {
        let b = p(k);
        let (v0, v1) = (entry[k], entry[k + 1]);
        let mut vmax = b.v;
        if let Some(kl) = lim.klipper {
            // minimum_cruise_ratio: szczyt liczony z „wygładzonym” przyspieszeniem a·(1 − r),
            // żeby część ruchu była w stałej prędkości (jak w planerze Klippera).
            let smooth = b.a * (1.0 - kl.min_cruise_ratio.clamp(0.0, 0.99));
            let peak2 = (v0 * v0 + v1 * v1) / 2.0 + smooth * b.len;
            vmax = vmax.min(peak2.sqrt());
        }
        times[idx[k]] = trapezoid(b.len, v0, v1, vmax.max(v0).max(v1), b.a);
    }
    times
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lim() -> Limits {
        Limits {
            max_speed: [500.0, 500.0, 12.0, 120.0],
            max_accel: [1000.0; 4],
            jerk: [8.0, 8.0, 0.4, 2.5],
            klipper: None,
        }
    }

    fn mv(dx: f64, dy: f64, feed: f64) -> Block {
        Block { dx, dy, dz: 0.0, de: 0.0, feed, accel: 1000.0, jerk: 0.0 }
    }

    #[test]
    fn single_move_trapezoid() {
        // 100 mm przy 100 mm/s, a = 1000: przyspieszanie 0.1 s / 5 mm, hamowanie tak samo, 90 mm stałej.
        let t = block_times(&[mv(100.0, 0.0, 100.0)], &lim());
        assert!((t[0] - (0.1 + 0.1 + 0.9)).abs() < 1e-9);
    }

    #[test]
    fn short_move_triangle() {
        // 1 mm: nie osiąga 100 mm/s; vp = sqrt(1000) ≈ 31.6; t = 2·vp/a.
        let t = block_times(&[mv(1.0, 0.0, 100.0)], &lim());
        assert!((t[0] - 2.0 * 1000f64.sqrt() / 1000.0).abs() < 1e-9);
    }

    #[test]
    fn straight_continuation_is_faster_than_corner() {
        let straight = block_times(&[mv(10.0, 0.0, 100.0), mv(10.0, 0.0, 100.0)], &lim());
        let corner = block_times(&[mv(10.0, 0.0, 100.0), mv(0.0, 10.0, 100.0)], &lim());
        let s: f64 = straight.iter().sum();
        let c: f64 = corner.iter().sum();
        assert!(s < c, "{s} vs {c}");
    }

    #[test]
    fn axis_speed_limit() {
        // Ruch w Z ograniczony do 12 mm/s.
        let t = block_times(
            &[Block { dx: 0.0, dy: 0.0, dz: 12.0, de: 0.0, feed: 100.0, accel: 1000.0, jerk: 0.0 }],
            &lim(),
        );
        assert!(t[0] > 1.0);
    }

    fn klipper(scv: f64, ratio: f64) -> Limits {
        Limits { klipper: Some(KlipperLimits { scv, min_cruise_ratio: ratio }), ..lim() }
    }

    #[test]
    fn klipper_square_corner_velocity() {
        // Narożnik 90°: prędkość na złączu = square_corner_velocity (definicja w Klipperze).
        let a = Prepared { len: 100.0, unit: [1.0, 0.0, 0.0, 0.0], v: 100.0, a: 1000.0, jerk: 0.0 };
        let b = Prepared { len: 100.0, unit: [0.0, 1.0, 0.0, 0.0], v: 100.0, a: 1000.0, jerk: 0.0 };
        let k = KlipperLimits { scv: 5.0, min_cruise_ratio: 0.5 };
        assert!((klipper_junction(&a, &b, k) - 5.0).abs() < 1e-6);
        // Prosto: bez ograniczenia ze złącza.
        assert!((klipper_junction(&a, &a, k) - 100.0).abs() < 1e-6);
        // Większe SCV – szybciej przez narożnik.
        let square = [mv(10.0, 0.0, 100.0), mv(0.0, 10.0, 100.0), mv(-10.0, 0.0, 100.0), mv(0.0, -10.0, 100.0)];
        let slow: f64 = block_times(&square, &klipper(2.0, 0.5)).iter().sum();
        let fast: f64 = block_times(&square, &klipper(10.0, 0.5)).iter().sum();
        assert!(fast < slow, "{fast} vs {slow}");
    }

    #[test]
    fn klipper_min_cruise_ratio_and_m204() {
        // Krótki ruch: przy minimum_cruise_ratio szczyt niższy – dłużej niż bez niego.
        let short = [mv(5.0, 0.0, 300.0)];
        let r0: f64 = block_times(&short, &klipper(5.0, 0.0)).iter().sum();
        let r5: f64 = block_times(&short, &klipper(5.0, 0.5)).iter().sum();
        assert!(r5 > r0);
        // M204 nie jest obcinane do max_accel osi (w Marlinie jest).
        let fast = [Block { accel: 5000.0, ..mv(50.0, 0.0, 300.0) }];
        let k: f64 = block_times(&fast, &klipper(5.0, 0.0)).iter().sum();
        let m: f64 = block_times(&fast, &lim()).iter().sum();
        assert!(k < m, "{k} vs {m}");
    }
}
