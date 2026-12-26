// SPDX-License-Identifier: AGPL-3.0-or-later
//! Projekt jako 3MF: siatki obiektów w ich własnym układzie z transformacją w `<build>`
//! (czytelne dla PrusaSlicera, Orca i Bambu Studio) oraz `Metadata/slicer_project.json`
//! ze stanem aplikacji (presety, zmiany ustawień, położenie, obrót i skala obiektów).
//! Malowanie szwu i podpór jest zapisane przy trójkątach siatki w atrybutach PrusaSlicera
//! i Orca (`slic3rpe:custom_seam` / `paint_seam`, `slic3rpe:custom_supports` / `paint_supports`),
//! kolory – `slic3rpe:mmu_segmentation` / `paint_color`.
//!
//! Płyty: każdy obiekt należy do jednej płyty (`plate`, od 0), położenie w JSON jest względem
//! stołu tej płyty. W `<build>` obiekty stoją jak w Orca / Bambu Studio – płyty w siatce
//! (`plate_origin`), a `Metadata/model_settings.config` przypisuje je do płyt.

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
    /// Kolory (filamenty): (numer trójkąta, drzewo `TriangleSelector` ze stanami = numer filamentu).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub color: Vec<(u32, String)>,
}

impl PaintSets {
    pub fn is_empty(&self) -> bool {
        self.seam.is_empty()
            && self.seam_block.is_empty()
            && self.enforce.is_empty()
            && self.block.is_empty()
            && self.seam_split.is_empty()
            && self.support_split.is_empty()
            && self.color.is_empty()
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
        for (i, text) in self.color.iter().filter(|(i, _)| (*i as usize) < triangles) {
            if let Some(t) = Tree::parse_color(text) {
                f.set_tree(Channel::Color, *i as usize, t);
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
            color: (0..f.color.len().max(f.color_split.keys().next_back().map_or(0, |&k| k + 1)))
                .filter_map(|i| f.tree(mesh::paint::Channel::Color, i).map(|t| (i as u32, t.encode())))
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plyline_one: bool,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub changes: IndexMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<RangeSettings>,
    /// Ręczny profil wysokości warstw `[z0, h0, z1, h1, …]` (z od dołu obiektu).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layer_profile: Vec<f64>,
    /// Płyta obiektu (od 0); położenie `x`, `y` jest względem stołu tej płyty.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub plate: u32,
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

/// Płyta projektu (kolejność = numer płyty).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProjectPlate {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Zablokowana: „Rozmieść wszystko” jej nie zmienia.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// Położenie płyty w widoku (przesunięcie stołu w `<build>`); tylko przy zapisie z GUI.
    #[serde(default, skip_serializing)]
    pub origin: [f64; 2],
}

/// Odstęp między płytami w Orca / Bambu Studio (`LOGICAL_PART_PLATE_GAP`): 1/5 wymiaru stołu.
pub const PLATE_GAP: f64 = 0.2;

/// Liczba kolumn siatki płyt (`compute_colum_count` w Orca): ⌈√n⌉.
pub fn plate_columns(count: usize) -> usize {
    let mut c = (count as f64).sqrt().round() as usize;
    if c * c < count {
        c += 1;
    }
    c.max(1)
}

/// Przesunięcie płyty `index` z `count` płyt o stole `w` × `d` mm, jak `compute_shape_position`
/// w Orca: kolumny w prawo, rzędy w stronę −Y, odstęp 1/5 wymiaru stołu.
pub fn plate_origin(index: usize, count: usize, w: f64, d: f64) -> [f64; 2] {
    let cols = plate_columns(count.max(index + 1));
    let (row, col) = (index / cols, index % cols);
    [col as f64 * w * (1.0 + PLATE_GAP), -(row as f64) * d * (1.0 + PLATE_GAP)]
}

/// Wymiary stołu z `Metadata/project_settings.config` projektu Orca / Bambu Studio
/// (`printable_area`: punkty `"XxY"`), potrzebne do położenia płyt.
pub fn orca_plate_size(archive: &mesh::threemf::Archive) -> Option<(f64, f64)> {
    let raw = archive.extra.get("Metadata/project_settings.config")?;
    let json: serde_json::Value = serde_json::from_slice(raw).ok()?;
    let pts: Vec<(f64, f64)> = json
        .get("printable_area")?
        .as_array()?
        .iter()
        .filter_map(|p| {
            let (x, y) = p.as_str()?.split_once('x')?;
            Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
        })
        .collect();
    let (min_x, max_x) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.0), b.max(p.0)));
    let (min_y, max_y) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
    let (w, d) = (max_x - min_x, max_y - min_y);
    (w.is_finite() && d.is_finite() && w > 0.0 && d > 0.0).then_some((w, d))
}

