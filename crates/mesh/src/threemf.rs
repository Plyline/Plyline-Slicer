// SPDX-License-Identifier: AGPL-3.0-or-later
//! 3MF (Core): siatki obiektów, komponenty (także z innych plików `.model`, jak
//! w projektach Bambu Studio / OrcaSlicer) i transformacje z sekcji `<build>`.

use crate::TriangleMesh;
use core_geom::Vec3;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::collections::HashMap;
use std::io::{Cursor, Read};

/// Macierz 3MF: 12 liczb, wiersz po wierszu; punkt jako wektor wierszowy.
type Mat = [f64; 12];
const IDENTITY: Mat = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.];

fn mul(a: &Mat, b: &Mat) -> Mat {
    // Najpierw a, potem b.
    let mut r = [0.0; 12];
    for row in 0..4 {
        for col in 0..3 {
            let mut s = if row == 3 { b[9 + col] } else { 0.0 };
            for k in 0..3 {
                s += a[row * 3 + k] * b[k * 3 + col];
            }
            r[row * 3 + col] = s;
        }
    }
    r
}

fn apply(m: &Mat, v: Vec3) -> Vec3 {
    Vec3::new(
        v.x * m[0] + v.y * m[3] + v.z * m[6] + m[9],
        v.x * m[1] + v.y * m[4] + v.z * m[7] + m[10],
        v.x * m[2] + v.y * m[5] + v.z * m[8] + m[11],
    )
}

fn parse_mat(s: &str) -> Result<Mat, String> {
    let v: Vec<f64> = s
        .split_whitespace()
        .map(|x| x.parse::<f64>())
        .collect::<Result<_, _>>()
        .map_err(|e| format!("transformacja `{s}`: {e}"))?;
    v.try_into().map_err(|_| format!("transformacja `{s}`: oczekiwano 12 liczb"))
}

#[derive(Default)]
struct Object {
    name: String,
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    /// (plik, id obiektu, transformacja)
    components: Vec<(String, String, Mat)>,
}

#[derive(Default)]
struct ModelFile {
    scale: f64,
    objects: HashMap<String, Object>,
    build: Vec<(String, Mat)>,
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn attrs(e: &BytesStart) -> HashMap<String, String> {
    e.attributes()
        .flatten()
        .map(|a| {
            let key = local(a.key.into_inner()).to_string();
            (key, a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.into_owned()).unwrap_or_default())
        })
        .collect()
}

