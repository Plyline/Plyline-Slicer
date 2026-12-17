// SPDX-License-Identifier: AGPL-3.0-or-later
//! Siatka trójkątów z indeksowanymi wierzchołkami.

pub mod custom_gcode;
pub mod obj;
pub mod paint;
pub mod primitives;
#[cfg(feature = "step")]
pub mod step;
pub mod stl;
pub mod threemf;

/// Wczytuje model z pliku STL, OBJ, 3MF lub STEP. 3MF i STEP mogą zawierać kilka obiektów.
pub fn load(path: &std::path::Path) -> Result<Vec<(String, TriangleMesh)>, String> {
    load_with_warnings(path).map(|(objects, _)| objects)
}

/// Rozszerzenia plików modeli obsługiwane przez [`load`] (małymi literami).
pub const MODEL_EXTENSIONS: &[&str] =
    if cfg!(feature = "step") { &["stl", "obj", "3mf", "step", "stp"] } else { &["stl", "obj", "3mf"] };

/// Jak [`load`], ale zwraca też ostrzeżenia konwersji (np. nieprzekształcone ściany STEP).
#[allow(clippy::type_complexity)]
pub fn load_with_warnings(path: &std::path::Path) -> Result<(Vec<(String, TriangleMesh)>, Vec<String>), String> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    match ext.as_str() {
        "stl" => Ok((vec![(name, stl::parse(&bytes).map_err(|e| e.to_string())?)], Vec::new())),
        "obj" => Ok((vec![(name, obj::parse(&String::from_utf8_lossy(&bytes))?)], Vec::new())),
        "3mf" => Ok((threemf::parse(&bytes)?, Vec::new())),
        #[cfg(feature = "step")]
        "step" | "stp" => step::parse(&bytes, &name).map(|r| (r.objects, r.warnings)),
        _ => Err(i18n::tr!("unsupported format `.{ext}` (supported: STL, OBJ, 3MF, STEP)", ext = ext)),
    }
}

use core_geom::{BoundingBox3, Vec3};
use std::collections::HashMap;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TriangleMesh {
    pub vertices: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
}

/// Wynik kontroli poprawności siatki.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MeshStats {
    pub vertices: usize,
    pub triangles: usize,
    /// Trójkąty o zerowym polu (lub z powtórzonym wierzchołkiem).
    pub degenerate: usize,
    /// Krawędzie należące tylko do jednego trójkąta (dziury).
    pub open_edges: usize,
    /// Krawędzie należące do więcej niż dwóch trójkątów.
    pub non_manifold_edges: usize,
    /// Krawędzie, na których sąsiednie trójkąty mają niezgodną orientację.
    pub flipped_edges: usize,
}

impl MeshStats {
    /// Siatka szczelna i spójnie zorientowana.
    pub fn is_watertight(&self) -> bool {
        self.open_edges == 0 && self.non_manifold_edges == 0 && self.flipped_edges == 0
    }
}

impl TriangleMesh {
    /// Buduje siatkę z „zupy trójkątów” (jak w STL), scalając identyczne wierzchołki.
    pub fn from_triangle_soup(tris: impl IntoIterator<Item = [Vec3; 3]>) -> Self {
        let mut mesh = TriangleMesh::default();
        let mut index: HashMap<[u64; 3], u32> = HashMap::new();
        for tri in tris {
            let mut ids = [0u32; 3];
            for (k, v) in tri.iter().enumerate() {
                // -0.0 i 0.0 to ten sam wierzchołek.
                let key = [(v.x + 0.0).to_bits(), (v.y + 0.0).to_bits(), (v.z + 0.0).to_bits()];
                ids[k] = *index.entry(key).or_insert_with(|| {
                    mesh.vertices.push(*v);
                    (mesh.vertices.len() - 1) as u32
                });
            }
            mesh.triangles.push(ids);
        }
        mesh
    }

    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    pub fn triangle(&self, i: usize) -> [Vec3; 3] {
        let [a, b, c] = self.triangles[i];
        [self.vertices[a as usize], self.vertices[b as usize], self.vertices[c as usize]]
    }

    pub fn bounding_box(&self) -> Option<BoundingBox3> {
        BoundingBox3::from_points(self.vertices.iter().copied())
    }