/// Stół przyjmowany, gdy projekt Orca nie podaje `printable_area` (Bambu Lab X1 / P1).
const DEFAULT_PLATE: (f64, f64) = (256.0, 256.0);

/// Położenie obiektów obcego projektu z płytami (Orca / Bambu Studio): płyta i środek obrysu
/// XY względem stołu tej płyty. `None` dla pliku bez płyt (np. PrusaSlicer).
pub fn plated_states(archive: &mesh::threemf::Archive) -> Vec<Option<ObjectState>> {
    if archive.plates.is_empty() {
        return vec![None; archive.items.len()];
    }
    let (w, d) = orca_plate_size(archive).unwrap_or(DEFAULT_PLATE);
    let count = archive.plates.len();
    archive
        .items
        .iter()
        .map(|it| {
            let plate = it.plate.unwrap_or(0);
            let bb = it.placed_mesh().bounding_box()?;
            let [ox, oy] = plate_origin(plate as usize, count, w, d);
            Some(ObjectState {
                plyline_one: false,
                placement: ObjectPlacement {
                    x: (bb.min.x + bb.max.x) / 2.0 - ox,
                    y: (bb.min.y + bb.max.y) / 2.0 - oy,
                    rot: [0.0; 3],
                    scale: [1.0; 3],
                },
                changes: IndexMap::new(),
                ranges: Vec::new(),
                layer_profile: Vec::new(),
                plate,
            })
        })
        .collect()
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
    /// Płyty projektu (puste = jedna płyta, jak w projektach sprzed płyt).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plates: Vec<ProjectPlate>,
    /// Akcje z suwaka warstw (pauza, zmiana koloru…) każdej płyty (indeks = numer płyty).
    /// W 3MF także w plikach PrusaSlicera (pierwsza płyta) i Orca / Bambu Studio.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layer_actions: Vec<Vec<slicer::LayerAction>>,
}

impl ProjectSettings {
    /// Kolory filamentów projektu (pierwszy ze zmian ustawień, jeśli jest).
    fn filament_colors(&self) -> Vec<String> {
        let first = self.changes.get("filament_colour").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        std::iter::once(first).chain(self.extra_filaments.iter().map(|e| e.colour.clone())).collect()
    }
}

/// Najwięcej płyt (`MAX_PLATE_COUNT` w Orca, `MAX_PLATES` w GUI) – akcje płyt o wyższym numerze
/// z obcego pliku są pomijane.
pub const MAX_PLATES: usize = 36;

