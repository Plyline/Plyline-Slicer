// SPDX-License-Identifier: AGPL-3.0-or-later
//! Ustawienia przeniesione z OrcaSlicera: własny G-code (początek pliku, zdjęcie poklatkowe,
//! zmiana typu linii), zmiana filamentu (ręczna, prąd ekstrudera, długa retrakcja przed cięciem,
//! czas zmiany narzędzia), wieża (prędkość płukania), filamenty typów linii, siatka stołu
//! i nazwa pliku z szablonu.

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, UserLayer, resolve};
use core_geom::Vec3;
use mesh::TriangleMesh;
use mesh::paint::FacetPaint;
use mesh::primitives::cuboid;
use serde_json::{Value, json};
use slicer::{Role, SliceObject, SliceResult};

fn config_with(printer: &str, set: &[(&str, Value)], per: &[(usize, &[(&str, Value)])]) -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    let mut sel =
        Selection::new(printer, &["generic.filament.pla", "generic.filament.pla"], Some("generic.process.0.20.0.4"));
    sel.user_layers.push(UserLayer {
        label: "test".into(),
        values: set.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        extruder: None,
    });
    for (e, values) in per {
        sel.user_layers.push(UserLayer {
            label: format!("filament {e}"),
            values: values.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            extruder: Some(*e),
        });
    }
    let cfg = resolve(&lib, Schema::builtin(), &sel).unwrap();
    assert!(!cfg.has_errors(), "{:?}", cfg.diagnostics);
    cfg
}

fn config(set: &[(&str, Value)]) -> ResolvedConfig {
    config_with("creality.k1.0.4", set, &[])
}

fn job() -> gcode::JobInfo {
    gcode::JobInfo { printer: "t".into(), filament: "PLA".into(), process: "0.20".into(), ..Default::default() }
}

fn cube(size: f64) -> TriangleMesh {
    cuboid(Vec3::new(100.0, 100.0, 0.0), Vec3::new(size, size, size))
}

/// Kostka 20 mm ze ścianą x = 120 pomalowaną filamentem 2 (zmiana na każdej warstwie).
fn painted(cfg: &ResolvedConfig) -> SliceResult {
    let m = cube(20.0);
    let mut paint = FacetPaint::default();
    for i in 0..m.triangles.len() {
        if m.triangle(i).iter().all(|v| (v.x - 120.0).abs() < 1e-9) {
            FacetPaint::set(&mut paint.color, i, 2);
        }
    }
    slicer::slice_objects(
        &[SliceObject { mesh: &m, config: None, ranges: vec![], paint: Some(&paint), layer_profile: None }],
        cfg,
    )
    .unwrap()
}

fn plain(cfg: &ResolvedConfig, size: f64) -> SliceResult {
    slicer::slice(&cube(size), cfg).unwrap()
}

#[test]
fn file_start_gcode_is_the_first_line_with_print_stats() {
    let cfg = config(&[("file_start_gcode", json!("; FS {print_time} {total_layer_count} {used_filament > 0}"))]);
    let out = gcode::generate(&plain(&cfg, 10.0), &cfg, &job());
    let first = out.text.lines().next().unwrap();
    assert_eq!(first, format!("; FS {} {} true", gcode::short_time(out.stats.time_s), out.stats.layers));
    assert!(out.warnings.iter().all(|w| !w.contains("template")), "{:?}", out.warnings);
}

