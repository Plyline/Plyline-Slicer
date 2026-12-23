// SPDX-License-Identifier: AGPL-3.0-or-later
//! Zagęszczanie warstw przy łukach poziomych otworów, bez przesuwania reszty wydruku.

use crate::{Group, Params, slice::LayerSpec};
use core_geom::{
    ExPolygon, Point, Polygon, Vec3,
    clip::{self, Join},
    scaled, unscaled,
};
use mesh::TriangleMesh;

pub(super) struct Hole {
    bottom: f64,
    top: f64,
    inside: Point,
}

/// Brzegi pionowych ścian modelu. Rzut na płaszczyznę ściany działa również
/// po obrocie obiektu na stole. Wewnętrzny obrys ma kierunek zgodny z zegarem.
fn rims(mesh: &TriangleMesh, holes: &mut Vec<Hole>) {
    let mut edges = vec![Vec::<(u32, Vec3)>::new(); mesh.vertices.len()];
    let coplanar = |a: Vec3, b: Vec3| a.dot(b) > 1.0 - 1e-6;
    for &[i, j, k] in &mesh.triangles {
        let [a, b, c] = [i, j, k].map(|v| mesh.vertices[v as usize]);
        let normal = (b - a).cross(c - a);
        let len = normal.length();
        if len < 1e-12 || normal.z.abs() > len * 1e-4 {
            continue;
        }
        let n = normal * (1.0 / len);
        // Przekątne wewnątrz płaskiej ściany występują w obu kierunkach.
        for (u, v) in [(i, j), (j, k), (k, i)] {
            let back = &mut edges[v as usize];
            if let Some(pos) = back.iter().position(|&(w, m)| w == u && coplanar(n, m)) {
                back.swap_remove(pos);
            } else {
                edges[u as usize].push((v, n));
            }
        }
    }
    for start in 0..edges.len() {
        while let Some((mut v, n)) = edges[start].pop() {
            let project = |p: Vec3| Point::from_mm(n.x * p.y - n.y * p.x, p.z);
            let mut points = vec![project(mesh.vertices[start])];
            while v as usize != start {
                let next = &mut edges[v as usize];
                let Some(pos) = next.iter().position(|&(_, m)| coplanar(n, m)) else { break };
                points.push(project(mesh.vertices[v as usize]));
                v = next.swap_remove(pos).0;
            }
            if v as usize != start || points.len() < 8 {
                continue;
            }
            let rim = Polygon::new(points);
            // Tolerancja na różne kompensacje skurczu XY i Z.
            if !rim.is_ccw()
                && let Some((cx, _, _)) = crate::polyhole::circle(&rim, |r| r * 0.02)
            {
                let bb = rim.bounding_box().unwrap();
                // Punkt tuż za wlotem identyfikuje szczelinę także po obrocie obiektu.
                let p = mesh.vertices[start];
                let d = n.x * p.x + n.y * p.y - 0.3;
                holes.push(Hole {
                    bottom: unscaled(bb.min.y),
                    top: unscaled(bb.max.y),
                    inside: Point::from_mm(n.x * d - n.y * cx, n.y * d + n.x * cx),
                });
            }
        }
    }
}

struct Arch {
    layers: std::ops::RangeInclusive<usize>,
    area: Vec<ExPolygon>,
}

/// Kompensacja opadania stropów. Łuki i płaskie mosty mogą leżeć na tej samej warstwie.
pub(super) fn raise_roofs(
    slices: &mut [Vec<ExPolygon>],
    specs: &[LayerSpec],
    params: &Params,
    holes: &[Hole],
    sections: impl Fn(&[LayerSpec]) -> Vec<Vec<ExPolygon>>,
) {
    let orig = slices.to_vec();
    let arches = stretch_roofs(holes, specs, &orig, slices, params, sections);
    let width = params.outer_wall_width;
    for i in 1..orig.len() {
        let support = clip::offset(&orig[i - 1], scaled(width / 2.0), Join::Miter);
        let mut roof = clip::opening(&clip::difference(&orig[i], &support), scaled(width / 4.0));
        if roof.is_empty() {
            continue;
        }
        // Nie podnoś ponownie fragmentów, które uwzględniają już kompensację łuku.
        for arch in &arches {
            if arch.layers.contains(&i) {
                roof = clip::difference(&roof, &arch.area);
            }
        }
        if clip::area_mm2(&roof) < 0.05 {
            continue;
        }
        let bottom = specs[i].z - specs[i].height;
        for j in i..orig.len() {
            let jb = specs[j].z - specs[j].height;
            if jb - bottom > params.roof_raise - specs[j].height / 2.0 {
                break;
            }
            slices[j] = clip::difference(&slices[j], &roof);
        }
    }
}