/// Akcje z suwaka warstw z obcego 3MF (indeks = płyta pliku): plik Orca / Bambu Studio
/// z płytami, a bez niego – plik PrusaSlicera (płyta 0). Drugi element – ostrzeżenia: płyty
/// spoza zakresu i akcje z własnym G-code (wstawiany do wydruku bez zmian – widoczne przy imporcie).
pub fn layer_actions_3mf(archive: &mesh::threemf::Archive) -> (Vec<Vec<slicer::LayerAction>>, Vec<String>) {
    use mesh::custom_gcode as cg;
    let text = |path: &str| archive.extra.get(path).map(|b| String::from_utf8_lossy(b).into_owned());
    let mut out: Vec<Vec<slicer::LayerAction>> = Vec::new();
    let mut warnings = Vec::new();
    if let Some(plates) = text(cg::ORCA_FILE).and_then(|t| cg::parse_orca(&t)) {
        let mut skipped = 0;
        for (plate, g) in plates {
            if plate >= MAX_PLATES {
                skipped += 1;
                continue;
            }
            if out.len() <= plate {
                out.resize(plate + 1, Vec::new());
            }
            out[plate] = slicer::layer_actions::from_3mf(&g);
        }
        if skipped > 0 {
            warnings.push(i18n::trn!(
                skipped,
                "layer slider actions of {n} plate beyond plate {max} were skipped|layer slider actions of {n} plates beyond plate {max} were skipped",
                max = MAX_PLATES
            ));
        }
    } else if let Some(g) = text(cg::PRUSA_FILE).and_then(|t| cg::parse_prusa(&t)) {
        out.push(slicer::layer_actions::from_3mf(&g));
    }
    while out.last().is_some_and(Vec::is_empty) {
        out.pop();
    }
    let custom: Vec<String> = out
        .iter()
        .flatten()
        .filter_map(|a| match &a.kind {
            slicer::ActionKind::Custom { gcode } => {
                let line: String =
                    gcode.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().chars().take(60).collect();
                Some(format!("Z {} mm: {line}", a.z))
            }
            _ => None,
        })
        .collect();
    if !custom.is_empty() {
        warnings.push(i18n::trn!(
            custom.len(),
            "the file adds {n} custom G-code on the layer slider – check it before printing: {list}|the file adds {n} custom G-codes on the layer slider – check them before printing: {list}",
            list = custom.join("; ")
        ));
    }
    (out, warnings)
}

