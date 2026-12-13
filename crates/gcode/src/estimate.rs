// SPDX-License-Identifier: AGPL-3.0-or-later
//! Estymacja czasu druku: planer ruchu z przyspieszeniami, jerkiem na złączach
//! i przejściami wstecz/wprzód (jak planer Marlina).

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
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub max_speed: [f64; 4],
    pub max_accel: [f64; 4],
    pub jerk: [f64; 4],
}

struct Prepared {
    len: f64,
    unit: [f64; 4],
    v: f64,
    a: f64,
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
    if a == f64::MAX {
        a = 1000.0;
    }
    Some(Prepared { len, unit, v, a })
}

/// Największa prędkość na złączu dwóch ruchów, przy której skok prędkości
/// na każdej osi nie przekracza jerku.
fn junction(p: &Prepared, n: &Prepared, lim: &Limits) -> f64 {
    let mut vj = p.v.min(n.v);
    for i in 0..4 {
        let jump = (n.unit[i] - p.unit[i]).abs() * vj;
        if jump > lim.jerk[i] && jump > 0.0 {
            vj *= lim.jerk[i] / jump;
        }
    }
    vj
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
        times[idx[k]] = trapezoid(b.len, entry[k], entry[k + 1], b.v.max(entry[k]).max(entry[k + 1]), b.a);
    }
    times
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lim() -> Limits {
        Limits { max_speed: [500.0, 500.0, 12.0, 120.0], max_accel: [1000.0; 4], jerk: [8.0, 8.0, 0.4, 2.5] }
    }

    fn mv(dx: f64, dy: f64, feed: f64) -> Block {
        Block { dx, dy, dz: 0.0, de: 0.0, feed, accel: 1000.0 }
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
        let t = block_times(&[Block { dx: 0.0, dy: 0.0, dz: 12.0, de: 0.0, feed: 100.0, accel: 1000.0 }], &lim());
        assert!(t[0] > 1.0);
    }
}
