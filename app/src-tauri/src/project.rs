// SPDX-License-Identifier: AGPL-3.0-or-later
//! Projekt jako 3MF: siatki obiektów w ich własnym układzie z transformacją w `<build>`
//! (czytelne dla PrusaSlicera, Orca i Bambu Studio) oraz `Metadata/slicer_project.json`
//! ze stanem aplikacji (presety, zmiany ustawień, położenie, obrót i skala obiektów).
//! Malowanie szwu i podpór jest zapisane przy trójkątach siatki w atrybutach PrusaSlicera
//! i Orca (`slic3rpe:custom_seam` / `paint_seam`, `slic3rpe:custom_supports` / `paint_supports`).

use crate::{AppState, CmdResult};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use tauri::State;

pub const PROJECT_FILE: &str = "Metadata/slicer_project.json";
const FORMAT: &str = "slicer-project";
const VERSION: u32 = 1;

/// Malowanie obiektu w postaci dla GUI: numery pomalowanych w całości trójkątów siatki
/// (rosnąco) oraz trójkąty podzielone pędzlem – numer i tekst `TriangleSelector` drzewa.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PaintSets {
    /// Szew wymuszony.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seam: Vec<u32>,
    /// Szew zablokowany (np. z pliku PrusaSlicera).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seam_block: Vec<u32>,
    /// Podpory wymuszone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enforce: Vec<u32>,
    /// Podpory zablokowane.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block: Vec<u32>,
    /// Szew na trójkątach podzielonych: (numer trójkąta, drzewo podziału).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seam_split: Vec<(u32, String)>,
    /// Podpory na trójkątach podzielonych: (numer trójkąta, drzewo podziału).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub support_split: Vec<(u32, String)>,
}

impl PaintSets {
    pub fn is_empty(&self) -> bool {
        self.seam.is_empty()
            && self.seam_block.is_empty()
            && self.enforce.is_empty()
            && self.block.is_empty()
            && self.seam_split.is_empty()
            && self.support_split.is_empty()
    }

    /// Stany trójkątów siatki o `triangles` trójkątach (numery spoza siatki są pomijane).
    pub fn to_facets(&self, triangles: usize) -> mesh::paint::FacetPaint {
        use mesh::paint::{BLOCKER, Channel, ENFORCER, FacetPaint, Tree};
        let mut f = FacetPaint::default();
        let put = |list: &mut Vec<u8>, ids: &[u32], state: u8| {
            for &i in ids.iter().filter(|&&i| (i as usize) < triangles) {
                FacetPaint::set(list, i as usize, state);
            }
        };
        put(&mut f.seam, &self.seam, ENFORCER);
        put(&mut f.seam, &self.seam_block, BLOCKER);
        put(&mut f.support, &self.enforce, ENFORCER);
        put(&mut f.support, &self.block, BLOCKER);
        for (ch, list) in [(Channel::Seam, &self.seam_split), (Channel::Support, &self.support_split)] {
            for (i, text) in list.iter().filter(|(i, _)| (*i as usize) < triangles) {
                if let Some(t) = Tree::parse(text) {
                    f.set_tree(ch, *i as usize, t);
                }
            }
        }
        f
    }

    pub fn from_facets(f: &mesh::paint::FacetPaint) -> PaintSets {
        use mesh::paint::{BLOCKER, ENFORCER};
        let ids = |list: &[u8], state: u8| -> Vec<u32> {
            list.iter().enumerate().filter(|&(_, &s)| s == state).map(|(i, _)| i as u32).collect()
        };
        PaintSets {
            seam: ids(&f.seam, ENFORCER),
            seam_block: ids(&f.seam, BLOCKER),
            enforce: ids(&f.support, ENFORCER),
            block: ids(&f.support, BLOCKER),
            seam_split: f
                .seam_split
                .iter()
                .filter(|(_, t)| t.has_paint())
                .map(|(&i, t)| (i as u32, t.encode()))
                .collect(),
            support_split: f
                .support_split
                .iter()
                .filter(|(_, t)| t.has_paint())
                .map(|(&i, t)| (i as u32, t.encode()))
                .collect(),
        }
    }
}