    /// Objętość w mm³ (dodatnia dla siatki z normalnymi na zewnątrz).
    pub fn volume(&self) -> f64 {
        (0..self.triangles.len())
            .map(|i| {
                let [a, b, c] = self.triangle(i);
                a.dot(b.cross(c))
            })
            .sum::<f64>()
            / 6.0
    }

    pub fn surface_area(&self) -> f64 {
        (0..self.triangles.len())
            .map(|i| {
                let [a, b, c] = self.triangle(i);
                (b - a).cross(c - a).length() / 2.0
            })
            .sum()
    }

    pub fn translate(&mut self, d: Vec3) {
        for v in &mut self.vertices {
            *v = *v + d;
        }
    }

    pub fn scale(&mut self, s: Vec3) {
        for v in &mut self.vertices {
            *v = Vec3::new(v.x * s.x, v.y * s.y, v.z * s.z);
        }
        // Skala ujemna nieparzystą liczbę razy odwraca orientację trójkątów.
        if s.x * s.y * s.z < 0.0 {
            for t in &mut self.triangles {
                t.swap(1, 2);
            }
        }
    }

    /// Kładzie model na stole (min z = 0) i centruje w XY względem punktu.
    pub fn place_on_bed(&mut self, center_xy: (f64, f64)) {
        if let Some(bb) = self.bounding_box() {
            let c = bb.center();
            self.translate(Vec3::new(center_xy.0 - c.x, center_xy.1 - c.y, -bb.min.z));
        }
    }

    pub fn stats(&self) -> MeshStats {
        // Dla każdej nieskierowanej krawędzi: (liczba wystąpień a→b, liczba b→a).
        let mut edges: HashMap<(u32, u32), (u32, u32)> = HashMap::new();
        let mut degenerate = 0;
        for (i, t) in self.triangles.iter().enumerate() {
            let [a, b, c] = self.triangle(i);
            if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] || (b - a).cross(c - a).length() < 1e-12 {
                degenerate += 1;
                continue;
            }
            for (u, v) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let e = edges.entry((u.min(v), u.max(v))).or_default();
                if u < v {
                    e.0 += 1;
                } else {
                    e.1 += 1;
                }
            }
        }
        let mut s = MeshStats {
            vertices: self.vertices.len(),
            triangles: self.triangles.len(),
            degenerate,
            ..Default::default()
        };
        for (fwd, back) in edges.values().copied() {
            match fwd + back {
                1 => s.open_edges += 1,
                2 if fwd != 1 => s.flipped_edges += 1,
                2 => {}
                _ => s.non_manifold_edges += 1,
            }
        }
        s
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Sześcian `size` mm z normalnymi na zewnątrz, jako zupa trójkątów.
    pub fn cube(size: f64) -> Vec<[Vec3; 3]> {
        let p = |x: f64, y: f64, z: f64| Vec3::new(x * size, y * size, z * size);
        let v = [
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
        quads.iter().flat_map(|q| [[v[q[0]], v[q[1]], v[q[2]]], [v[q[0]], v[q[2]], v[q[3]]]]).collect()
    }

    #[test]
    fn cube_is_watertight() {
        let m = TriangleMesh::from_triangle_soup(cube(20.0));
        assert_eq!(m.vertices.len(), 8);
        assert_eq!(m.triangles.len(), 12);
        assert!((m.volume() - 8000.0).abs() < 1e-6);
        assert!((m.surface_area() - 2400.0).abs() < 1e-6);
        let s = m.stats();
        assert!(s.is_watertight(), "{s:?}");
    }

    #[test]
    fn detects_holes_and_flips() {
        let mut soup = cube(10.0);
        soup.pop();
        let s = TriangleMesh::from_triangle_soup(soup).stats();
        assert_eq!(s.open_edges, 3);

        let mut soup = cube(10.0);
        soup[0].swap(1, 2);
        let s = TriangleMesh::from_triangle_soup(soup).stats();
        assert_eq!(s.flipped_edges, 3);
    }

    #[test]
    fn mirror_keeps_orientation() {
        let mut m = TriangleMesh::from_triangle_soup(cube(10.0));
        m.scale(Vec3::new(-1.0, 1.0, 1.0));
        assert!(m.volume() > 0.0);
        m.place_on_bed((100.0, 100.0));
        let bb = m.bounding_box().unwrap();
        assert_eq!(bb.min.z, 0.0);
        assert!((bb.center().x - 100.0).abs() < 1e-9);
    }
}
