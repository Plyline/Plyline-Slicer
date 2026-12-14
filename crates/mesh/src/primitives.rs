// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bryły generowane w kodzie (szczelne, normalne na zewnątrz): prostopadłościan, graniastosłup,
//! walec, kula. Używane w testach regresji G-code i benchmarkach.

use crate::TriangleMesh;
use core_geom::Vec3;

/// Prostopadłościan o wymiarach `size` z narożnikiem w `min`.
pub fn cuboid(min: Vec3, size: Vec3) -> TriangleMesh {
    let p = |x: f64, y: f64, z: f64| Vec3::new(min.x + x * size.x, min.y + y * size.y, min.z + z * size.z);
    let vertices = vec![
        p(0., 0., 0.),
        p(1., 0., 0.),
        p(1., 1., 0.),
        p(0., 1., 0.),
        p(0., 0., 1.),
        p(1., 0., 1.),
        p(1., 1., 1.),
        p(0., 1., 1.),
    ];
    let quads = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]];
    let triangles = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
    TriangleMesh { vertices, triangles }
}

/// Graniastosłup: wielokąt wypukły `points` (XY, przeciwnie do wskazówek zegara) wyciągnięty
/// od `z0` na wysokość `height`. Podstawy triangulowane wachlarzem z pierwszego wierzchołka.
pub fn prism(points: &[(f64, f64)], z0: f64, height: f64) -> TriangleMesh {
    let n = points.len() as u32;
    assert!(n >= 3, "graniastosłup wymaga co najmniej 3 wierzchołków");
    let mut vertices: Vec<Vec3> = points.iter().map(|&(x, y)| Vec3::new(x, y, z0)).collect();
    vertices.extend(points.iter().map(|&(x, y)| Vec3::new(x, y, z0 + height)));
    let mut triangles = Vec::new();
    for i in 1..n - 1 {
        triangles.push([0, i + 1, i]);
        triangles.push([n, n + i, n + i + 1]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        triangles.push([i, j, n + j]);
        triangles.push([i, n + j, n + i]);
    }
    TriangleMesh { vertices, triangles }
}

/// Walec o osi pionowej: środek podstawy `(cx, cy)`, `segments` ścian bocznych.
pub fn cylinder(center: (f64, f64), radius: f64, height: f64, segments: usize) -> TriangleMesh {
    let pts: Vec<(f64, f64)> = (0..segments)
        .map(|i| {
            let a = i as f64 / segments as f64 * std::f64::consts::TAU;
            (center.0 + radius * a.cos(), center.1 + radius * a.sin())
        })
        .collect();
    prism(&pts, 0.0, height)
}

/// Kula UV: `rings` pasów od bieguna do bieguna, `segments` południków;
/// 2 · `segments` · (`rings` − 1) trójkątów.
pub fn uv_sphere(center: Vec3, radius: f64, rings: usize, segments: usize) -> TriangleMesh {
    assert!(rings >= 2 && segments >= 3);
    let mut vertices = vec![center + Vec3::new(0.0, 0.0, radius)];
    for i in 1..rings {
        let t = i as f64 / rings as f64 * std::f64::consts::PI;
        for j in 0..segments {
            let f = j as f64 / segments as f64 * std::f64::consts::TAU;
            vertices.push(center + Vec3::new(radius * t.sin() * f.cos(), radius * t.sin() * f.sin(), radius * t.cos()));
        }
    }
    vertices.push(center - Vec3::new(0.0, 0.0, radius));
    let south = (vertices.len() - 1) as u32;
    let (r, s) = (rings as u32, segments as u32);
    // Wierzchołek pasa i (1..rings), południka j.
    let v = |i: u32, j: u32| 1 + (i - 1) * s + j % s;
    let mut triangles = Vec::with_capacity(2 * segments * (rings - 1));
    for j in 0..s {
        triangles.push([0, v(1, j), v(1, j + 1)]);
        for i in 1..r - 1 {
            let (a, b, c, d) = (v(i, j), v(i + 1, j), v(i + 1, j + 1), v(i, j + 1));
            triangles.push([a, b, c]);
            triangles.push([a, c, d]);
        }
        triangles.push([v(r - 1, j), south, v(r - 1, j + 1)]);
    }
    TriangleMesh { vertices, triangles }
}

/// Łączy siatki w jedną (osobne powłoki).
pub fn merge<'a>(meshes: impl IntoIterator<Item = &'a TriangleMesh>) -> TriangleMesh {
    let mut out = TriangleMesh::default();
    for m in meshes {
        let base = out.vertices.len() as u32;
        out.vertices.extend(&m.vertices);
        out.triangles.extend(m.triangles.iter().map(|t| t.map(|i| i + base)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(m: &TriangleMesh, volume: f64, rel: f64) {
        let s = m.stats();
        assert!(s.is_watertight(), "{s:?}");
        assert!((m.volume() / volume - 1.0).abs() < rel, "{} vs {volume}", m.volume());
    }

    #[test]
    fn primitives_are_closed_and_outward() {
        check(&cuboid(Vec3::new(1.0, 2.0, 3.0), Vec3::new(10.0, 20.0, 5.0)), 1000.0, 1e-9);
        check(&prism(&[(0.0, 0.0), (10.0, 0.0), (10.0, 2.0), (0.0, 2.0)], 0.0, 3.0), 60.0, 1e-9);
        let pi = std::f64::consts::PI;
        check(&cylinder((50.0, 50.0), 10.0, 5.0, 256), pi * 500.0, 1e-3);
        let sphere = uv_sphere(Vec3::new(0.0, 0.0, 10.0), 10.0, 160, 160);
        assert_eq!(sphere.triangles.len(), 2 * 160 * 159);
        check(&sphere, 4.0 / 3.0 * pi * 1000.0, 1e-3);
        let two =
            merge([&cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)), &cylinder((5.0, 5.0), 1.0, 1.0, 64)]);
        assert!(two.stats().is_watertight());
    }
}
