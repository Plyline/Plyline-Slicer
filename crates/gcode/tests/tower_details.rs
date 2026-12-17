// SPDX-License-Identifier: AGPL-3.0-or-later
//! Szczegóły wieży czyszczącej i wielu materiałów z OrcaSlicera: typ wieży, ramming przy
//! zmianie ekstrudera, stemplowanie, styk materiałów, napełnianie przed wydrukiem, wieża bez
//! rzadkich warstw, kolejność cykliczna, filament ściany wieży, powłoki na styku regionów.

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::{Vec3, unscaled};
use mesh::TriangleMesh;
use mesh::paint::FacetPaint;
use serde_json::{Value, json};
use slicer::{Role, SliceObject, SliceResult};

fn cube(size: f64, at: (f64, f64)) -> TriangleMesh {
    let p = |x: f64, y: f64, z: f64| Vec3::new(at.0 + x * size, at.1 + y * size, z * size);
    let v = [
        p(0., 0., 0.),
        p(1., 0., 0.),
        p(1., 1., 0.),
        p(0., 1., 0.),
        p(0., 0., 1.),
        p(1., 0., 1.),
        p(1., 1., 1.),
        p(0., 1., 1.),
    ];
    let quads = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]];
    TriangleMesh::from_triangle_soup(
        quads.iter().flat_map(|q| [[v[q[0]], v[q[1]], v[q[2]]], [v[q[0]], v[q[2]], v[q[3]]]]),
    )
}

fn config(set: &[(&str, Value)]) -> ResolvedConfig {
    config2(set, &[])
}

/// Jak [`config`], z ustawieniami tylko filamentu 2 (`second`).
fn config2(set: &[(&str, Value)], second: &[(&str, Value)]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    let mut sel = Selection::new(
        "creality.k1.0.4",
        &["generic.filament.pla", "generic.filament.pla"],
        Some("generic.process.0.20.0.4"),
    );
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: set.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        extruder: None,
    });
    if !second.is_empty() {
        sel.user_layers.push(UserLayer {
            label: "second".into(),
            values: second.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            extruder: Some(1),
        });
    }
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

fn job() -> gcode::JobInfo {
    gcode::JobInfo { printer: "test".into(), filament: "PLA".into(), process: "0.20".into(), ..Default::default() }
}

/// Kostka 20 mm w (100, 100) z pomalowanymi filamentem 2 ścianami spełniającymi `face`.
fn painted(face: impl Fn(&[Vec3; 3]) -> bool) -> (TriangleMesh, FacetPaint) {
    let m = cube(20.0, (100.0, 100.0));
    let mut paint = FacetPaint::default();
    for i in 0..m.triangles.len() {
        if face(&m.triangle(i)) {
            FacetPaint::set(&mut paint.color, i, 2);
        }
    }
    (m, paint)
}

/// Ściana x = 120 pomalowana – zmiana filamentu na każdej warstwie.
fn side_painted() -> (TriangleMesh, FacetPaint) {
    painted(|t| t.iter().all(|v| (v.x - 120.0).abs() < 1e-9))
}

/// Góra pomalowana – zmiany tylko w kilku górnych warstwach.
fn top_painted() -> (TriangleMesh, FacetPaint) {
    painted(|t| t.iter().all(|v| (v.z - 20.0).abs() < 1e-9))
}

fn slice(m: &TriangleMesh, paint: &FacetPaint, cfg: &ResolvedConfig) -> SliceResult {
    slicer::slice_objects(
        &[SliceObject { mesh: m, config: None, ranges: vec![], paint: Some(paint), layer_profile: None }],
        cfg,
    )
    .unwrap()
}

fn word(l: &str, c: char) -> Option<f64> {
    l.split_whitespace().find(|w| w.starts_with(c)).and_then(|w| w[1..].parse().ok())
}

/// Osobne dysze (zmieniacz narzędzi) z wieżą.
fn multi_tool(extra: &[(&str, Value)]) -> ResolvedConfig {
    let mut set = vec![("single_extruder_multi_material", json!(false)), ("enable_prime_tower", json!(true))];
    set.extend(extra.iter().cloned());
    config(&set)
}

/// Suma E linii rammingu (od znacznika do pierwszej linii bez ruchu XY z wytłaczaniem).
fn ram_e(block: &str) -> f64 {
    block
        .lines()
        .skip(1)
        .filter(|l| !l.starts_with("M104"))
        .take_while(|l| l.starts_with("G1 X") && l.contains(" E"))
        .filter_map(|l| word(l, 'E'))
        .sum()
}