/// Położenie obiektu tak, jak trzyma je GUI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ObjectPlacement {
    pub x: f64,
    pub y: f64,
    pub rot: [f64; 3],
    pub scale: [f64; 3],
}

/// Zakres wysokości obiektu z innymi ustawieniami.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RangeSettings {
    pub from_z: f64,
    pub to_z: f64,
    #[serde(default)]
    pub changes: IndexMap<String, serde_json::Value>,
}

/// Położenie i własne ustawienia obiektu.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ObjectState {
    #[serde(flatten)]
    pub placement: ObjectPlacement,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub changes: IndexMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<RangeSettings>,
    /// Ręczny profil wysokości warstw `[z0, h0, z1, h1, …]` (z od dołu obiektu).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layer_profile: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectObject {
    pub name: String,
    #[serde(flatten)]
    pub state: ObjectState,
}

/// Ustawienia zapisane w projekcie.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSettings {
    pub printer: String,
    pub filament: String,
    pub process: String,
    /// Nazwy presetów (do komunikatu, gdy na tym komputerze ich nie ma).
    #[serde(default)]
    pub preset_names: IndexMap<String, String>,
    /// Niezapisane zmiany ustawień (klucz → wartość).
    #[serde(default)]
    pub changes: IndexMap<String, serde_json::Value>,
    /// Filamenty 2., 3.… (wydruk wielokolorowy).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_filaments: Vec<ExtraFilament>,
}

/// Kolejny filament płyty: preset i kolor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExtraFilament {
    pub preset: String,
    #[serde(default)]
    pub colour: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct ProjectJson {
    format: String,
    version: u32,
    #[serde(flatten)]
    settings: ProjectSettings,
    objects: Vec<ProjectObject>,
}

/// Obiekt do zapisu z GUI.
#[derive(Deserialize)]
pub struct SaveObject {
    id: u32,
    name: String,
    #[serde(flatten)]
    state: ObjectState,
    /// Macierz 4×4 kolumnami (jak `Matrix4.elements` w Three.js).
    matrix: [f64; 16],
    /// Malowanie szwu i podpór.
    #[serde(default)]
    paint: PaintSets,
}

/// Obiekt projektu do zapisu: nazwa, siatka, macierz GUI, stan i malowanie.
pub type ProjectMesh = (String, mesh::TriangleMesh, [f64; 16], ObjectState, mesh::paint::FacetPaint);

/// Macierz Three.js (kolumnami, wektor kolumnowy) → 12 liczb 3MF (wektor wierszowy).
fn to_3mf(e: &[f64; 16]) -> [f64; 12] {
    [e[0], e[1], e[2], e[4], e[5], e[6], e[8], e[9], e[10], e[12], e[13], e[14]]
}

/// Buduje archiwum projektu.
pub fn build_project(meshes: &[ProjectMesh], settings: &ProjectSettings) -> Result<Vec<u8>, String> {
    // Profile wysokości warstw poprawione przed zapisem (JSON projektu i pliki PrusaSlicera / Orca).
    let states: Vec<ObjectState> = meshes
        .iter()
        .map(|(_, _, _, state, _)| ObjectState {
            layer_profile: slicer::layer_profile::sanitize(&state.layer_profile),
            ..state.clone()
        })
        .collect();
    let items: Vec<mesh::threemf::BuildItem> = meshes
        .iter()
        .zip(&states)
        .map(|((name, m, mat, _, paint), state)| mesh::threemf::BuildItem {
            name: name.clone(),
            mesh: m.clone(),
            transform: to_3mf(mat),
            paint: paint.clone(),
            layer_profile: state.layer_profile.clone(),
        })
        .collect();
    let json = ProjectJson {
        format: FORMAT.into(),
        version: VERSION,
        settings: settings.clone(),
        objects: meshes
            .iter()
            .zip(states)
            .map(|((name, _, _, _, _), state)| ProjectObject { name: name.clone(), state })
            .collect(),
    };
    let mut extra = vec![(PROJECT_FILE.to_string(), serde_json::to_vec_pretty(&json).map_err(|e| e.to_string())?)];
    // Miniatura płyty (podgląd w eksploratorze plików i w innych slicerach).
    let mut plate = mesh::TriangleMesh::default();
    for it in &items {
        let base = plate.vertices.len() as u32;
        plate.vertices.extend(it.mesh.vertices.iter().map(|v| {
            let m = &it.transform;
            core_geom::Vec3::new(
                v.x * m[0] + v.y * m[3] + v.z * m[6] + m[9],
                v.x * m[1] + v.y * m[4] + v.z * m[7] + m[10],
                v.x * m[2] + v.y * m[5] + v.z * m[8] + m[11],
            )
        }));
        plate.triangles.extend(it.mesh.triangles.iter().map(|t| t.map(|i| i + base)));
    }
    if !plate.triangles.is_empty() {
        let img = gcode::thumbnail::render(&plate, 256, 256, [0xE8, 0x8A, 0x2E]);
        extra.push(("Metadata/thumbnail.png".into(), gcode::thumbnail::encode_png(&img)));
    }
    mesh::threemf::write(&items, &extra)
}

