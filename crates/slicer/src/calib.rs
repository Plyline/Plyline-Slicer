// SPDX-License-Identifier: AGPL-3.0-or-later
//! Kalibracje jako gotowe modele testowe: wieża temperatur, test przepływu, wieża
//! pressure advance i wieża retrakcji. Każdy model to zwykły obiekt płyty z własnymi
//! ustawieniami i zakresami wysokości – zmieniana wartość trafia do G-code przez
//! [`crate::LayerOverrides`] (temperatura, PA, retrakcja) albo mnożnik przepływu ścieżek.

use core_geom::Vec3;
use mesh::TriangleMesh;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibKind {
    PlylineOne,
    Temperature,
    Flow,
    PressureAdvance,
    Retraction,
    /// Kreator: wymiary XY/Z i otwory pionowe (skurcz, kompensacja konturów i otworów).
    Dimensions,
    /// Kreator: owalność otworów poziomych.
    HorizontalHoles,
    /// Kreator: stopa słonia.
    ElephantFoot,
    /// Kreator: przepływ z grubości ściany.
    WallFlow,
}

impl CalibKind {
    /// Kalibrowane ustawienie.
    pub fn key(self) -> &'static str {
        match self {
            CalibKind::Temperature => "nozzle_temperature",
            CalibKind::Flow => "filament_flow_ratio",
            CalibKind::PressureAdvance | CalibKind::PlylineOne => "pressure_advance",
            CalibKind::Retraction => "retraction_length",
            CalibKind::Dimensions => "filament_shrink",
            CalibKind::HorizontalHoles => "horizontal_hole_compensation",
            CalibKind::ElephantFoot => "elephant_foot_compensation",
            CalibKind::WallFlow => "filament_flow_ratio",
        }
    }

    /// Kreator z pomiarem suwmiarką (wartość liczona z pomiarów, a nie wybierana z wydruku).
    pub fn is_wizard(self) -> bool {
        matches!(
            self,
            CalibKind::PlylineOne
                | CalibKind::Dimensions
                | CalibKind::HorizontalHoles
                | CalibKind::ElephantFoot
                | CalibKind::WallFlow
        )
    }
}

/// Zakres wartości: od `start` do `end` co `step` (oba końce włącznie).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct CalibRequest {
    pub kind: CalibKind,
    pub start: f64,
    pub end: f64,
    pub step: f64,
}

/// Zakres wysokości obiektu z innymi ustawieniami.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibRange {
    pub from_z: f64,
    pub to_z: f64,
    pub changes: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone)]
pub struct CalibObject {
    pub name: String,
    /// Siatka stojąca na stole, wyśrodkowana w XY w (0, 0).
    pub mesh: TriangleMesh,
    pub paint: mesh::paint::FacetPaint,
    /// Ustawienia obiektu.
    pub changes: serde_json::Map<String, Value>,
    pub ranges: Vec<CalibRange>,
}

/// Jedna sprawdzana wartość i gdzie jej szukać na wydruku.
#[derive(Debug, Clone, Serialize)]
pub struct CalibStep {
    pub value: f64,
    /// Np. „sekcja 3 od dołu (20–30 mm)” albo nazwa obiektu.
    pub place: String,
}

#[derive(Debug, Clone)]
pub struct Calibration {
    pub kind: CalibKind,
    pub objects: Vec<CalibObject>,
    pub steps: Vec<CalibStep>,
    /// Jak ocenić wydruk.
    pub instructions: String,
}

