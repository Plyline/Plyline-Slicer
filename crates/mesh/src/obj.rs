// SPDX-License-Identifier: AGPL-3.0-or-later
//! Wavefront OBJ: tylko geometria (`v`, `f`); wielokąty są dzielone na trójkąty wachlarzem.

use crate::TriangleMesh;
use core_geom::Vec3;

pub fn parse(text: &str) -> Result<TriangleMesh, String> {
    let mut verts: Vec<Vec3> = Vec::new();
    let mut tris: Vec<[Vec3; 3]> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                let c: Vec<f64> = it
                    .take(3)
                    .map(|s| s.parse::<f64>())
                    .collect::<Result<_, _>>()
                    .map_err(|e| i18n::tr!("line {line}: {error}", line = n + 1, error = e))?;
                if c.len() != 3 {
                    return Err(i18n::tr!("line {line}: vertex must have 3 coordinates", line = n + 1));
                }
                verts.push(Vec3::new(c[0], c[1], c[2]));
            }
            Some("f") => {
                let mut idx = Vec::new();
                for tok in it {
                    let first = tok.split('/').next().unwrap_or("");
                    let i: i64 = first
                        .parse()
                        .map_err(|_| i18n::tr!("line {line}: invalid index `{index}`", line = n + 1, index = tok))?;
                    // Indeksy od 1; ujemne liczone od końca listy.
                    let k = if i < 0 { verts.len() as i64 + i } else { i - 1 };
                    let v = *verts
                        .get(k as usize)
                        .ok_or_else(|| i18n::tr!("line {line}: index {index} out of range", line = n + 1, index = i))?;
                    idx.push(v);
                }
                for k in 1..idx.len().saturating_sub(1) {
                    tris.push([idx[0], idx[k], idx[k + 1]]);
                }
            }
            _ => {}
        }
    }
    if tris.is_empty() {
        return Err(i18n::tr!("file contains no faces"));
    }
    Ok(TriangleMesh::from_triangle_soup(tris))
}

#[cfg(test)]
mod tests {
    #[test]
    fn quad_and_negative_indices() {
        let m = super::parse("v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1/1/1 2/2/2 3/3/3 4/4/4\nf -4 -2 -1\n").unwrap();
        assert_eq!(m.triangles.len(), 3);
        assert_eq!(m.vertices.len(), 4);
    }
}
