// SPDX-License-Identifier: AGPL-3.0-or-later
//! Ustawienia wytrzymałości wypełnienia na całym potoku (presety → cięcie → G-code):
//! pionowe powłoki na skosach, próg pola pełnego wypełnienia, wypełnienie stopniowane
//! i łączenie wypełnienia kilku warstw.

mod support;

use core_geom::Vec3;
use core_geom::{Point, unscaled};
use mesh::TriangleMesh;
use mesh::primitives::{cuboid, merge};
use serde_json::{Value, json};
use slicer::{Role, SliceResult};
use support::{config, summarize};

const PRINTER: &str = "creality.k1.0.4";
const PLA: &[&str] = &["generic.filament.pla"];

fn slice(mesh: &TriangleMesh, set: &[(&str, Value)]) -> (SliceResult, config::ResolvedConfig) {
    let cfg = config(PRINTER, PLA, set);
    (slicer::slice(mesh, &cfg).unwrap(), cfg)
}

fn len_mm(points: &[Point]) -> f64 {
    points.windows(2).map(|w| unscaled(w[0].distance_to(w[1]) as i64)).sum()
}

/// Długość ścieżek typu `role` w warstwach o Z w `[z0, z1]`, z punktami spełniającymi `inside`.
fn role_len(r: &SliceResult, role: Role, z0: f64, z1: f64, inside: impl Fn(Point) -> bool) -> f64 {
    r.layers
        .iter()
        .filter(|l| l.z >= z0 - 1e-6 && l.z <= z1 + 1e-6)
        .flat_map(|l| &l.paths)
        .filter(|p| p.role == role && p.points.iter().all(|q| inside(*q)))
        .map(|p| len_mm(&p.points))
        .sum()
}