#[test]
fn timelapse_gcode_at_layer_change_or_end_of_layer() {
    let tl = ("time_lapse_gcode", json!("; TIMELAPSE {layer_num} {layer_z}\nG1 Z{layer_z + 5}"));
    let after = ("layer_change_gcode", json!("; AFTER {layer_num}"));
    // CoreXY: po zmianie warstwy, przed G-code po zmianie warstwy.
    let cfg = config(&[tl.clone(), after.clone()]);
    let r = plain(&cfg, 10.0);
    let t = gcode::generate(&r, &cfg, &job()).text;
    assert_eq!(t.lines().filter(|l| l.starts_with("; TIMELAPSE ")).count(), r.layers.len());
    let i = t.find("; TIMELAPSE 1 ").unwrap();
    assert!(t[i..].find("; AFTER 1").unwrap() < t[i..].find(";TYPE:").unwrap());
    // Po zdjęciu głowica wraca z wysokości z G-code (ruch Z przed dalszym drukiem).
    let rest = &t[i..];
    let first_e = rest.find(" E0.6 ").unwrap();
    assert!(rest[..first_e].contains("\nG1 Z0.4 "), "{}", &rest[..first_e]);
    // Drukarka z ruchomym stołem: na końcu warstwy (po ostatniej ścieżce, przed zmianą warstwy).
    let cart = config(&[tl.clone(), after, ("kinematics", json!("cartesian"))]);
    let t = gcode::generate(&plain(&cart, 10.0), &cart, &job()).text;
    let i = t.find("; TIMELAPSE 0 ").unwrap();
    assert!(i > t.find(";TYPE:").unwrap() && i < t.find("; AFTER 1").unwrap());
    // Bambu: nagrywa firmware – bez wstawiania.
    let bambu = config_with("bambu.a1.0.4", &[tl], &[]);
    let t = gcode::generate(&plain(&bambu, 10.0), &bambu, &job()).text;
    assert!(!t.lines().any(|l| l.starts_with("; TIMELAPSE")));
}

#[test]
fn heat_detection_only_considers_active_commands() {
    let start = |code: &str| {
        let cfg = config(&[("start_gcode", json!(code))]);
        let out = gcode::generate(&plain(&cfg, 2.0), &cfg, &job()).checked().unwrap();
        out.text.split_once(";LAYER_CHANGE").unwrap().0.to_string()
    };
    for code in [
        "G28\n; M104 M140 START_PRINT",
        "G28\n{if false}M109 S210\nM190 S60{endif}",
        "M117 PRINT_START M104 M140\nM1090",
    ] {
        let header = start(code);
        for cmd in ["M104 S", "M140 S", "M109 S", "M190 S"] {
            assert!(header.lines().any(|l| l.starts_with(cmd)), "{cmd} missing for {code}");
        }
    }
    for code in ["  print_start BED=60", "m109S210\nm190 S60"] {
        let header = start(code);
        assert!(!header.lines().any(|l| l.starts_with("M109 ") || l.starts_with("M190 ")), "{header}");
    }
}

#[test]
fn invalid_templates_block_output() {
    for code in ["M109 S{unknown_temperature}", "M109 S{nozzle_temperature", "{if true}G28"] {
        let cfg = config(&[("start_gcode", json!(code))]);
        let out = gcode::generate(&plain(&cfg, 2.0), &cfg, &job());
        assert!(out.text.is_empty());
        assert!(out.checked().unwrap_err().contains("G-code template"));
    }
}

#[test]
fn layer_hook_restores_positioning_extrusion_and_height() {
    for (rel, mode) in [(true, "M83"), (false, "M82")] {
        let cfg = config(&[("layer_change_gcode", json!("M82\nG91\nG1 Z0.2")), ("use_relative_e", json!(rel))]);
        let out = gcode::generate(&plain(&cfg, 2.0), &cfg, &job()).checked().unwrap();
        assert!(out.text.contains(&format!("G91\nG1 Z0.2\nG90\n{mode}\nG1 Z0.2 F")));
    }
}

#[test]
fn timelapse_with_relative_z_returns_to_the_layer() {
    // Względny ruch Z w G-code zdjęcia: wysokość nieznana – powrót na wysokość warstwy, `G90`,
    // a następny ruch z prędkością F.
    let tl = ("time_lapse_gcode", json!("; SNAP\nG91\nG1 Z2 F600"));
    let cfg = config(&[tl]);
    let t = gcode::generate(&plain(&cfg, 10.0), &cfg, &job()).text;
    let i = t.find("; SNAP\nG91\nG1 Z2 F600\n").unwrap();
    let after: Vec<&str> = t[i..].lines().skip(3).take(3).collect();
    assert_eq!(after[0], "G90", "{after:?}");
    assert_eq!(after[1], "M83", "{after:?}");
    assert!(after[2].starts_with("G1 Z0.2 "), "{after:?}");
    let next_move = t[i..].lines().skip(6).find(|l| l.starts_with("G0 ") || l.starts_with("G1 X")).unwrap();
    assert!(next_move.contains(" F"), "{next_move}");
    // Waza: bez retrakcji przy zdjęciu, przy zmianie warstwy.
    let vase = config(&[
        ("time_lapse_gcode", json!("; SNAP")),
        ("spiral_mode", json!(true)),
        ("kinematics", json!("cartesian")),
    ]);
    let t = gcode::generate(&plain(&vase, 10.0), &vase, &job()).text;
    let snaps: Vec<usize> = t.match_indices("\n; SNAP\n").map(|(i, _)| i).collect();
    assert!(snaps.len() > 10);
    for &i in &snaps[5..8] {
        let before = &t[t[..i].rfind(";LAYER_CHANGE").unwrap()..i];
        assert!(!before.lines().any(|l| l.starts_with("G1 E-")), "{before}");
    }
}

