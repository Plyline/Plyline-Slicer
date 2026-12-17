// SPDX-License-Identifier: AGPL-3.0-or-later
//! Szew szalowy (scarf joint, OrcaSlicer `seam_slope_*`): pętla zaczyna się na rampie –
//! dysza startuje niżej (`start_height` nad poprzednią warstwą) i wznosi się do góry warstwy
//! na długości rampy, z przepływem proporcjonalnym do wysokości szczeliny. Na końcu pętla
//! przechodzi drugi raz nad rampą na pełnej wysokości z przepływem malejącym do zera –
//! dopełnia brakujący materiał, więc początek i koniec zachodzą na siebie bez widocznego szwu.

use crate::params::ScarfParams;
use crate::toolpath::{ExtrusionPath, PointAttr};
use core_geom::{Point, SCALE};

/// Indeks odcinka (kończącego się w punkcie) na długości `s`.
fn seg_at(pts: &[Point], cum: &[f64], s: f64) -> usize {
    cum.partition_point(|&c| c < s).clamp(1, pts.len() - 1)
}

/// Punkt na długości `s` [mm] polilinii o długościach narastających `cum`.
fn point_at(pts: &[Point], cum: &[f64], s: f64) -> Point {
    let i = seg_at(pts, cum, s);
    let (a, b) = (pts[i - 1], pts[i]);
    let len = cum[i] - cum[i - 1];
    let t = if len > 0.0 { ((s - cum[i - 1]) / len).clamp(0.0, 1.0) } else { 0.0 };
    Point::new(a.x + ((b.x - a.x) as f64 * t).round() as i64, a.y + ((b.y - a.y) as f64 * t).round() as i64)
}

