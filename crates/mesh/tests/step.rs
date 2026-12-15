// SPDX-License-Identifier: AGPL-3.0-or-later
//! Import STEP: bryły zbudowane w truck-modeling, zapisane writerem truck-stepio
//! i wczytane z powrotem, oraz ręcznie przygotowane pliki w `tests/data`.
#![cfg(feature = "step")]

use mesh::TriangleMesh;
use mesh::step::{StepImport, parse};
use std::f64::consts::PI;
use truck_modeling::*;
use truck_stepio::out;

fn to_step(solid: &Solid) -> String {
    out::CompleteStepDisplay::new(out::StepModel::from(&solid.compress()), Default::default()).to_string()
}

fn to_step_many(solids: &[Solid]) -> String {
    let compressed: Vec<_> = solids.iter().map(|s| s.compress()).collect();
    out::CompleteStepDisplay::new(compressed.iter().collect::<out::StepModels<_, _, _>>(), Default::default())
        .to_string()
}

fn cube_solid(size: f64) -> Solid {
    let v = builder::vertex(Point3::new(0.0, 0.0, 0.0));
    let e = builder::tsweep(&v, Vector3::new(size, 0.0, 0.0));
    let f = builder::tsweep(&e, Vector3::new(0.0, size, 0.0));
    builder::tsweep(&f, Vector3::new(0.0, 0.0, size))
}

fn cylinder_solid(r: f64, h: f64) -> Solid {
    let v = builder::vertex(Point3::new(r, 0.0, 0.0));
    let circle = builder::rsweep(&v, Point3::origin(), Vector3::unit_z(), Rad(2.0 * PI));
    let disk = builder::try_attach_plane(&[circle]).unwrap();
    builder::tsweep(&disk, Vector3::new(0.0, 0.0, h))
}

fn single(r: StepImport) -> TriangleMesh {
    assert_eq!(r.objects.len(), 1, "{:?}", r.objects.iter().map(|o| &o.0).collect::<Vec<_>>());
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    r.objects.into_iter().next().unwrap().1
}

fn assert_bbox(m: &TriangleMesh, min: [f64; 3], max: [f64; 3], eps: f64) {
    let bb = m.bounding_box().unwrap();
    let (lo, hi) = ([bb.min.x, bb.min.y, bb.min.z], [bb.max.x, bb.max.y, bb.max.z]);
    for k in 0..3 {
        assert!(
            (lo[k] - min[k]).abs() < eps && (hi[k] - max[k]).abs() < eps,
            "bbox {lo:?}–{hi:?}, expected {min:?}–{max:?}"
        );
    }
}

fn assert_closed(m: &TriangleMesh) {
    let s = m.stats();
    assert!(s.is_watertight() && s.degenerate == 0, "{s:?}");
}

#[test]
fn cube_round_trip() {
    let m = single(parse(to_step(&cube_solid(20.0)).as_bytes(), "cube").unwrap());
    assert_bbox(&m, [0.0; 3], [20.0; 3], 1e-9);
    assert!((m.volume() - 8000.0).abs() < 1e-6, "volume {}", m.volume());
    assert_closed(&m);
}

