// SPDX-License-Identifier: AGPL-3.0-or-later
//! Adaptacyjny pressure advance (OrcaSlicer `adaptive_pressure_advance_model`): PA dobierany do
//! przepływu objętościowego [mm³/s] i przyspieszenia linii z tabeli pomiarów „PA,przepływ,
//! przyspieszenie”.
//!
//! Interpolacja jak w Orca (`AdaptivePAInterpolator.cpp`, `PchipInterpolatorHelper.cpp`):
//! monotoniczna kubiczna PCHIP przepływ → PA dla każdego przyspieszenia (grupy z co najmniej
//! dwoma pomiarami), potem PCHIP przyspieszenie → PA między grupami; poza zakresem pomiarów
//! wartość brzegowa; wynik zaokrąglony do 0,001.

/// Monotoniczna interpolacja kubiczna Hermite'a (PCHIP) jak `PchipInterpolatorHelper` w Orca.
#[derive(Debug, Clone, PartialEq)]
struct Pchip {
    x: Vec<f64>,
    y: Vec<f64>,
    /// Pochodne w węzłach.
    d: Vec<f64>,
}

impl Pchip {
    /// Węzły posortowane rosnąco po `x`; powtórzone `x` – ostatnia wartość. `None` przy mniej niż
    /// dwóch różnych węzłach.
    fn new(mut pts: Vec<(f64, f64)>) -> Option<Pchip> {
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut x: Vec<f64> = Vec::with_capacity(pts.len());
        let mut y: Vec<f64> = Vec::with_capacity(pts.len());
        for (px, py) in pts {
            if x.last().is_some_and(|&l| (l - px).abs() < 1e-12) {
                *y.last_mut().unwrap() = py;
            } else {
                x.push(px);
                y.push(py);
            }
        }
        if x.len() < 2 {
            return None;
        }
        let n = x.len() - 1;
        let h: Vec<f64> = (0..n).map(|i| x[i + 1] - x[i]).collect();
        let delta: Vec<f64> = (0..n).map(|i| (y[i + 1] - y[i]) / h[i]).collect();
        let mut d = vec![0.0; n + 1];
        // Końce: sieczna skrajnego odcinka (jak w Orca, nie trzypunktowy wzór PCHIP).
        d[0] = delta[0];
        d[n] = delta[n - 1];
        for i in 1..n {
            if delta[i - 1] * delta[i] > 0.0 {
                let w1 = 2.0 * h[i] + h[i - 1];
                let w2 = h[i] + 2.0 * h[i - 1];
                d[i] = (w1 + w2) / (w1 / delta[i - 1] + w2 / delta[i]);
            }
        }
        Some(Pchip { x, y, d })
    }

    fn at(&self, xi: f64) -> f64 {
        let (x, y, d) = (&self.x, &self.y, &self.d);
        if xi.is_nan() || xi <= x[0] {
            return y[0];
        }
        if xi >= x[x.len() - 1] {
            return y[y.len() - 1];
        }
        let i = x.partition_point(|&v| v < xi) - 1;
        let h = x[i + 1] - x[i];
        let t = (xi - x[i]) / h;
        let (t2, t3) = (t * t, t * t * t);
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        h00 * y[i] + h10 * h * d[i] + h01 * y[i + 1] + h11 * h * d[i + 1]
    }
}

/// Model PA z pomiarów.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Model {
    /// (przyspieszenie, PCHIP przepływ → PA), rosnąco po przyspieszeniu.
    groups: Vec<(f64, Pchip)>,
    /// Wiersze, których nie udało się odczytać (pominięte).
    pub bad_rows: usize,
}

