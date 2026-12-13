// SPDX-License-Identifier: AGPL-3.0-or-later
//! Kolejność druku w warstwie i wybór szwu.

use crate::params::Seam;
use crate::toolpath::{ExtrusionPath, Role};
use core_geom::{ExPolygon, Point, Polygon, Polyline, scaled};

/// Ścieżki jednej wyspy przed ustaleniem kolejności.
#[derive(Debug, Default)]
pub struct IslandPlan {
    /// Grupy pętli w kolejności druku (np. obwody od wewnętrznego).
    pub loops: Vec<(Role, f64, Vec<Polygon>)>,
    /// Linie pełnego wypełnienia w kolejności skanowania (drukowane zygzakiem),
    /// z obszarem, w którym wolno łączyć końce sąsiednich linii.
    pub ordered_lines: Vec<(Role, f64, Vec<Polyline>, Vec<ExPolygon>)>,
    /// Linie bez wymaganej kolejności (najbliższy sąsiad).
    pub free_lines: Vec<(Role, f64, Vec<Polyline>)>,
    /// Punkt odniesienia wyspy (do kolejności wysp).
    pub anchor: Point,
}

pub struct SeamState {
    pub mode: Seam,
    /// Szew poprzedniej warstwy (dla trybu `aligned`).
    pub previous: Option<Point>,
    pub current: Option<Point>,
    pub layer: usize,
}

fn dist2(a: Point, b: Point) -> i128 {
    let dx = (a.x - b.x) as i128;
    let dy = (a.y - b.y) as i128;
    dx * dx + dy * dy
}

fn nearest_index(points: &[Point], to: Point) -> usize {
    (0..points.len()).min_by_key(|&i| dist2(points[i], to)).unwrap_or(0)
}

fn seam_index(poly: &Polygon, pos: Point, seam: &mut SeamState, loop_no: usize) -> usize {
    let pts = &poly.points;
    let rear = || (0..pts.len()).max_by_key(|&i| (pts[i].y, -pts[i].x)).unwrap_or(0);
    match seam.mode {
        Seam::Nearest => nearest_index(pts, pos),
        Seam::Rear => rear(),
        Seam::Random => {
            // Deterministyczny „losowy” wybór – ten sam plik daje ten sam G-code.
            let mut h =
                (seam.layer as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (loop_no as u64).wrapping_mul(0xC2B2_AE3D);
            h ^= h >> 29;
            (h as usize) % pts.len().max(1)
        }
        Seam::Aligned => match seam.previous {
            Some(prev) => nearest_index(pts, prev),
            None => rear(),
        },
    }
}

fn push_loop(out: &mut Vec<ExtrusionPath>, role: Role, width: f64, height: f64, poly: &Polygon, start: usize) {
    let mut pts = poly.points.clone();
    pts.rotate_left(start);
    out.push(ExtrusionPath { role, points: pts, closed: true, width, height });
}

/// Ustala kolejność: wyspy od najbliższej, w wyspie pętle → linie uporządkowane → pozostałe.
pub fn order_layer(
    islands: Vec<IslandPlan>,
    pre: Vec<ExtrusionPath>,
    height: f64,
    pos: &mut Point,
    seam: &mut SeamState,
) -> Vec<ExtrusionPath> {
    let mut out = pre;
    if let Some(last) = out.last() {
        *pos = last.end();
    }
    let mut remaining = islands;
    let mut loop_no = 0;
    while !remaining.is_empty() {
        let i = (0..remaining.len()).min_by_key(|&i| dist2(remaining[i].anchor, *pos)).unwrap();
        let island = remaining.swap_remove(i);

        for (role, width, loops) in island.loops {
            let mut todo = loops;
            while !todo.is_empty() {
                let j = (0..todo.len())
                    .min_by_key(|&j| todo[j].points.iter().map(|p| dist2(*p, *pos)).min().unwrap_or(i128::MAX))
                    .unwrap();
                let poly = todo.swap_remove(j);
                if poly.points.len() < 3 {
                    continue;
                }
                let start = seam_index(&poly, *pos, seam, loop_no);
                loop_no += 1;
                if role == Role::OuterWall {
                    seam.current = Some(poly.points[start]);
                }
                push_loop(&mut out, role, width, height, &poly, start);
                *pos = poly.points[start];
            }
        }

        for (role, width, lines, region) in island.ordered_lines {
            if lines.is_empty() {
                continue;
            }
            // Końce sąsiednich linii bliżej niż 3 szerokości łączymy odcinkiem wzdłuż
            // krawędzi (zygzak) – bez tego przy obwodzie zostają trójkątne szczeliny.
            let max_link = dist2(Point::new(0, 0), Point::new(scaled(3.0 * width), 0));
            let mut prev_end: Option<usize> = None;
            // Zygzak w kolejności skanowania; zaczynamy od końca bliższego dyszy.
            let d_first = dist2(lines[0].points[0], *pos).min(dist2(*lines[0].points.last().unwrap(), *pos));
            let last = lines.last().unwrap();
            let d_last = dist2(last.points[0], *pos).min(dist2(*last.points.last().unwrap(), *pos));
            let iter: Box<dyn Iterator<Item = Polyline>> =
                if d_last < d_first { Box::new(lines.into_iter().rev()) } else { Box::new(lines.into_iter()) };
            for mut l in iter {
                if dist2(*l.points.last().unwrap(), *pos) < dist2(l.points[0], *pos) {
                    l.reverse();
                }
                let start = l.points[0];
                let mid = Point::new((start.x + pos.x) / 2, (start.y + pos.y) / 2);
                let link =
                    prev_end.is_some() && dist2(start, *pos) <= max_link && region.iter().any(|e| e.contains(mid));
                *pos = *l.points.last().unwrap();
                match prev_end {
                    Some(k) if link => out[k].points.extend(l.points),
                    _ => {
                        out.push(ExtrusionPath { role, points: l.points, closed: false, width, height });
                        prev_end = Some(out.len() - 1);
                    }
                }
            }
        }

        for (role, width, lines) in island.free_lines {
            let mut todo = lines;
            while !todo.is_empty() {
                let (j, rev) = (0..todo.len())
                    .map(|j| {
                        let a = dist2(todo[j].points[0], *pos);
                        let b = dist2(*todo[j].points.last().unwrap(), *pos);
                        if b < a { (j, true, b) } else { (j, false, a) }
                    })
                    .min_by_key(|t| t.2)
                    .map(|t| (t.0, t.1))
                    .unwrap();
                let mut l = todo.swap_remove(j);
                if rev {
                    l.reverse();
                }
                *pos = *l.points.last().unwrap();
                out.push(ExtrusionPath { role, points: l.points, closed: false, width, height });
            }
        }
    }
    out
}