#[test]
fn type1_rams_filament_change_length_before_an_extruder_change() {
    // Orca `WipeTower` (typ 1), zmiana ekstrudera: `filament_change_length` mm starego filamentu
    // na wieży, studzenie do `filament_pre_cooling_temperature`, ruch wsteczny bez wytłaczania.
    let cfg = multi_tool(&[
        ("wipe_tower_type", json!("type1")),
        ("filament_change_length", json!(12.0)),
        ("filament_pre_cooling_temperature", json!(170)),
        ("filament_ramming_travel_time", json!(0.2)),
    ]);
    let (m, paint) = side_painted();
    let r = slice(&m, &paint, &cfg);
    let out = gcode::generate(&r, &cfg, &job());
    let t = &out.text;
    let n = out.stats.tool_changes;
    assert!(n > 0);
    assert_eq!(t.matches("; CP TOOLCHANGE UNLOAD (ramming)").count(), n);
    // Bez wyładowania do rurki chłodzącej (osobne dysze).
    assert!(!t.contains("; CP TOOLCHANGE LOAD"));
    for block in t.split("; CP TOOLCHANGE UNLOAD (ramming)").skip(1) {
        assert!(block.lines().nth(1).unwrap().starts_with("M104 S170"), "{}", &block[..200]);
        let e = ram_e(block);
        assert!((e - 12.0).abs() < 0.05, "E {e}");
        // Ruch wsteczny po rammingu: przejazd bez E przed retrakcją.
        let after: Vec<&str> = block.lines().skip(1).filter(|l| !l.starts_with("M104")).collect();
        let k = after.iter().position(|l| !(l.starts_with("G1 X") && l.contains(" E"))).unwrap();
        assert!(after[k].starts_with("G1 X") && !after[k].contains(" E"), "{}", after[k]);
    }
    // Typ 2 bez `filament_multitool_ramming` – bez rammingu.
    let cfg = multi_tool(&[("filament_change_length", json!(12.0))]);
    let out = gcode::generate(&slice(&m, &paint, &cfg), &cfg, &job());
    assert!(!out.text.contains("CP TOOLCHANGE UNLOAD"));
}

#[test]
fn multitool_ramming_on_type2_tower() {
    // Orca `filament_multitool_ramming` (`WipeTower2::set_extruder`): objętość z przepływem,
    // linia 2× szersza, bez wyładowania.
    let cfg = multi_tool(&[
        ("filament_multitool_ramming", json!(true)),
        ("filament_multitool_ramming_volume", json!(15.0)),
        ("filament_multitool_ramming_flow", json!(5.0)),
    ]);
    let (m, paint) = side_painted();
    let r = slice(&m, &paint, &cfg);
    let lane = r.layers.iter().flat_map(|l| &l.paths).find(|p| p.ramming).unwrap();
    let tower = r.layers[3].paths.iter().find(|p| p.role == Role::WipeTower && !p.ramming).unwrap();
    assert!((lane.width - 2.0 * tower.width).abs() < 0.05, "{} {}", lane.width, tower.width);
    let out = gcode::generate(&r, &cfg, &job());
    let t = &out.text;
    assert_eq!(t.matches("; CP TOOLCHANGE UNLOAD (ramming)").count(), out.stats.tool_changes);
    assert!(!t.contains("; CP TOOLCHANGE LOAD"));
    let fil_area = std::f64::consts::PI * 1.75f64.powi(2) / 4.0;
    let block = t.split("; CP TOOLCHANGE UNLOAD (ramming)").nth(1).unwrap();
    let vol = ram_e(block) * fil_area;
    assert!((vol - 15.0).abs() < 0.3, "{vol} mm³");
    // Przepływ 5 mm³/s: F = 5 / pole linii × 60.
    let f = block.lines().nth(1).and_then(|l| word(l, 'F')).unwrap();
    let area = (lane.width - lane.height) * lane.height + std::f64::consts::PI * lane.height.powi(2) / 4.0;
    assert!((f - 5.0 / area * 60.0).abs() < 2.0, "F{f}");
}