/// Czy obiekty płyty drukują kilkoma filamentami: malowanie kolorów albo filament obiektu,
/// zakresu lub linii obiektu w ustawieniach (tryb zapisu akcji dla PrusaSlicera / Orca).
fn multi_material_objects(meshes: &[ProjectMesh], states: &[ObjectState], plate: usize) -> bool {
    let sets_filament = |c: &IndexMap<String, serde_json::Value>| {
        c.keys().any(|k| k == "extruder" || (k.ends_with("_filament") && !k.starts_with("support")))
    };
    for ((_, _, _, _, paint), st) in meshes.iter().zip(states) {
        if st.plate as usize != plate {
            continue;
        }
        if paint.has_color() || sets_filament(&st.changes) || st.ranges.iter().any(|r| sets_filament(&r.changes)) {
            return true;
        }
    }
    false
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

/// Buduje archiwum projektu z kolorami filamentów (z presetów; puste – kolor ze zmian ustawień).
pub fn build_project_with_colors(
    meshes: &[ProjectMesh],
    settings: &ProjectSettings,
    preset_colors: &[String],
) -> Result<Vec<u8>, String> {
    // Profile wysokości warstw poprawione przed zapisem (JSON projektu i pliki PrusaSlicera / Orca).
    let states: Vec<ObjectState> = meshes
        .iter()
        .map(|(_, _, _, state, _)| ObjectState {
            layer_profile: slicer::layer_profile::sanitize(&state.layer_profile),
            ..state.clone()
        })
        .collect();
    // Kilka płyt: obiekty w <build> przesunięte o położenie płyty (jak w Orca) i przypisane do płyt.
    let plated = settings.plates.len() > 1 || states.iter().any(|s| s.plate > 0);
    let items: Vec<mesh::threemf::BuildItem> = meshes
        .iter()
        .zip(&states)
        .map(|((name, m, mat, _, paint), state)| {
            let mut transform = to_3mf(mat);
            if plated {
                let [ox, oy] = settings.plates.get(state.plate as usize).map(|p| p.origin).unwrap_or_default();
                transform[9] += ox;
                transform[10] += oy;
            }
            mesh::threemf::BuildItem {
                name: name.clone(),
                mesh: m.clone(),
                transform,
                paint: paint.clone(),
                layer_profile: state.layer_profile.clone(),
                plate: plated.then_some(state.plate),
            }
        })
        .collect();
    let json = ProjectJson {
        format: FORMAT.into(),
        version: VERSION,
        settings: settings.clone(),
        objects: meshes
            .iter()
            .zip(states.iter().cloned())
            .map(|((name, _, _, _, _), state)| ProjectObject { name: name.clone(), state })
            .collect(),
    };
    let mut extra = vec![(PROJECT_FILE.to_string(), serde_json::to_vec_pretty(&json).map_err(|e| e.to_string())?)];
    // Akcje z suwaka warstw także dla PrusaSlicera (bez płyt – pierwsza płyta) i Orca / Bambu Studio.
    {
        use mesh::custom_gcode as cg;
        // Kolor ze zmian ustawień projektu, a bez niego – z presetu filamentu.
        let colors: Vec<String> = settings
            .filament_colors()
            .into_iter()
            .enumerate()
            .map(|(i, c)| {
                let c = slicer::layer_actions::valid_color(&c);
                if c.is_empty() {
                    slicer::layer_actions::valid_color(preset_colors.get(i).map_or("", |s| s))
                } else {
                    c
                }
            })
            .collect();
        let per_plate: Vec<(usize, cg::PlateGcodes)> = settings
            .layer_actions
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let multi = multi_material_objects(meshes, &states, i);
                (i, slicer::layer_actions::to_3mf(&slicer::layer_actions::sorted(a.clone()), &colors, multi))
            })
            .collect();
        let orca = cg::format_orca(&per_plate);
        if !orca.is_empty() {
            extra.push((cg::ORCA_FILE.to_string(), orca.into_bytes()));
        }
        if let Some((_, first)) = per_plate.first() {
            let prusa = cg::format_prusa(first);
            if !prusa.is_empty() {
                extra.push((cg::PRUSA_FILE.to_string(), prusa.into_bytes()));
            }
        }
    }
    // Miniatura pierwszej płyty z obiektami (podgląd w eksploratorze plików i w innych slicerach).
    let mut plate = mesh::TriangleMesh::default();
    let first = states.iter().map(|s| s.plate).min().unwrap_or(0);
    for ((_, m, mat, _, _), state) in meshes.iter().zip(&states) {
        if state.plate != first {
            continue;
        }
        let base = plate.vertices.len() as u32;
        let tr = to_3mf(mat);
        plate.vertices.extend(m.vertices.iter().map(|v| {
            let m = &tr;
            core_geom::Vec3::new(
                v.x * m[0] + v.y * m[3] + v.z * m[6] + m[9],
                v.x * m[1] + v.y * m[4] + v.z * m[7] + m[10],
                v.x * m[2] + v.y * m[5] + v.z * m[8] + m[11],
            )
        }));
        plate.triangles.extend(m.triangles.iter().map(|t| t.map(|i| i + base)));
    }
    if !plate.triangles.is_empty() {
        let img = gcode::thumbnail::render(&plate, 256, 256, [0xE8, 0x8A, 0x2E]);
        extra.push(("Metadata/thumbnail.png".into(), gcode::thumbnail::encode_png(&img)));
    }
    let plates: Vec<mesh::threemf::PlateMeta> = if plated {
        let count = settings.plates.len().max(states.iter().map(|s| s.plate as usize + 1).max().unwrap_or(1));
        (0..count)
            .map(|i| {
                let p = settings.plates.get(i).cloned().unwrap_or_default();
                mesh::threemf::PlateMeta { name: p.name, locked: p.locked }
            })
            .collect()
    } else {
        Vec::new()
    };
    mesh::threemf::write_with_plates(&items, &plates, &extra)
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
    let preset_colors: Vec<String> = {
        let lib = state.library.read().map_err(|e| e.to_string())?;
        for id in [&settings.printer, &settings.filament, &settings.process] {
            if let Some(p) = lib.get(id) {
                settings.preset_names.insert(id.clone(), p.file.name.clone());
            }
        }
        // Kolory filamentów z presetów (zapis akcji z suwaka warstw dla PrusaSlicera / Orca).
        let fils: Vec<&str> = std::iter::once(settings.filament.as_str())
            .chain(settings.extra_filaments.iter().map(|e| e.preset.as_str()))
            .collect();
        let sel = config::Selection::new(&settings.printer, &fils, Some(&settings.process));
        match config::resolve(&lib, config::Schema::builtin(), &sel) {
            Ok(cfg) => (0..fils.len())
                .map(|i| {
                    cfg.get_for("filament_colour", i)
                        .and_then(|r| r.value.as_str().map(str::to_string))
                        .unwrap_or_default()
                })
                .collect(),
            Err(_) => Vec::new(),
        }
    };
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
    let bytes = build_project_with_colors(&meshes, &settings, &preset_colors)?;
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

    /// Buduje archiwum projektu (kolory filamentów tylko ze zmian ustawień).
    fn build_project(meshes: &[ProjectMesh], settings: &ProjectSettings) -> Result<Vec<u8>, String> {
        build_project_with_colors(meshes, settings, &settings.filament_colors())
    }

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
            plates: Vec::new(),
            layer_actions: Vec::new(),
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
            plyline_one: false,
            placement: pl.clone(),
            changes: obj_changes,
            ranges: vec![RangeSettings { from_z: 2.0, to_z: 4.0, changes: IndexMap::new() }],
            layer_profile: vec![0.0, 0.2, 4.0, 0.12, 10.0, 0.2],
            plate: 0,
        };
        let paint = PaintSets {
            seam: vec![1],
            enforce: vec![0, 2],
            block: vec![3],
            seam_split: vec![(2, "84403".into())],
            color: vec![(0, "1C".into()), (3, "84403".into())],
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
            plates: Vec::new(),
            layer_actions: Vec::new(),
        };
        let state = ObjectState {
            plyline_one: false,
            placement: ObjectPlacement { x: 0.0, y: 0.0, rot: [0.0; 3], scale: [1.0; 3] },
            changes: IndexMap::new(),
            ranges: Vec::new(),
            layer_profile: vec![8.0, 0.1, 0.0, 0.2, 4.0, -0.3, f64::NAN, 0.1, 9.0],
            plate: 0,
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

    fn settings_with(plates: Vec<ProjectPlate>) -> ProjectSettings {
        ProjectSettings {
            printer: "p".into(),
            filament: "f".into(),
            process: "q".into(),
            preset_names: IndexMap::new(),
            changes: IndexMap::new(),
            extra_filaments: Vec::new(),
            plates,
            layer_actions: Vec::new(),
        }
    }

    #[test]
    fn foreign_layer_actions_are_capped_and_custom_gcode_is_reported() {
        let xml = r##"<custom_gcodes_per_layer>
<plate><plate_info id="99999999999"/><layer top_z="1" type="1" extruder="1" color="" extra=""/></plate>
<plate><plate_info id="2"/><layer top_z="2" type="4" extruder="1" color="" extra="M104 S0&#10;G4"/></plate>
</custom_gcodes_per_layer>"##;
        let archive = mesh::threemf::Archive {
            items: Vec::new(),
            plates: Vec::new(),
            extra: [(mesh::custom_gcode::ORCA_FILE.to_string(), xml.as_bytes().to_vec())].into_iter().collect(),
        };
        let (actions, warnings) = layer_actions_3mf(&archive);
        assert_eq!(actions.len(), 2);
        assert!(actions[0].is_empty());
        assert_eq!(actions[1][0].kind, slicer::ActionKind::Custom { gcode: "M104 S0\nG4".into() });
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings[1].contains("M104 S0") && !warnings[1].contains("G4"), "{warnings:?}");
    }

    #[test]
    fn layer_actions_roundtrip_through_project_and_other_slicers_files() {
        use slicer::{ActionKind, LayerAction};
        let mut settings = settings_with(vec![ProjectPlate::default(), ProjectPlate::default()]);
        settings.extra_filaments = vec![ExtraFilament { preset: "x".into(), colour: "#0000FF".into() }];
        let first = vec![
            LayerAction { z: 1.2, kind: ActionKind::ColorChange { extruder: 0, color: "#FF0000".into() } },
            LayerAction { z: 0.6, kind: ActionKind::Pause { message: "Magnets".into() } },
        ];
        let second = vec![LayerAction { z: 3.0, kind: ActionKind::ToolChange { extruder: 1 } }];
        settings.layer_actions = vec![first.clone(), second.clone()];
        let (m0, s0) = at(50.0, 50.0, 0);
        let (m1, s1) = at(50.0, 50.0, 1);
        let bytes = build_project(
            &[("a".into(), cube(), m0, s0, Default::default()), ("b".into(), cube(), m1, s1, Default::default())],
            &settings,
        )
        .unwrap();
        let archive = mesh::threemf::read(&bytes).unwrap();
        // Projekt tej aplikacji: akcje z JSON.
        let (back, _) = read_project(&archive).unwrap().unwrap();
        assert_eq!(back.layer_actions, vec![first.clone(), second.clone()]);
        // Pliki dla Orca (obie płyty, posortowane) i PrusaSlicera (pierwsza płyta).
        let sorted = slicer::layer_actions::sorted(first);
        assert_eq!(layer_actions_3mf(&archive).0, vec![sorted.clone(), second]);
        let prusa = String::from_utf8(archive.extra[mesh::custom_gcode::PRUSA_FILE].clone()).unwrap();
        let g = mesh::custom_gcode::parse_prusa(&prusa).unwrap();
        // Dwa filamenty, obiekty jednym – przełączenia filamentu ważne w PrusaSlicerze.
        assert_eq!(g.mode, mesh::custom_gcode::Mode::MultiAsSingle);
        assert_eq!(slicer::layer_actions::from_3mf(&g), sorted);
        // Sam plik PrusaSlicera (bez pliku Orca) – płyta 0.
        let mut only_prusa = archive;
        only_prusa.extra.remove(mesh::custom_gcode::ORCA_FILE);
        assert_eq!(layer_actions_3mf(&only_prusa).0, vec![sorted]);
        // Bez akcji – bez plików.
        let bytes = build_project(
            &[("a".into(), cube(), m0, at(1.0, 1.0, 0).1, Default::default())],
            &settings_with(Vec::new()),
        )
        .unwrap();
        let archive = mesh::threemf::read(&bytes).unwrap();
        assert!(!archive.extra.contains_key(mesh::custom_gcode::ORCA_FILE));
        assert!(!archive.extra.contains_key(mesh::custom_gcode::PRUSA_FILE));
    }

    fn at(x: f64, y: f64, plate: u32) -> ([f64; 16], ObjectState) {
        let mut mat = [0.0; 16];
        mat[0] = 1.0;
        mat[5] = 1.0;
        mat[10] = 1.0;
        mat[15] = 1.0;
        mat[12] = x;
        mat[13] = y;
        let state = ObjectState {
            plyline_one: false,
            placement: ObjectPlacement { x, y, rot: [0.0; 3], scale: [1.0; 3] },
            changes: IndexMap::new(),
            ranges: Vec::new(),
            layer_profile: Vec::new(),
            plate,
        };
        (mat, state)
    }

    #[test]
    fn plyline_one_project_keeps_wizard_and_pa() {
        use slicer::calib::{CalibKind, CalibRequest, generate};
        let c = generate(&CalibRequest { kind: CalibKind::PlylineOne, start: 0., end: 0., step: 0. }).unwrap();
        let o = c.objects.into_iter().next().unwrap();
        let (mat, mut state) = at(110., 110., 0);
        state.plyline_one = true;
        state.changes = o.changes.into_iter().collect();
        state.ranges = o
            .ranges
            .into_iter()
            .map(|r| RangeSettings { from_z: r.from_z, to_z: r.to_z, changes: r.changes.into_iter().collect() })
            .collect();
        let paint = PaintSets::from_facets(&o.paint);
        assert!(!paint.seam_split.is_empty());
        let facets = paint.to_facets(o.mesh.triangles.len());
        let bytes = build_project(&[(o.name, o.mesh, mat, state.clone(), facets)], &settings_with(vec![])).unwrap();
        let archive = mesh::threemf::read(&bytes).unwrap();
        assert_eq!(archive.items[0].paint, o.paint);
        let (_, objects) = read_project(&archive).unwrap().unwrap();
        assert_eq!(objects[0].state, state);
        assert_eq!(state.ranges.len(), 11);
        assert_eq!(state.changes["layer_height"], 0.2);
    }

    #[test]
    fn plate_grid_matches_orca() {
        assert_eq!((1..=10).map(plate_columns).collect::<Vec<_>>(), vec![1, 2, 2, 2, 3, 3, 3, 3, 3, 4]);
        assert_eq!(plate_origin(0, 1, 256.0, 256.0), [0.0, 0.0]);
        // Dwie płyty obok siebie, trzecia w drugim rzędzie (w stronę −Y), odstęp 1/5 stołu.
        let [x, y] = plate_origin(1, 3, 250.0, 200.0);
        assert!((x - 300.0).abs() < 1e-9 && y == 0.0);
        let [x, y] = plate_origin(2, 3, 250.0, 200.0);
        assert!(x == 0.0 && (y + 240.0).abs() < 1e-9);
    }

    /// Projekt z płytami: płyty i przypisanie obiektów wracają w JSON, położenie jest względem
    /// płyty, a w <build> i `model_settings.config` obiekty stoją na płytach jak w Orca.
    #[test]
    fn project_roundtrip_keeps_plates() {
        let plates = vec![
            ProjectPlate { name: String::new(), locked: false, origin: [0.0, 0.0] },
            ProjectPlate { name: "Spare parts".into(), locked: true, origin: [300.0, 0.0] },
            ProjectPlate { name: String::new(), locked: false, origin: [0.0, -240.0] },
        ];
        let (m1, s1) = at(100.0, 80.0, 0);
        let (m2, s2) = at(50.0, 60.0, 1);
        let (m3, s3) = at(120.0, 100.0, 2);
        let meshes = vec![
            ("a".to_string(), cube(), m1, s1.clone(), Default::default()),
            ("b".to_string(), cube(), m2, s2.clone(), Default::default()),
            ("c".to_string(), cube(), m3, s3.clone(), Default::default()),
        ];
        let bytes = build_project(&meshes, &settings_with(plates.clone())).unwrap();
        let archive = mesh::threemf::read(&bytes).unwrap();
        let (s, objs) = read_project(&archive).unwrap().unwrap();
        assert_eq!(s.plates.len(), 3);
        assert_eq!(s.plates[1].name, "Spare parts");
        assert!(s.plates[1].locked);
        // Położenie płyty w widoku nie trafia do JSON.
        assert_eq!(s.plates[1].origin, [0.0, 0.0]);
        assert_eq!(objs.iter().map(|o| o.state.clone()).collect::<Vec<_>>(), vec![s1, s2, s3]);
        // Orca / Bambu Studio: płyty i obiekty przesunięte o położenie płyty.
        assert_eq!(archive.plates.len(), 3);
        assert_eq!(archive.plates[1].name, "Spare parts");
        assert_eq!(archive.items.iter().map(|it| it.plate).collect::<Vec<_>>(), vec![Some(0), Some(1), Some(2)]);
        assert_eq!(archive.items[1].transform[9], 350.0);
        assert_eq!(archive.items[2].transform[10], -140.0);
        // Ten sam plik czytany jak obcy projekt Orca daje te same płyty i położenia.
        let foreign = plated_states(&archive);
        assert_eq!(foreign[1].as_ref().map(|s| s.plate), Some(1));
    }

    /// Projekt z jedną płytą (także sprzed płyt) zapisuje się jak dotąd – bez pliku płyt Orca.
    #[test]
    fn single_plate_project_has_no_orca_plates() {
        let (m, st) = at(100.0, 80.0, 0);
        let bytes =
            build_project(&[("a".into(), cube(), m, st, Default::default())], &settings_with(Vec::new())).unwrap();
        let archive = mesh::threemf::read(&bytes).unwrap();
        assert!(!archive.extra.contains_key(mesh::threemf::ORCA_MODEL_SETTINGS));
        let raw = String::from_utf8_lossy(&archive.extra[PROJECT_FILE]).to_string();
        assert!(!raw.contains("plate"), "{raw}");
        let (s, objs) = read_project(&archive).unwrap().unwrap();
        assert!(s.plates.is_empty());
        assert_eq!(objs[0].state.plate, 0);
    }

    /// Ręcznie przygotowany projekt w formacie Bambu Studio / OrcaSlicer (`bbs_3mf.cpp`):
    /// obiekty z siatkami w osobnym pliku, dwie płyty w `model_settings.config`, stół 220 × 200
    /// w `project_settings.config`. Obiekty trafiają na płyty z położeniem względem ich stołu.
    #[test]
    fn imports_orca_project_with_plates() {
        use std::io::Write;
        let tetra = r#"<vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/></vertices>
<triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/><triangle v1="1" v2="2" v3="3"/><triangle v1="0" v2="3" v3="2"/></triangles>"#;
        let root = r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06" requiredextensions="p">
 <metadata name="Application">OrcaSlicer-2.3.0</metadata>
 <resources>
  <object id="2" p:UUID="00000001-61cb-4c03-9d28-80fed5dfa1dc" type="model">
   <components><component p:path="/3D/Objects/object_1.model" objectid="1" transform="1 0 0 0 1 0 0 0 1 -5 -5 0"/></components>
  </object>
  <object id="4" p:UUID="00000002-61cb-4c03-9d28-80fed5dfa1dc" type="model">
   <components><component p:path="/3D/Objects/object_2.model" objectid="3" transform="1 0 0 0 1 0 0 0 1 -5 -5 0"/></components>
  </object>
 </resources>
 <build>
  <item objectid="2" transform="1 0 0 0 1 0 0 0 1 110 100 0" printable="1"/>
  <item objectid="4" transform="1 0 0 0 1 0 0 0 1 324 90 0" printable="1"/>
  <item objectid="4" transform="1 0 0 0 1 0 0 0 1 60 -170 0" printable="1"/>
 </build>
</model>"#;
        let part = |id: u32| {
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources><object id="{id}" type="model"><mesh>{tetra}</mesh></object></resources></model>"#
            )
        };
        let config = r#"<?xml version="1.0" encoding="UTF-8"?>