/// Bryła z kolejnych poziomów: wielokąty wypukłe o tej samej liczbie wierzchołków
/// (przeciwnie do ruchu wskazówek zegara), łączone ścianami; dno i wierzch zamknięte.
/// Dwa poziomy na tej samej wysokości dają poziomy stopień (np. rowek).
fn loft(rings: &[(f64, Vec<[f64; 2]>)]) -> TriangleMesh {
    let n = rings[0].1.len();
    let mut m = TriangleMesh::default();
    for (z, ring) in rings {
        debug_assert_eq!(ring.len(), n);
        m.vertices.extend(ring.iter().map(|p| Vec3::new(p[0], p[1], *z)));
    }
    let v = |r: usize, i: usize| (r * n + i % n) as u32;
    for r in 0..rings.len() - 1 {
        for i in 0..n {
            let (a0, a1, b0, b1) = (v(r, i), v(r, i + 1), v(r + 1, i), v(r + 1, i + 1));
            m.triangles.push([a0, a1, b1]);
            m.triangles.push([a0, b1, b0]);
        }
    }
    let top = rings.len() - 1;
    for i in 1..n - 1 {
        m.triangles.push([v(0, 0), v(0, i + 1), v(0, i)]);
        m.triangles.push([v(top, 0), v(top, i), v(top, i + 1)]);
    }
    m
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<[f64; 2]> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

fn merge(parts: Vec<TriangleMesh>) -> TriangleMesh {
    let mut out = TriangleMesh::default();
    for p in parts {
        let base = out.vertices.len() as u32;
        out.vertices.extend(p.vertices);
        out.triangles.extend(p.triangles.into_iter().map(|t| t.map(|i| i + base)));
    }
    out
}

/// Wyśrodkowanie w XY.
fn centered(mut m: TriangleMesh) -> TriangleMesh {
    if let Some(bb) = m.bounding_box() {
        let c = bb.center();
        m.translate(Vec3::new(-c.x, -c.y, -bb.min.z));
    }
    m
}

fn values(r: &CalibRequest, max: usize) -> Result<Vec<f64>, String> {
    if r.step.is_nan() || r.step <= 0.0 || !r.start.is_finite() || !r.end.is_finite() {
        return Err(i18n::tr!("step must be positive"));
    }
    if r.end < r.start {
        return Err(i18n::tr!("end value must be greater than start value"));
    }
    let count = ((r.end - r.start) / r.step + 1e-6).floor() as usize + 1;
    if count < 2 {
        return Err(i18n::tr!("range must include at least two values"));
    }
    if count > max {
        return Err(i18n::tr!(
            "too many values ({count}) – at most {max}; increase the step",
            count = count,
            max = max
        ));
    }
    // Zaokrąglenie do kroku (bez 0.30000000000000004).
    let digits = (-(r.step.log10().floor()) as i32 + 1).clamp(0, 6);
    let k = 10f64.powi(digits);
    Ok((0..count).map(|i| ((r.start + r.step * i as f64) * k).round() / k).collect())
}

fn fmt(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn range(from_z: f64, to_z: f64, key: &str, v: f64) -> CalibRange {
    let mut changes = serde_json::Map::new();
    changes.insert(key.to_string(), json!(v));
    CalibRange { from_z, to_z, changes }
}

/// Model kalibracji. Wartości opisują pierwszą sekcję od dołu (albo pierwszy obiekt).
pub fn generate(r: &CalibRequest) -> Result<Calibration, String> {
    match r.kind {
        CalibKind::PlylineOne => plyline_one(),
        CalibKind::Temperature => temperature(r),
        CalibKind::Flow => flow(r),
        CalibKind::PressureAdvance => pressure_advance(r),
        CalibKind::Retraction => retraction(r),
        CalibKind::Dimensions => Ok(dimensions()),
        CalibKind::HorizontalHoles => Ok(horizontal_holes()),
        CalibKind::ElephantFoot => Ok(elephant_foot()),
        CalibKind::WallFlow => Ok(wall_flow()),
    }
}

/// Stałe ustawienia płyty kalibracyjnej, wspólne z podglądem zmian w aplikacji.
pub fn plyline_one_settings() -> serde_json::Map<String, Value> {
    serde_json::from_str(include_str!("../assets/Plyline-One.json")).expect("Plyline-One.json")
}

/// Zatwierdzony model i odpowiadające podziałce zakresy PA z jednego pliku.
fn plyline_one() -> Result<Calibration, String> {
    const BASE_HEIGHT: f64 = 4.0;
    #[derive(Deserialize)]
    struct Project {
        objects: [Object; 1],
    }
    #[derive(Deserialize)]
    struct Object {
        ranges: Vec<CalibRange>,
    }
    let archive = mesh::threemf::read(include_bytes!("../assets/Plyline-One.3mf"))?;
    let invalid = || i18n::tr!("Invalid Plyline One calibration project.");
    let raw = archive.extra.get("Metadata/slicer_project.json").ok_or_else(invalid)?;
    let Project { objects: [object] } = serde_json::from_slice(raw).map_err(|_| invalid())?;
    let [item]: [_; 1] = archive.items.try_into().map_err(|_| invalid())?;
    let mut model = obj(item.name, item.mesh, plyline_one_settings());
    model.ranges = object.ranges;
    model.paint = item.paint;
    let steps = model
        .ranges
        .iter()
        .map(|r| {
            Ok(CalibStep {
                value: r.changes.get("pressure_advance").and_then(Value::as_f64).ok_or_else(invalid)?,
                place: format!("{}–{} mm", fmt(r.from_z - BASE_HEIGHT), fmt(r.to_z - BASE_HEIGHT)),
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(Calibration {
        kind: CalibKind::PlylineOne,
        objects: vec![model],
        steps,
        instructions: i18n::tr!(
            "Measure the cooled base and rear bar. Measure the height of the cleanest PA corner from the top of the base where the tower starts. Inspect the 10 and 20 mm bridges and the 0.90 mm wall."
        ),
    })
}

/// Prostopadłościan `w`×`d`×`h` z okrągłym otworem średnicy `hole` wzdłuż osi Z (środek w (0, 0)).
fn holed_block(w: f64, d: f64, h: f64, hole: f64) -> TriangleMesh {
    const N: usize = 96;
    let outer: Vec<[f64; 2]> = (0..N)
        .map(|k| {
            let a = k as f64 / N as f64 * std::f64::consts::TAU;
            let (c, s) = (a.cos(), a.sin());
            let t = (w / 2.0 / c.abs().max(1e-12)).min(d / 2.0 / s.abs().max(1e-12));
            [c * t, s * t]
        })
        .collect();
    let inner: Vec<[f64; 2]> = (0..N)
        .map(|k| {
            let a = k as f64 / N as f64 * std::f64::consts::TAU;
            [a.cos() * hole / 2.0, a.sin() * hole / 2.0]
        })
        .collect();
    // Pierścienie: zewnętrzny dół → zewnętrzny góra → wewnętrzny góra → wewnętrzny dół → (zamknięcie).
    let rings = [(0.0, &outer), (h, &outer), (h, &inner), (0.0, &inner)];
    let mut m = TriangleMesh::default();
    for (z, ring) in rings {
        m.vertices.extend(ring.iter().map(|p| Vec3::new(p[0], p[1], z)));
    }
    let v = |r: usize, i: usize| ((r % 4) * N + i % N) as u32;
    for r in 0..4 {
        for i in 0..N {
            let (a0, a1, b0, b1) = (v(r, i), v(r, i + 1), v(r + 1, i), v(r + 1, i + 1));
            m.triangles.push([a0, a1, b1]);
            m.triangles.push([a0, b1, b0]);
        }
    }
    m
}

fn obj(name: impl Into<String>, mesh: TriangleMesh, changes: serde_json::Map<String, Value>) -> CalibObject {
    CalibObject { name: name.into(), mesh: centered(mesh), paint: Default::default(), changes, ranges: Vec::new() }
}

/// Nominalne wymiary modeli kreatorów (używane też w oknie pomiarów).
pub const DIM_LONG: f64 = 60.0;
pub const DIM_SHORT: f64 = 12.0;
pub const DIM_HEIGHT: f64 = 20.0;
pub const DIM_HOLES: [f64; 3] = [6.0, 10.0, 15.0];
pub const HORIZONTAL_HOLES: [f64; 3] = [6.0, 10.0, 14.0];

fn dimensions() -> Calibration {
    let none = serde_json::Map::new;
    let mut objects = vec![
        obj(
            i18n::tr!("X size"),
            loft(&[(0.0, rect(0.0, 0.0, DIM_LONG, DIM_SHORT)), (DIM_HEIGHT, rect(0.0, 0.0, DIM_LONG, DIM_SHORT))]),
            none(),
        ),
        obj(
            i18n::tr!("Y size"),
            loft(&[(0.0, rect(0.0, 0.0, DIM_SHORT, DIM_LONG)), (DIM_HEIGHT, rect(0.0, 0.0, DIM_SHORT, DIM_LONG))]),
            none(),
        ),
    ];
    for d in DIM_HOLES {
        objects.push(obj(i18n::tr!("Hole Ø{d}", d = fmt(d)), holed_block(d + 10.0, d + 10.0, 6.0, d), none()));
    }
    Calibration {
        kind: CalibKind::Dimensions,
        objects,
        steps: Vec::new(),
        instructions: i18n::tr!(
            "Print with the settings you use every day and let it cool down. Measure with calipers: the length and width of both bars ({l}×{s} mm), the height ({h} mm, measure a bar, not the first layer) and the diameters of the three holes (in two directions, enter the average). The wizard will calculate filament shrinkage in XY and Z and the contour and hole compensation.",
            l = fmt(DIM_LONG),
            s = fmt(DIM_SHORT),
            h = fmt(DIM_HEIGHT)
        ),
    }
}

fn horizontal_holes() -> Calibration {
    let objects = HORIZONTAL_HOLES
        .iter()
        .map(|&d| {
            let mut m = holed_block(d + 10.0, d + 10.0, 10.0, d);
            // Obrót o 90° wokół X: oś otworu wzdłuż Y, otwór równoległy do stołu.
            for v in &mut m.vertices {
                *v = Vec3::new(v.x, -v.z, v.y);
            }
            obj(i18n::tr!("Horizontal hole Ø{d}", d = fmt(d)), m, serde_json::Map::new())
        })
        .collect();
    Calibration {
        kind: CalibKind::HorizontalHoles,
        objects,
        steps: Vec::new(),
        instructions: i18n::tr!(
            "Blocks with holes parallel to the bed, no supports. Measure each hole horizontally (width) and vertically (height). The top of the hole prints like a bridge and sags, so the height comes out smaller – the wizard will calculate how much to raise the hole ceilings (horizontal hole sag compensation)."
        ),
    }
}

fn elephant_foot() -> Calibration {
    let cube = loft(&[(0.0, rect(0.0, 0.0, 20.0, 20.0)), (10.0, rect(0.0, 0.0, 20.0, 20.0))]);
    Calibration {
        kind: CalibKind::ElephantFoot,
        objects: vec![obj(i18n::tr!("Elephant foot 20 mm"), cube, serde_json::Map::new())],
        steps: Vec::new(),
        instructions: i18n::tr!(
            "A 20×20×10 mm cube. Measure the width at the very bottom (first layer, with the tips of the caliper jaws) and at half height. The difference is the first layer squish – the wizard will correct the elephant foot compensation."
        ),
    }
}

fn wall_flow() -> Calibration {
    let mut changes = serde_json::Map::new();
    changes.insert("wall_loops".into(), json!(2));
    changes.insert("top_shell_layers".into(), json!(0));
    changes.insert("sparse_infill_density".into(), json!(0));
    let boxm = loft(&[(0.0, rect(0.0, 0.0, 30.0, 30.0)), (15.0, rect(0.0, 0.0, 30.0, 30.0))]);
    Calibration {
        kind: CalibKind::WallFlow,
        objects: vec![obj(i18n::tr!("Flow – wall"), boxm, changes)],
        steps: Vec::new(),
        instructions: i18n::tr!(
            "An open 30×30×15 mm box with a two-perimeter wall (no infill or top). Measure the wall thickness with calipers on each of the four sides at half height and enter the average. The wizard will compare it with the thickness expected from the line width and correct the flow ratio."
        ),
    }
}

/// Wieża temperatur: sekcje 10 mm z nawisem 45° i rowkiem między sekcjami;
/// najgorętsza sekcja na dole (`end`), potem co `step` w dół do `start`.
fn temperature(r: &CalibRequest) -> Result<Calibration, String> {
    let vals = values(r, 12)?;
    const H: f64 = 10.0;
    const GROOVE: f64 = 1.0;
    let (w, d) = (20.0, 10.0);
    let mut rings = Vec::new();
    for i in 0..vals.len() {
        let z0 = i as f64 * H;
        let z1 = z0 + H - GROOVE;
        // Prawa ściana z nawisem 45° (szerokość rośnie z wysokością).
        rings.push((z0, rect(0.0, 0.0, w, d)));
        rings.push((z1, rect(0.0, 0.0, w + (H - GROOVE), d)));
        // Rowek: wcięcie o 1 mm dookoła, widoczna granica sekcji.
        rings.push((z1, rect(1.0, 1.0, w - 1.0, d - 1.0)));
        rings.push((z0 + H, rect(1.0, 1.0, w - 1.0, d - 1.0)));
    }
    let mesh = centered(loft(&rings));
    // Malejąco od dołu jest typowe (gorąco na dole) – zakresy idą w kolejności wartości.
    let ordered: Vec<f64> = vals.iter().rev().copied().collect();
    let key = r.kind.key();
    let ranges = ordered.iter().enumerate().map(|(i, &v)| range(i as f64 * H, (i + 1) as f64 * H, key, v)).collect();
    let steps = ordered
        .iter()
        .enumerate()
        .map(|(i, &v)| CalibStep {
            value: v,
            place: i18n::tr!(
                "section {i} from the bottom ({from}–{to} mm)",
                i = i + 1,
                from = fmt(i as f64 * H),
                to = fmt((i + 1) as f64 * H)
            ),
        })
        .collect();
    Ok(Calibration {
        kind: r.kind,
        objects: vec![CalibObject {
            paint: Default::default(),
            name: i18n::tr!("Temperature tower {from}–{to} °C", from = fmt(vals[0]), to = fmt(vals[vals.len() - 1])),
            mesh,
            changes: serde_json::Map::new(),
            ranges,
        }],
        steps,
        instructions: i18n::tr!(
            "The temperature decreases from the bottom of the tower every 10 mm (grooves mark section boundaries). \
Pick the lowest section where the overhang on the right is smooth, there is no stringing between the tower and the overhang, \
the walls are as glossy/matte as you like and the layers bond well (try to break the tower at a section boundary). \
Too hot: stringing, sagging overhang, discoloration. Too cold: matte, rough walls and weak layer adhesion."
        ),
    })
}

/// Test przepływu: osobne płytki 20 × 20 × 3 mm z różnym współczynnikiem przepływu.
fn flow(r: &CalibRequest) -> Result<Calibration, String> {
    let vals = values(r, 15)?;
    let key = r.kind.key();
    let mut objects = Vec::new();
    let mut steps = Vec::new();
    for &v in &vals {
        let name = i18n::tr!("Flow {v}", v = fmt(v));
        let mut changes = serde_json::Map::new();
        changes.insert(key.into(), json!(v));
        // Gładka, pełna powierzchnia do oceny.
        changes.insert("top_shell_layers".into(), json!(5));
        changes.insert("top_surface_pattern".into(), json!("monotonic"));
        objects.push(CalibObject {
            paint: Default::default(),
            name: name.clone(),
            mesh: centered(loft(&[(0.0, rect(0.0, 0.0, 20.0, 20.0)), (3.0, rect(0.0, 0.0, 20.0, 20.0))])),
            changes,
            ranges: Vec::new(),
        });
        steps.push(CalibStep { value: v, place: i18n::tr!("tile “{name}”", name = name) });
    }
    Ok(Calibration {
        kind: r.kind,
        objects,
        steps,
        instructions: i18n::tr!(
            "Each tile has a different flow ratio (object name in the list). \
Look at the top surfaces against the light and run your finger over them. Pick the tile with the smoothest surface: \
no gaps between lines (flow too low) and no ridges, bulges or rough edges (flow too high). \
If two tiles look similar, pick the value in between."
        ),
    })
}

/// Wieża pressure advance: pusta kwadratowa wieża 40 × 40 mm, PA rośnie co 2 mm.
fn pressure_advance(r: &CalibRequest) -> Result<Calibration, String> {
    let vals = values(r, 60)?;
    const BAND: f64 = 2.0;
    let height = BAND * vals.len() as f64;
    let mesh = centered(loft(&[(0.0, rect(0.0, 0.0, 40.0, 40.0)), (height, rect(0.0, 0.0, 40.0, 40.0))]));
    let key = r.kind.key();
    let ranges = vals.iter().enumerate().map(|(i, &v)| range(i as f64 * BAND, (i + 1) as f64 * BAND, key, v)).collect();
    let steps = vals
        .iter()
        .enumerate()
        .map(|(i, &v)| CalibStep {
            value: v,
            place: format!("{}–{} mm", fmt(i as f64 * BAND), fmt((i + 1) as f64 * BAND)),
        })
        .collect();
    let mut changes = serde_json::Map::new();
    // Same ściany: narożniki pokazują nadmiar albo niedobór materiału.
    changes.insert("sparse_infill_density".into(), json!(0));
    changes.insert("top_shell_layers".into(), json!(0));
    changes.insert("wall_loops".into(), json!(2));
    Ok(Calibration {
        kind: r.kind,
        objects: vec![CalibObject {
            paint: Default::default(),
            name: i18n::tr!("PA tower {from}–{to}", from = fmt(vals[0]), to = fmt(vals[vals.len() - 1])),
            mesh,
            changes,
            ranges,
        }],
        steps,
        instructions: i18n::tr!(
            "Pressure advance increases from the bottom of the tower every 2 mm. Look at the corners and the walls right after them: \
with too little PA the corners bulge and the wall after the corner is thinner; with too much the corners are \
rounded or underextruded and gaps appear before the corner. Measure the height of the best spot (with calipers) \
and read the value from the table. It is most visible at high wall speeds and accelerations. After the print the printer keeps the last value from the tower if the filament preset has no \
PA of its own (0 = firmware value): restart the firmware (Klipper: FIRMWARE_RESTART) or enter the value you found \
into the filament preset or printer configuration right away."
        ),
    })
}

/// Wieża retrakcji: dwa słupki 6 × 6 mm co 40 mm na wspólnej podstawie; długość
/// retrakcji rośnie co 5 mm wysokości (rowki oznaczają granice).
fn retraction(r: &CalibRequest) -> Result<Calibration, String> {
    let vals = values(r, 16)?;
    const BASE: f64 = 1.0;
    const H: f64 = 5.0;
    const GROOVE: f64 = 0.6;
    let pillar = |x0: f64| {
        let mut rings = Vec::new();
        for i in 0..vals.len() {
            let z0 = BASE + i as f64 * H;
            let z1 = z0 + H - GROOVE;
            rings.push((z0, rect(x0, 2.0, x0 + 6.0, 8.0)));
            rings.push((z1, rect(x0, 2.0, x0 + 6.0, 8.0)));
            rings.push((z1, rect(x0 + 0.6, 2.6, x0 + 5.4, 7.4)));
            rings.push((z0 + H, rect(x0 + 0.6, 2.6, x0 + 5.4, 7.4)));
        }
        loft(&rings)
    };
    let base = loft(&[(0.0, rect(0.0, 0.0, 52.0, 10.0)), (BASE, rect(0.0, 0.0, 52.0, 10.0))]);
    let mesh = centered(merge(vec![base, pillar(3.0), pillar(43.0)]));
    let key = r.kind.key();
    let ranges = vals
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let from = if i == 0 { 0.0 } else { BASE + i as f64 * H };
            range(from, BASE + (i + 1) as f64 * H, key, v)
        })
        .collect();
    let steps = vals
        .iter()
        .enumerate()
        .map(|(i, &v)| CalibStep {
            value: v,
            place: i18n::tr!(
                "section {i} from the bottom ({from}–{to} mm)",
                i = i + 1,
                from = fmt(BASE + i as f64 * H),
                to = fmt(BASE + (i + 1) as f64 * H)
            ),
        })
        .collect();
    Ok(Calibration {
        kind: r.kind,
        objects: vec![CalibObject {
            paint: Default::default(),
            name: i18n::tr!("Retraction tower {from}–{to} mm", from = fmt(vals[0]), to = fmt(vals[vals.len() - 1])),
            mesh,
            changes: serde_json::Map::new(),
            ranges,
        }],
        steps,
        instructions: i18n::tr!(
            "The retraction length increases from the bottom every 5 mm (grooves mark section boundaries). The nozzle jumps \
between the pillars on every layer. Pick the lowest section without strings and “hairs” between the pillars; more \
retraction than needed only lengthens the print and can clog the nozzle. The pillars should have even, clean walls."
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(kind: CalibKind, start: f64, end: f64, step: f64) -> CalibRequest {
        CalibRequest { kind, start, end, step }
    }

    #[test]
    fn plyline_one_rear_bar_has_room_for_calipers() {
        let c = plyline_one().unwrap();
        let mesh = &c.objects[0].mesh;
        let base = mesh.bounding_box().unwrap();
        let rear = mesh.vertices.iter().copied().filter(|p| p.z > 4.0 && p.y > 14.0);
        let bar = core_geom::BoundingBox3::from_points(rear.clone().filter(|p| p.x < 0.0)).unwrap();
        let tower = core_geom::BoundingBox3::from_points(rear.filter(|p| p.x >= 0.0)).unwrap();
        assert_eq!((bar.size().x, bar.size().y, bar.max.z), (46.0, 12.0, 20.0));
        assert_eq!((bar.min.x - base.min.x, base.max.y - bar.max.y), (1.5, 1.5));
        assert!(tower.min.x - bar.max.x >= 7.5);
    }

    #[test]
    fn meshes_are_closed() {
        for r in [
            req(CalibKind::PlylineOne, 0.0, 0.0, 0.0),
            req(CalibKind::Temperature, 190.0, 230.0, 5.0),
            req(CalibKind::Flow, 0.9, 1.1, 0.05),
            req(CalibKind::PressureAdvance, 0.0, 0.1, 0.005),
            req(CalibKind::Retraction, 0.2, 2.0, 0.2),
            req(CalibKind::Dimensions, 0.0, 0.0, 0.0),
            req(CalibKind::HorizontalHoles, 0.0, 0.0, 0.0),
            req(CalibKind::ElephantFoot, 0.0, 0.0, 0.0),
            req(CalibKind::WallFlow, 0.0, 0.0, 0.0),
        ] {
            let c = generate(&r).unwrap();
            for o in &c.objects {
                let s = o.mesh.stats();
                assert!(s.is_watertight(), "{:?} {}: {s:?}", r.kind, o.name);
                assert!(o.mesh.volume() > 0.0, "{}: odwrócone ściany", o.name);
                let bb = o.mesh.bounding_box().unwrap();
                assert!(bb.min.z.abs() < 1e-9 && (bb.center().x).abs() < 1e-9);
            }
            assert!(c.steps.len() >= 2 || r.kind.is_wizard());
        }
    }

    #[test]
    fn steps_and_ranges() {
        let c = generate(&req(CalibKind::Temperature, 200.0, 220.0, 5.0)).unwrap();
        // Najgoręcej na dole.
        let vals: Vec<f64> = c.steps.iter().map(|s| s.value).collect();
        assert_eq!(vals, [220.0, 215.0, 210.0, 205.0, 200.0]);
        let o = &c.objects[0];
        assert_eq!(o.ranges.len(), 5);
        assert_eq!(o.ranges[1].from_z, 10.0);
        assert_eq!(o.ranges[1].changes["nozzle_temperature"], 215.0);
        let bb = o.mesh.bounding_box().unwrap();
        assert!((bb.max.z - 50.0).abs() < 1e-9);

        let c = generate(&req(CalibKind::Flow, 0.9, 1.0, 0.025)).unwrap();
        assert_eq!(c.objects.len(), 5);
        assert_eq!(c.objects[1].changes["filament_flow_ratio"], 0.925);
        assert_eq!(c.objects[1].name, "Flow 0.925");

        assert!(generate(&req(CalibKind::PressureAdvance, 0.0, 1.0, 0.001)).is_err());
        assert!(generate(&req(CalibKind::Retraction, 2.0, 1.0, 0.1)).is_err());
    }
}