#[test]
fn stamping_between_cooling_moves() {
    // Orca `filament_stamping_distance`: między ruchami chłodzącymi (od drugiego) filament wsuwany
    // o odległość + połowę rurki chłodzącej i wyciągany; bilans wyładowania bez zmian.
    let base = [
        ("single_extruder_multi_material", json!(true)),
        ("enable_filament_ramming", json!(true)),
        ("cooling_tube_length", json!(5.0)),
        ("filament_cooling_moves", json!(4)),
    ];
    let mut set = base.to_vec();
    set.extend([("filament_stamping_distance", json!(20.0)), ("filament_stamping_loading_speed", json!(30.0))]);
    let cfg = config(&set);
    let (m, paint) = side_painted();
    let r = slice(&m, &paint, &cfg);
    let out = gcode::generate(&r, &cfg, &job());
    let t = &out.text;
    let block = t.split("; CP TOOLCHANGE UNLOAD").nth(1).unwrap();
    let block = &block[..block.find("\nT").unwrap()];
    // 3 stemplowania (ruchy chłodzące 2–4): wyciągnięcie 20 + 5/2 = 22,5 mm.
    assert_eq!(block.lines().filter(|l| l.starts_with("G1 E-22.5 ")).count(), 3, "{block}");
    // Wsuwanie: 17,5 mm z prędkością stemplowania (30 mm/s) z ruchem w X.
    assert_eq!(block.lines().filter(|l| l.starts_with("G1 X") && l.contains(" E17.5 ")).count(), 3, "{block}");
    // Bez stemplowania tego nie ma.
    let plain = config(&base);
    let out = gcode::generate(&slice(&m, &paint, &plain), &plain, &job());
    assert!(!out.text.contains("G1 E-22.5 "));
}

#[test]
fn tower_interface_purges_hotter_with_pre_extrusion() {
    // Orca `enable_tower_interface_features` (`WipeTower2::tool_change`): M109 do temperatury
    // styku, wstępne wytłoczenie przy F600, po pasie powrót do zwykłej temperatury.
    let set = [
        ("enable_tower_interface_features", json!(true)),
        ("filament_tower_interface_print_temp", json!(235)),
        ("filament_tower_interface_pre_extrusion_dist", json!(8.0)),
        ("filament_tower_interface_pre_extrusion_length", json!(2.0)),
        (
            "toolchange_gcode",
            json!(
                "; iface={is_prime_tower_interface} t={filament_tower_interface_print_temp} cool={filament_cooling_before_tower[0]}\nT[next_extruder]"
            ),
        ),
    ];
    let cfg = config(&set);
    let (m, paint) = side_painted();
    let r = slice(&m, &paint, &cfg);
    assert!(r.layers.iter().flat_map(|l| &l.paths).any(|p| p.tower_interface));
    let out = gcode::generate(&r, &cfg, &job());
    let t = &out.text;
    let n = out.stats.tool_changes;
    assert_eq!(t.matches("M109 S235 ; tower interface").count(), n);
    assert!(t.contains("; iface=true t=235 cool=0"), "{}", t.lines().find(|l| l.starts_with("; iface")).unwrap_or(""));
    for block in t.split("M109 S235 ; tower interface").skip(1) {
        let pre = block.lines().nth(1).unwrap();
        assert!(pre.starts_with("G1 X") && pre.ends_with(" F600") && word(pre, 'E') == Some(2.0), "{pre}");
        // Po pasie: powrót do temperatury druku (215 °C PLA) przed następną zmianą.
        let rest = &block[..block.find("\nT").unwrap_or(block.len())];
        assert!(rest.contains("M104 S215"), "{rest}");
    }
    // Chłodzenie w trakcie wieży: M104 od razu po M109.
    let mut set = set.to_vec();
    set.push(("enable_tower_interface_cooldown_during_tower", json!(true)));
    let cfg = config(&set);
    let out = gcode::generate(&slice(&m, &paint, &cfg), &cfg, &job());
    assert_eq!(out.text.matches("M109 S235 ; tower interface\nM104 S215\n").count(), out.stats.tool_changes);
    // Wyłączone – zwykła temperatura i zmienne G-code bez styku.
    let cfg = config(&[set[4].clone()]);
    let out = gcode::generate(&slice(&m, &paint, &cfg), &cfg, &job());
    assert!(!out.text.contains("tower interface"));
    assert!(out.text.contains("; iface=false"));
}