<config>
  <object id="2">
    <metadata key="name" value="Cube"/>
    <metadata key="extruder" value="1"/>
    <part id="1" subtype="normal_part"><metadata key="name" value="Cube"/></part>
  </object>
  <object id="4">
    <metadata key="name" value="Pin"/>
    <part id="3" subtype="normal_part"><metadata key="name" value="Pin"/></part>
  </object>
  <plate>
    <metadata key="plater_id" value="1"/>
    <metadata key="plater_name" value=""/>
    <metadata key="locked" value="false"/>
    <metadata key="thumbnail_file" value="Metadata/plate_1.png"/>
    <model_instance>
      <metadata key="object_id" value="2"/>
      <metadata key="instance_id" value="0"/>
      <metadata key="identify_id" value="122"/>
    </model_instance>
  </plate>
  <plate>
    <metadata key="plater_id" value="2"/>
    <metadata key="plater_name" value="Pins"/>
    <metadata key="locked" value="true"/>
    <model_instance>
      <metadata key="object_id" value="4"/>
      <metadata key="instance_id" value="0"/>
      <metadata key="identify_id" value="140"/>
    </model_instance>
  </plate>
  <plate>
    <metadata key="plater_id" value="3"/>
    <metadata key="plater_name" value=""/>
    <metadata key="locked" value="false"/>
    <model_instance>
      <metadata key="object_id" value="4"/>
      <metadata key="instance_id" value="1"/>
      <metadata key="identify_id" value="141"/>
    </model_instance>
  </plate>