#[test]
fn cylinder_approximates_radius() {
    let (r, h) = (10.0, 5.0);
    let res = parse(to_step(&cylinder_solid(r, h)).as_bytes(), "cyl").unwrap();
    assert_eq!(res.objects[0].0, "cyl");
    let m = single(res);
    assert_closed(&m);
    assert_bbox(&m, [-r, -r, 0.0], [r, r, h], 0.06);
    // Odchyłka cięciwy ≤ 0,05 mm: wierzchołki na walcu, środki krawędzi obwodu blisko niego.
    for v in &m.vertices {
        let d = (v.x * v.x + v.y * v.y).sqrt();
        assert!(d <= r + 1e-6, "vertex outside the cylinder: {d}");
    }
    // Największy kąt między kolejnymi wierzchołkami obwodu podstawy → odchyłka cięciwy.
    let mut angles: Vec<f64> = m
        .vertices
        .iter()
        .filter(|v| v.z.abs() < 1e-9 && ((v.x * v.x + v.y * v.y).sqrt() - r).abs() < 1e-6)
        .map(|v| v.y.atan2(v.x))
        .collect();
    angles.sort_by(f64::total_cmp);
    assert!(angles.len() > 16, "{} rim vertices", angles.len());
    let max_step = angles
        .windows(2)
        .map(|w| w[1] - w[0])
        .chain([angles[0] + 2.0 * PI - angles[angles.len() - 1]])
        .fold(0.0, f64::max);
    let deviation = r * (1.0 - (max_step / 2.0).cos());
    assert!(deviation <= 0.05, "chord deviation {deviation}");
    assert!(deviation >= 0.001, "needlessly fine tessellation: {deviation}");
    let exact = PI * r * r * h;
    assert!((m.volume() - exact).abs() / exact < 0.01, "volume {} vs {exact}", m.volume());
}

#[test]
fn several_solids_are_separate_objects() {
    let a = cube_solid(10.0);
    let b = builder::translated(&cylinder_solid(5.0, 8.0), Vector3::new(30.0, 0.0, 0.0));
    let res = parse(to_step_many(&[a, b]).as_bytes(), "pair").unwrap();
    assert!(res.warnings.is_empty(), "{:?}", res.warnings);
    assert_eq!(res.objects.len(), 2);
    let names: Vec<_> = res.objects.iter().map(|o| o.0.as_str()).collect();
    assert_eq!(names, ["pair 1", "pair 2"]);
    let mut vols: Vec<f64> = res.objects.iter().map(|o| o.1.volume()).collect();
    vols.sort_by(f64::total_cmp);
    assert!((vols[1] - 1000.0).abs() < 1e-6);
    assert!((vols[0] - PI * 25.0 * 8.0).abs() / (PI * 200.0) < 0.01);
    for (_, m) in &res.objects {
        assert_closed(m);
    }
}

#[test]
fn solid_with_void() {
    let outer = cube_solid(20.0).into_boundaries().pop().unwrap();
    let mut inner =
        builder::translated(&cube_solid(10.0), Vector3::new(5.0, 5.0, 5.0)).into_boundaries().pop().unwrap();
    inner.invert();
    let text = to_step(&Solid::new(vec![outer, inner]));
    assert!(text.contains("BREP_WITH_VOIDS"));
    let m = single(parse(text.as_bytes(), "hollow").unwrap());
    assert!((m.volume() - 7000.0).abs() < 1e-6, "volume {}", m.volume());
    assert_closed(&m);
    // Pustka zapisana „po normie” (powłoka na zewnątrz, flaga .F.) daje to samo.
    let outer2 = cube_solid(20.0).into_boundaries().pop().unwrap();
    let inner2 = builder::translated(&cube_solid(10.0), Vector3::new(5.0, 5.0, 5.0)).into_boundaries().pop().unwrap();
    let text2: String = to_step(&Solid::new_unchecked(vec![outer2, inner2]))
        .lines()
        .map(|l| if l.contains("ORIENTED_CLOSED_SHELL") { l.replace(".T.", ".F.") + "\n" } else { format!("{l}\n") })
        .collect();
    assert!(text2.contains(".F.);\n#167 = CLOSED_SHELL"));
    let m2 = single(parse(text2.as_bytes(), "hollow").unwrap());
    assert!((m2.volume() - 7000.0).abs() < 1e-6, "volume {}", m2.volume());
}

#[test]
fn metre_fixture_with_cad_entities() {
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/cube_metre.step")).unwrap();
    let m = single(parse(&bytes, "cube_metre").unwrap());
    assert_bbox(&m, [0.0; 3], [20.0; 3], 1e-9);
    assert!((m.volume() - 8000.0).abs() < 1e-6);
    assert_closed(&m);
}