/// Wysoki ostrosłup (podstawa 20×20, 30 mm): obrys warstwy cofa się o ~0,07 mm na warstwę.
fn steep_pyramid(at: (f64, f64)) -> TriangleMesh {
    let (x, y) = at;
    TriangleMesh {
        vertices: vec![
            Vec3::new(x - 10.0, y - 10.0, 0.0),
            Vec3::new(x + 10.0, y - 10.0, 0.0),
            Vec3::new(x + 10.0, y + 10.0, 0.0),
            Vec3::new(x - 10.0, y + 10.0, 0.0),
            Vec3::new(x, y, 30.0),
        ],
        triangles: vec![[0, 2, 1], [0, 3, 2], [0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
    }
}

#[test]
fn vertical_shells_put_solid_infill_under_slopes() {
    let mesh = steep_pyramid((110.0, 110.0));
    let all = |_| true;
    let (on, _) = slice(&mesh, &[("ensure_vertical_shell_thickness", json!(true))]);
    let (off, _) = slice(&mesh, &[("ensure_vertical_shell_thickness", json!(false))]);
    let solid_on = role_len(&on, Role::SolidInfill, 4.0, 16.0, all);
    let solid_off = role_len(&off, Role::SolidInfill, 4.0, 16.0, all);
    // Bez opcji środek ostrosłupa nie ma pełnego wypełnienia (obwody kolejnych warstw zachodzą na siebie);
    // z opcją przy każdej ścianie powstaje pas pełnego wypełnienia.
    assert!(solid_off < 1.0, "bez pionowych powłok: {solid_off:.1} mm");
    assert!(solid_on > 500.0, "z pionowymi powłokami: {solid_on:.1} mm");
}

#[test]
fn thin_pillar_below_threshold_is_solid() {
    // Kolumna 4×4 mm obok kostki: wnętrze ~5 mm² < 15 mm² (domyślny próg).
    let mesh = merge([
        &cuboid(Vec3::new(100.0, 100.0, 0.0), Vec3::new(20.0, 20.0, 20.0)),
        &cuboid(Vec3::new(130.0, 100.0, 0.0), Vec3::new(4.0, 4.0, 20.0)),
    ]);
    let in_pillar = |q: Point| unscaled(q.x) > 125.0;
    let in_cube = |q: Point| unscaled(q.x) < 125.0;
    let (def, _) = slice(&mesh, &[]);
    let (zero, _) = slice(&mesh, &[("solid_infill_threshold_area", json!(0))]);
    assert_eq!(role_len(&def, Role::SparseInfill, 3.0, 17.0, in_pillar), 0.0);
    assert!(role_len(&def, Role::SolidInfill, 3.0, 17.0, in_pillar) > 100.0);
    assert!(role_len(&zero, Role::SparseInfill, 3.0, 17.0, in_pillar) > 10.0);
    // Duża kostka bez zmian.
    let a = role_len(&def, Role::SparseInfill, 3.0, 17.0, in_cube);
    let b = role_len(&zero, Role::SparseInfill, 3.0, 17.0, in_cube);
    assert!(a > 100.0 && (a - b).abs() < 1e-6 * b, "{a} / {b}");
}

#[test]
fn narrow_post_starts_with_a_perimeter_in_the_last_top_layer() {
    // Stopka mostu Plyline One. Przy ścieżce 0,42 mm rdzeń ma nieco ponad 15 mm².
    let mesh = merge([
        &cuboid(Vec3::new(100., 100., 0.), Vec3::new(20., 20., 4.)),
        &cuboid(Vec3::new(108., 106., 4.), Vec3::new(4., 8., 8.)),
    ]);
    let mut settings = vec![
        ("outer_wall_line_width", json!(0.42)),
        ("inner_wall_line_width", json!(0.42)),
        ("infill_line_width", json!(0.42)),
        ("wall_loops", json!(2)),
        ("top_shell_layers", json!(5)),
        ("sparse_infill_density", json!(15)),
    ];
    let (r, _) = slice(&mesh, &settings);
    // Pięć pełnych warstw w podstawie, bez zalewania reszty podstawy ani słupka.
    let sparse = |a, b| role_len(&r, Role::SparseInfill, a, b, |_| true);
    assert!(sparse(2., 3.) > 0. && sparse(5., 8.) > 0.);
    assert_eq!(sparse(3.2, 4.), 0.);
    for (i, role) in [(15, Role::InternalBridgeInfill), (18, Role::SolidInfill)] {
        // Długie linie przecinają środek stopki zamiast kończyć się na jej obrysie.
        let crosses = r.layers[i].paths.iter().filter(|p| p.role == role).any(|p| {
            p.points.windows(2).any(|w| {
                len_mm(w) > 12.
                    && (unscaled(w[0].x + w[1].x) / 2. - 110.).abs() < 1.
                    && (unscaled(w[0].y + w[1].y) / 2. - 110.).abs() < 1.
            })
        });
        assert!(crosses, "warstwa {}, {role:?}", i + 1);
    }

    let post = |i: usize| {
        r.layers[i]
            .paths
            .iter()
            .filter(|p| {
                p.role == Role::OuterWall
                    && p.points.iter().all(|q| (unscaled(q.x) - 110.).abs() <= 2. && (unscaled(q.y) - 110.).abs() <= 4.)
            })
            .collect::<Vec<_>>()
    };
    assert!(post(18).is_empty());
    assert_eq!(post(19).len(), 1);
    assert_eq!(post(19)[0].points, post(20)[0].points);
    assert!(role_len(&r, Role::SolidInfill, 4., 4., |_| true) > 10.);
    assert!(role_len(&r, Role::TopSolidInfill, 4., 4., |_| true) > 10.);

    // Rzadszy wzór powierzchni nie może zastąpić pełnego podparcia.
    settings.push(("top_surface_density", json!(50)));
    let (partial, _) = slice(&mesh, &settings);
    assert!(role_len(&partial, Role::SolidInfill, 4., 4., |_| true) > 10.);
    settings.pop();
    settings.push(("ensure_vertical_shell_thickness", json!(false)));
    let (off, _) = slice(&mesh, &settings);
    assert!(role_len(&off, Role::SparseInfill, 3.2, 4., |_| true) > 0.);
}

#[test]
fn gradual_infill_is_densest_near_the_top() {
    let mesh = cuboid(Vec3::new(100.0, 100.0, 0.0), Vec3::new(20.0, 20.0, 20.0));
    let (r, _) = slice(
        &mesh,
        &[
            ("sparse_infill_density", json!(40)),
            ("gradual_infill_steps", json!(2)),
            ("gradual_infill_step_height", json!(2.0)),
        ],
    );
    let top = r.layers.iter().filter(|l| l.paths.iter().any(|p| p.role == Role::SparseInfill)).map(|l| l.z);
    let top = top.fold(0.0, f64::max);
    let at = |dz: f64| role_len(&r, Role::SparseInfill, top - dz - 0.6, top - dz, |_| true);
    let (l0, l1, l2) = (at(0.0), at(2.6), at(8.0));
    assert!(l0 > l1 && l1 > l2, "{l0:.0} > {l1:.0} > {l2:.0}");
    assert!(l0 / l2 > 2.5, "{l0:.0} / {l2:.0}");
    // Bez stopniowania: jednakowo w całej wysokości.
    let (u, _) = slice(&mesh, &[("sparse_infill_density", json!(40))]);
    let lu = role_len(&u, Role::SparseInfill, top - 0.6, top, |_| true);
    assert!((lu - l0).abs() < 0.1 * lu, "{lu:.0} vs {l0:.0}");
}

/// Objętość ścieżek wypełnienia rzadkiego wg modelu przekroju linii [mm³].
fn sparse_volume(r: &SliceResult) -> f64 {
    let area = |w: f64, h: f64| (w - h) * h + std::f64::consts::PI * h * h / 4.0;
    r.layers
        .iter()
        .flat_map(|l| &l.paths)
        .filter(|p| p.role == Role::SparseInfill)
        .map(|p| len_mm(&p.points) * area(p.width, p.height))
        .sum()
}

fn infill_filament(r: &SliceResult, cfg: &config::ResolvedConfig) -> f64 {
    let job = gcode::JobInfo { printer: "t".into(), filament: "PLA".into(), process: "t".into(), ..Default::default() };
    let out = gcode::generate(r, cfg, &job);
    summarize(&out.text, &out.stats)["roles"]["Internal infill"]["filament_mm"].as_f64().unwrap()
}

#[test]
fn combined_infill_every_third_layer_with_matching_volume() {
    let mesh = cuboid(Vec3::new(100.0, 100.0, 0.0), Vec3::new(20.0, 20.0, 10.0));
    let base = [("layer_height", json!(0.1)), ("infill_combination_max_layer_height", json!(0.3))];
    let (plain, cfg_p) = slice(&mesh, &[base[0].clone(), base[1].clone(), ("infill_combination", json!(false))]);
    let (comb, cfg_c) = slice(&mesh, &[base[0].clone(), base[1].clone(), ("infill_combination", json!(true))]);
    // Warstwy z wypełnieniem rzadkim: co trzecia, ścieżki o wysokości 3 warstw.
    let with_sparse = |r: &SliceResult| -> Vec<usize> {
        r.layers.iter().filter(|l| l.paths.iter().any(|p| p.role == Role::SparseInfill)).map(|l| l.index).collect()
    };
    let lp = with_sparse(&plain);
    let lc = with_sparse(&comb);
    assert!(lc.len() * 3 <= lp.len() + 3 && lc.len() * 3 + 6 >= lp.len(), "{} vs {}", lc.len(), lp.len());
    assert!(lc.windows(2).all(|w| w[1] - w[0] == 3), "{lc:?}");
    // Prawie całe wypełnienie wysokimi liniami (poza grupą stykającą się z powłoką dolną / górną).
    let by_height = |h: f64| -> f64 {
        comb.layers
            .iter()
            .flat_map(|l| &l.paths)
            .filter(|p| p.role == Role::SparseInfill && (p.height - h).abs() < 1e-6)
            .map(|p| len_mm(&p.points))
            .sum()
    };
    let (tall, thin) = (by_height(0.3), by_height(0.1));
    assert!(thin < 0.15 * tall, "linie 0,3 mm: {tall:.0} mm, 0,1 mm: {thin:.0} mm");
    // Ta sama ilość materiału: poszerzona wysoka linia ma przekrój 3 niskich (model Slic3r), więc
    // objętość różni się tylko długością ścieżek (kotwice / łączniki); nigdy więcej niż bez łączenia.
    let (vp, vc) = (sparse_volume(&plain), sparse_volume(&comb));
    assert!((0.85..1.0 + 1e-9).contains(&(vc / vp)), "objętość {vc:.3} / {vp:.3} mm³ ({})", vc / vp);
    // G-code wytłacza objętość odpowiadającą wysokości ścieżek.
    let (fp, fc) = (infill_filament(&plain, &cfg_p), infill_filament(&comb, &cfg_c));
    assert!(((fc / vc) / (fp / vp) - 1.0).abs() < 0.01, "filament {fc:.1} / {fp:.1} mm");
}

/// Ścięty ostrosłup: podstawa `base`×`base`, góra `top`×`top`, wysokość `h`.
fn frustum(at: (f64, f64), base: f64, top: f64, h: f64) -> TriangleMesh {
    let (x, y) = at;
    let (b, t) = (base / 2.0, top / 2.0);
    TriangleMesh {
        vertices: vec![
            Vec3::new(x - b, y - b, 0.0),
            Vec3::new(x + b, y - b, 0.0),
            Vec3::new(x + b, y + b, 0.0),
            Vec3::new(x - b, y + b, 0.0),
            Vec3::new(x - t, y - t, h),
            Vec3::new(x + t, y - t, h),
            Vec3::new(x + t, y + t, h),
            Vec3::new(x - t, y + t, h),
        ],
        triangles: vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ],
    }
}

/// Ścieżki typu `role` w warstwach o Z w `[z0, z1]`: (liczba ruchów, łączna długość [mm]).
fn role_moves(r: &SliceResult, role: Role, z0: f64, z1: f64) -> (usize, f64) {
    let paths: Vec<_> = r
        .layers
        .iter()
        .filter(|l| l.z >= z0 - 1e-6 && l.z <= z1 + 1e-6)
        .flat_map(|l| &l.paths)
        .filter(|p| p.role == role)
        .collect();
    (paths.iter().map(|p| p.points.len().saturating_sub(1)).sum(), paths.iter().map(|p| len_mm(&p.points)).sum())
}

#[test]
fn vertical_shells_skip_slivers_and_follow_drafted_walls() {
    let on = [("ensure_vertical_shell_thickness", json!(true))];
    // Ściany prawie pionowe (pochylenie ~0,045 mm na warstwę × 5 warstw górnych): pas pod
    // obwodami węższy niż 2/3 linii – obwody go pokrywają, bez pełnego wypełnienia (wcześniej
    // poszerzany do zygzaka z odcinków ~0,3 mm).
    let (r, _) = slice(&frustum((110.0, 110.0), 20.0, 6.5, 30.0), &on);
    let (n, len) = role_moves(&r, Role::SolidInfill, 4.0, 24.0);
    assert!(len < 5.0, "pełne przy prawie pionowych ścianach: {n} ruchów, {len:.1} mm");
    // Wyraźny skos (~0,12 mm na warstwę): pas zostaje, ale drukowany wzdłuż ściany – długie
    // ruchy zamiast krótkich zygzaków w poprzek pasa.
    let (r, _) = slice(&frustum((110.0, 110.0), 20.0, 2.0, 15.0), &on);
    let (n, len) = role_moves(&r, Role::SolidInfill, 2.0, 10.0);
    assert!(len > 300.0, "pas pełnego wypełnienia: {len:.1} mm");
    assert!(len / n as f64 > 4.0, "średni ruch {:.2} mm ({n} ruchów, {len:.0} mm)", len / n as f64);
}

#[test]
fn internal_bridges_only_under_wide_roofs() {
    // Kostka 30×30×12 z dachem o łagodnym spadku (30 mm → 2 mm na 8 mm wysokości):
    // granica powłoki górnej przesuwa się co warstwę o ~0,35 mm – wąski pas nad rzadkim
    // wypełnieniem, oparty z boku na pełnym. To nie most wewnętrzny.
    let roof = merge([&cuboid(Vec3::new(110.0, 110.0, 0.0), Vec3::new(30.0, 30.0, 12.0)), &{
        let mut m = frustum((110.0, 110.0), 30.0, 2.0, 8.0);
        m.translate(Vec3::new(0.0, 0.0, 12.0));
        m
    }]);
    let (r, _) = slice(&roof, &[]);
    let layers = r.layers.iter().filter(|l| l.paths.iter().any(|p| p.role == Role::InternalBridgeInfill)).count();
    assert!(layers <= 2, "mosty wewnętrzne na {layers} warstwach");
    // Płaski strop: jedna warstwa mostu wewnętrznego na całej powierzchni.
    let (r, _) = slice(&cuboid(Vec3::new(110.0, 110.0, 0.0), Vec3::new(30.0, 30.0, 12.0)), &[]);
    let (n, len) = role_moves(&r, Role::InternalBridgeInfill, 0.0, 12.0);
    assert!(len > 500.0, "most wewnętrzny pod stropem: {len:.0} mm");
    assert!(len / n as f64 > 5.0, "średni ruch mostu {:.2} mm", len / n as f64);
}

#[test]
fn sparse_infill_lines_are_connected_along_the_boundary() {
    // Kostka z wycięciem w kształcie L: linie siatki łączone wzdłuż brzegu (także przez narożniki),
    // więc na warstwę przypada kilka ścieżek wypełnienia zamiast jednej na linię.
    let mesh = merge([
        &cuboid(Vec3::new(100.0, 100.0, 0.0), Vec3::new(30.0, 30.0, 10.0)),
        &cuboid(Vec3::new(130.0, 100.0, 0.0), Vec3::new(20.0, 10.0, 10.0)),
    ]);
    let (r, _) = slice(&mesh, &[("sparse_infill_pattern", json!("grid"))]);
    let layer = r.layers.iter().find(|l| (l.z - 5.0).abs() < 0.11).unwrap();
    let paths: Vec<_> = layer.paths.iter().filter(|p| p.role == Role::SparseInfill).collect();
    let lines = paths.iter().map(|p| p.points.len()).sum::<usize>() / 2;
    assert!(paths.len() <= 6, "{} ścieżek wypełnienia rzadkiego (~{lines} linii)", paths.len());
}