/// Rozciągnij górny łuk do skompensowanej wysokości. Powtarzanie ostatniego
/// przekroju przez kilka cienkich warstw tworzyłoby pionowe wcięcie pod mostem.
fn stretch_roofs(
    holes: &[Hole],
    specs: &[LayerSpec],
    originals: &[Vec<ExPolygon>],
    slices: &mut [Vec<ExPolygon>],
    params: &Params,
    sections: impl Fn(&[LayerSpec]) -> Vec<Vec<ExPolygon>>,
) -> Vec<Arch> {
    let mut masks = Vec::new();
    let mut samples = Vec::new();
    for rims in holes.chunk_by(|a, b| a.top == b.top && a.bottom == b.bottom) {
        let top = rims[0].top;
        let depth = (5.0 * params.layer_height).min((top - rims[0].bottom) / 2.0);
        let start = top - depth;
        let raised = top + params.roof_raise;
        let first = specs.partition_point(|s| s.slice_z <= start);
        let roof = specs.partition_point(|s| s.slice_z < top);
        if first == 0 || first >= roof || roof >= specs.len() {
            continue;
        }
        // Tylko pustka połączona z wlotem. Inne mosty na tej samej wysokości
        // zachowują zwykłą kompensację stropu.
        let mut mask = clip::difference(&originals[roof], &originals[first - 1]);
        mask.retain(|part| rims.iter().any(|r| part.contains(r.inside)));
        if mask.is_empty() {
            continue;
        }
        let end = specs.partition_point(|s| s.slice_z < raised - 1e-8);
        for (i, spec) in specs.iter().enumerate().take(end).skip(first) {
            let slice_z = start + (spec.slice_z - start) * depth / (depth + params.roof_raise);
            samples.push((LayerSpec { slice_z, ..*spec }, i, masks.len()));
        }
        masks.push(Arch { layers: first..=roof, area: mask });
    }
    if samples.is_empty() {
        return masks;
    }
    // Jedno dodatkowe cięcie siatki dla wszystkich łuków, tylko na potrzebnych wysokościach.
    samples.sort_by(|a, b| a.0.slice_z.total_cmp(&b.0.slice_z));
    let planes: Vec<_> = samples.iter().map(|s| s.0).collect();
    for ((_, i, k), section) in samples.into_iter().zip(sections(&planes)) {
        let opening = clip::difference(&masks[k].area, &section);
        slices[i] = clip::difference(&slices[i], &opening);
    }
    masks
}

/// Podziel odcinek na cienkie warstwy. Reszta trafia na koniec oddalony od łuku.
fn span(out: &mut Vec<LayerSpec>, from: f64, to: f64, fine: f64, max: f64, approach: bool) {
    let length = to - from;
    let count = ((length / fine + 1e-8).floor() as usize).max(1);
    let step = if length - (count - 1) as f64 * fine > max + 1e-9 { length / count as f64 } else { fine };
    let mut z = from;
    for i in 1..=count {
        let top = if approach || i == count { to - (count - i) as f64 * step } else { from + i as f64 * step };
        out.push(LayerSpec { z: top, height: top - z, slice_z: (top + z) / 2.0 });
        z = top;
    }
}

pub(super) fn refine(
    specs: &mut Vec<LayerSpec>,
    groups: &[Group<'_>],
    first: usize,
    base: f64,
    (min, max): (f64, f64),
    manual: impl Fn(f64, f64) -> bool,
) -> Vec<Vec<Hole>> {
    let fine = 0.08_f64.max(min);
    if fine >= base - 1e-9 || max < base || specs.len() <= first + 1 {
        return Vec::new();
    }
    // Dolna krawędź na granicy warstw. Przed mostem kończymy pół cienkiej
    // warstwy niżej, by ostatnia ścianka miała mniejszy wysięg na poprzedniej.
    let mut bands = Vec::new();
    let mut detected = Vec::with_capacity(groups.len());
    for group in groups {
        let mut holes = Vec::new();
        for mesh in &group.meshes {
            rims(mesh, &mut holes);
        }
        holes.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.bottom.total_cmp(&b.bottom)));
        for hole in &holes {
            let bottom = hole.bottom;
            let top = hole.top + group.params.base.roof_raise;
            bands.push((bottom - 2.0 * base, bottom, bottom + 3.0 * base));
            bands.push((hole.top - 5.0 * base, top - fine * 0.5, top + fine));
        }
        detected.push(holes);
    }
    if bands.is_empty() {
        return detected;
    }
    bands.sort_by(|a, b| a.1.total_cmp(&b.1));
    bands.dedup();
    let mut active = vec![false; specs.len()];
    for &(lo, _, hi) in &bands {
        let start = specs.partition_point(|s| s.z <= lo + 1e-8);
        let end = specs.partition_point(|s| s.z - s.height < hi - 1e-8);
        active[start..end].fill(true);
    }
    // Nawet po wyrównaniu do łuku każda część musi zmieścić całe warstwy w granicach drukarki.
    let fits = |d: f64| d >= fine - 1e-9 && (d / fine + 1e-8).floor() * base >= d - 1e-9;
    let mut result = Vec::with_capacity(specs.len());
    let mut i = first + 1;
    result.extend_from_slice(&specs[..i]);
    while i < specs.len() {
        let start = i;
        let from = specs[i - 1].z;
        while i < specs.len() && active[i] {
            let layer = specs[i];
            if layer.height <= fine + 1e-9 || manual(specs[i - 1].z + 1e-8, layer.z - 1e-8) {
                break;
            }
            i += 1;
        }
        if i == start {
            result.push(specs[i]);
            i += 1;
            continue;
        }
        let end = specs[i - 1].z;
        if !fits(end - from) {
            result.extend_from_slice(&specs[start..i]);
            continue;
        }
        let mut z = from;
        for &(_, target, _) in &bands[bands.partition_point(|b| b.1 <= from)..] {
            if target >= end {
                break;
            }
            if fits(target - z) && fits(end - target) {
                span(&mut result, z, target, fine, base, true);
                z = target;
            }
        }
        span(&mut result, z, end, fine, base, false);
    }
    *specs = result;
    detected
}