#[test]
fn priming_all_filaments_at_the_front_edge() {
    // Orca / PrusaSlicer `single_extruder_multi_material_priming` (wieża typu 2): na początku
    // pierwszej warstwy każdy filament na przedniej krawędzi stołu, ostatni ten, którym zaczyna
    // się wydruk.
    let cfg = config(&[
        ("single_extruder_multi_material_priming", json!(true)),
        ("start_gcode", json!("; priming={has_single_extruder_multi_material_priming}")),
    ]);
    let (m, paint) = side_painted();
    let r = slice(&m, &paint, &cfg);
    let first = &r.layers[0].paths;
    let prime: Vec<_> = first.iter().take_while(|p| p.points.iter().all(|q| unscaled(q.y) < 30.0)).collect();
    assert_eq!(prime.len(), 2);
    let next = first[2].extruder;
    assert_eq!(prime[1].extruder, next);
    assert_ne!(prime[0].extruder, next);
    let out = gcode::generate(&r, &cfg, &job());
    assert!(out.text.contains("; priming=true"));
    // Typ 1 (Bambu) – bez napełniania.
    let cfg = config(&[("single_extruder_multi_material_priming", json!(true)), ("wipe_tower_type", json!("type1"))]);
    let r = slice(&m, &paint, &cfg);
    assert!(r.layers[0].paths.iter().all(|p| p.points.iter().any(|q| unscaled(q.y) > 30.0)));
}

#[test]
fn no_sparse_layers_prints_the_tower_only_on_changes() {
    // Orca `wipe_tower_no_sparse_layers`: warstwy bez zmian bez wieży, wieża na warstwie ze
    // zmianą leży na poprzedniej warstwie wieży (niżej niż wydruk).
    let cfg = config(&[("wipe_tower_no_sparse_layers", json!(true))]);
    // Dół i góra pomalowane: zmiany na granicach (kilka dolnych i górnych warstw).
    let (m, paint) = painted(|t| t.iter().all(|v| v.z.abs() < 1e-9) || t.iter().all(|v| (v.z - 20.0).abs() < 1e-9));
    let r = slice(&m, &paint, &cfg);
    let has_tower = |l: &slicer::LayerToolpaths| l.paths.iter().any(|p| p.role == Role::WipeTower);
    // Warstwy ze zmianą filamentu (także na granicy warstw).
    let mut cur = None;
    let mut changes = Vec::new();
    for l in &r.layers {
        let mut changed = false;
        for p in l.paths.iter().filter(|p| !p.ramming) {
            changed |= cur.is_some_and(|c| c != p.extruder);
            cur = Some(p.extruder);
        }
        if changed {
            changes.push(l.index);
        }
    }
    assert!(changes.len() >= 2 && changes[1] > changes[0] + 5, "{changes:?}");
    for l in &r.layers[1..] {
        assert_eq!(has_tower(l), changes.contains(&l.index), "warstwa {}", l.index);
    }
    // Druga warstwa ze zmianą (nad warstwami bez wieży): wieża k-tą warstwą wieży, na
    // warstwie wieży poniżej.
    let li = changes[1];
    let tower: Vec<_> = r.layers[li].paths.iter().filter(|p| p.role == Role::WipeTower).collect();
    let h = r.layers[li].height;
    let k = if changes[0] == 0 { 1 } else { 2 };
    let z_tower = r.layers[0].z + k as f64 * h;
    let want = z_tower - r.layers[li].z;
    assert!(want < -1.0, "{want}");
    for p in &tower {
        assert_eq!(p.attrs.len(), p.points.len());
        assert!(p.attrs.iter().all(|a| (a.dz - want).abs() < 1e-6), "{:?} {want}", p.attrs.first());
    }
    assert!(r.warnings.iter().any(|w| w.contains("no sparse layers")), "{:?}", r.warnings);
    // G-code: wieża drukowana na Z poniżej warstwy.
    let out = gcode::generate(&r, &cfg, &job());
    assert!(
        out.text.lines().any(|l| l.starts_with("G1 Z") && word(l, 'Z').is_some_and(|z| (z - z_tower).abs() < 1e-3)),
        "{z_tower}"
    );
    // Bez opcji – wieża na każdej warstwie do ostatniej zmiany.
    let cfg = config(&[]);
    let r = slice(&m, &paint, &cfg);
    assert!(r.layers[..=changes[1]].iter().all(has_tower));
}

