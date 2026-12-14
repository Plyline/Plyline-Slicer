// SPDX-License-Identifier: AGPL-3.0-or-later
//! Kompensacja przepływu małych powierzchni (`small_area_infill_flow_compensation`, jak w Orca):
//! krótkie ścieżki pełnego i górnego wypełnienia dostają mniejszy przepływ według modelu
//! `small_area_infill_flow_compensation_model` – par „długość [mm],mnożnik” interpolowanych
//! liniowo (poza zakresem – wartość skrajna).

/// Model: punkty (długość, mnożnik) rosnąco po długości.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowModel {
    points: Vec<(f64, f64)>,
}

impl FlowModel {
    /// Pary „długość,mnożnik” rozdzielone nową linią albo średnikiem (format Orca:
    /// `0,0\n0.2,0.4444\n…`). `None`, gdy model ma mniej niż dwa poprawne punkty.
    pub fn parse(text: &str) -> Option<FlowModel> {
        let mut points: Vec<(f64, f64)> = text
            .split(['\n', ';', '|'])
            .filter_map(|entry| {
                let (a, b) = entry.trim().split_once(',')?;
                let (l, f) = (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?);
                (l.is_finite() && f.is_finite() && l >= 0.0 && f >= 0.0).then_some((l, f))
            })
            .collect();
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        points.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-12);
        (points.len() >= 2).then_some(FlowModel { points })
    }

    /// Mnożnik przepływu dla ścieżki o długości `len` [mm].
    pub fn factor(&self, len: f64) -> f64 {
        let p = &self.points;
        if len <= p[0].0 {
            return p[0].1;
        }
        for w in p.windows(2) {
            let ((l0, f0), (l1, f1)) = (w[0], w[1]);
            if len <= l1 {
                return f0 + (f1 - f0) * (len - l0) / (l1 - l0);
            }
        }
        p[p.len() - 1].1
    }
}

/// Domyślny model OrcaSlicera.
pub const ORCA_DEFAULT: &str =
    "0,0\n0.2,0.4444\n0.4,0.6145\n0.6,0.7059\n0.8,0.7619\n1.5,0.8571\n2,0.8889\n3,0.9231\n5,0.9520\n10,1";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_model() {
        let m = FlowModel::parse(ORCA_DEFAULT).unwrap();
        assert_eq!(m.factor(0.0), 0.0);
        assert!((m.factor(0.2) - 0.4444).abs() < 1e-9);
        assert!((m.factor(1.0) - (0.7619 + (0.8571 - 0.7619) * 0.2 / 0.7)).abs() < 1e-9);
        assert_eq!(m.factor(10.0), 1.0);
        assert_eq!(m.factor(250.0), 1.0);
        // Średniki i spacje, kolejność dowolna.
        let m = FlowModel::parse(" 10,1 ; 0, 0.5 ").unwrap();
        assert!((m.factor(5.0) - 0.75).abs() < 1e-9);
        assert!(FlowModel::parse("abc").is_none());
        assert!(FlowModel::parse("1,1").is_none());
    }
}
