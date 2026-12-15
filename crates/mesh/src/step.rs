// SPDX-License-Identifier: AGPL-3.0-or-later
//! Import STEP (ISO 10303-21, AP203/AP214/AP242) – czysty Rust: parser `ruststep`
//! i geometria B-rep z crate'ów `truck` (Apache-2.0).
//!
//! Bryły (MANIFOLD_SOLID_BREP, BREP_WITH_VOIDS, SHELL_BASED_SURFACE_MODEL) są
//! tesselowane z odchyłką cięciwy 0,02–0,05 mm (rośnie z rozmiarem modelu);
//! geometria już strojkątowana z AP242 (TESSELLATED_SOLID…) jest czytana wprost.
//! Każda bryła (także każde wystąpienie części w złożeniu) to osobny obiekt –
//! tak jak obiekty w 3MF. Położenia części w złożeniu (REPRESENTATION_RELATIONSHIP_
//! WITH_TRANSFORMATION, MAPPED_ITEM) i jednostki długości (mm, cm, m, cale…)
//! są uwzględniane; wynik jest zawsze w milimetrach.

use crate::TriangleMesh;
use core_geom::Vec3;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use truck_meshalgo::tessellation::RobustMeshableShape;
use truck_stepio::r#in::Table;
use truck_stepio::r#in::ruststep::ast::{DataSection, EntityInstance, Name, Parameter, Record};

/// Wynik importu: obiekty (nazwa, siatka w mm) i ostrzeżenia dla użytkownika.
#[derive(Debug, Default)]
pub struct StepImport {
    pub objects: Vec<(String, TriangleMesh)>,
    pub warnings: Vec<String>,
}

/// Powłoka do zesiatkowania: (numer encji, odchyłka w jednostkach pliku jako bity f64, pustka?).
type ShellKey = (u64, u64, bool);
/// Ok: siatka i liczba ścian, których nie udało się przekształcić; Err: cała powłoka
/// nieudana (z liczbą jej ścian).
type ShellMesh = Result<(TriangleMesh, usize), usize>;

/// Granice odchyłki cięciwy tesselacji w mm.
/// (0,01 mm dla gwintów i NURBS daje miliony trójkątów bez zysku dla druku FDM.)
const MIN_TOL_MM: f64 = 0.02;
const MAX_TOL_MM: f64 = 0.05;
/// Odchyłka jako ułamek przekątnej modelu (200 mm → 0,05 mm).
const TOL_PER_DIAG: f64 = 2.5e-4;

/// Wczytuje plik STEP. `name` – nazwa obiektu, gdy w pliku jest jedna bryła.
pub fn parse(bytes: &[u8], name: &str) -> Result<StepImport, String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    if !text.trim_start().starts_with("ISO-10303-21") {
        return Err(i18n::tr!("not a STEP file (missing ISO-10303-21 header)"));
    }
    match catch_unwind(AssertUnwindSafe(|| parse_text(text, name))) {
        Ok(r) => r,
        Err(_) => Err(i18n::tr!("the STEP file could not be read (internal error of the STEP reader)")),
    }
}