#[test]
fn cyclic_order_and_tower_wall_filament() {
    let (m, paint) = side_painted();
    let plain = config(&[]);
    let base = gcode::generate(&slice(&m, &paint, &plain), &plain, &job()).stats.tool_changes;
    // Orca `toolchange_ordering` = cyclic: każda warstwa (poza pierwszą) od filamentu 1.
    let set = |wall: i64| {
        config(&[
            ("toolchange_ordering", json!("cyclic")),
            ("wipe_tower_filament", json!(wall)),
            ("prime_tower_skip_points", json!(false)),
        ])
    };
    let cfg = set(2);
    let r = slice(&m, &paint, &cfg);
    for l in &r.layers[1..] {
        let first = l.paths.iter().find(|p| p.role != Role::WipeTower).unwrap();
        assert_eq!(first.extruder, 0, "warstwa {}", l.index);
    }
    let cyclic = gcode::generate(&r, &cfg, &job()).stats.tool_changes;
    assert!(cyclic > base + r.layers.len() / 2, "{cyclic} vs {base}");
    // Orca `wipe_tower_filament`: ściana i rzadka część wieży (ścieżki zamknięte) tym filamentem.
    for (wall, tool) in [(2, 1), (1, 0)] {
        let r = slice(&m, &paint, &set(wall));
        for l in &r.layers[1..r.layers.len() - 1] {
            let closed: Vec<usize> =
                l.paths.iter().filter(|p| p.role == Role::WipeTower && p.closed).map(|p| p.extruder).collect();
            assert!(!closed.is_empty() && closed.iter().all(|&e| e == tool), "warstwa {}: {closed:?}", l.index);
        }
    }
}

#[test]
fn interface_shells_add_solid_layers_between_filament_regions() {
    // Orca / PrusaSlicer `interface_shells`: górne powłoki filamentu 1 pod pomalowaną górą.
    let (m, paint) = top_painted();
    let count = |cfg: &ResolvedConfig| {
        slice(&m, &paint, cfg)
            .layers
            .iter()
            .flat_map(|l| &l.paths)
            .filter(|p| p.extruder == 0 && matches!(p.role, Role::TopSolidInfill | Role::SolidInfill))
            .count()
    };
    let off = count(&config(&[]));
    let on = count(&config(&[("interface_shells", json!(true))]));
    assert!(on > off, "{on} vs {off}");
}

#[test]
fn rotated_rib_and_cone_towers_stay_on_the_bed() {
    let (m, paint) = side_painted();
    for (wall, angle) in [("rib", 30.0), ("cone", 0.0), ("rectangle", 45.0)] {
        let cfg = config(&[("wipe_tower_wall_type", json!(wall)), ("wipe_tower_rotation_angle", json!(angle))]);
        let r = slice(&m, &paint, &cfg);
        let tower: Vec<_> =
            r.layers.iter().flat_map(|l| &l.paths).filter(|p| matches!(p.role, Role::WipeTower | Role::Brim)).collect();
        assert!(!tower.is_empty());
        for q in tower.iter().flat_map(|p| &p.points) {
            let (x, y) = (unscaled(q.x), unscaled(q.y));
            assert!((0.0..=220.0).contains(&x) && (0.0..=220.0).contains(&y), "{wall}: {x} {y}");
            // Wieża nie nachodzi na kostkę.
            assert!(!((99.0..121.0).contains(&x) && (99.0..121.0).contains(&y)), "{wall}: {x} {y}");
        }
        let out = gcode::generate(&r, &cfg, &job());
        assert!(out.stats.tool_changes > 0);
    }
}

/// Linie G-code z bieżącym Z i Z warstwy (z komentarza `;Z:`).
fn with_z(t: &str) -> Vec<(&str, f64, f64)> {
    let (mut z, mut layer) = (0.0, 0.0);
    t.lines()
        .map(|l| {
            if let Some(v) = l.strip_prefix(";Z:").and_then(|v| v.trim().parse().ok()) {
                layer = v;
            }
            if l.starts_with("G1") || l.starts_with("G0") {
                if let Some(v) = word(l, 'Z') {
                    z = v;
                }
            }
            (l, z, layer)
        })
        .collect()
}