#[test]
fn manual_change_on_separate_nozzles_waits_for_the_named_nozzle() {
    let set = [
        ("manual_filament_change", json!(true)),
        ("single_extruder_multi_material", json!(false)),
        ("toolchange_gcode", json!("M600")),
    ];
    let cfg = config_with("creality.k1.0.4", &set, &[(1, &[("nozzle_temperature", json!(240))])]);
    let t = gcode::generate(&painted(&cfg), &cfg, &job()).text;
    assert!(
        t.contains("M109 T1 S240"),
        "{}",
        t.lines().filter(|l| l.starts_with("M109")).collect::<Vec<_>>().join("|")
    );
}

#[test]
fn change_extrusion_role_gcode_uses_orca_role_names() {
    let cfg =
        config(&[("change_extrusion_role_gcode", json!("; ROLE {last_extrusion_role}>{extrusion_role} L{layer_num}"))]);
    let t = gcode::generate(&plain(&cfg, 10.0), &cfg, &job()).text;
    let roles: Vec<&str> = t.lines().filter_map(|l| l.strip_prefix("; ROLE ")).collect();
    assert_eq!(roles.len(), t.matches(";TYPE:").count());
    assert!(roles[0].starts_with("Mixed>") && roles[0].ends_with(" L1"), "{roles:?}");
    for name in ["ExternalPerimeter", "Perimeter", "InternalInfill", "TopSolidInfill", "BottomSurface"] {
        assert!(roles.iter().any(|r| r.contains(&format!(">{name} "))), "{name}: {roles:?}");
    }
}

#[test]
fn manual_filament_change_emits_no_t_commands() {
    let cfg = config(&[("manual_filament_change", json!(true)), ("toolchange_gcode", json!("M600"))]);
    let out = gcode::generate(&painted(&cfg), &cfg, &job());
    assert!(out.stats.tool_changes > 0);
    let tees = out.text.lines().filter(|l| l.len() >= 2 && l.starts_with('T') && l[1..].parse::<u32>().is_ok()).count();
    assert_eq!(tees, 0);
    assert_eq!(out.text.matches("\nM600").count(), out.stats.tool_changes);
    // Bez ręcznej zmiany – polecenia T.
    let cfg = config(&[]);
    assert!(gcode::generate(&painted(&cfg), &cfg, &job()).text.contains("\nT1\n"));
}

#[test]
fn high_current_around_ramming() {
    let set = |flavor: &str| {
        config(&[
            ("single_extruder_multi_material", json!(true)),
            ("enable_filament_ramming", json!(true)),
            ("high_current_on_filament_swap", json!(true)),
            ("gcode_flavor", json!(flavor)),
        ])
    };
    let cfg = set("marlin2");
    let out = gcode::generate(&painted(&cfg), &cfg, &job());
    let t = &out.text;
    let n = out.stats.tool_changes;
    assert!(n > 0);
    assert_eq!(t.matches("M907 E750\n").count(), n);
    assert_eq!(t.matches("M907 E550\n").count(), n);
    // Prąd podniesiony przed rammingiem, przywrócony po płukaniu nowego filamentu.
    let i = t.find("M907 E750").unwrap();
    assert!(t[i..].find("; CP TOOLCHANGE UNLOAD").unwrap() < t[i..].find("M907 E550").unwrap());
    assert!(t[i..].find("\nT").unwrap() < t[i..].find("M907 E550").unwrap());
    let rrf = set("reprapfirmware");
    assert!(gcode::generate(&painted(&rrf), &rrf, &job()).text.contains("M906 E750"));
    let klipper = set("klipper");
    assert!(!gcode::generate(&painted(&klipper), &klipper, &job()).text.contains("E750"));
}