fn parse_text(text: &str, name: &str) -> Result<StepImport, String> {
    let mut entities = parse_entities(text)?;
    normalize_entities(&mut entities);
    let data = DataSection { meta: Vec::new(), entities };
    let data = &data;
    let table = Table::from_data_section(data);
    let ents = Entities::new(&data.entities);
    let structure = Structure::build(&ents, &table);
    if structure.solids.is_empty() {
        return Err(i18n::tr!("the STEP file contains no solids or surfaces (B-rep)"));
    }

    // Odchyłka cięciwy w mm wg przekątnej modelu (z wierzchołków topologii).
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for s in &structure.solids {
        for inst in &s.instances {
            for &sh in std::iter::once(&s.outer).chain(&s.voids) {
                for p in ents.shell_points(sh) {
                    let q = inst.apply(p);
                    for k in 0..3 {
                        lo[k] = lo[k].min(q[k] * s.unit_mm);
                        hi[k] = hi[k].max(q[k] * s.unit_mm);
                    }
                }
            }
        }
    }
    let diag = (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt();
    let tol_mm = if diag.is_finite() { (diag * TOL_PER_DIAG).clamp(MIN_TOL_MM, MAX_TOL_MM) } else { MIN_TOL_MM };

    // Każda powłoka raz (części złożenia wstawione wiele razy dzielą siatkę), równolegle.
    // Klucz: (powłoka, odchyłka w jednostkach pliku, pustka?).
    let mut jobs: Vec<ShellKey> = Vec::new();
    for s in &structure.solids {
        let tol = (tol_mm / s.unit_mm).to_bits();
        jobs.push((s.outer, tol, false));
        jobs.extend(s.voids.iter().map(|&v| (v, tol, true)));
    }
    jobs.sort_unstable();
    jobs.dedup();
    let results: Vec<(ShellKey, ShellMesh)> = jobs
        .par_iter()
        .map(|&(sh, tol, void)| {
            let res = if ents.is_tessellated(sh) {
                tessellated_mesh(&ents, sh)
            } else {
                tessellate_shell(&table, &ents, sh, f64::from_bits(tol))
            };
            let res = res.map(|(mut m, failed)| {
                // Bryła: normalne na zewnątrz materiału (objętość > 0), pustka: do wnętrza
                // pustki (objętość < 0) – niezależnie od flag orientacji w pliku.
                let vol = m.volume();
                if (!void && vol < 0.0) || (void && vol > 0.0) {
                    for t in &mut m.triangles {
                        t.swap(1, 2);
                    }
                }
                (m, failed)
            });
            ((sh, tol, void), res)
        })
        .collect();
    let mut failed_faces = 0usize;
    let mut failed_shells = 0usize;
    let mut meshed: HashMap<ShellKey, TriangleMesh> = HashMap::new();
    for (key, res) in results {
        match res {
            Ok((m, failed)) => {
                failed_faces += failed;
                meshed.insert(key, m);
            }
            Err(failed) => {
                failed_faces += failed;
                failed_shells += 1;
            }
        }
    }

    let mut objects = Vec::new();
    for s in &structure.solids {
        let tol = (tol_mm / s.unit_mm).to_bits();
        let Some(outer) = meshed.get(&(s.outer, tol, false)) else { continue };
        for inst in &s.instances {
            let parts: Vec<TriangleMesh> = std::iter::once(outer)
                .chain(s.voids.iter().filter_map(|&v| meshed.get(&(v, tol, true))))
                .map(|m| transformed(m, inst, s.unit_mm))
                .collect();
            let m = crate::primitives::merge(&parts);
            if !m.is_empty() {
                objects.push((s.label.clone(), m));
            }
        }
    }

    let mut warnings = Vec::new();
    if failed_faces > 0 {
        warnings.push(i18n::tr!(
            "{name}: {count} STEP faces could not be converted – the mesh may have holes",
            name = name,
            count = failed_faces
        ));
    }
    if failed_shells > 0 && !objects.is_empty() {
        warnings.push(i18n::tr!(
            "{name}: {count} STEP bodies could not be converted and were skipped",
            name = name,
            count = failed_shells
        ));
    }
    if objects.is_empty() {
        return Err(i18n::tr!("no STEP body could be converted to a mesh"));
    }
    // Jedna bryła – nazwa pliku; kilka – nazwa części/bryły albo „plik N”.
    if objects.len() == 1 {
        objects[0].0 = name.to_string();
    } else {
        for (i, o) in objects.iter_mut().enumerate() {
            if o.0.trim().is_empty() {
                o.0 = format!("{name} {}", i + 1);
            }
        }
    }
    Ok(StepImport { objects, warnings })
}

/// Encje sekcji DATA, każda parsowana osobno przez `ruststep` – encja, której parser
/// nie rozumie, jest pomijana (liczona), zamiast odrzucać cały plik. Nagłówek nie jest
/// potrzebny do geometrii (eksportery wpisują w nim różne niestandardowe rzeczy).
fn parse_entities(text: &str) -> Result<Vec<EntityInstance>, String> {
    let start = find_data_section(text).ok_or_else(|| i18n::tr!("the STEP file has no DATA section"))?;
    let mut stmts: Vec<String> = Vec::new();
    let mut stmt = String::new();
    let mut first = true;
    let mut chars = text[start..].chars().peekable();
    let mut in_str = false;
    let mut ended = false;
    while let Some(c) = chars.next() {
        if in_str {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    // Apostrof w napisie ('') – parser ruststep go nie zna; kodujemy jak \X\27.
                    chars.next();
                    stmt.push_str("\\X\\27");
                    continue;
                }
                in_str = false;
            }
            // Znaki sterujące (np. podział długiego napisu na linie) nie należą do napisu.
            if !c.is_control() {
                stmt.push(c);
            }
            continue;
        }
        match c {
            '\'' => {
                in_str = true;
                stmt.push(c);
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut prev = ' ';
                for c in chars.by_ref() {
                    if prev == '*' && c == '/' {
                        break;
                    }
                    prev = c;
                }
                stmt.push(' ');
            }
            ';' => {
                let s = stmt.trim();
                if first {
                    // „DATA;” albo „DATA(...);”
                    first = false;
                } else if s == "ENDSEC" {
                    ended = true;
                    break;
                } else if !s.is_empty() {
                    stmt.push(';');
                    stmts.push(std::mem::take(&mut stmt));
                }
                stmt.clear();
            }
            // Pusta lista „()” – parser ruststep jej nie przyjmuje; zapisujemy „($)”.
            ')' if stmt.trim_end().ends_with('(') => stmt.push_str("$)"),
            _ => stmt.push(c),
        }
    }
    if !ended {
        return Err(i18n::tr!("the STEP file is incomplete (missing end of the DATA section)"));
    }
    // Encja nieczytelna dla parsera jest pomijana; jeśli była potrzebna, jej ściana
    // trafi do licznika nieprzekształconych ścian.
    let entities: Vec<EntityInstance> = stmts.par_iter().filter_map(|s| s.parse::<EntityInstance>().ok()).collect();
    if entities.is_empty() {
        return Err(i18n::tr!("the STEP file contains no readable entities"));
    }
    Ok(entities)
}

/// Dopasowuje encje do tego, co rozumie `truck`: kąt rozwarcia stożka w radianach
/// (pliki z jednostką kąta w stopniach – częste, np. HOOPS / Shapr3D, SolidWorks)
/// i zdegenerowany torus jako zwykły.
fn normalize_entities(entities: &mut [EntityInstance]) {
    let factor = {
        let ents = Entities::new(entities);
        // Jednostka kąta przypisana kontekstom geometrii (nie pomocnicza jednostka bazowa).
        ents.ids()
            .into_iter()
            .filter_map(|c| ents.record(c, "GLOBAL_UNIT_ASSIGNED_CONTEXT"))
            .flat_map(|r| params(r).first().map(as_list).unwrap_or_default().iter().filter_map(as_ref))
            .find_map(|u| ents.angle_unit_rad(u))
    };
    for e in entities.iter_mut() {
        // DEGENERATE_TOROIDAL_SURFACE = TOROIDAL_SURFACE + flaga wyboru połówki (tę
        // rozstrzygają granice ściany); truck zna tylko zwykły torus.
        if let EntityInstance::Simple { record, .. } = e
            && record.name == "DEGENERATE_TOROIDAL_SURFACE"
            && let Parameter::List(p) = &mut record.parameter
        {
            p.truncate(4);
            record.name = "TOROIDAL_SURFACE".to_string();
        }
    }
    let Some(f) = factor.filter(|f| (f - 1.0).abs() > 1e-12) else { return };
    for e in entities {
        let EntityInstance::Simple { record, .. } = e else { continue };
        if record.name == "CONICAL_SURFACE"
            && let Parameter::List(p) = &mut record.parameter
            && let Some(Parameter::Real(a)) = p.get_mut(3)
        {
            *a *= f;
        }
    }
}

/// Początek sekcji `DATA` (słowo kluczowe na początku instrukcji, nie w napisie).
fn find_data_section(text: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = text[from..].find("DATA") {
        let at = from + i;
        let before = text[..at].trim_end();
        let after = text[at + 4..].trim_start();
        if (before.is_empty() || before.ends_with(';')) && (after.starts_with(';') || after.starts_with('(')) {
            return Some(at);
        }
        from = at + 4;
    }
    None
}

