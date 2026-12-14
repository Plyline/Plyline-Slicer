// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wczytywanie STL (binarny i ASCII). Działa na bajtach, bez dostępu do plików.

use crate::TriangleMesh;
use core_geom::Vec3;
use thiserror::Error;

#[derive(Debug, Error, PartialEq)]
pub enum StlError {
    #[error("{}", i18n::tr!("file is too short for STL"))]
    TooShort,
    #[error("{}", i18n::tr!("binary STL: header declares {declared} triangles, but the data holds {available}", declared = .declared, available = .available))]
    Truncated { declared: u32, available: usize },
    #[error("{}", i18n::tr!("ASCII STL, line {line}: {msg}", line = .line, msg = .msg))]
    Ascii { line: usize, msg: String },
    #[error("{}", i18n::tr!("STL contains no triangles"))]
    Empty,
}

pub fn parse(bytes: &[u8]) -> Result<TriangleMesh, StlError> {
    let mesh = if looks_ascii(bytes) { parse_ascii(bytes)? } else { parse_binary(bytes)? };
    if mesh.is_empty() {
        return Err(StlError::Empty);
    }
    Ok(mesh)
}

/// Część binarnych STL zaczyna nagłówek od „solid”, więc sam prefiks nie
/// wystarcza: sprawdzamy też, czy rozmiar pasuje do formatu binarnego.
fn looks_ascii(bytes: &[u8]) -> bool {
    let starts_solid = bytes.len() >= 5 && bytes[..5].eq_ignore_ascii_case(b"solid");
    if !starts_solid {
        return false;
    }
    if bytes.len() >= 84 {
        let n = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        if 84 + n * 50 == bytes.len() {
            return false;
        }
    }
    true
}

fn parse_binary(bytes: &[u8]) -> Result<TriangleMesh, StlError> {
    if bytes.len() < 84 {
        return Err(StlError::TooShort);
    }
    let declared = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]);
    let available = (bytes.len() - 84) / 50;
    if (declared as usize) > available {
        return Err(StlError::Truncated { declared, available });
    }
    let f = |o: usize| f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]) as f64;
    let tris = (0..declared as usize).map(|i| {
        let base = 84 + i * 50 + 12; // pomijamy normalną – liczymy ją z wierzchołków
        let v = |k: usize| {
            let o = base + k * 12;
            Vec3::new(f(o), f(o + 4), f(o + 8))
        };
        [v(0), v(1), v(2)]
    });
    Ok(TriangleMesh::from_triangle_soup(tris))
}

fn parse_ascii(bytes: &[u8]) -> Result<TriangleMesh, StlError> {
    let text = String::from_utf8_lossy(bytes);
    let mut tris = Vec::new();
    let mut current: Vec<Vec3> = Vec::with_capacity(3);
    for (n, line) in text.lines().enumerate() {
        let mut parts = line.split_whitespace();
        if parts.next() != Some("vertex") {
            if line.trim_start().starts_with("endloop") {
                if current.len() != 3 {
                    return Err(StlError::Ascii {
                        line: n + 1,
                        msg: i18n::tr!("loop has {count} vertices instead of 3", count = current.len()),
                    });
                }
                tris.push([current[0], current[1], current[2]]);
                current.clear();
            }
            continue;
        }
        let coords: Vec<f64> = parts
            .map(|p| p.parse::<f64>())
            .collect::<Result<_, _>>()
            .map_err(|e| StlError::Ascii { line: n + 1, msg: e.to_string() })?;
        if coords.len() != 3 {
            return Err(StlError::Ascii { line: n + 1, msg: i18n::tr!("vertex must have 3 coordinates") });
        }
        current.push(Vec3::new(coords[0], coords[1], coords[2]));
    }
    Ok(TriangleMesh::from_triangle_soup(tris))
}

/// Zapis binarnego STL (testy, eksport).
pub fn write_binary(mesh: &TriangleMesh) -> Vec<u8> {
    let mut out = Vec::with_capacity(84 + mesh.triangles.len() * 50);
    out.extend_from_slice(&[0u8; 80]);
    out.extend_from_slice(&(mesh.triangles.len() as u32).to_le_bytes());
    for i in 0..mesh.triangles.len() {
        let [a, b, c] = mesh.triangle(i);
        let n = (b - a).cross(c - a);
        let len = n.length();
        let n = if len > 0.0 { n * (1.0 / len) } else { n };
        for v in [n, a, b, c] {
            for x in [v.x, v.y, v.z] {
                out.extend_from_slice(&(x as f32).to_le_bytes());
            }
        }
        out.extend_from_slice(&[0, 0]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::cube;

    #[test]
    fn binary_round_trip() {
        let m = TriangleMesh::from_triangle_soup(cube(10.0));
        let bytes = write_binary(&m);
        assert_eq!(bytes.len(), 84 + 12 * 50);
        let back = parse(&bytes).unwrap();
        assert_eq!(back.triangles.len(), 12);
        assert!((back.volume() - 1000.0).abs() < 1e-3);
    }

    #[test]
    fn binary_with_solid_header() {
        let m = TriangleMesh::from_triangle_soup(cube(10.0));
        let mut bytes = write_binary(&m);
        bytes[..5].copy_from_slice(b"solid");
        assert_eq!(parse(&bytes).unwrap().triangles.len(), 12);
    }

    #[test]
    fn ascii() {
        let mut s = String::from("solid test\n");
        for t in cube(10.0) {
            s.push_str("facet normal 0 0 0\n outer loop\n");
            for v in t {
                s.push_str(&format!("  vertex {} {} {}\n", v.x, v.y, v.z));
            }
            s.push_str(" endloop\nendfacet\n");
        }
        s.push_str("endsolid test\n");
        let m = parse(s.as_bytes()).unwrap();
        assert_eq!(m.vertices.len(), 8);
        assert!(m.stats().is_watertight());
    }

    #[test]
    fn errors() {
        assert_eq!(parse(b"abc"), Err(StlError::TooShort));
        let mut bytes = vec![0u8; 84];
        bytes[80] = 5;
        assert!(matches!(parse(&bytes), Err(StlError::Truncated { declared: 5, available: 0 })));
        assert!(matches!(parse(b"solid x\nendsolid x\n"), Err(StlError::Empty)));
        assert!(matches!(
            parse(b"solid x\nfacet\nouter loop\nvertex 1 2\nendloop\n"),
            Err(StlError::Ascii { line: 4, .. })
        ));
    }
}