#[test]
fn cut_retraction_and_flush_variables_in_tool_change() {
    let tc = "; TC {current_filament_id}>{next_extruder} {long_retraction_when_cut} {retraction_distance_when_cut} \
              {flush_temperatures[next_extruder]} {flush_volumetric_speeds[next_extruder]}\nT{next_extruder}";
    let first: &[(&str, Value)] =
        &[("long_retractions_when_cut", json!(true)), ("retraction_distances_when_cut", json!(12))];
    let second: &[(&str, Value)] = &[
        ("filament_flush_temp", json!(250)),
        ("filament_flush_volumetric_speed", json!(7)),
        ("retraction_distances_when_cut", json!(15)),
    ];
    let cfg = config_with("creality.k1.0.4", &[("toolchange_gcode", json!(tc))], &[(0, first), (1, second)]);
    let t = gcode::generate(&painted(&cfg), &cfg, &job()).text;
    // Długa retrakcja – z filamentu wyładowywanego (jak w Orca), płukanie – nowego filamentu.
    assert!(t.contains("; TC 0>1 true 12 250 7\n"), "{}", t.lines().find(|l| l.starts_with("; TC")).unwrap_or(""));
    // Powrót: filament 2 bez długiej retrakcji; temperatura płukania PLA = górna temperatura
    // albo temperatura druku, prędkość = maksymalna prędkość objętościowa.
    let mvs = cfg.get_for("filament_max_volumetric_speed", 0).unwrap().value.as_f64().unwrap();
    let line = t.lines().find(|l| l.starts_with("; TC 1>0 ")).unwrap();
    assert!(line.starts_with("; TC 1>0 false 15 "), "{line}");
    let last: f64 = line.rsplit(' ').next().unwrap().parse().unwrap();
    assert!((last - mvs).abs() < 1e-3, "{line}");
}

#[test]
fn tool_change_time_adds_to_estimate() {
    // Orca: czas zmiany narzędzia tylko przy osobnych dyszach / głowicach; przy jednej dyszy –
    // ładowanie i wyładowanie filamentu.
    let single = [("machine_tool_change_time", json!(10)), ("single_extruder_multi_material", json!(true))];
    let (a, b) = (config(&[("single_extruder_multi_material", json!(true))]), config(&single));
    let (ta, tb) = (gcode::generate(&painted(&a), &a, &job()), gcode::generate(&painted(&b), &b, &job()));
    assert!((tb.stats.time_s - ta.stats.time_s).abs() < 0.5);
    let base = config(&[("single_extruder_multi_material", json!(false))]);
    let slow = config(&[("machine_tool_change_time", json!(10)), ("single_extruder_multi_material", json!(false))]);
    let (a, b) = (gcode::generate(&painted(&base), &base, &job()), gcode::generate(&painted(&slow), &slow, &job()));
    let extra = b.stats.time_s - a.stats.time_s;
    assert!((extra - 10.0 * a.stats.tool_changes as f64).abs() < 1.0, "{extra} {}", a.stats.tool_changes);
}

#[test]
fn prime_tower_purge_speed_is_capped() {
    let cfg = config(&[("wipe_tower_max_purge_speed", json!(20))]);
    let out = gcode::generate(&painted(&cfg), &cfg, &job());
    // Ruchy wieży (w obszarze wieży, z wytłaczaniem) nie szybciej niż 20 mm/s.
    let mut in_tower = false;
    let mut feeds = Vec::new();
    for l in out.text.lines() {
        if let Some(role) = l.strip_prefix(";TYPE:") {
            in_tower = role == "Wipe tower";
        } else if in_tower && l.starts_with("G1 X") && l.contains(" E") {
            if let Some(f) = l.split_whitespace().find_map(|w| w.strip_prefix('F')) {
                feeds.push(f.parse::<f64>().unwrap());
            }
        }
    }
    assert!(!feeds.is_empty());
    assert!(feeds.iter().all(|&f| f <= 20.0 * 60.0 + 1e-6), "{feeds:?}");
}