/// Tesseluje jedną powłokę (w jednostkach pliku). Ok: siatka i liczba ścian, których
/// nie udało się przekształcić; Err: cała powłoka nieudana (z liczbą ścian).
fn tessellate_shell(table: &Table, ents: &Entities, id: u64, tol: f64) -> ShellMesh {
    let total = ents.shell_faces(id).len();
    let Some(holder) = table.shell.get(&id) else { return Err(total) };
    let res = catch_unwind(AssertUnwindSafe(|| {
        let cshell = table.to_compressed_shell(holder).ok()?;
        let converted = cshell.faces.len();
        let tess = cshell.robust_triangulation(tol);
        // Ściany składamy samodzielnie: ściana bez siatki albo z NaN (zdarza się przy
        // nietypowej geometrii) jest pomijana i liczona, zamiast psuć całą powłokę.
        let mut failed = total.saturating_sub(converted);
        let mut mesh = TriangleMesh::default();
        for face in &tess.faces {
            let Some(poly) = &face.surface else {
                failed += 1;
                continue;
            };
            let pos = poly.positions();
            if pos.iter().any(|p| !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite())) {
                failed += 1;
                continue;
            }
            let off = mesh.vertices.len() as u32;
            mesh.vertices.extend(pos.iter().map(|p| Vec3::new(p.x, p.y, p.z)));
            mesh.triangles.extend(poly.faces().triangle_iter().map(|t| {
                let (a, b, c) = (t[0].pos as u32 + off, t[1].pos as u32 + off, t[2].pos as u32 + off);
                if face.orientation { [a, b, c] } else { [a, c, b] }
            }));
        }
        // Sąsiednie ściany dzielą łamane krawędzi – scalamy ich punkty.
        weld(&mut mesh, tol * 0.1);
        Some((mesh, failed))
    }));
    match res {
        Ok(Some((m, failed))) if !m.is_empty() => Ok((m, failed)),
        _ => Err(total),
    }
}

/// Siatka z encji AP242 TESSELLATED_SOLID / TESSELLATED_SHELL / *TRIANGULATED_SURFACE_SET.
/// Ok: siatka i liczba nieczytelnych ścian; Err: nic się nie dało odczytać.
fn tessellated_mesh(ents: &Entities, id: u64) -> ShellMesh {
    let Some(recs) = ents.map.get(&id) else { return Err(0) };
    let r = recs[0];
    let faces: Vec<u64> = match r.name.as_str() {
        "TESSELLATED_SOLID" | "TESSELLATED_SHELL" => {
            // Elementy to ściany i krawędzie (TESSELLATED_CONNECTING_EDGE…) – bierzemy ściany.
            params(r)
                .get(1)
                .map(as_list)
                .unwrap_or_default()
                .iter()
                .filter_map(as_ref)
                .filter(|f| ents.simple_name(*f).is_some_and(|n| n.ends_with("FACE")))
                .collect()
        }
        _ => vec![id],
    };
    let mut mesh = TriangleMesh::default();
    let mut failed = 0;
    let mut coord_offsets = HashMap::new();
    for f in &faces {
        if !ents.append_triangulated(*f, &mut mesh, &mut coord_offsets) {
            failed += 1;
        }
    }
    // Ściany mogą mieć osobne listy współrzędnych – scalamy wspólne punkty.
    let bb = mesh.bounding_box();
    let diag = bb.map_or(1.0, |b| (b.max - b.min).length());
    weld(&mut mesh, (diag * 1e-9).max(1e-12));
    if mesh.is_empty() { Err(faces.len()) } else { Ok((mesh, failed)) }
}

/// Scala wierzchołki bliższe niż `eps` (siatka haszująca), usuwa zdegenerowane
/// trójkąty i nieużywane wierzchołki.
fn weld(m: &mut TriangleMesh, eps: f64) {
    let cell = |v: &Vec3| [(v.x / eps).floor() as i64, (v.y / eps).floor() as i64, (v.z / eps).floor() as i64];
    let mut used = vec![false; m.vertices.len()];
    for t in &m.triangles {
        for &i in t {
            used[i as usize] = true;
        }
    }
    let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    let mut vertices: Vec<Vec3> = Vec::new();
    let mut remap = vec![u32::MAX; m.vertices.len()];
    for (k, v) in m.vertices.iter().enumerate().filter(|(k, _)| used[*k]) {
        let c = cell(v);
        let mut found = None;
        'search: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &i in grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]).into_iter().flatten() {
                        if (vertices[i as usize] - *v).length() <= eps {
                            found = Some(i);
                            break 'search;
                        }
                    }
                }
            }
        }
        remap[k] = found.unwrap_or_else(|| {
            vertices.push(*v);
            let id = (vertices.len() - 1) as u32;
            grid.entry(c).or_default().push(id);
            id
        });
    }
    m.vertices = vertices;
    m.triangles = m
        .triangles
        .iter()
        .map(|t| [remap[t[0] as usize], remap[t[1] as usize], remap[t[2] as usize]])
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .collect();
}

fn transformed(m: &TriangleMesh, t: &Affine, unit_mm: f64) -> TriangleMesh {
    let mut out = TriangleMesh {
        vertices: m
            .vertices
            .iter()
            .map(|v| {
                let q = t.apply([v.x, v.y, v.z]);
                Vec3::new(q[0] * unit_mm, q[1] * unit_mm, q[2] * unit_mm)
            })
            .collect(),
        triangles: m.triangles.clone(),
    };
    // Odbicie lustrzane w przekształceniu odwraca orientację trójkątów.
    if t.det() < 0.0 {
        for tri in &mut out.triangles {
            tri.swap(1, 2);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Przekształcenia

/// Przekształcenie afiniczne: macierz 3×3 (kolumnami osie) i przesunięcie.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Affine {
    m: [[f64; 3]; 3],
    t: [f64; 3],
}

impl Affine {
    const IDENTITY: Affine = Affine { m: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]], t: [0.; 3] };

    fn apply(&self, p: [f64; 3]) -> [f64; 3] {
        let m = &self.m;
        [
            m[0][0] * p[0] + m[1][0] * p[1] + m[2][0] * p[2] + self.t[0],
            m[0][1] * p[0] + m[1][1] * p[1] + m[2][1] * p[2] + self.t[1],
            m[0][2] * p[0] + m[1][2] * p[1] + m[2][2] * p[2] + self.t[2],
        ]
    }

    fn apply_dir(&self, d: [f64; 3]) -> [f64; 3] {
        let m = &self.m;
        [
            m[0][0] * d[0] + m[1][0] * d[1] + m[2][0] * d[2],
            m[0][1] * d[0] + m[1][1] * d[1] + m[2][1] * d[2],
            m[0][2] * d[0] + m[1][2] * d[1] + m[2][2] * d[2],
        ]
    }

    /// `self ∘ o` – najpierw `o`, potem `self`.
    fn then_after(&self, o: &Affine) -> Affine {
        Affine { m: [self.apply_dir(o.m[0]), self.apply_dir(o.m[1]), self.apply_dir(o.m[2])], t: self.apply(o.t) }
    }

    /// Odwrotność układu ortonormalnego (osie AXIS2_PLACEMENT_3D).
    fn inverse_rigid(&self) -> Affine {
        let m = &self.m;
        let mt = [[m[0][0], m[1][0], m[2][0]], [m[0][1], m[1][1], m[2][1]], [m[0][2], m[1][2], m[2][2]]];
        let r = Affine { m: mt, t: [0.; 3] };
        let t = r.apply(self.t);
        Affine { m: mt, t: [-t[0], -t[1], -t[2]] }
    }

    fn det(&self) -> f64 {
        let [a, b, c] = self.m;
        a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])
    }
}