#[test]
fn tessellated_ap242_fixture() {
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/cube_tessellated_ap242.step")).unwrap();
    let m = single(parse(&bytes, "cube_tessellated").unwrap());
    assert_eq!(m.triangles.len(), 12);
    assert_bbox(&m, [0.0; 3], [10.0; 3], 1e-12);
    assert!((m.volume() - 1000.0).abs() < 1e-9);
    assert_closed(&m);
}

#[test]
fn load_dispatches_step_and_stp() {
    let dir = std::env::temp_dir().join(format!("plyline-step-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for ext in ["step", "STP"] {
        let p = dir.join(format!("Part.{ext}"));
        std::fs::write(&p, to_step(&cube_solid(5.0))).unwrap();
        let objs = mesh::load(&p).unwrap();
        assert_eq!(objs.len(), 1);
        assert_eq!(objs[0].0, "Part");
        assert!((objs[0].1.volume() - 125.0).abs() < 1e-9);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Zamienia jednostkę długości (#12, milimetry) na cal.
fn in_inches(text: &str) -> String {
    text.replace(
        "#12 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );",
        "#12 = ( CONVERSION_BASED_UNIT('INCH', #900) LENGTH_UNIT() NAMED_UNIT(#901) );
#900 = LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4), #902);
#901 = DIMENSIONAL_EXPONENTS(1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
#902 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );",
    )
}

#[test]
fn inch_units_are_converted() {
    let text = in_inches(&to_step(&cube_solid(1.0)));
    assert!(text.contains("'INCH'"));
    let m = single(parse(text.as_bytes(), "inch").unwrap());
    assert_bbox(&m, [0.0; 3], [25.4; 3], 1e-9);
    assert_closed(&m);
}

/// Złożenie: część (sześcian 20 mm, produkt „Cube”) wstawiona dwa razy.
/// `swap` – relacja zapisana odwrotnie (rep_1 = złożenie), jak w części eksporterów.
fn assembly(swap: bool) -> String {
    let part = to_step(&cube_solid(20.0))
        .replace("#7 = PRODUCT('','','', (#8));", "#7 = PRODUCT('cube','Cube','', (#8));")
        .replace("#3 = SHAPE_DEFINITION_REPRESENTATION(#4, #10);", "#3 = SHAPE_DEFINITION_REPRESENTATION(#4, #1020);");
    let mut extra = String::from(
        "#1000 = SHAPE_REPRESENTATION('asm', (#1001), #11);
#1001 = AXIS2_PLACEMENT_3D('', #1002, #1003, #1004);
#1002 = CARTESIAN_POINT('', (0.0, 0.0, 0.0));
#1003 = DIRECTION('', (0.0, 0.0, 1.0));
#1004 = DIRECTION('', (1.0, 0.0, 0.0));
#1010 = PRODUCT_DEFINITION('design', '', #1011, #9);
#1011 = PRODUCT_DEFINITION_FORMATION('', '', #1012);
#1012 = PRODUCT('asm', 'Assembly', '', (#8));
#1013 = PRODUCT_DEFINITION_SHAPE('', '', #1010);
#1014 = SHAPE_DEFINITION_REPRESENTATION(#1013, #1000);
#1020 = SHAPE_REPRESENTATION('part', (#1021), #11);
#1021 = AXIS2_PLACEMENT_3D('', #1002, #1003, #1004);
#1022 = SHAPE_REPRESENTATION_RELATIONSHIP('', '', #1020, #10);
",
    );
    // Wystąpienie 1: przesunięcie (100, 0, 0); wystąpienie 2: obrót 90° wokół Z i (0, 50, 0).
    for (i, (t, x_dir)) in
        [([100.0, 0.0, 0.0], [1.0, 0.0, 0.0]), ([0.0, 50.0, 0.0], [0.0, 1.0, 0.0])].iter().enumerate()
    {
        let b = 2000 + i * 10;
        let (r1, r2, a1, a2) = if swap { (1000, 1020, b + 5, 1021) } else { (1020, 1000, 1001, b + 5) };
        extra += &format!(
            "#{b} = NEXT_ASSEMBLY_USAGE_OCCURRENCE('{i}', '', '', #1010, #5, $);
#{} = PRODUCT_DEFINITION_SHAPE('', '', #{b});
#{} = CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{}, #{});
#{} = ( REPRESENTATION_RELATIONSHIP('', '', #{r1}, #{r2}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{}) SHAPE_REPRESENTATION_RELATIONSHIP() );
#{} = ITEM_DEFINED_TRANSFORMATION('', '', #{a1}, #{a2});
#{} = AXIS2_PLACEMENT_3D('', #{}, #1003, #{});
#{} = CARTESIAN_POINT('', ({:?}, {:?}, {:?}));
#{} = DIRECTION('', ({:?}, {:?}, {:?}));
",
            b + 1,
            b + 2,
            b + 3,
            b + 1,
            b + 3,
            b + 4,
            b + 4,
            b + 5,
            b + 6,
            b + 7,
            b + 6,
            t[0],
            t[1],
            t[2],
            b + 7,
            x_dir[0],
            x_dir[1],
            x_dir[2],
        );
    }
    part.replace("ENDSEC;\nEND-ISO-10303-21;", &format!("{extra}ENDSEC;\nEND-ISO-10303-21;"))
}

#[test]
fn assembly_instances_are_placed() {
    for swap in [false, true] {
        let res = parse(assembly(swap).as_bytes(), "asm").unwrap();
        assert!(res.warnings.is_empty(), "{:?}", res.warnings);
        assert_eq!(res.objects.len(), 2, "swap={swap}");
        let mut objs = res.objects;
        objs.sort_by(|a, b| {
            let (ba, bb) = (a.1.bounding_box().unwrap(), b.1.bounding_box().unwrap());
            bb.min.x.total_cmp(&ba.min.x)
        });
        for (name, m) in &objs {
            assert_eq!(name, "Cube");
            assert!((m.volume() - 8000.0).abs() < 1e-6);
            assert_closed(m);
        }
        assert_bbox(&objs[0].1, [100.0, 0.0, 0.0], [120.0, 20.0, 20.0], 1e-9);
        assert_bbox(&objs[1].1, [-20.0, 50.0, 0.0], [0.0, 70.0, 20.0], 1e-9);
    }
}

#[test]
fn invalid_input_is_an_error() {
    assert!(parse(b"", "x").is_err());
    assert!(parse(b"solid cube\nendsolid\n", "x").is_err());
    assert!(parse(b"ISO-10303-21;\nHEADER;\nthis is not step\n", "x").is_err());
    let text = to_step(&cube_solid(10.0));
    assert!(parse(&text.as_bytes()[..text.len() / 2], "x").is_err());
    // Poprawny plik bez brył.
    let empty = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n#1 = CARTESIAN_POINT('', (0.0, 0.0, 0.0));\nENDSEC;\nEND-ISO-10303-21;\n";
    assert!(parse(empty.as_bytes(), "x").is_err());
}

#[test]
fn unsupported_faces_are_reported() {
    // Jedna ściana sześcianu na nieobsługiwanej powierzchni → ostrzeżenie, nie panika.
    let text = to_step(&cube_solid(10.0)).replace("#80 = PLANE('', #81);", "#80 = OFFSET_SURFACE('', #85, 1.0, .F.);");
    let res = parse(text.as_bytes(), "broken").unwrap();
    assert_eq!(res.objects.len(), 1);
    assert_eq!(res.warnings.len(), 1, "{:?}", res.warnings);
    assert!(res.warnings[0].contains('1'), "{:?}", res.warnings);
    assert!(!res.objects[0].1.stats().is_watertight());
}