impl Model {
    /// Wiersze „PA,przepływ,przyspieszenie” rozdzielone nową linią albo średnikiem (jak pole
    /// w Orca, gdzie wiersze są w osobnych liniach). Wiersze błędne są pomijane i liczone.
    pub fn parse(text: &str) -> Model {
        let mut rows: Vec<(f64, f64, f64)> = Vec::new();
        let mut bad_rows = 0;
        for row in text.split(['\n', ';']).map(str::trim).filter(|r| !r.is_empty()) {
            let v: Vec<Option<f64>> =
                row.split(',').map(|x| x.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)).collect();
            match v.as_slice() {
                [Some(pa), Some(flow), Some(accel)] if *pa < 2.0 => rows.push((*pa, *flow, *accel)),
                _ => bad_rows += 1,
            }
        }
        let mut accels: Vec<f64> = rows.iter().map(|r| r.2).collect();
        accels.sort_by(f64::total_cmp);
        accels.dedup();
        let groups = accels
            .into_iter()
            .filter_map(|a| {
                let pts = rows.iter().filter(|r| r.2 == a).map(|r| (r.1, r.0)).collect();
                Pchip::new(pts).map(|p| (a, p))
            })
            .collect();
        Model { groups, bad_rows }
    }

    /// Model bez żadnej grupy (co najmniej dwa pomiary jednego przyspieszenia) – PA ze stałej
    /// wartości filamentu.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// PA dla przepływu [mm³/s] i przyspieszenia [mm/s²]; `None` – brak danych.
    pub fn eval(&self, flow: f64, accel: f64) -> Option<f64> {
        let at_accel: Vec<(f64, f64)> = self.groups.iter().map(|(a, p)| (*a, p.at(flow))).collect();
        let pa = match at_accel.len() {
            0 => return None,
            1 => at_accel[0].1,
            _ => Pchip::new(at_accel)?.at(accel),
        };
        Some((pa * 1000.0).round() / 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rows_and_groups_by_acceleration() {
        let m = Model::parse("0.04,3.96,3000\n0.033,3.96,10000\n0.029,7.91,3000\n0.026,7.91,10000");
        assert_eq!(m.groups.len(), 2);
        assert_eq!(m.bad_rows, 0);
        // Średnik jak w polu ustawień; wiersz błędny pominięty.
        let m2 = Model::parse("0.04,3.96,3000; 0.029,7.91,3000; abc; 0.1,2");
        assert_eq!(m2.groups.len(), 1);
        assert_eq!(m2.bad_rows, 2);
        // Jeden pomiar przyspieszenia to za mało na krzywą.
        assert!(Model::parse("0.04,3.96,3000").is_empty());
        assert!(Model::parse("").is_empty());
        assert_eq!(Model::parse("").eval(5.0, 3000.0), None);
    }

    #[test]
    fn interpolates_flow_and_acceleration_with_clamping() {
        let m = Model::parse("0.04,3.96,3000\n0.033,3.96,10000\n0.029,7.91,3000\n0.026,7.91,10000");
        // Węzły.
        assert_eq!(m.eval(3.96, 3000.0), Some(0.04));
        assert_eq!(m.eval(7.91, 10000.0), Some(0.026));
        // Poza zakresem – wartość brzegowa (przepływ i przyspieszenie).
        assert_eq!(m.eval(1.0, 1000.0), Some(0.04));
        assert_eq!(m.eval(20.0, 20000.0), Some(0.026));
        // Pomiędzy – monotonicznie między węzłami.
        let mid = m.eval(5.9, 3000.0).unwrap();
        assert!(mid < 0.04 && mid > 0.029, "{mid}");
        let both = m.eval(5.9, 6500.0).unwrap();
        assert!(both < mid && both > m.eval(5.9, 10000.0).unwrap() - 1e-9, "{both}");
    }

    #[test]
    fn pchip_matches_orca_formula() {
        // Trzy węzły o tym samym znaku nachylenia: pochodna środkowa – ważona średnia harmoniczna.
        let p = Pchip::new(vec![(0.0, 0.0), (1.0, 1.0), (3.0, 2.0)]).unwrap();
        let (h0, h1, d0, d1) = (1.0, 2.0, 1.0, 0.5);
        let (w1, w2) = (2.0 * h1 + h0, h1 + 2.0 * h0);
        assert!((p.d[1] - (w1 + w2) / (w1 / d0 + w2 / d1)).abs() < 1e-12);
        assert_eq!((p.d[0], p.d[2]), (1.0, 0.5));
        assert!((p.at(1.0) - 1.0).abs() < 1e-12);
        // Ekstremum – pochodna 0, bez przestrzelenia.
        let q = Pchip::new(vec![(0.0, 0.0), (1.0, 1.0), (2.0, 0.0)]).unwrap();
        assert_eq!(q.d[1], 0.0);
        assert!(q.at(0.5) <= 1.0 && q.at(1.5) <= 1.0);
    }
}