/// Przekształcenie z układu `from` do układu `to` (oba w swoich przestrzeniach): to · from⁻¹.
fn displacement(from: &Affine, to: &Affine) -> Affine {
    to.then_after(&from.inverse_rigid())
}

fn normalize(v: [f64; 3]) -> Option<[f64; 3]> {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (l > 1e-12 && l.is_finite()).then(|| [v[0] / l, v[1] / l, v[2] / l])
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

// ---------------------------------------------------------------------------
// Surowe encje pliku

/// Encje pliku wg numeru; encja złożona to kilka rekordów.
struct Entities<'a> {
    map: HashMap<u64, Vec<&'a Record>>,
}

fn params(r: &Record) -> &[Parameter] {
    match &r.parameter {
        Parameter::List(l) => l,
        _ => &[],
    }
}

fn as_ref(p: &Parameter) -> Option<u64> {
    match p {
        Parameter::Ref(Name::Entity(id)) => Some(*id),
        _ => None,
    }
}

fn as_list(p: &Parameter) -> &[Parameter] {
    match p {
        Parameter::List(l) => l,
        _ => &[],
    }
}

fn as_real(p: &Parameter) -> Option<f64> {
    match p {
        Parameter::Real(x) => Some(*x),
        Parameter::Integer(i) => Some(*i as f64),
        Parameter::Typed { parameter, .. } => as_real(parameter),
        _ => None,
    }
}

fn as_str(p: &Parameter) -> Option<&str> {
    match p {
        Parameter::String(s) => Some(s),
        _ => None,
    }
}