fn parse_model(xml: &str, path: &str) -> Result<ModelFile, String> {
    let mut reader = Reader::from_str(xml);
    let mut file = ModelFile { scale: 1.0, ..Default::default() };
    let mut current: Option<(String, Object)> = None;
    let num = |m: &HashMap<String, String>, k: &str| -> Result<f64, String> {
        m.get(k).ok_or(format!("brak atrybutu `{k}`"))?.parse::<f64>().map_err(|e| format!("`{k}`: {e}"))
    };
    loop {
        let ev = reader.read_event().map_err(|e| format!("{path}: XML: {e}"))?;
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let a = attrs(e);
                match local(e.name().into_inner()) {
                    "model" => {
                        file.scale = match a.get("unit").map(String::as_str) {
                            Some("micron") => 0.001,
                            Some("centimeter") => 10.0,
                            Some("inch") => 25.4,
                            Some("foot") => 304.8,
                            Some("meter") => 1000.0,
                            _ => 1.0,
                        }
                    }
                    "object" => {
                        let id = a.get("id").cloned().unwrap_or_default();
                        let name = a.get("name").cloned().unwrap_or_default();
                        current = Some((id, Object { name, ..Default::default() }));
                    }
                    "vertex" => {
                        if let Some((_, o)) = current.as_mut() {
                            o.vertices.push(Vec3::new(num(&a, "x")?, num(&a, "y")?, num(&a, "z")?));
                        }
                    }
                    "triangle" => {
                        if let Some((_, o)) = current.as_mut() {
                            let i = |k| -> Result<u32, String> { Ok(num(&a, k)? as u32) };
                            o.triangles.push([i("v1")?, i("v2")?, i("v3")?]);
                        }
                    }
                    "component" => {
                        if let Some((_, o)) = current.as_mut() {
                            let m = a.get("transform").map(|s| parse_mat(s)).transpose()?.unwrap_or(IDENTITY);
                            let target = a
                                .get("path")
                                .map(|p| p.trim_start_matches('/').to_string())
                                .unwrap_or_else(|| path.to_string());
                            o.components.push((target, a.get("objectid").cloned().unwrap_or_default(), m));
                        }
                    }
                    "item" => {
                        let m = a.get("transform").map(|s| parse_mat(s)).transpose()?.unwrap_or(IDENTITY);
                        file.build.push((a.get("objectid").cloned().unwrap_or_default(), m));
                    }
                    _ => {}
                }
                if matches!(ev, Event::Empty(_))
                    && local(e.name().into_inner()) == "object"
                    && let Some((id, o)) = current.take()
                {
                    file.objects.insert(id, o);
                }
            }
            Event::End(ref e) if local(e.name().into_inner()) == "object" => {
                if let Some((id, o)) = current.take() {
                    file.objects.insert(id, o);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(file)
}

fn collect(
    files: &HashMap<String, ModelFile>,
    path: &str,
    id: &str,
    m: &Mat,
    out: &mut Vec<[Vec3; 3]>,
    depth: usize,
) -> Result<(), String> {
    if depth > 32 {
        return Err("zbyt głęboko zagnieżdżone komponenty (cykl?)".into());
    }
    let file = files.get(path).ok_or_else(|| format!("brak pliku `{path}` w archiwum"))?;
    let obj = file.objects.get(id).ok_or_else(|| format!("brak obiektu {id} w `{path}`"))?;
    let s = file.scale;
    for t in &obj.triangles {
        let mut tri = [Vec3::new(0., 0., 0.); 3];
        for k in 0..3 {
            let v = *obj
                .vertices
                .get(t[k] as usize)
                .ok_or_else(|| format!("obiekt {id}: indeks wierzchołka {} poza zakresem", t[k]))?;
            tri[k] = apply(m, Vec3::new(v.x * s, v.y * s, v.z * s));
        }
        out.push(tri);
    }
    for (p, cid, cm) in &obj.components {
        // Przesunięcie komponentu jest w jednostkach pliku z obiektem nadrzędnym.
        let mut cm = *cm;
        for v in cm.iter_mut().skip(9) {
            *v *= s;
        }
        collect(files, p, cid, &mul(&cm, m), out, depth + 1)?;
    }
    Ok(())
}

/// Obiekty z sekcji `<build>`: nazwa i siatka po transformacji.
pub fn parse(bytes: &[u8]) -> Result<Vec<(String, TriangleMesh)>, String> {
    let mut zip =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("to nie jest poprawny plik 3MF (zip): {e}"))?;
    let mut files = HashMap::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().map_err(|e| e.to_string())?.to_string();
        if !name.to_lowercase().ends_with(".model") {
            continue;
        }
        let mut xml = String::new();
        f.read_to_string(&mut xml).map_err(|e| format!("{name}: {e}"))?;
        files.insert(name.clone(), parse_model(&xml, &name)?);
    }
    let root = files
        .iter()
        .find(|(_, f)| !f.build.is_empty())
        .map(|(p, _)| p.clone())
        .ok_or("w pliku 3MF nie ma sekcji <build> z obiektami")?;
    let mut out = Vec::new();
    for (n, (id, m)) in files[&root].build.iter().enumerate() {
        let mut tris = Vec::new();
        let mut m = *m;
        let s = files[&root].scale;
        for v in m.iter_mut().skip(9) {
            *v *= s;
        }
        collect(&files, &root, id, &m, &mut tris, 0)?;
        if tris.is_empty() {
            continue;
        }
        let name = files[&root]
            .objects
            .get(id)
            .map(|o| o.name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or(format!("obiekt {}", n + 1));
        out.push((name, TriangleMesh::from_triangle_soup(tris)));
    }
    if out.is_empty() {
        return Err("plik 3MF nie zawiera siatek".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    fn make(files: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut z = zip::ZipWriter::new(&mut buf);
        for (name, body) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        buf.into_inner()
    }

    const TETRA: &str = r#"<vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/></vertices>
<triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/><triangle v1="1" v2="2" v3="3"/><triangle v1="0" v2="3" v3="2"/></triangles>"#;

    #[test]
    fn simple_model_with_build_transform() {
        let xml = format!(
            r#"<?xml version="1.0"?><model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
<resources><object id="1" name="Czworościan" type="model"><mesh>{TETRA}</mesh></object></resources>
<build><item objectid="1" transform="1 0 0 0 1 0 0 0 1 100 50 0"/></build></model>"#
        );
        let objs = super::parse(&make(&[("3D/3dmodel.model", &xml)])).unwrap();
        assert_eq!(objs.len(), 1);
        assert_eq!(objs[0].0, "Czworościan");
        let bb = objs[0].1.bounding_box().unwrap();
        assert!((bb.min.x - 100.0).abs() < 1e-9 && (bb.max.y - 60.0).abs() < 1e-9);
        assert!((objs[0].1.volume() - 1000.0 / 6.0).abs() < 1e-6);
    }

    #[test]
    fn components_in_separate_file_and_units() {
        let main = r#"<model unit="centimeter" xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06">
<resources><object id="5" name="Złożenie"><components><component p:path="/3D/Objects/o.model" objectid="1" transform="1 0 0 0 1 0 0 0 1 1 0 0"/></components></object></resources>
<build><item objectid="5"/></build></model>"#;
        let part = format!(
            r#"<model unit="centimeter"><resources><object id="1"><mesh>{TETRA}</mesh></object></resources></model>"#
        );
        let objs = super::parse(&make(&[("3D/3dmodel.model", main), ("3D/Objects/o.model", &part)])).unwrap();
        let bb = objs[0].1.bounding_box().unwrap();
        // 10 cm = 100 mm, przesunięcie 1 cm = 10 mm.
        assert!((bb.min.x - 10.0).abs() < 1e-9 && (bb.max.x - 110.0).abs() < 1e-9, "{bb:?}");
    }
}