#[test]
fn pre_cooled_nozzle_is_reheated_when_used_again() {
    // Ramming z `filament_pre_cooling_temperature` studzi dyszę; przy powrocie do niej M109 do
    // temperatury druku, nawet gdy druga dysza ma tę samą temperaturę.
    let set = [
        ("wipe_tower_type", json!("type1")),
        ("filament_change_length", json!(5.0)),
        ("filament_pre_cooling_temperature", json!(170)),
    ];
    let cfg = multi_tool(&set);
    let (m, paint) = side_painted();
    let out = gcode::generate(&slice(&m, &paint, &cfg), &cfg, &job());
    let t = &out.text;
    let n = out.stats.tool_changes;
    assert!(n >= 3);
    // Po każdej zmianie (linia `T` po starcie) czekanie na temperaturę druku przed drukiem.
    let body = &t[t.find(";LAYER_CHANGE").unwrap()..];
    let lines: Vec<&str> = body.lines().collect();
    let mut changes = 0;
    for (i, l) in lines.iter().enumerate() {
        if !(l.starts_with('T') && l[1..].trim().parse::<usize>().is_ok()) {
            continue;
        }
        changes += 1;
        let head: Vec<&&str> = lines[i + 1..]
            .iter()
            .take_while(|l| !(l.starts_with("G1 X") && word(l, 'E').is_some_and(|e| e > 0.0)))
            .collect();
        assert!(head.iter().any(|l| l.starts_with("M109") && l.contains("S215")), "{l}: {head:?}");
    }
    assert_eq!(changes, n);
    // Zapobieganie wyciekom: czuwanie nie wyższe niż temperatura po studzeniu.
    let mut ooze = set.to_vec();
    ooze.push(("ooze_prevention", json!(true)));
    let cfg = multi_tool(&ooze);
    let out = gcode::generate(&slice(&m, &paint, &cfg), &cfg, &job());
    for l in out.text.lines().filter(|l| l.contains("standby (ooze prevention)")) {
        assert!(word(l, 'S').unwrap() <= 170.0, "{l}");
    }
}

#[test]
fn interface_temperature_restore_waits_and_is_clamped() {
    let (m, paint) = side_painted();
    // Temperatura styku niższa niż druku – powrót z czekaniem (M109).
    let cfg = config(&[
        ("enable_tower_interface_features", json!(true)),
        ("filament_tower_interface_print_temp", json!(200)),
    ]);
    let out = gcode::generate(&slice(&m, &paint, &cfg), &cfg, &job());
    let n = out.stats.tool_changes;
    assert_eq!(out.text.matches("M109 S200 ; tower interface").count(), n);
    for block in out.text.split("M109 S200 ; tower interface").skip(1) {
        let rest = &block[..block.find("\nT").unwrap_or(block.len())];
        assert!(rest.contains("M109 S215"), "{rest}");
    }
    // Przycięta do górnej temperatury filamentu.
    let cfg = config(&[
        ("enable_tower_interface_features", json!(true)),
        ("filament_tower_interface_print_temp", json!(300)),
        ("nozzle_temperature_range_high", json!(240)),
    ]);
    let out = gcode::generate(&slice(&m, &paint, &cfg), &cfg, &job());
    assert!(out.text.contains("M109 S240 ; tower interface") && !out.text.contains("S300"));
}

#[test]
fn interface_pre_extrusion_follows_the_rotated_tower() {
    // Wstępne wytłoczenie wzdłuż pierwszego odcinka pasa (oś wieży), przycięte do niego.
    let cfg = config(&[
        ("enable_tower_interface_features", json!(true)),
        ("filament_tower_interface_pre_extrusion_dist", json!(1000.0)),
        ("filament_tower_interface_pre_extrusion_length", json!(2.0)),
        ("filament_tower_interface_print_temp", json!(230)),
        ("wipe_tower_rotation_angle", json!(90.0)),
    ]);
    let (m, paint) = side_painted();
    let r = slice(&m, &paint, &cfg);
    let tower: Vec<(f64, f64)> = r
        .layers
        .iter()
        .flat_map(|l| &l.paths)
        .filter(|p| p.role == Role::WipeTower)
        .flat_map(|p| &p.points)
        .map(|q| (unscaled(q.x), unscaled(q.y)))
        .collect();
    let lo = |f: fn(&(f64, f64)) -> f64| tower.iter().map(f).fold(f64::MAX, f64::min);
    let hi = |f: fn(&(f64, f64)) -> f64| tower.iter().map(f).fold(f64::MIN, f64::max);
    let (x0, y0, x1, y1) = (lo(|q| q.0), lo(|q| q.1), hi(|q| q.0), hi(|q| q.1));
    let out = gcode::generate(&r, &cfg, &job());
    let lines: Vec<&str> = out.text.lines().collect();
    let mut seen = 0;
    for (i, l) in lines.iter().enumerate() {
        if !l.starts_with("M109") || !l.ends_with("; tower interface") {
            continue;
        }
        let pre = lines[i + 1];
        assert!(pre.ends_with(" F600"), "{pre}");
        let (x, y) = (word(pre, 'X').unwrap(), word(pre, 'Y').unwrap());
        assert!(x >= x0 - 1e-3 && x <= x1 + 1e-3 && y >= y0 - 1e-3 && y <= y1 + 1e-3, "{pre} vs {x0} {y0} {x1} {y1}");
        // Obrót o 90°: linie pasa biegną wzdłuż Y – X się nie zmienia.
        let prev_x = lines[..i].iter().rev().find_map(|l| word(l, 'X')).unwrap();
        assert!((x - prev_x).abs() < 1e-3, "{pre}");
        seen += 1;
    }
    assert!(seen > 0);
}

