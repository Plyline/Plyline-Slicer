// SPDX-License-Identifier: AGPL-3.0-or-later
//! 3MF (Core): siatki obiektów, komponenty (także z innych plików `.model`, jak
//! w projektach Bambu Studio / OrcaSlicer) i transformacje z sekcji `<build>`.

use crate::TriangleMesh;
use crate::paint::{Channel, FacetPaint, Tree};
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
        .map_err(|e| i18n::tr!("transform `{value}`: {error}", value = s, error = e))?;
    v.try_into().map_err(|_| i18n::tr!("transform `{value}`: expected 12 numbers", value = s))
}

#[derive(Default)]
struct Object {
    name: String,
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    /// Malowanie trójkątów (podpory, szew) – indeksy jak w `triangles`.
    paint: FacetPaint,
    /// (plik, id obiektu, transformacja)
    components: Vec<(String, String, Mat)>,
}

#[derive(Default)]
struct ModelFile {
    scale: f64,
    objects: HashMap<String, Object>,
    /// Identyfikatory `<object>` w kolejności w pliku.
    order: Vec<String>,
    build: Vec<(String, Mat)>,
}

pub(crate) fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

pub(crate) fn attrs(e: &BytesStart) -> HashMap<String, String> {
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
        m.get(k)
            .ok_or_else(|| i18n::tr!("missing attribute `{name}`", name = k))?
            .parse::<f64>()
            .map_err(|e| format!("`{k}`: {e}"))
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
                            let i = |k| -> Result<u32, String> {
                                let v = num(&a, k)?;
                                // Ujemny albo niecałkowity indeks to błąd pliku (rzutowanie dałoby 0).
                                if v.is_finite() && v >= 0.0 && v.fract() == 0.0 && v <= u32::MAX as f64 {
                                    Ok(v as u32)
                                } else {
                                    Err(i18n::tr!("invalid vertex index `{name}`", name = k))
                                }
                            };
                            o.triangles.push([i("v1")?, i("v2")?, i("v3")?]);
                            // PrusaSlicer: `slic3rpe:custom_*`, Orca / Bambu: `paint_*` (przestrzeń nazw pominięta).
                            // Trójkąty podzielone pędzlem zostają podzielone (drzewo `TriangleSelector`).
                            let tree = |keys: [&str; 2]| {
                                keys.iter()
                                    .filter_map(|k| a.get(*k))
                                    .filter_map(|v| Tree::parse(v))
                                    .find(Tree::has_paint)
                            };
                            let n = o.triangles.len() - 1;
                            if let Some(t) = tree(["custom_supports", "paint_supports"]) {
                                o.paint.set_tree(Channel::Support, n, t);
                            }
                            if let Some(t) = tree(["custom_seam", "paint_seam"]) {
                                o.paint.set_tree(Channel::Seam, n, t);
                            }
                            // Kolory: PrusaSlicer `slic3rpe:mmu_segmentation`, Orca / Bambu `paint_color`
                            // (stan = numer filamentu od 1, 0 = filament obiektu).
                            if let Some(t) = ["mmu_segmentation", "paint_color"]
                                .iter()
                                .filter_map(|k| a.get(*k))
                                .filter_map(|v| Tree::parse_color(v))
                                .find(Tree::has_paint)
                            {
                                o.paint.set_tree(Channel::Color, n, t);
                            }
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
                    file.order.push(id.clone());
                    file.objects.insert(id, o);
                }
            }
            Event::End(ref e) if local(e.name().into_inner()) == "object" => {
                if let Some((id, o)) = current.take() {
                    file.order.push(id.clone());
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
    painted: &mut FacetPaint,
    depth: usize,
) -> Result<(), String> {
    if depth > 32 {
        return Err(i18n::tr!("components nested too deeply (cycle?)"));
    }
    let file = files.get(path).ok_or_else(|| i18n::tr!("file `{path}` missing from the archive", path = path))?;
    let obj = file.objects.get(id).ok_or_else(|| i18n::tr!("object {id} missing in `{path}`", id = id, path = path))?;
    let s = file.scale;
    for ch in [Channel::Support, Channel::Seam, Channel::Color] {
        for n in 0..obj.triangles.len() {
            if let Some(t) = obj.paint.tree(ch, n) {
                painted.set_tree(ch, out.len() + n, t);
            }
        }
    }
    for t in &obj.triangles {
        let mut tri = [Vec3::new(0., 0., 0.); 3];
        for k in 0..3 {
            let v = *obj
                .vertices
                .get(t[k] as usize)
                .ok_or_else(|| i18n::tr!("object {id}: vertex index {index} out of range", id = id, index = t[k]))?;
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
        collect(files, p, cid, &mul(&cm, m), out, painted, depth + 1)?;
    }
    Ok(())
}

/// Obiekt z sekcji `<build>`: nazwa, siatka we własnym układzie (komponenty już złożone)
/// i transformacja elementu w mm (12 liczb 3MF, wiersz po wierszu).
#[derive(Debug, Clone, Default)]
pub struct BuildItem {
    pub name: String,
    pub mesh: TriangleMesh,
    pub transform: [f64; 12],
    /// Malowanie trójkątów siatki (szew, podpory) – indeksy jak w `mesh.triangles`.
    pub paint: FacetPaint,
    /// Ręczny profil wysokości warstw `[z0, h0, z1, h1, …]` (z od dołu obiektu), pusty = brak.
    pub layer_profile: Vec<f64>,
    /// Płyta (od 0) z `Metadata/model_settings.config` Orca / Bambu Studio; `None` = bez płyt.
    pub plate: Option<u32>,
}

/// Płyta projektu Orca / Bambu Studio (`<plate>` w `Metadata/model_settings.config`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlateMeta {
    pub name: String,
    pub locked: bool,
}

/// Plik z płytami i przypisaniem obiektów w projektach Orca / Bambu Studio.
pub const ORCA_MODEL_SETTINGS: &str = "Metadata/model_settings.config";

/// Płyta odczytana z `model_settings.config`: numer `plater_id` (od 1), metadane i elementy
/// `<model_instance>` jako (id obiektu 3MF z `<build>`, numer kopii tego obiektu od 0).
struct OrcaPlate {
    id: i64,
    meta: PlateMeta,
    instances: Vec<(String, usize)>,
}

/// Płyty z `Metadata/model_settings.config` (format `bbs_3mf.cpp` OrcaSlicera / Bambu Studio):
/// `<plate>` z `<metadata key="plater_id" value="N"/>`, `plater_name`, `locked` i elementami
/// `<model_instance>` z kluczami `object_id` (id `<object>` wskazywanego przez `<build>`)
/// i `instance_id` (numer kopii obiektu). Wynik posortowany wg `plater_id`.
fn parse_orca_plates(xml: &str) -> Vec<OrcaPlate> {
    let mut reader = Reader::from_str(xml);
    let mut plates = Vec::new();
    let mut plate: Option<OrcaPlate> = None;
    let mut instance: Option<(Option<String>, Option<usize>)> = None;
    // Uszkodzony plik: płyty, które udało się odczytać.
    while let Ok(ev) = reader.read_event() {
        match ev {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(ev, Event::Empty(_));
                match local(e.name().into_inner()) {
                    "plate" if !empty => {
                        plate = Some(OrcaPlate { id: 0, meta: PlateMeta::default(), instances: Vec::new() })
                    }
                    "model_instance" if plate.is_some() && !empty => instance = Some((None, None)),
                    "metadata" => {
                        let a = attrs(e);
                        let (Some(key), Some(value)) = (a.get("key"), a.get("value")) else { continue };
                        if let Some(inst) = instance.as_mut() {
                            match key.as_str() {
                                "object_id" => inst.0 = Some(value.trim().to_string()),
                                "instance_id" => inst.1 = value.trim().parse().ok(),
                                _ => {}
                            }
                        } else if let Some(p) = plate.as_mut() {
                            match key.as_str() {
                                "plater_id" => p.id = value.trim().parse().unwrap_or(0),
                                "plater_name" => p.meta.name = value.clone(),
                                "locked" => p.meta.locked = value.trim() == "true",
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::End(ref e) => match local(e.name().into_inner()) {
                "model_instance" => {
                    if let (Some(p), Some((Some(obj), Some(k)))) = (plate.as_mut(), instance.take()) {
                        p.instances.push((obj, k));
                    }
                }
                "plate" => plates.extend(plate.take()),
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    plates.sort_by_key(|p| p.id);
    plates
}

/// Profil wysokości warstw w plikach PrusaSlicera i Orca / Bambu Studio: linie
/// `object_id=N|z0;h0;z1;h1;…`, gdzie `N` to numer obiektu modelu od 1 (`ModelObject`,
/// nie identyfikator zasobu 3MF). PrusaSlicer tworzy obiekt modelu z każdego `<object>`
/// z siatką w kolejności pliku (kolejne kopie zapisuje jako `<object>` z samym komponentem
/// wskazującym na pierwszą), Orca – z każdego obiektu przy jego pierwszym elemencie `<build>`.
pub const PRUSA_LAYER_PROFILE: &str = "Metadata/Slic3r_PE_layer_heights_profile.txt";
pub const ORCA_LAYER_PROFILE: &str = "Metadata/layer_heights_profile.txt";

/// Profile z pliku `…layer_heights_profile.txt`: numer obiektu → `[z0, h0, …]`.
/// Pomija linie z błędami i profile krótsze niż dwa punkty (jak PrusaSlicer).
pub fn parse_layer_profiles(text: &str) -> HashMap<String, Vec<f64>> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let Some((head, values)) = line.trim().split_once('|') else { continue };
        let Some(id) = head.trim().strip_prefix("object_id=") else { continue };
        let v: Result<Vec<f64>, _> =
            values.split(';').filter(|s| !s.trim().is_empty()).map(|s| s.trim().parse::<f64>()).collect();
        if let Ok(v) = v
            && v.len() >= 4
            && v.len() % 2 == 0
            && v.iter().all(|x| x.is_finite())
        {
            out.insert(id.trim().to_string(), v);
        }
    }
    out
}

/// Tekst pliku profili dla obiektów zapisanych z identyfikatorami 1, 2, … (kolejność `items`).
pub fn format_layer_profiles(items: &[BuildItem]) -> String {
    let mut out = String::new();
    for (i, it) in items.iter().enumerate() {
        if it.layer_profile.len() >= 4 && it.layer_profile.len() % 2 == 0 {
            let vals: Vec<String> = it.layer_profile.iter().map(|v| format!("{v:.6}")).collect();
            out.push_str(&format!("object_id={}|{}\n", i + 1, vals.join(";")));
        }
    }
    out
}

impl BuildItem {
    /// Siatka po nałożeniu transformacji elementu (kolejność trójkątów bez zmian).
    pub fn placed_mesh(&self) -> TriangleMesh {
        let mut m = self.mesh.clone();
        for v in &mut m.vertices {
            *v = apply(&self.transform, *v);
        }
        m
    }
}

/// Pliki `.model` i pozostałe pliki archiwum (np. metadane projektu).
pub struct Archive {
    pub items: Vec<BuildItem>,
    /// Płyty projektu Orca / Bambu Studio (puste = plik bez płyt); `BuildItem::plate` to indeks tej listy.
    pub plates: Vec<PlateMeta>,
    /// Pliki spoza `.model` (ścieżka bez wiodącego `/` → zawartość), do 16 MiB każdy.
    pub extra: HashMap<String, Vec<u8>>,
}

/// Czyta archiwum 3MF: obiekty z `<build>` bez nakładania transformacji elementu.
pub fn read(bytes: &[u8]) -> Result<Archive, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| i18n::tr!("not a valid 3MF file (zip): {error}", error = e))?;
    let mut files = HashMap::new();
    let mut extra = HashMap::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = f.name().map_err(|e| e.to_string())?.to_string();
        if !name.to_lowercase().ends_with(".model") {
            if f.size() <= 16 << 20 && !f.is_dir() {
                let mut data = Vec::new();
                f.read_to_end(&mut data).map_err(|e| format!("{name}: {e}"))?;
                extra.insert(name.trim_start_matches('/').to_string(), data);
            }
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
        .ok_or_else(|| i18n::tr!("the 3MF file has no <build> section with objects"))?;
    let profiles =
        |path: &str| extra.get(path).map(|b| parse_layer_profiles(&String::from_utf8_lossy(b))).unwrap_or_default();
    let (profiles_prusa, profiles_orca) = (profiles(PRUSA_LAYER_PROFILE), profiles(ORCA_LAYER_PROFILE));
    let mut distinct: Vec<&String> = Vec::new();
    for (id, _) in &files[&root].build {
        if !distinct.contains(&id) {
            distinct.push(id);
        }
    }
    let prusa_index = |id: &str| prusa_object_index(&files[&root], &root, id);
    let orca_plates =
        extra.get(ORCA_MODEL_SETTINGS).map(|b| parse_orca_plates(&String::from_utf8_lossy(b))).unwrap_or_default();
    // Plik niezgodny z numeracją PrusaSlicera (numer bez obiektu modelu) – numeracja wg
    // identyfikatora zasobu, a gdy go brak – kolejnego numeru obiektu.
    let prusa_by_index = {
        let known: Vec<String> =
            files[&root].build.iter().filter_map(|(id, _)| prusa_index(id)).map(|i| i.to_string()).collect();
        profiles_prusa.keys().all(|k| known.contains(k))
    };
    let mut items = Vec::new();
    let s = files[&root].scale;
    for (n, (id, m)) in files[&root].build.iter().enumerate() {
        // Numer kopii obiektu (kolejne elementy <build> z tym samym obiektem), jak `instance_id` w Orca.
        let copy = files[&root].build[..n].iter().filter(|(other, _)| other == id).count();
        let plate = orca_plates
            .iter()
            .position(|p| p.instances.iter().any(|(obj, k)| obj == id && *k == copy))
            .map(|p| p as u32);
        let mut tris = Vec::new();
        let mut paint = FacetPaint::default();
        // Siatka w jednostkach pliku przeliczona na mm, bez transformacji elementu.
        let unit: Mat = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.];
        collect(&files, &root, id, &unit, &mut tris, &mut paint, 0)?;
        if tris.is_empty() {
            continue;
        }
        let mut transform = *m;
        for v in transform.iter_mut().skip(9) {
            *v *= s;
        }
        let name = files[&root]
            .objects
            .get(id)
            .map(|o| o.name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| i18n::tr!("object {n}", n = n + 1));
        // Profil wysokości warstw: PrusaSlicer – numer obiektu modelu (`prusa_object_index`),
        // Orca – kolejny numer obiektu w <build> (kilka elementów tego samego obiektu = jeden numer).
        let ordinal = (distinct.iter().position(|i| *i == id).unwrap_or(n) + 1).to_string();
        let prusa_key = match prusa_index(id) {
            Some(i) if prusa_by_index => i.to_string(),
            _ if profiles_prusa.contains_key(id) => id.clone(),
            _ => ordinal.clone(),
        };
        let layer_profile =
            profiles_prusa.get(&prusa_key).or_else(|| profiles_orca.get(&ordinal)).cloned().unwrap_or_default();
        items.push(BuildItem {
            name,
            mesh: TriangleMesh::from_triangle_soup(tris),
            transform,
            paint,
            layer_profile,
            plate,
        });
    }
    if items.is_empty() {
        return Err(i18n::tr!("3MF file contains no meshes"));
    }
    // Obiekty spoza wszystkich płyt (np. plik zmieniony innym programem) trafiają na pierwszą.
    let plates: Vec<PlateMeta> = orca_plates.into_iter().map(|p| p.meta).collect();
    if !plates.is_empty() {
        for it in &mut items {
            it.plate.get_or_insert(0);
        }
    }
    Ok(Archive { items, plates, extra })
}

/// Numer obiektu modelu PrusaSlicera (od 1) dla elementu `<build>` wskazującego obiekt `id`:
/// pozycja wśród `<object>` z siatką w kolejności pliku. Obiekt bez siatki z komponentem
/// (kolejna kopia w zapisie PrusaSlicera) dostaje numer obiektu, na który wskazuje.
fn prusa_object_index(file: &ModelFile, path: &str, id: &str) -> Option<usize> {
    let has_mesh = |id: &str| file.objects.get(id).is_some_and(|o| !o.triangles.is_empty());
    let target = if has_mesh(id) {
        id
    } else {
        let o = file.objects.get(id)?;
        let (cpath, cid, _) = o.components.first()?;
        (cpath == path && has_mesh(cid)).then_some(cid.as_str())?
    };
    file.order.iter().filter(|i| has_mesh(i)).position(|i| i == target).map(|p| p + 1)
}

/// Obiekty z sekcji `<build>`: nazwa i siatka po transformacji.
pub fn parse(bytes: &[u8]) -> Result<Vec<(String, TriangleMesh)>, String> {
    Ok(read(bytes)?.items.into_iter().map(|it| (it.placed_mesh(), it.name)).map(|(m, name)| (name, m)).collect())
}

pub(crate) fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// Zapisuje archiwum 3MF (Core, milimetry): każdy obiekt jako osobny `<object>` z elementem
/// `<build>` o podanej transformacji, plus dodatkowe pliki (ścieżka → zawartość).
/// Plik `Metadata/thumbnail.png` (jeśli jest) staje się miniaturą pakietu.
pub fn write(items: &[BuildItem], extra: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    write_with_plates(items, &[], extra)
}

/// `Metadata/model_settings.config` z płytami jak w Orca / Bambu Studio: `<plate>` z `plater_id`
/// (od 1), `plater_name`, `locked` i `<model_instance>` (`object_id` = id `<object>` z `<build>`,
/// `instance_id` = 0, bo każdy obiekt ma jeden element `<build>`).
pub fn format_orca_plates(items: &[BuildItem], plates: &[PlateMeta]) -> String {
    use std::fmt::Write as _;
    let count = items.iter().filter_map(|it| it.plate).map(|p| p as usize + 1).max().unwrap_or(0).max(plates.len());
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config>\n");
    for p in 0..count {
        let meta = plates.get(p).cloned().unwrap_or_default();
        out.push_str("  <plate>\n");
        let _ = writeln!(out, "    <metadata key=\"plater_id\" value=\"{}\"/>", p + 1);
        let _ = writeln!(out, "    <metadata key=\"plater_name\" value=\"{}\"/>", xml_escape(&meta.name));
        let _ = writeln!(out, "    <metadata key=\"locked\" value=\"{}\"/>", meta.locked);
        for (i, _) in items.iter().enumerate().filter(|(_, it)| it.plate == Some(p as u32)) {
            out.push_str("    <model_instance>\n");
            let _ = writeln!(out, "      <metadata key=\"object_id\" value=\"{}\"/>", i + 1);
            out.push_str("      <metadata key=\"instance_id\" value=\"0\"/>\n");
            out.push_str("    </model_instance>\n");
        }
        out.push_str("  </plate>\n");
    }
    out.push_str("</config>\n");
    out
}

/// Jak [`write`], a przy obiektach z płytami (`BuildItem::plate`) także
/// `Metadata/model_settings.config` z płytami dla Orca / Bambu Studio.
pub fn write_with_plates(
    items: &[BuildItem],
    plates: &[PlateMeta],
    extra: &[(String, Vec<u8>)],
) -> Result<Vec<u8>, String> {
    use std::fmt::Write as _;
    use std::io::Write as _;
    let mut model = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"millimeter\" xml:lang=\"en-US\" \
         xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\" \
         xmlns:slic3rpe=\"http://schemas.slic3r.org/3mf/2017/06\">\n<metadata name=\"Application\">Plyline Slicer</metadata>\n",
    );
    if items.iter().any(|it| it.paint.has_color()) {
        // Wersja zapisu kolorów, której oczekuje PrusaSlicer 2.x przy `slic3rpe:mmu_segmentation`.
        model.push_str("<metadata name=\"slic3rpe:MmPaintingVersion\">1</metadata>\n");
    }
    model.push_str("<resources>\n");
    for (i, it) in items.iter().enumerate() {
        let _ = writeln!(
            model,
            "<object id=\"{}\" name=\"{}\" type=\"model\"><mesh><vertices>",
            i + 1,
            xml_escape(&it.name)
        );
        for v in &it.mesh.vertices {
            let _ = writeln!(model, "<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", v.x as f32, v.y as f32, v.z as f32);
        }
        model.push_str("</vertices><triangles>\n");
        for (n, t) in it.mesh.triangles.iter().enumerate() {
            let _ = write!(model, "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"", t[0], t[1], t[2]);
            // Malowanie w atrybutach PrusaSlicera i Orca / Bambu Studio (każdy program czyta swoje).
            if let Some(v) = it.paint.tree(Channel::Support, n) {
                let v = v.encode();
                let _ = write!(model, " slic3rpe:custom_supports=\"{v}\" paint_supports=\"{v}\"");
            }
            if let Some(v) = it.paint.tree(Channel::Seam, n) {
                let v = v.encode();
                let _ = write!(model, " slic3rpe:custom_seam=\"{v}\" paint_seam=\"{v}\"");
            }
            if let Some(v) = it.paint.tree(Channel::Color, n) {
                let v = v.encode();
                let _ = write!(model, " slic3rpe:mmu_segmentation=\"{v}\" paint_color=\"{v}\"");
            }
            model.push_str("/>\n");
        }
        model.push_str("</triangles></mesh></object>\n");
    }
    model.push_str("</resources>\n<build>\n");
    for (i, it) in items.iter().enumerate() {
        let tr: Vec<String> = it.transform.iter().map(|x| format!("{x}")).collect();
        let _ = writeln!(model, "<item objectid=\"{}\" transform=\"{}\"/>", i + 1, tr.join(" "));
    }
    model.push_str("</build>\n</model>\n");

    let has_thumb = extra.iter().any(|(p, _)| p == "Metadata/thumbnail.png");
    let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/>\
<Default Extension=\"png\" ContentType=\"image/png\"/>\
<Default Extension=\"json\" ContentType=\"application/json\"/>\
<Default Extension=\"config\" ContentType=\"text/plain\"/></Types>\n";
    let mut rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/>",
    );
    if has_thumb {
        rels.push_str("<Relationship Target=\"/Metadata/thumbnail.png\" Id=\"rel1\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail\"/>");
    }
    rels.push_str("</Relationships>\n");

    let mut buf = Cursor::new(Vec::new());
    let mut z = zip::ZipWriter::new(&mut buf);
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut put = |name: &str, data: &[u8]| -> Result<(), String> {
        z.start_file(name, opt).map_err(|e| e.to_string())?;
        z.write_all(data).map_err(|e| e.to_string())
    };
    put("[Content_Types].xml", content_types.as_bytes())?;
    put("_rels/.rels", rels.as_bytes())?;
    put("3D/3dmodel.model", model.as_bytes())?;
    for (p, data) in extra {
        put(p, data)?;
    }
    if (!plates.is_empty() || items.iter().any(|it| it.plate.is_some()))
        && !extra.iter().any(|(e, _)| e == ORCA_MODEL_SETTINGS)
    {
        put(ORCA_MODEL_SETTINGS, format_orca_plates(items, plates).as_bytes())?;
    }
    // Profil wysokości warstw dla PrusaSlicera i Orca (ten sam format, różne nazwy plików).
    let profiles = format_layer_profiles(items);
    if !profiles.is_empty() {
        for p in [PRUSA_LAYER_PROFILE, ORCA_LAYER_PROFILE] {
            if !extra.iter().any(|(e, _)| e == p) {
                put(p, profiles.as_bytes())?;
            }
        }
    }
    z.finish().map_err(|e| e.to_string())?;
    Ok(buf.into_inner())
}

#[cfg(test)]
mod tests {
    use crate::paint::{Channel, Tree};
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
    fn prusa_and_orca_paint_attributes() {
        let xml = r#"<model unit="millimeter" xmlns:slic3rpe="http://schemas.slic3r.org/3mf/2017/06"><resources><object id="1"><mesh>
<vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/></vertices>
<triangles><triangle v1="0" v2="2" v3="1" slic3rpe:custom_supports="4"/><triangle v1="0" v2="1" v3="3" paint_seam="4"/>
<triangle v1="1" v2="2" v3="3" paint_supports="8"/><triangle v1="0" v2="3" v3="2"/></triangles></mesh></object></resources>
<build><item objectid="1"/></build></model>"#;
        let a = super::read(&make(&[("3D/3dmodel.model", xml)])).unwrap();
        assert_eq!(a.items[0].paint.support, vec![1, 0, 2]);
        assert_eq!(a.items[0].paint.seam, vec![0, 1]);
    }

    #[test]
    fn color_paint_prusa_and_orca_roundtrip() {
        use super::{BuildItem, read, write};
        // PrusaSlicer: `slic3rpe:mmu_segmentation`, Orca / Bambu: `paint_color`; „1C” = filament 4,
        // „0FC” = filament 18, „84403” – podział na 4 (stany 2, 1, 1, 0).
        let xml = r#"<model unit="millimeter" xmlns:slic3rpe="http://schemas.slic3r.org/3mf/2017/06"><resources><object id="1"><mesh>
<vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/></vertices>
<triangles><triangle v1="0" v2="2" v3="1" slic3rpe:mmu_segmentation="8"/><triangle v1="0" v2="1" v3="3" paint_color="1C"/>
<triangle v1="1" v2="2" v3="3" paint_color="84403"/><triangle v1="0" v2="3" v3="2" slic3rpe:mmu_segmentation="0FC"/></triangles></mesh></object></resources>
<build><item objectid="1"/></build></model>"#;
        let a = read(&make(&[("3D/3dmodel.model", xml)])).unwrap();
        let p = &a.items[0].paint;
        assert_eq!(p.color, vec![2, 4, 0, 18]);
        assert_eq!(p.color_split[&2].encode(), "84403");
        assert_eq!(p.colors(), vec![1, 2, 4, 18]);
        // Kolor nie wpływa na kanały szwu i podpór.
        assert!(p.seam.is_empty() && p.support.is_empty());
        // Zapis: oba atrybuty i wersja malowania dla PrusaSlicera; odczyt daje to samo.
        let item = BuildItem {
            name: "k".into(),
            mesh: a.items[0].mesh.clone(),
            transform: [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.],
            paint: p.clone(),
            layer_profile: Vec::new(),
            plate: None,
        };
        let bytes = write(&[item], &[]).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.clone())).unwrap();
        let mut model = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("3D/3dmodel.model").unwrap(), &mut model).unwrap();
        assert!(model.contains(r#"slic3rpe:mmu_segmentation="1C" paint_color="1C""#), "{model}");
        assert!(model.contains("slic3rpe:MmPaintingVersion"));
        let back = read(&bytes).unwrap();
        assert_eq!(back.items[0].paint, *p);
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

    #[test]
    fn split_paint_from_prusa_file() {
        // Trójkąt podzielony na 4 z jednym dzieckiem wymuszonym; drugi z podziałem na 2.
        let xml = r#"<model unit="millimeter"><resources><object id="1"><mesh>
<vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/></vertices>
<triangles><triangle v1="0" v2="2" v3="1" slic3rpe:custom_supports="00043"/><triangle v1="0" v2="1" v3="3" slic3rpe:custom_seam="481"/>
<triangle v1="1" v2="2" v3="3"/><triangle v1="0" v2="3" v3="2" paint_supports="0"/></triangles></mesh></object></resources>
<build><item objectid="1"/></build></model>"#;
        let a = super::read(&make(&[("3D/3dmodel.model", xml)])).unwrap();
        let p = &a.items[0].paint;
        assert!(p.support.iter().all(|&s| s == 0));
        assert_eq!(p.support_split[&0].encode(), "00043");
        assert_eq!(p.seam_split[&1].encode(), "481");
        assert_eq!(p.painted(Channel::Support, &a.items[0].mesh, 1).len(), 1);
        assert_eq!(p.painted(Channel::Seam, &a.items[0].mesh, 1).len(), 1);
        assert_eq!(p.painted(Channel::Seam, &a.items[0].mesh, 2).len(), 1);
    }

    #[test]
    fn write_then_read_roundtrip() {
        use super::{BuildItem, read, write};
        let tetra = super::parse(&make(&[(
            "3D/3dmodel.model",
            &format!(r#"<model unit="millimeter"><resources><object id="1" name="t"><mesh>{TETRA}</mesh></object></resources><build><item objectid="1"/></build></model>"#),
        )]))
        .unwrap()
        .remove(0)
        .1;
        let items = vec![
            BuildItem {
                name: "kostka & <A>".into(),
                mesh: tetra.clone(),
                transform: [1., 0., 0., 0., 1., 0., 0., 0., 1., 50., 60., 0.],
                paint: Default::default(),
                layer_profile: Vec::new(),
                plate: None,
            },
            BuildItem {
                name: "druga".into(),
                mesh: tetra,
                transform: [0., 1., 0., -1., 0., 0., 0., 0., 1., 10., 0., 0.],
                paint: {
                    let mut p =
                        crate::paint::FacetPaint { seam: vec![0, 0, 1], support: vec![2, 1], ..Default::default() };
                    // Trójkąt 3 podzielony pędzlem: ćwiartka z wymuszeniem podpór.
                    p.set_tree(Channel::Support, 3, Tree::parse("00043").unwrap());
                    p.set_tree(Channel::Seam, 1, Tree::parse("800400A3").unwrap());
                    p
                },
                layer_profile: vec![0.0, 0.2, 5.0, 0.1, 10.0, 0.28],
                plate: None,
            },
        ];
        let bytes = write(&items, &[("Metadata/slicer_project.json".into(), b"{\"v\":1}".to_vec())]).unwrap();
        let back = read(&bytes).unwrap();
        assert_eq!(back.items.len(), 2);
        assert_eq!(back.items[0].name, "kostka & <A>");
        assert_eq!(back.items[1].transform, items[1].transform);
        assert_eq!(back.items[0].mesh.triangles.len(), 4);
        // Malowanie: szew i podpory wracają na te same trójkąty.
        assert!(back.items[0].paint.is_empty());
        assert_eq!(back.items[1].paint, items[1].paint);
        assert_eq!(back.items[1].paint.support, vec![2, 1]);
        assert_eq!(back.items[1].paint.seam, vec![0, 0, 1]);
        assert_eq!(back.items[1].paint.support_split[&3].encode(), "00043");
        assert_eq!(back.items[1].paint.seam_split[&1].encode(), "800400A3");
        assert_eq!(back.extra["Metadata/slicer_project.json"], b"{\"v\":1}");
        assert!(back.extra.contains_key("[Content_Types].xml"));
        // Profil wysokości warstw w plikach PrusaSlicera i Orca.
        assert!(back.items[0].layer_profile.is_empty());
        assert_eq!(back.items[1].layer_profile, items[1].layer_profile);
        let prusa = String::from_utf8_lossy(&back.extra[super::PRUSA_LAYER_PROFILE]).to_string();
        assert_eq!(prusa, "object_id=2|0.000000;0.200000;5.000000;0.100000;10.000000;0.280000\n");
        assert_eq!(back.extra[super::ORCA_LAYER_PROFILE], back.extra[super::PRUSA_LAYER_PROFILE]);
        // Odczyt „płaski” nakłada transformację.
        let flat = super::parse(&bytes).unwrap();
        let bb = flat[0].1.bounding_box().unwrap();
        assert!((bb.min.x - 50.0).abs() < 1e-6 && (bb.min.y - 60.0).abs() < 1e-6);
    }

    /// PrusaSlicer numeruje profile numerem obiektu modelu (obiekty z siatką w kolejności
    /// pliku), nie identyfikatorem zasobu; kolejne kopie to `<object>` z samym komponentem.
    #[test]
    fn prusa_layer_profiles_use_the_model_object_index() {
        let model = format!(
            r#"<model unit="millimeter"><resources>
<object id="9" name="a"><mesh>{TETRA}</mesh></object>
<object id="4" name="b"><mesh>{TETRA}</mesh></object>
<object id="2" name="b2"><components><component objectid="4"/></components></object>
</resources><build><item objectid="9"/><item objectid="4"/><item objectid="2"/></build></model>"#
        );
        let a = super::read(&make(&[
            ("3D/3dmodel.model", &model),
            (
                super::PRUSA_LAYER_PROFILE,
                "object_id=2|0;0.1;2;0.3
",
            ),
        ]))
        .unwrap();
        assert!(a.items[0].layer_profile.is_empty(), "object_id=2 is not resource id 2");
        assert_eq!(a.items[1].layer_profile, vec![0.0, 0.1, 2.0, 0.3]);
        assert_eq!(a.items[2].layer_profile, vec![0.0, 0.1, 2.0, 0.3], "second instance of the same object");
        // Orca: numer obiektu przy pierwszym elemencie <build> (tu 9 → 1, 4 → 2, 2 → 3).
        let a = super::read(&make(&[
            ("3D/3dmodel.model", &model),
            (
                super::ORCA_LAYER_PROFILE,
                "object_id=3|0;0.12;2;0.2
",
            ),
        ]))
        .unwrap();
        assert!(a.items[0].layer_profile.is_empty() && a.items[1].layer_profile.is_empty());
        assert_eq!(a.items[2].layer_profile, vec![0.0, 0.12, 2.0, 0.2]);
    }

    /// Plik z numerami spoza numeracji PrusaSlicera: najpierw id zasobu, potem kolejny numer.
    #[test]
    fn prusa_layer_profiles_fall_back_to_resource_id_then_ordinal() {
        let model = format!(
            r#"<model unit="millimeter"><resources><object id="12" name="a"><mesh>{TETRA}</mesh></object><object id="30" name="b"><components><component p:path="/3D/o.model" objectid="1"/></components></object></resources><build><item objectid="12"/><item objectid="30"/></build></model>"#
        );
        let part = format!(
            r#"<model unit="millimeter"><resources><object id="1"><mesh>{TETRA}</mesh></object></resources></model>"#
        );
        // „2” nie jest numerem żadnego obiektu modelu (drugi obiekt ma siatkę w innym pliku),
        // a „12” to id zasobu pierwszego.
        let a = super::read(&make(&[
            ("3D/3dmodel.model", &model),
            ("3D/o.model", &part),
            (
                super::PRUSA_LAYER_PROFILE,
                "object_id=12|0;0.1;2;0.3
object_id=2|0;0.15;2;0.25
",
            ),
        ]))
        .unwrap();
        assert_eq!(a.items[0].layer_profile, vec![0.0, 0.1, 2.0, 0.3]);
        assert_eq!(a.items[1].layer_profile, vec![0.0, 0.15, 2.0, 0.25]);
    }

    /// Profil z PrusaSlicera z numerami zasobów (stare pliki / inne programy) i z Orca.
    #[test]
    fn reads_layer_profiles_from_prusa_and_orca() {
        let model = format!(
            r#"<model unit="millimeter"><resources><object id="3" name="a"><mesh>{TETRA}</mesh></object><object id="7" name="b"><mesh>{TETRA}</mesh></object></resources><build><item objectid="3"/><item objectid="7"/></build></model>"#
        );
        let prusa = make(&[
            ("3D/3dmodel.model", &model),
            (super::PRUSA_LAYER_PROFILE, "object_id=7|0;0.1;2;0.3\nobject_id=x|bad\n"),
        ]);
        let a = super::read(&prusa).unwrap();
        assert!(a.items[0].layer_profile.is_empty());
        assert_eq!(a.items[1].layer_profile, vec![0.0, 0.1, 2.0, 0.3]);
        let orca =
            make(&[("3D/3dmodel.model", &model), (super::ORCA_LAYER_PROFILE, "object_id=1|0.000000;0.08;1.5;0.2\n")]);
        let a = super::read(&orca).unwrap();
        assert_eq!(a.items[0].layer_profile, vec![0.0, 0.08, 1.5, 0.2]);
        assert!(a.items[1].layer_profile.is_empty());
        // Profil z jednym punktem PrusaSlicer odrzuca – my też.
        assert!(super::parse_layer_profiles("object_id=1|0;0.2").is_empty());
    }

    /// Płyty z `Metadata/model_settings.config` (format OrcaSlicera / Bambu Studio, `bbs_3mf.cpp`):
    /// `object_id` to id `<object>` z `<build>`, `instance_id` – numer kopii tego obiektu.
    #[test]
    fn reads_orca_plates_with_instances() {
        let model = format!(
            r#"<model unit="millimeter"><metadata name="Application">BambuStudio-01.09.00.00</metadata><resources>
<object id="2" name="a"><mesh>{TETRA}</mesh></object><object id="4" name="b"><mesh>{TETRA}</mesh></object></resources>
<build><item objectid="2" transform="1 0 0 0 1 0 0 0 1 100 100 0"/><item objectid="4" transform="1 0 0 0 1 0 0 0 1 400 120 0"/>
<item objectid="4" transform="1 0 0 0 1 0 0 0 1 420 130 0"/></build></model>"#
        );
        let config = r#"<?xml version="1.0" encoding="UTF-8"?>
<config>
  <object id="2"><metadata key="name" value="a"/></object>
  <plate>
    <metadata key="plater_id" value="2"/>
    <metadata key="plater_name" value="Second &amp; last"/>
    <metadata key="locked" value="true"/>
    <model_instance>
      <metadata key="object_id" value="4"/>
      <metadata key="instance_id" value="1"/>
      <metadata key="identify_id" value="77"/>
    </model_instance>
    <model_instance>
      <metadata key="object_id" value="4"/>
      <metadata key="instance_id" value="0"/>
    </model_instance>
  </plate>
  <plate>
    <metadata key="plater_id" value="1"/>
    <metadata key="plater_name" value=""/>
    <metadata key="locked" value="false"/>
    <model_instance>
      <metadata key="object_id" value="2"/>
      <metadata key="instance_id" value="0"/>
    </model_instance>
  </plate>
</config>"#;
        let a = super::read(&make(&[("3D/3dmodel.model", &model), (super::ORCA_MODEL_SETTINGS, config)])).unwrap();
        assert_eq!(a.plates.len(), 2);
        assert_eq!(a.plates[0], super::PlateMeta { name: String::new(), locked: false });
        assert_eq!(a.plates[1], super::PlateMeta { name: "Second & last".into(), locked: true });
        let plates: Vec<_> = a.items.iter().map(|it| it.plate).collect();
        assert_eq!(plates, vec![Some(0), Some(1), Some(1)]);
        // Plik bez płyt: brak przypisania.
        let a = super::read(&make(&[("3D/3dmodel.model", &model)])).unwrap();
        assert!(a.plates.is_empty() && a.items.iter().all(|it| it.plate.is_none()));
    }

    #[test]
    fn writes_orca_plates_and_reads_them_back() {
        use super::{BuildItem, PlateMeta, read, write_with_plates};
        let tetra = super::read(&make(&[(
            "3D/3dmodel.model",
            &format!(r#"<model><resources><object id="1"><mesh>{TETRA}</mesh></object></resources><build><item objectid="1"/></build></model>"#),
        )]))
        .unwrap()
        .items
        .remove(0)
        .mesh;
        let item =
            |plate| BuildItem { name: "t".into(), mesh: tetra.clone(), plate: Some(plate), ..Default::default() };
        let items = vec![item(2), item(0), item(2)];
        let plates = vec![PlateMeta::default(), PlateMeta { name: "<B>".into(), locked: true }];
        let bytes = write_with_plates(&items, &plates, &[]).unwrap();
        let back = read(&bytes).unwrap();
        // Płyta 3 bez metadanych, płyta 2 pusta, ale zapisana.
        assert_eq!(back.plates.len(), 3);
        assert_eq!(back.plates[1], plates[1]);
        assert_eq!(back.items.iter().map(|it| it.plate).collect::<Vec<_>>(), vec![Some(2), Some(0), Some(2)]);
        let text = String::from_utf8_lossy(&back.extra[super::ORCA_MODEL_SETTINGS]).to_string();
        assert!(text.contains(r#"<metadata key="plater_id" value="3"/>"#), "{text}");
        assert!(text.contains(r#"<metadata key="object_id" value="3"/>"#), "{text}");
        // Bez płyt plik nie powstaje.
        let bytes = super::write(&[BuildItem { plate: None, ..item(0) }], &[]).unwrap();
        assert!(!read(&bytes).unwrap().extra.contains_key(super::ORCA_MODEL_SETTINGS));
    }
}