</config>"#;
        let settings = r#"{ "printable_area": ["0x0", "220x0", "220x200", "0x200"], "printer_model": "Some printer" }"#;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            for (name, body) in [
                ("3D/3dmodel.model", root.to_string()),
                ("3D/Objects/object_1.model", part(1)),
                ("3D/Objects/object_2.model", part(3)),
                ("Metadata/model_settings.config", config.to_string()),
                ("Metadata/project_settings.config", settings.to_string()),
            ] {
                z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(body.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        let archive = mesh::threemf::read(&buf.into_inner()).unwrap();
        assert!(read_project(&archive).unwrap().is_none());
        assert_eq!(orca_plate_size(&archive), Some((220.0, 200.0)));
        assert_eq!(archive.plates.len(), 3);
        assert_eq!(archive.plates[1].name, "Pins");
        let states: Vec<ObjectState> = plated_states(&archive).into_iter().map(Option::unwrap).collect();
        assert_eq!(states.iter().map(|s| s.plate).collect::<Vec<_>>(), vec![0, 1, 2]);
        // Płyta 2 zaczyna się w x = 220 · 1.2 = 264, płyta 3 (drugi rząd) w y = −200 · 1.2 = −240.
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} != {b}");
        near(states[0].placement.x, 110.0 - 5.0 + 5.0);
        near(states[0].placement.y, 100.0);
        near(states[1].placement.x, 324.0 - 264.0);
        near(states[1].placement.y, 90.0);
        near(states[2].placement.x, 60.0);
        near(states[2].placement.y, -170.0 + 240.0);
    }
}