#[test]
fn per_feature_filaments() {
    let cfg = config(&[
        ("outer_wall_filament", json!(2)),
        ("top_surface_filament", json!(2)),
        ("bottom_surface_filament", json!(2)),
    ]);
    let r = plain(&cfg, 10.0);
    let paths = || r.layers.iter().flat_map(|l| l.paths.iter().map(move |p| (l.index, p)));
    for (li, p) in paths() {
        let want = match p.role {
            Role::OuterWall | Role::TopSolidInfill => 1,
            Role::SolidInfill if li == 0 => 1,
            Role::InnerWall | Role::SparseInfill => 0,
            _ => continue,
        };
        assert_eq!(p.extruder, want, "warstwa {li} {:?}", p.role);
    }
    assert!(paths().any(|(_, p)| p.role == Role::InnerWall));
    assert_eq!(r.used_extruders(), vec![0, 1]);
    // 0 = filament obiektu (ściany wewnętrzne – `wall_filament`).
    let cfg = config(&[("inner_wall_filament", json!(2)), ("wall_filament", json!(1))]);
    let r = plain(&cfg, 10.0);
    for p in r.layers.iter().flat_map(|l| &l.paths) {
        match p.role {
            Role::InnerWall => assert_eq!(p.extruder, 1),
            Role::OuterWall => assert_eq!(p.extruder, 0),
            _ => {}
        }
    }
}

#[test]
fn top_colour_penetration_layers() {
    // Pomalowana górna ściana: kolor wnika na liczbę warstw z ustawienia (0 = warstwy górne).
    let painted_top = |set: &[(&str, Value)]| {
        let cfg = config(set);
        let m = cube(20.0);
        let mut paint = FacetPaint::default();
        for i in 0..m.triangles.len() {
            if m.triangle(i).iter().all(|v| (v.z - 20.0).abs() < 1e-9) {
                FacetPaint::set(&mut paint.color, i, 2);
            }
        }
        let r = slicer::slice_objects(
            &[SliceObject { mesh: &m, config: None, ranges: vec![], paint: Some(&paint), layer_profile: None }],
            &cfg,
        )
        .unwrap();
        r.layers.iter().filter(|l| l.paths.iter().any(|p| p.extruder == 1 && p.role != Role::WipeTower)).count()
    };
    let shell = painted_top(&[("top_shell_layers", json!(5))]);
    let two = painted_top(&[("top_shell_layers", json!(5)), ("top_color_penetration_layers", json!(2))]);
    assert!(shell >= 5, "{shell}");
    assert!(two < shell && two >= 2, "{two} {shell}");
}

#[test]
fn adaptive_bed_mesh_variables() {
    let m = gcode::bed_mesh(
        [100.0, 100.0, 140.0, 120.0],
        (-99999.0, -99999.0),
        (99999.0, 99999.0),
        (50.0, 50.0),
        5.0,
        false,
    );
    assert_eq!(m.min, (95.0, 95.0));
    assert_eq!(m.max, (145.0, 125.0));
    // 50 mm → ceil(50/50)+1 = 2 → co najmniej 3; 30 mm → 3. 9 punktów – bicubic.
    assert_eq!(m.count, (3, 3));
    assert_eq!(m.algo, "bicubic");
    // Klipper: bicubic co najmniej 4 × 4; obszar przycięty do dozwolonego.
    let k = gcode::bed_mesh([0.0, 0.0, 200.0, 10.0], (5.0, 5.0), (150.0, 150.0), (25.0, 25.0), 0.0, true);
    assert_eq!((k.min, k.max), ((5.0, 5.0), (150.0, 10.0)));
    assert_eq!(k.count, (7, 4));
    // W szablonie startowym.
    let cfg = config(&[
        (
            "start_gcode",
            json!("; MESH {adaptive_bed_mesh_min[0]} {bed_mesh_probe_count[0]} {bed_mesh_algo} {bed_mesh_max[0]}"),
        ),
        ("adaptive_bed_mesh_margin", json!(5)),
        ("bed_mesh_max", json!("200x200")),
    ]);
    let out = gcode::generate(&plain(&cfg, 10.0), &cfg, &job());
    let line = out.text.lines().find(|l| l.starts_with("; MESH ")).unwrap();
    let w: Vec<&str> = line.split(' ').collect();
    let x0: f64 = w[2].parse().unwrap();
    assert!((80.0..100.0).contains(&x0), "{line}");
    // 3 × 3 punkty → bicubic, w Klipperze (K1) co najmniej 4 w osi.
    assert_eq!(&w[3..], ["4", "bicubic", "200"], "{line}");
    assert!(out.warnings.iter().all(|w| !w.contains("template")), "{:?}", out.warnings);
}