/// Zamienia zamkniętą pętlę (start = szew) w ścieżkę otwartą z rampą Z i przepływu.
/// `height` – wysokość warstwy [mm]. Ścieżki otwarte i za krótkie zostają bez zmian.
pub fn apply(path: &mut ExtrusionPath, height: f64, sc: &ScarfParams) {
    if !path.closed || path.points.len() < 3 || !path.attrs.is_empty() || height <= 0.0 {
        return;
    }
    let mut pts = path.points.clone();
    pts.push(pts[0]);
    // Szerokości odcinków pętli o zmiennej szerokości (Arachne) idą z punktami.
    let mut widths = path.widths.clone();
    let var = widths.len() == path.points.len();
    if var {
        widths.push(widths[0]);
    }
    let mut out_w: Vec<f64> = Vec::new();
    let mut cum = vec![0.0; pts.len()];
    for i in 1..pts.len() {
        cum[i] = cum[i - 1] + pts[i - 1].distance_to(pts[i]) / SCALE;
    }
    let total = *cum.last().unwrap();
    let ramp = if sc.entire_loop { total } else { sc.length.min(total) };
    if ramp < 1e-3 {
        return;
    }
    let h0 = sc.start_height.clamp(0.0, height);
    let steps = sc.steps.max(1);
    // Wysokość szczeliny pod dyszą na rampie (stała w każdym stopniu) → przepływ.
    let step_of = |s: f64| ((s / ramp * steps as f64).floor() as usize).min(steps - 1);
    let ramp_flow = |j: usize| (h0 + (height - h0) * (j as f64 + 0.5) / steps as f64) / height;
    let dz = |s: f64| -(height - h0) * (1.0 - (s / ramp).min(1.0));

    // Położenia na rampie: wierzchołki i granice stopni.
    let mut stops: Vec<f64> = cum.iter().copied().filter(|&c| c < ramp).collect();
    stops.extend((0..=steps).map(|k| ramp * k as f64 / steps as f64));
    stops.sort_by(f64::total_cmp);
    stops.dedup_by(|b, a| (*b - *a).abs() < 1e-6);

    // Rampa i drugie przejście: własna prędkość i mnożnik przepływu (Orca `scarf_joint_speed`,
    // `scarf_joint_flow_ratio` – ścieżki „sloped”).
    let speed = match sc.speed {
        (v, true) if v > 0.0 => -(v / 100.0),
        (v, false) if v > 0.0 => v,
        _ => 0.0,
    };
    let fr = sc.flow_ratio;
    let mut out = Vec::with_capacity(stops.len() * 2 + pts.len());
    let mut attrs = Vec::with_capacity(out.capacity());
    // 1. Rampa: Z w górę, przepływ rośnie.
    let mut prev = 0.0;
    for &s in &stops {
        let flow = if s > 0.0 { ramp_flow(step_of((prev + s) / 2.0)) } else { 1.0 };
        out.push(point_at(&pts, &cum, s));
        attrs.push(PointAttr { dz: dz(s), flow: flow * if s > 0.0 { fr } else { 1.0 }, speed });
        if var {
            out_w.push(widths[seg_at(&pts, &cum, s)]);
        }
        prev = s;
    }
    // 2. Reszta pętli na pełnej wysokości, do punktu startu.
    for i in 0..pts.len() {
        if cum[i] > ramp + 1e-6 {
            out.push(pts[i]);
            attrs.push(PointAttr::default());
            if var {
                out_w.push(widths[i]);
            }
        }
    }
    // 3. Drugie przejście nad rampą: przepływ dopełnia rampę do pełnej warstwy.
    let mut prev = 0.0;
    for &s in stops.iter().filter(|&&s| s > 0.0) {
        let flow = 1.0 - ramp_flow(step_of((prev + s) / 2.0));
        out.push(point_at(&pts, &cum, s));
        attrs.push(PointAttr { dz: 0.0, flow: flow * fr, speed });
        if var {
            out_w.push(widths[seg_at(&pts, &cum, s)]);
        }
        prev = s;
    }
    path.points = out;
    path.attrs = attrs;
    path.widths = out_w;
    path.closed = false;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::ScarfKind;
    use crate::toolpath::Role;

    fn square_loop(size: f64) -> ExtrusionPath {
        let pts = vec![
            Point::from_mm(0.0, 0.0),
            Point::from_mm(size, 0.0),
            Point::from_mm(size, size),
            Point::from_mm(0.0, size),
        ];
        ExtrusionPath::new(Role::OuterWall, pts, true, 0.45, 0.2)
    }

    fn params(length: f64) -> ScarfParams {
        ScarfParams {
            kind: ScarfKind::External,
            start_height: 0.0,
            entire_loop: false,
            length,
            steps: 10,
            inner_walls: false,
            conditional: None,
            speed: (100.0, true),
            flow_ratio: 1.0,
        }
    }

    /// Objętość względna: długość × przepływ każdego odcinka.
    fn material(p: &ExtrusionPath) -> f64 {
        p.points.windows(2).zip(&p.attrs[1..]).map(|(w, a)| w[0].distance_to(w[1]) / SCALE * a.flow).sum()
    }

    #[test]
    fn ramp_rises_and_overlap_completes_material() {
        let mut p = square_loop(10.0);
        let orig = p.clone();
        apply(&mut p, 0.2, &params(15.0));
        assert!(!p.closed);
        assert_eq!(p.points.len(), p.attrs.len());
        assert_eq!(p.points[0], orig.points[0]);
        // Start na wysokości poprzedniej warstwy, Z nie maleje na rampie, potem góra warstwy.
        assert!((p.attrs[0].dz + 0.2).abs() < 1e-9);
        let top = p.attrs.iter().position(|a| a.dz == 0.0).unwrap();
        for w in p.attrs[..=top].windows(2) {
            assert!(w[1].dz >= w[0].dz);
        }
        assert!(p.attrs[top..].iter().all(|a| a.dz == 0.0));
        // Długość: pętla + rampa; materiał: dokładnie jedna pełna pętla.
        let len = p.length_mm();
        assert!((len - 55.0).abs() < 1e-3, "{len}");
        assert!((material(&p) - 40.0).abs() < 1e-3, "{}", material(&p));
        // Koniec 15 mm za szwem (na drugim boku), przepływ na końcu mały.
        assert_eq!(*p.points.last().unwrap(), Point::from_mm(10.0, 5.0));
        assert!(p.attrs.last().unwrap().flow < 0.1);
    }

    #[test]
    fn start_height_and_entire_loop() {
        let mut p = square_loop(10.0);
        let sc = ScarfParams { start_height: 0.1, entire_loop: true, steps: 4, ..params(5.0) };
        apply(&mut p, 0.2, &sc);
        assert!((p.attrs[0].dz + 0.1).abs() < 1e-9);
        assert!((p.length_mm() - 80.0).abs() < 1e-3);
        assert!((material(&p) - 40.0).abs() < 1e-3);
        // Pierwszy stopień: szczelina 0,1 + ⅛·0,1 → przepływ 0,5625.
        assert!((p.attrs[1].flow - 0.5625).abs() < 1e-9, "{}", p.attrs[1].flow);
    }

    #[test]
    fn open_paths_untouched() {
        let mut p = square_loop(10.0);
        p.closed = false;
        let orig = p.clone();
        apply(&mut p, 0.2, &params(15.0));
        assert_eq!(p, orig);
    }
}