#[test]
fn type1_interface_only_where_a_material_appears() {
    // Orca `WipeTower` (typ 1): styk (`WipeTowerLayerType::Contact`) tylko na warstwie, na której
    // pojawia się rodzaj filamentu nieobecny na poprzedniej – tu PETG na pomalowanej górze.
    let set = [
        ("wipe_tower_type", json!("type1")),
        ("enable_tower_interface_features", json!(true)),
        ("filament_tower_interface_print_temp", json!(250)),
    ];
    // Oba rodzaje na każdej warstwie – styk tylko na pierwszej warstwie (przed nią nic nie było).
    let (m, paint) = side_painted();
    let cfg = config2(&set, &[("filament_type", json!("PETG"))]);
    let out = gcode::generate(&slice(&m, &paint, &cfg), &cfg, &job());
    assert!(out.stats.tool_changes >= 3, "{}", out.stats.tool_changes);
    assert!(out.text.matches("; tower interface").count() <= 1);
    // Typ 2: każda warstwa ze zmianami.
    let cfg = config2(&set[1..], &[("filament_type", json!("PETG"))]);
    let out = gcode::generate(&slice(&m, &paint, &cfg), &cfg, &job());
    assert_eq!(out.text.matches("; tower interface").count(), out.stats.tool_changes);
}

#[test]
fn lowered_tower_retracts_and_rises_before_leaving_and_changing() {
    // Bez rzadkich warstw: G-code zmiany na wysokości warstwy, przed podniesieniem z wieży retrakcja.
    let cfg = config(&[("wipe_tower_no_sparse_layers", json!(true))]);
    let (m, paint) = painted(|t| t.iter().all(|v| v.z.abs() < 1e-9) || t.iter().all(|v| (v.z - 20.0).abs() < 1e-9));
    let out = gcode::generate(&slice(&m, &paint, &cfg), &cfg, &job());
    let lines = with_z(&out.text);
    let mut lowered = 0;
    for (i, &(l, z, layer)) in lines.iter().enumerate() {
        if l.starts_with('T') && l[1..].trim().parse::<usize>().is_ok() {
            assert!(z >= layer - 1e-6, "{l} at Z{z} below layer {layer}");
        }
        // Podniesienie z obniżonej wieży: wcześniej retrakcja (ostatni ruch E ujemny).
        if i > 0 && l.starts_with("G1 Z") && lines[i - 1].1 > 0.0 && lines[i - 1].1 < layer - 0.1 && z >= layer - 1e-6 {
            lowered += 1;
            let last_e = lines[..i].iter().rev().find_map(|(l, _, _)| {
                (l.starts_with("G1") && l.contains(" E") || l.starts_with("G1 E")).then(|| word(l, 'E')).flatten()
            });
            assert!(last_e.is_some_and(|e| e < 0.0), "line {i}: {l} after {:?}", &lines[i.saturating_sub(3)..i]);
        }
    }
    assert!(lowered > 0);
}