#[test]
fn output_file_name_from_template() {
    let name = |fmt: &str| {
        let cfg = config(&[("filename_format", json!(fmt))]);
        let r = plain(&cfg, 10.0);
        let out = gcode::generate(&r, &cfg, &job());
        let n = gcode::OutputName { input_filename: "my cube.stl", plate_number: 2, plate_name: "", num_objects: 1 };
        (gcode::output_filename(&cfg, &r, &out.stats, &n), out.stats)
    };
    let ((n, errs), stats) = name("{input_filename_base}_{filament_type[initial_tool]}_{print_time}.gcode");
    assert!(errs.is_empty(), "{errs:?}");
    assert_eq!(n, format!("my cube_PLA_{}.gcode", gcode::short_time(stats.time_s)));
    // Bez rozszerzenia – `.gcode`; znaki niedozwolone zamienione; numer płyty.
    assert_eq!(name("{input_filename_base}/p{plate_number}").0.0, "my cube_p2.gcode");
    // Domyślny szablon i błędny szablon – nazwa modelu.
    assert_eq!(name("").0.0, "my cube.gcode");
    let ((n, errs), _) = name("{no_such_variable}");
    assert_eq!(n, "my cube.gcode");
    assert!(!errs.is_empty());
    // Rozszerzenie z szablonu (np. Bambu `.gcode.3mf` zachowuje to, co wpisano).
    assert_eq!(name("{input_filename_base}.bgcode").0.0, "my cube.bgcode");
    assert_eq!(name("{printing_filament_types}_{layer_height}mm").0.0, "PLA_0.2mm.gcode");
    // Nazwa modelu: tylko rozszerzenie pliku modelu jest obcinane.
    let named = |input: &str, fmt: &str| {
        let cfg = config(&[("filename_format", json!(fmt))]);
        let r = plain(&cfg, 10.0);
        let out = gcode::generate(&r, &cfg, &job());
        let n = gcode::OutputName { input_filename: input, plate_number: 1, plate_name: "", num_objects: 1 };
        gcode::output_filename(&cfg, &r, &out.stats, &n).0
    };
    assert_eq!(named("part_v1.2", "{input_filename_base}"), "part_v1.2.gcode");
    assert_eq!(named("part_v1.2.STL", "{input_filename_base}"), "part_v1.2.gcode");
    assert_eq!(named("bracket.step", "{input_filename_base}_x"), "bracket_x.gcode");
    // Błąd szablonu: nazwa modelu, też oczyszczona.
    assert_eq!(named("a:b?.stl", "{nope}"), "a_b_.gcode");
    // Klamry z tekstu (nie z błędu) zostają.
    assert_eq!(named("m.stl", "{\"{x}\"}"), "{x}.gcode");
    assert_eq!(gcode::safe_file_name("con"), "_con.gcode");
    assert_eq!(gcode::safe_file_name("NUL.gcode"), "_NUL.gcode");
    assert_eq!(gcode::safe_file_name("com1.tar.gcode"), "_com1.tar.gcode");
    assert_eq!(gcode::safe_file_name("com0"), "com0.gcode");
    assert_eq!(gcode::safe_file_name("console"), "console.gcode");
    assert_eq!(gcode::safe_file_name("lpt9 .bgcode"), "_lpt9.bgcode");
    assert_eq!(gcode::safe_file_name(".hidden"), "_.hidden.gcode");
    assert_eq!(gcode::safe_file_name("name. . "), "name.gcode");
    assert_eq!(gcode::safe_file_name("..."), "plyline.gcode");
    let long = "x".repeat(500);
    let n = gcode::safe_file_name(&format!("{long}.gcode"));
    assert_eq!(n.len(), 200 + ".gcode".len());
    assert_eq!(gcode::short_time(3725.0), "1h2m");
    assert_eq!(gcode::short_time(90000.0), "1d1h0m");
    assert_eq!(gcode::short_time(42.0), "42s");
}