/// Odczytuje metadane projektu, jeśli plik pochodzi z tej aplikacji i pasuje do obiektów.
pub fn read_project(archive: &mesh::threemf::Archive) -> Result<Option<(ProjectSettings, Vec<ProjectObject>)>, String> {
    let Some(raw) = archive.extra.get(PROJECT_FILE) else {
        return Ok(None);
    };
    let json: ProjectJson = serde_json::from_slice(raw)
        .map_err(|e| i18n::tr!("corrupted project metadata ({file}): {err}", file = PROJECT_FILE, err = e))?;
    if json.format != FORMAT {
        return Ok(None);
    }
    if json.version > VERSION {
        return Err(i18n::tr!(
            "the project was saved by a newer version of the program (format {version}, supported {supported}) – update the program",
            version = json.version,
            supported = VERSION
        ));
    }
    if json.objects.len() != archive.items.len() {
        // Plik zmieniony innym programem – geometria jest ważniejsza niż nasze metadane.
        return Ok(None);
    }
    Ok(Some((json.settings, json.objects)))
}

#[tauri::command]
pub fn save_project(
    state: State<AppState>,
    path: String,
    settings: ProjectSettings,
    objects: Vec<SaveObject>,
) -> CmdResult<()> {
    if objects.is_empty() {
        return Err(i18n::tr!("the plate is empty – nothing to save"));
    }
    let mut settings = settings;
    {
        let lib = state.library.read().map_err(|e| e.to_string())?;
        for id in [&settings.printer, &settings.filament, &settings.process] {
            if let Some(p) = lib.get(id) {
                settings.preset_names.insert(id.clone(), p.file.name.clone());
            }
        }
    }
    let meshes = {
        let store = state.objects.lock().map_err(|e| e.to_string())?;
        objects
            .into_iter()
            .map(|o| {
                let m = store.meshes.get(&o.id).cloned().ok_or_else(|| i18n::tr!("no object {id}", id = o.id))?;
                let paint = o.paint.to_facets(m.triangles.len());
                Ok((o.name, m, o.matrix, o.state, paint))
            })
            .collect::<CmdResult<Vec<_>>>()?
    };
    let bytes = build_project(&meshes, &settings)?;
    // Zapis przez plik tymczasowy – przerwany zapis nie niszczy poprzedniej wersji projektu.
    let tmp = format!("{path}.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("{path}: {e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{path}: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> mesh::TriangleMesh {
        let v = core_geom::Vec3::new;
        mesh::TriangleMesh::from_triangle_soup(vec![
            [v(0., 0., 0.), v(0., 10., 0.), v(10., 0., 0.)],
            [v(0., 0., 0.), v(10., 0., 0.), v(0., 0., 10.)],
            [v(10., 0., 0.), v(0., 10., 0.), v(0., 0., 10.)],
            [v(0., 0., 0.), v(0., 0., 10.), v(0., 10., 0.)],
        ])
    }

    #[test]
    fn project_roundtrip_keeps_settings_and_placement() {
        let mut changes = IndexMap::new();
        changes.insert("sparse_infill_density".to_string(), serde_json::json!(35));
        let settings = ProjectSettings {
            printer: "creality.k1.0.4".into(),
            filament: "generic.filament.pla".into(),
            process: "generic.process.0.20.0.4".into(),
            preset_names: IndexMap::new(),
            changes,
            extra_filaments: vec![ExtraFilament { preset: "generic.filament.petg".into(), colour: "#E53935".into() }],
        };
        let pl = ObjectPlacement { x: 120.0, y: 80.0, rot: [0.0, 0.0, 45.0], scale: [1.0, 1.0, 2.0] };
        let mut mat = [0.0; 16];
        mat[0] = 1.0;
        mat[5] = 1.0;
        mat[10] = 2.0;
        mat[15] = 1.0;
        mat[12] = 120.0;
        mat[13] = 80.0;
        let mut obj_changes = IndexMap::new();
        obj_changes.insert("wall_loops".to_string(), serde_json::json!(5));
        let state = ObjectState {
            placement: pl.clone(),
            changes: obj_changes,
            ranges: vec![RangeSettings { from_z: 2.0, to_z: 4.0, changes: IndexMap::new() }],
            layer_profile: vec![0.0, 0.2, 4.0, 0.12, 10.0, 0.2],
        };
        let paint = PaintSets {
            seam: vec![1],
            enforce: vec![0, 2],
            block: vec![3],
            seam_split: vec![(2, "84403".into())],
            ..Default::default()
        };
        let bytes =
            build_project(&[("kostka".into(), cube(), mat, state.clone(), paint.to_facets(4))], &settings).unwrap();
        let archive = mesh::threemf::read(&bytes).unwrap();
        assert!(archive.extra.contains_key("Metadata/thumbnail.png"));
        let (s, objs) = read_project(&archive).unwrap().unwrap();
        assert_eq!(s.printer, "creality.k1.0.4");
        assert_eq!(s.changes["sparse_infill_density"], serde_json::json!(35));
        assert_eq!(s.extra_filaments[0].preset, "generic.filament.petg");
        assert_eq!(s.extra_filaments[0].colour, "#E53935");
        assert_eq!(objs[0].state, state);
        assert_eq!(objs[0].name, "kostka");
        // Profil wysokości warstw także dla PrusaSlicera / Orca.
        assert_eq!(archive.items[0].layer_profile, state.layer_profile);
        assert!(archive.extra.contains_key(mesh::threemf::PRUSA_LAYER_PROFILE));
        assert!(archive.extra.contains_key(mesh::threemf::ORCA_LAYER_PROFILE));
        // Malowanie wraca na te same trójkąty.
        assert_eq!(PaintSets::from_facets(&archive.items[0].paint), paint);
        assert_eq!(archive.items[0].transform[9], 120.0);
        assert_eq!(archive.items[0].transform[8], 2.0);
        // Inny program widzi obiekt na stole w tym samym miejscu.
        let flat = mesh::threemf::parse(&bytes).unwrap();
        assert!(flat[0].1.bounding_box().unwrap().min.x >= 119.0);
    }

    /// Błędny profil (nieposortowany, ujemne wysokości, NaN) poprawiony przed zapisem:
    /// w JSON projektu i w plikach profili PrusaSlicera / Orca.
    #[test]
    fn project_save_sanitizes_layer_profile() {
        let settings = ProjectSettings {
            printer: "p".into(),
            filament: "f".into(),
            process: "q".into(),
            preset_names: IndexMap::new(),
            changes: IndexMap::new(),
            extra_filaments: Vec::new(),
        };
        let state = ObjectState {
            placement: ObjectPlacement { x: 0.0, y: 0.0, rot: [0.0; 3], scale: [1.0; 3] },
            changes: IndexMap::new(),
            ranges: Vec::new(),
            layer_profile: vec![8.0, 0.1, 0.0, 0.2, 4.0, -0.3, f64::NAN, 0.1, 9.0],
        };
        let mut mat = [0.0; 16];
        mat[0] = 1.0;
        mat[5] = 1.0;
        mat[10] = 1.0;
        mat[15] = 1.0;
        let bytes = build_project(&[("k".into(), cube(), mat, state, Default::default())], &settings).unwrap();
        let archive = mesh::threemf::read(&bytes).unwrap();
        let clean = vec![0.0, 0.2, 8.0, 0.1];
        assert_eq!(archive.items[0].layer_profile, clean);
        let (_, objs) = read_project(&archive).unwrap().unwrap();
        assert_eq!(objs[0].state.layer_profile, clean);
    }
}