/// Dekoduje znaki `\X2\…\X0\` (UTF-16) i `\X\hh` z napisów STEP; reszta bez zmian.
fn decode_step_string(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if let Some(body) = tail.strip_prefix("\\X2\\")
            && let Some(end) = body.find("\\X0\\")
        {
            let hex = &body[..end];
            let units: Vec<u16> =
                (0..hex.len() / 4).filter_map(|k| u16::from_str_radix(hex.get(k * 4..k * 4 + 4)?, 16).ok()).collect();
            out.push_str(&String::from_utf16_lossy(&units));
            rest = &body[end + 4..];
        } else if let Some(body) = tail.strip_prefix("\\X\\")
            && let Some(b) = body.get(..2).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(b as char);
            rest = &body[2..];
        } else {
            out.push('\\');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

impl<'a> Entities<'a> {
    fn new(list: &'a [EntityInstance]) -> Self {
        let map = list
            .iter()
            .map(|e| match e {
                EntityInstance::Simple { id, record } => (*id, vec![record]),
                EntityInstance::Complex { id, subsuper } => (*id, subsuper.0.iter().collect()),
            })
            .collect();
        Entities { map }
    }

    /// Numery encji rosnąco (deterministyczna kolejność obiektów i nazw).
    fn ids(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self.map.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// Rekord o danej nazwie w encji (prostej lub złożonej).
    fn record(&self, id: u64, name: &str) -> Option<&'a Record> {
        self.map.get(&id)?.iter().copied().find(|r| r.name == name)
    }

    /// Nazwa encji prostej.
    fn simple_name(&self, id: u64) -> Option<&'a str> {
        match self.map.get(&id)?.as_slice() {
            [r] => Some(r.name.as_str()),
            _ => None,
        }
    }

    fn point(&self, id: u64) -> Option<[f64; 3]> {
        let c = as_list(params(self.record(id, "CARTESIAN_POINT")?).get(1)?);
        Some([
            as_real(c.first()?)?,
            c.get(1).and_then(as_real).unwrap_or(0.0),
            c.get(2).and_then(as_real).unwrap_or(0.0),
        ])
    }

    fn direction(&self, p: Option<&Parameter>) -> Option<[f64; 3]> {
        let c = as_list(params(self.record(as_ref(p?)?, "DIRECTION")?).get(1)?);
        normalize([
            as_real(c.first()?)?,
            c.get(1).and_then(as_real).unwrap_or(0.0),
            c.get(2).and_then(as_real).unwrap_or(0.0),
        ])
    }

    /// AXIS2_PLACEMENT_3D jako układ współrzędnych.
    fn placement(&self, id: u64) -> Option<Affine> {
        let p = params(self.record(id, "AXIS2_PLACEMENT_3D")?);
        let t = self.point(as_ref(p.get(1)?)?)?;
        let z = self.direction(p.get(2)).unwrap_or([0., 0., 1.]);
        let x0 = self.direction(p.get(3)).unwrap_or(if z[0].abs() < 0.9 { [1., 0., 0.] } else { [0., 1., 0.] });
        let d = x0[0] * z[0] + x0[1] * z[1] + x0[2] * z[2];
        let x = normalize([x0[0] - d * z[0], x0[1] - d * z[1], x0[2] - d * z[2]])
            .or_else(|| normalize(cross([0., 1., 0.], z)))
            .or_else(|| normalize(cross([1., 0., 0.], z)))?;
        let y = cross(z, x);
        Some(Affine { m: [x, y, z], t })
    }

    /// Długość jednostki w mm (SI_UNIT z przedrostkiem albo CONVERSION_BASED_UNIT).
    fn unit_mm(&self, id: u64, depth: u32) -> Option<f64> {
        if depth > 8 {
            return None;
        }
        self.record(id, "LENGTH_UNIT")?;
        if let Some(si) = self.record(id, "SI_UNIT") {
            let p = params(si);
            let prefix = match p.first() {
                Some(Parameter::Enumeration(e)) => match e.as_str() {
                    "MILLI" => 1e-3,
                    "CENTI" => 1e-2,
                    "DECI" => 1e-1,
                    "MICRO" => 1e-6,
                    "NANO" => 1e-9,
                    "DECA" => 1e1,
                    "HECTO" => 1e2,
                    "KILO" => 1e3,
                    _ => 1.0,
                },
                _ => 1.0,
            };
            return Some(prefix * 1000.0);
        }
        let cb = self.record(id, "CONVERSION_BASED_UNIT")?;
        let p = params(cb);
        // MEASURE_WITH_UNIT(LENGTH_MEASURE(x), jednostka bazowa)
        let from_measure = p.get(1).and_then(as_ref).and_then(|m| {
            let mp = self
                .map
                .get(&m)?
                .iter()
                .find(|r| r.name.ends_with("MEASURE_WITH_UNIT"))
                .map(|r| params(r))
                .filter(|mp| mp.len() >= 2)?;
            Some(as_real(&mp[0])? * self.unit_mm(as_ref(&mp[1])?, depth + 1)?)
        });
        from_measure.or_else(|| match p.first().and_then(as_str)?.to_ascii_uppercase().as_str() {
            "INCH" | "IN" => Some(25.4),
            "FOOT" | "FT" => Some(304.8),
            "MIL" => Some(0.0254),
            _ => None,
        })
    }

    /// Jednostka kąta płaskiego w radianach (CONVERSION_BASED_UNIT, np. 'DEGREE').
    fn angle_unit_rad(&self, id: u64) -> Option<f64> {
        self.record(id, "PLANE_ANGLE_UNIT")?;
        if self.record(id, "SI_UNIT").is_some() {
            return Some(1.0);
        }
        let p = params(self.record(id, "CONVERSION_BASED_UNIT")?);
        let measured = p.get(1).and_then(as_ref).and_then(|m| {
            let mp = params(self.map.get(&m)?.iter().find(|r| r.name.ends_with("MEASURE_WITH_UNIT"))?);
            let base = as_ref(mp.get(1)?).map_or(Some(1.0), |b| self.angle_unit_rad_base(b))?;
            Some(as_real(mp.first()?)? * base)
        });
        measured.filter(|v| *v > 0.0).or_else(|| match p.first().and_then(as_str)?.to_ascii_uppercase().as_str() {
            "DEGREE" | "DEGREES" | "DEG" => Some(std::f64::consts::PI / 180.0),
            _ => None,
        })
    }

    fn angle_unit_rad_base(&self, id: u64) -> Option<f64> {
        // Jednostka bazowa to zwykle SI_UNIT($,.RADIAN.).
        if self.record(id, "SI_UNIT").is_some() { Some(1.0) } else { None }
    }

    /// Jednostka długości kontekstu reprezentacji (GLOBAL_UNIT_ASSIGNED_CONTEXT).
    fn context_unit_mm(&self, ctx: u64) -> Option<f64> {
        let units = params(self.record(ctx, "GLOBAL_UNIT_ASSIGNED_CONTEXT")?);
        as_list(units.first()?).iter().filter_map(as_ref).find_map(|u| self.unit_mm(u, 0))
    }

    /// Punkty wierzchołków powłoki (do szacowania rozmiaru modelu).
    fn shell_points(&self, shell: u64) -> Vec<[f64; 3]> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        // Ściana → granice → pętla → krawędzie → wierzchołki; po surowych encjach.
        for f in self.shell_faces(shell) {
            self.collect_vertices(f, 0, &mut seen, &mut out);
        }
        out
    }

    /// Ściany powłoki (CLOSED_SHELL / OPEN_SHELL).
    fn shell_faces(&self, shell: u64) -> Vec<u64> {
        let Some(r) = self.map.get(&shell).and_then(|rs| rs.iter().find(|r| r.name.ends_with("_SHELL"))) else {
            return Vec::new();
        };
        params(r).get(1).map(as_list).unwrap_or_default().iter().filter_map(as_ref).collect()
    }

    fn collect_vertices(&self, id: u64, depth: u32, seen: &mut HashSet<u64>, out: &mut Vec<[f64; 3]>) {
        if depth > 6 || !seen.insert(id) {
            return;
        }
        let Some(recs) = self.map.get(&id) else { return };
        for r in recs {
            if r.name == "VERTEX_POINT" {
                if let Some(p) = params(r).get(1).and_then(as_ref).and_then(|p| self.point(p)) {
                    out.push(p);
                }
                return;
            }
            // Nie schodzimy do geometrii (powierzchnie, krzywe) – tylko topologia.
            if matches!(
                r.name.as_str(),
                "ADVANCED_FACE"
                    | "FACE_SURFACE"
                    | "ORIENTED_FACE"
                    | "FACE_BOUND"
                    | "FACE_OUTER_BOUND"
                    | "EDGE_LOOP"
                    | "ORIENTED_EDGE"
                    | "EDGE_CURVE"
            ) {
                for p in params(r) {
                    let refs: Vec<u64> = match p {
                        Parameter::List(l) => l.iter().filter_map(as_ref).collect(),
                        p => as_ref(p).into_iter().collect(),
                    };
                    for c in refs {
                        self.collect_vertices(c, depth + 1, seen, out);
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Struktura: bryły, reprezentacje, złożenia

/// Bryła do zesiatkowania: powłoka zewnętrzna, pustki i wszystkie jej położenia.
struct SolidRef {
    outer: u64,
    voids: Vec<u64>,
    label: String,
    unit_mm: f64,
    instances: Vec<Affine>,
}

struct Structure {
    solids: Vec<SolidRef>,
}

/// Union-find po reprezentacjach powiązanych bez przekształcenia.
struct Groups(HashMap<u64, u64>);

impl Groups {
    fn find(&mut self, x: u64) -> u64 {
        let p = *self.0.get(&x).unwrap_or(&x);
        if p == x {
            return x;
        }
        let r = self.find(p);
        self.0.insert(x, r);
        r
    }
    fn union(&mut self, a: u64, b: u64) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.0.insert(ra, rb);
        }
    }
}

impl Structure {
    fn build(e: &Entities, table: &Table) -> Structure {
        let ids = e.ids();
        let recs_of = |id: &u64| e.map[id].as_slice();
        // Reprezentacje: (elementy, kontekst).
        let mut reps: HashMap<u64, (Vec<u64>, Option<u64>)> = HashMap::new();
        for &id in &ids {
            for r in recs_of(&id) {
                if r.name.ends_with("REPRESENTATION") && r.name != "DEFINITIONAL_REPRESENTATION" {
                    let p = params(r);
                    if let Some(items) = p.get(1).filter(|p| matches!(p, Parameter::List(_))) {
                        let entry = reps.entry(id).or_default();
                        entry.0.extend(as_list(items).iter().filter_map(as_ref));
                        if let Some(c) = p.get(2).and_then(as_ref) {
                            entry.1 = Some(c);
                        }
                    }
                }
            }
        }

        let mut groups = Groups(HashMap::new());
        // Krawędzie złożenia: (dziecko, rodzic, przekształcenie dziecko→rodzic).
        let mut links: Vec<(u64, u64, Affine)> = Vec::new();
        // Reprezentacja produktu (PRODUCT_DEFINITION → reprezentacja) i nazwy produktów.
        let mut pd_rep: HashMap<u64, u64> = HashMap::new();
        let mut rep_name: Vec<(u64, String)> = Vec::new();
        for id in &ids {
            for r in recs_of(id) {
                if r.name == "SHAPE_DEFINITION_REPRESENTATION" {
                    let p = params(r);
                    let (Some(pds), Some(rep)) = (p.first().and_then(as_ref), p.get(1).and_then(as_ref)) else {
                        continue;
                    };
                    let Some(pd) = e.record(pds, "PRODUCT_DEFINITION_SHAPE").and_then(|r| as_ref(params(r).get(2)?))
                    else {
                        continue;
                    };
                    pd_rep.insert(pd, rep);
                    if let Some(n) = e.product_name(pd) {
                        rep_name.push((rep, n));
                    }
                }
            }
        }
        for &id in &ids {
            let rr = recs_of(&id)
                .iter()
                .find(|r| r.name == "REPRESENTATION_RELATIONSHIP" || r.name == "SHAPE_REPRESENTATION_RELATIONSHIP");
            let Some(rr) = rr else { continue };
            let p = params(rr);
            let (Some(r1), Some(r2)) = (p.get(2).and_then(as_ref), p.get(3).and_then(as_ref)) else { continue };
            let wt = e.record(id, "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION");
            match wt.and_then(|w| params(w).first().and_then(as_ref)) {
                None => groups.union(r1, r2),
                Some(tr) => {
                    let Some(idt) = e.record(tr, "ITEM_DEFINED_TRANSFORMATION") else { continue };
                    let ip = params(idt);
                    let a1 = ip.get(2).and_then(as_ref).and_then(|a| e.placement(a)).unwrap_or(Affine::IDENTITY);
                    let a2 = ip.get(3).and_then(as_ref).and_then(|a| e.placement(a)).unwrap_or(Affine::IDENTITY);
                    links.push((r1, r2, displacement(&a1, &a2)));
                }
            }
        }
        // MAPPED_ITEM w reprezentacji: wstawia inną reprezentację w danym położeniu.
        let mut rep_of_item: HashMap<u64, Vec<u64>> = HashMap::new();
        for id in &ids {
            for &it in reps.get(id).map(|r| r.0.as_slice()).unwrap_or_default() {
                rep_of_item.entry(it).or_default().push(*id);
            }
        }
        for &id in &ids {
            let Some(mi) = e.record(id, "MAPPED_ITEM") else { continue };
            let p = params(mi);
            let Some(map) = p.get(1).and_then(as_ref).and_then(|m| e.record(m, "REPRESENTATION_MAP")) else {
                continue;
            };
            let mp = params(map);
            let (Some(origin), Some(child)) = (mp.first().and_then(as_ref), mp.get(1).and_then(as_ref)) else {
                continue;
            };
            let from = e.placement(origin).unwrap_or(Affine::IDENTITY);
            let to = p.get(2).and_then(as_ref).and_then(|t| e.placement(t)).unwrap_or(Affine::IDENTITY);
            for &parent in rep_of_item.get(&id).into_iter().flatten() {
                links.push((child, parent, displacement(&from, &to)));
            }
        }
        // Kierunek relacji wg NEXT_ASSEMBLY_USAGE_OCCURRENCE: dzieckiem jest reprezentacja
        // części podrzędnej (zwykle rep_1, ale nie wszystkie programy tego przestrzegają).
        let mut child_groups: HashSet<u64> = HashSet::new();
        for id in &ids {
            for r in recs_of(id) {
                if r.name == "NEXT_ASSEMBLY_USAGE_OCCURRENCE" {
                    if let Some(rep) = params(r).get(4).and_then(as_ref).and_then(|pd| pd_rep.get(&pd)) {
                        child_groups.insert(groups.find(*rep));
                    }
                }
            }
        }
        let mut edges: HashMap<u64, Vec<(u64, Affine)>> = HashMap::new();
        for (c, p, t) in links {
            let (gc, gp) = (groups.find(c), groups.find(p));
            if gc == gp {
                continue;
            }
            let (gc, gp, t) = if !child_groups.contains(&gc) && child_groups.contains(&gp) {
                (gp, gc, t.inverse_rigid())
            } else {
                (gc, gp, t)
            };
            edges.entry(gc).or_default().push((gp, t));
        }
        // Nazwy produktów po grupach.
        let mut group_name: HashMap<u64, String> = HashMap::new();
        for (rep, n) in rep_name {
            let g = groups.find(rep);
            if !n.trim().is_empty() {
                group_name.entry(g).or_insert(n);
            }
        }

        // Bryły w reprezentacjach.
        let mut solids = Vec::new();
        let mut used: HashSet<u64> = HashSet::new();
        // Jednostka z kontekstów geometrii (pierwszy wg numeru encji); domyślnie mm.
        let global_unit = ids.iter().find_map(|&c| e.context_unit_mm(c)).unwrap_or(1.0);
        for rep in ids.iter().copied().filter(|id| reps.contains_key(id)) {
            let (items, ctx) = &reps[&rep];
            let unit = ctx.and_then(|c| e.context_unit_mm(c)).unwrap_or(global_unit);
            let g = groups.find(rep);
            let mut instances = Vec::new();
            world_transforms(g, &Affine::IDENTITY, &edges, 0, &mut instances);
            for &it in items {
                for (outer, voids, label) in e.solid_shells(it, table) {
                    if !used.insert(outer) {
                        continue;
                    }
                    let label = group_name.get(&g).cloned().filter(|_| label.trim().is_empty()).unwrap_or(label);
                    solids.push(SolidRef { outer, voids, label, unit_mm: unit, instances: instances.clone() });
                }
            }
        }
        // Powłoki spoza reprezentacji (np. pliki bez struktury produktu).
        let voids: HashSet<u64> = solids.iter().flat_map(|s| s.voids.iter().copied()).collect();
        let mut rest: Vec<u64> =
            table.shell.keys().copied().filter(|s| !used.contains(s) && !voids.contains(s)).collect();
        rest.sort_unstable();
        // Powłoki w ORIENTED_CLOSED_SHELL / użyte jako pustki pomijamy (już obsłużone).
        for s in rest {
            solids.push(SolidRef {
                outer: s,
                voids: Vec::new(),
                label: String::new(),
                unit_mm: global_unit,
                instances: vec![Affine::IDENTITY],
            });
        }
        Structure { solids }
    }
}

/// Wszystkie położenia grupy w układzie korzenia złożenia (każda ścieżka do korzenia).
fn world_transforms(g: u64, acc: &Affine, edges: &HashMap<u64, Vec<(u64, Affine)>>, depth: u32, out: &mut Vec<Affine>) {
    if out.len() > 10_000 {
        return;
    }
    match edges.get(&g) {
        Some(parents) if depth < 32 => {
            for (p, t) in parents {
                world_transforms(*p, &t.then_after(acc), edges, depth + 1, out);
            }
        }
        _ => out.push(*acc),
    }
}

impl Entities<'_> {
    /// Nazwa produktu dla PRODUCT_DEFINITION.
    fn product_name(&self, pd: u64) -> Option<String> {
        let pdf = as_ref(params(self.record(pd, "PRODUCT_DEFINITION")?).get(2)?)?;
        let pdf_rec = self.map.get(&pdf)?.iter().find(|r| r.name.starts_with("PRODUCT_DEFINITION_FORMATION"))?;
        let prod = as_ref(params(pdf_rec).get(2)?)?;
        let pp = params(self.record(prod, "PRODUCT")?);
        let name =
            pp.get(1).and_then(as_str).filter(|s| !s.trim().is_empty()).or_else(|| pp.first().and_then(as_str))?;
        Some(decode_step_string(name))
    }

    /// Powłoki bryły (zewnętrzna, pustki, etykieta) dla elementu reprezentacji.
    fn solid_shells(&self, item: u64, table: &Table) -> Vec<(u64, Vec<u64>, String)> {
        let Some(recs) = self.map.get(&item) else { return Vec::new() };
        let mut out = Vec::new();
        for r in recs {
            let p = params(r);
            let label = p.first().and_then(as_str).map(decode_step_string).unwrap_or_default();
            match r.name.as_str() {
                "MANIFOLD_SOLID_BREP" | "FACETED_BREP" => {
                    if let Some(s) = p.get(1).and_then(as_ref).and_then(|s| self.shell_id(s, table)) {
                        out.push((s, Vec::new(), label));
                    }
                }
                "BREP_WITH_VOIDS" => {
                    // BREP_WITH_VOIDS('nazwa', #zewnętrzna, (#pustki))
                    if let Some(o) = p.get(1).and_then(as_ref).and_then(|s| self.shell_id(s, table)) {
                        let voids = p
                            .get(2)
                            .map(as_list)
                            .unwrap_or_default()
                            .iter()
                            .filter_map(as_ref)
                            .filter_map(|s| self.shell_id(s, table))
                            .collect();
                        out.push((o, voids, label));
                    }
                }
                // AP242: geometria już strojkątowana (np. CATIA, NX „tessellated”).
                "TESSELLATED_SOLID"
                | "TESSELLATED_SHELL"
                | "TRIANGULATED_SURFACE_SET"
                | "COMPLEX_TRIANGULATED_SURFACE_SET" => {
                    out.push((item, Vec::new(), label));
                }
                "SHELL_BASED_SURFACE_MODEL" => {
                    for s in p.get(1).map(as_list).unwrap_or_default().iter().filter_map(as_ref) {
                        if let Some(s) = self.shell_id(s, table) {
                            out.push((s, Vec::new(), label.clone()));
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn is_tessellated(&self, id: u64) -> bool {
        self.simple_name(id).is_some_and(|n| {
            matches!(
                n,
                "TESSELLATED_SOLID"
                    | "TESSELLATED_SHELL"
                    | "TRIANGULATED_SURFACE_SET"
                    | "COMPLEX_TRIANGULATED_SURFACE_SET"
            )
        })
    }

    /// Dopisuje trójkąty ściany TRIANGULATED_FACE / COMPLEX_TRIANGULATED_FACE (lub zbioru
    /// powierzchni) do siatki. `false`, gdy encji nie da się odczytać.
    /// `coord_offsets`: lista współrzędnych → indeks jej pierwszego punktu w `mesh`
    /// (ściany bryły zwykle dzielą jedną listę – dopisujemy ją raz).
    fn append_triangulated(
        &self,
        id: u64,
        mesh: &mut TriangleMesh,
        coord_offsets: &mut HashMap<u64, (u32, usize)>,
    ) -> bool {
        let Some(r) = self.map.get(&id).and_then(|rs| rs.first()) else { return false };
        let p = params(r);
        // Ściany mają dodatkowy parametr geometric_link przed pnindex.
        let (pn_at, rest_at) = match r.name.as_str() {
            "TRIANGULATED_FACE" | "COMPLEX_TRIANGULATED_FACE" => (5, 6),
            "TRIANGULATED_SURFACE_SET" | "COMPLEX_TRIANGULATED_SURFACE_SET" => (4, 5),
            _ => return false,
        };
        let complex = r.name.starts_with("COMPLEX_");
        let Some(coords_id) = p.get(1).and_then(as_ref) else { return false };
        let (off, n_points) = match coord_offsets.get(&coords_id) {
            Some(&v) => v,
            None => {
                let Some(coords) = self.record(coords_id, "COORDINATES_LIST") else { return false };
                let off = mesh.vertices.len() as u32;
                // Punkt nieczytelny → NaN, żeby nie przesunąć numeracji kolejnych.
                mesh.vertices.extend(params(coords).get(2).map(as_list).unwrap_or_default().iter().map(|pt| {
                    let c = as_list(pt);
                    let x = |k: usize| c.get(k).and_then(as_real).unwrap_or(f64::NAN);
                    Vec3::new(x(0), x(1), x(2))
                }));
                let v = (off, mesh.vertices.len() - off as usize);
                coord_offsets.insert(coords_id, v);
                v
            }
        };
        let ints = |p: &Parameter| -> Vec<usize> {
            as_list(p)
                .iter()
                .filter_map(|x| if let Parameter::Integer(i) = x { usize::try_from(*i).ok() } else { None })
                .collect()
        };
        let pnindex = p.get(pn_at).map(ints).unwrap_or_default();
        // Indeks (od 1) w ścianie → indeks w liście współrzędnych (od 0).
        let resolve = |k: usize| -> Option<usize> {
            let i = if pnindex.is_empty() { k } else { *pnindex.get(k.checked_sub(1)?)? };
            i.checked_sub(1).filter(|i| *i < n_points)
        };
        let mut tris: Vec<[usize; 3]> = Vec::new();
        let lists = |at: usize| p.get(at).map(as_list).unwrap_or_default().iter().map(ints).collect::<Vec<_>>();
        if complex {
            for strip in lists(rest_at) {
                for i in 0..strip.len().saturating_sub(2) {
                    let (a, b, c) = (strip[i], strip[i + 1], strip[i + 2]);
                    tris.push(if i % 2 == 0 { [a, b, c] } else { [b, a, c] });
                }
            }
            for fan in lists(rest_at + 1) {
                for i in 1..fan.len().saturating_sub(1) {
                    tris.push([fan[0], fan[i], fan[i + 1]]);
                }
            }
        } else {
            tris.extend(lists(rest_at).into_iter().filter(|t| t.len() == 3).map(|t| [t[0], t[1], t[2]]));
        }
        let mut any = false;
        let finite = |i: usize| {
            let v = mesh.vertices[off as usize + i];
            v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
        };
        for t in tris {
            let (Some(a), Some(b), Some(c)) = (resolve(t[0]), resolve(t[1]), resolve(t[2])) else { continue };
            if a != b && b != c && a != c && finite(a) && finite(b) && finite(c) {
                mesh.triangles.push([a as u32 + off, b as u32 + off, c as u32 + off]);
                any = true;
            }
        }
        any
    }

    /// Powłoka bezpośrednio albo przez ORIENTED_*_SHELL.
    fn shell_id(&self, id: u64, table: &Table) -> Option<u64> {
        if table.shell.contains_key(&id) {
            return Some(id);
        }
        let name = self.simple_name(id)?;
        if name.starts_with("ORIENTED_") && name.ends_with("_SHELL") {
            let p = params(self.map.get(&id)?[0]);
            return p.get(2).and_then(as_ref).filter(|s| table.shell.contains_key(s));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_step_strings() {
        assert_eq!(decode_step_string("Cz\\X2\\0119015B0107\\X0\\"), "Część");
        assert_eq!(decode_step_string("plain"), "plain");
        assert_eq!(decode_step_string("a\\X\\E9b"), "aéb");
    }

    #[test]
    fn tolerant_statement_parsing() {
        let text = "ISO-10303-21;\nHEADER;\nFILE_NAME('C:\\\\x', /* c */ 'odd' header);\nENDSEC;\nDATA;\n\
                    #1=PRODUCT('a','Bob''s /* not a comment */ part','',());\n/* comment */#2=UNKNOWN_THING(@@@);\n\
                    #3=CARTESIAN_POINT('',(1.,2.,3.));\nENDSEC;\nEND-ISO-10303-21;\n";
        let ents = parse_entities(text).unwrap();
        let e = Entities::new(&ents);
        assert_eq!(e.map.len(), 2, "the unreadable entity is skipped");
        let name = params(e.record(1, "PRODUCT").unwrap())[1].clone();
        assert_eq!(as_str(&name).map(decode_step_string).as_deref(), Some("Bob's /* not a comment */ part"));
        assert_eq!(e.point(3), Some([1.0, 2.0, 3.0]));
        assert!(parse_entities("ISO-10303-21;\nDATA;\n#1=CARTESIAN_POINT('',(1.,2.,3.));").is_err(), "truncated");
    }

    #[test]
    fn cone_angle_in_degrees_becomes_radians() {
        let text = "DATA;\n#3=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n\
                    #4=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925),#3);\n\
                    #5=(CONVERSION_BASED_UNIT('DEGREE',#4)NAMED_UNIT(#6)PLANE_ANGLE_UNIT());\n\
                    #8=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n\
                    #10=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#8,#5))REPRESENTATION_CONTEXT('',''));\n\
                    #20=CONICAL_SURFACE('',#21,4.6,45.);\n\
                    #30=DEGENERATE_TOROIDAL_SURFACE('',#31,5.7,20.,.F.);\nENDSEC;";
        let mut ents = parse_entities(text).unwrap();
        normalize_entities(&mut ents);
        let e = Entities::new(&ents);
        let a = as_real(&params(e.record(20, "CONICAL_SURFACE").unwrap())[3]).unwrap();
        assert!((a - std::f64::consts::FRAC_PI_4).abs() < 1e-8, "{a}");
        assert_eq!(params(e.record(30, "TOROIDAL_SURFACE").unwrap()).len(), 4);
        assert_eq!(e.context_unit_mm(10), Some(1.0));
    }

    #[test]
    fn displacement_maps_origin_to_target() {
        let from = Affine::IDENTITY;
        let to = Affine { m: [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]], t: [10., 0., 0.] };
        let d = displacement(&from, &to);
        let p = d.apply([1., 0., 0.]);
        assert!((p[0] - 10.).abs() < 1e-12 && (p[1] - 1.).abs() < 1e-12);
        let back = d.inverse_rigid().apply(p);
        assert!((back[0] - 1.).abs() < 1e-12 && back[1].abs() < 1e-12);
    }
}