#[test]
fn cone_that_does_not_fit_falls_back_to_a_plain_tower() {
    // Stożek tan(45°) × 40 mm = 40 mm promienia (80 mm w Y) nie mieści się w pasie 60 mm przed
    // prostopadłościanem zajmującym resztę stołu (zwykła wieża – tak).
    let p = |x: f64, y: f64, z: f64| Vec3::new(5.0 + x * 210.0, 60.0 + y * 155.0, z * 40.0);
    let v = [
        p(0., 0., 0.),
        p(1., 0., 0.),
        p(1., 1., 0.),
        p(0., 1., 0.),
        p(0., 0., 1.),
        p(1., 0., 1.),
        p(1., 1., 1.),
        p(0., 1., 1.),
    ];
    let quads = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]];
    let m = TriangleMesh::from_triangle_soup(
        quads.iter().flat_map(|q| [[v[q[0]], v[q[1]], v[q[2]]], [v[q[0]], v[q[2]], v[q[3]]]]),
    );
    let mut paint = FacetPaint::default();
    for i in 0..m.triangles.len() {
        if m.triangle(i).iter().all(|v| (v.x - 215.0).abs() < 1e-9) {
            FacetPaint::set(&mut paint.color, i, 2);
        }
    }
    let cfg = config(&[
        ("wipe_tower_wall_type", json!("cone")),
        ("wipe_tower_cone_angle", json!(90.0)),
        ("layer_height", json!(0.3)),
    ]);
    let r = slice(&m, &paint, &cfg);
    assert!(r.warnings.iter().any(|w| w.contains("stabilization cone")), "{:?}", r.warnings);
    assert!(r.layers.iter().any(|l| l.paths.iter().any(|p| p.role == Role::WipeTower)));
}

#[test]
fn priming_is_skipped_near_objects_and_flushes_in_printer_mode() {
    // Kostka przy przedniej krawędzi: linie napełniania weszłyby w skirt / brim – pominięte.
    let m = cube(20.0, (20.0, 6.0));
    let mut paint = FacetPaint::default();
    for i in 0..m.triangles.len() {
        if m.triangle(i).iter().all(|v| (v.x - 40.0).abs() < 1e-9) {
            FacetPaint::set(&mut paint.color, i, 2);
        }
    }
    let cfg = config(&[("single_extruder_multi_material_priming", json!(true))]);
    let r = slice(&m, &paint, &cfg);
    assert!(r.warnings.iter().any(|w| w.contains("priming of all extruders skipped")), "{:?}", r.warnings);
    assert!(r.layers[0].paths.iter().all(|p| p.points.iter().any(|q| unscaled(q.y) > 3.0)));
    // Płukanie w drukarce (`purge_in_prime_tower` wyłączone): ostatnie pole napełnia, resztę
    // płucze G-code zmiany.
    let (m, paint) = side_painted();
    let cfg =
        config(&[("single_extruder_multi_material_priming", json!(true)), ("purge_in_prime_tower", json!(false))]);
    let r = slice(&m, &paint, &cfg);
    let prime: Vec<_> = r.layers[0].paths.iter().take(2).collect();
    assert!(prime.iter().all(|p| p.points.iter().all(|q| unscaled(q.y) < 30.0)));
    assert!(prime[1].flush > 0.0, "{}", prime[1].flush);
    // IDEX kopia / lustro – bez napełniania.
    let cfg = config(&[("single_extruder_multi_material_priming", json!(true)), ("imex_parallel_mode", json!("copy"))]);
    let r = slice(&m, &paint, &cfg);
    assert!(r.warnings.iter().any(|w| w.contains("IDEX/IQEX")), "{:?}", r.warnings);
    assert!(r.layers[0].paths.iter().all(|p| p.points.iter().any(|q| unscaled(q.y) > 30.0)));
}

#[test]
fn type1_on_a_non_bambu_single_nozzle_printer_flushes_in_the_printer() {
    // Orca `Print::_make_wipe_tower` (Print.cpp:5646): typ 1 także poza Bambu – płukanie
    // `flush_length` w G-code zmiany, na wieży `filament_prime_volume` (bez ustawienia –
    // `prime_volume`).
    let cfg = config(&[
        ("wipe_tower_type", json!("type1")),
        ("toolchange_gcode", json!("; flush {flush_length}\nT[next_extruder]")),
    ]);
    let (m, paint) = side_painted();
    let r = slice(&m, &paint, &cfg);
    assert!(r.layers.iter().flat_map(|l| &l.paths).any(|p| p.flush > 0.0));
    let out = gcode::generate(&r, &cfg, &job());
    assert!(out.text.lines().any(|l| l.starts_with("; flush ") && word(&l[2..], 'f').is_none() && !l.ends_with(" 0")));
    let p = slicer::params::PurgeParams::from_config(&cfg);
    assert_eq!(p.mode, slicer::params::PurgeMode::Bambu);
    assert_eq!(p.prime_for(1), p.prime_volume);
    let cfg = config(&[("wipe_tower_type", json!("type1")), ("filament_prime_volume", json!(30.0))]);
    assert_eq!(slicer::params::PurgeParams::from_config(&cfg).prime_for(1), 30.0);
}
