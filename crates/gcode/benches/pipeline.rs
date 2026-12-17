// SPDX-License-Identifier: AGPL-3.0-or-later
//! Benchmarki etapów cięcia na średnim modelu (kula UV, ~51 tys. trójkątów, Creality K1, 0.2 mm).
//!
//! `cargo bench -p gcode` – wszystkie; `cargo bench -p gcode -- infill` – tylko pasujące nazwy.
//! Prosta własna uprząż (`harness = false`, bez zależności): rozgrzewka, potem próbki do
//! `SAMPLES` albo `BUDGET`; wypisuje medianę, minimum i maksimum. Uruchomione bez `--bench`
//! (np. `cargo test --benches`) wykonuje każdy etap raz – test dymny.
//!
//! Etapy `walls`, `surfaces`, `infill_*` liczone na jednym wątku (koszt algorytmu);
//! `slice_total` to cały silnik z równoległością jak w aplikacji.

use config::{Origin, PresetLibrary, ResolvedConfig, Schema, Selection, resolve};
use core_geom::Vec3;
use slicer::params::Params;
use slicer::regions::{self, IslandWalls};
use slicer::{infill, slice};
use std::hint::black_box;
use std::time::{Duration, Instant};

const SAMPLES: usize = 10;
const BUDGET: Duration = Duration::from_secs(5);

struct Harness {
    filter: Vec<String>,
    full: bool,
}

impl Harness {
    fn from_args() -> Self {
        let args: Vec<String> = std::env::args().skip(1).collect();
        Harness {
            full: args.iter().any(|a| a == "--bench"),
            filter: args.into_iter().filter(|a| !a.starts_with("--")).collect(),
        }
    }

    fn run<T>(&self, name: &str, mut f: impl FnMut() -> T) {
        if !self.filter.is_empty() && !self.filter.iter().any(|p| name.contains(p.as_str())) {
            return;
        }
        if !self.full {
            let t = Instant::now();
            black_box(f());
            println!("{name:<16} smoke run {:>10.2} ms", ms(t.elapsed()));
            return;
        }
        black_box(f());
        let start = Instant::now();
        let mut times = Vec::with_capacity(SAMPLES);
        while times.len() < SAMPLES && (times.len() < 3 || start.elapsed() < BUDGET) {
            let t = Instant::now();
            black_box(f());
            times.push(t.elapsed());
        }
        times.sort();
        println!(
            "{name:<16} median {:>10.2} ms   min {:>10.2} ms   max {:>10.2} ms   ({} samples)",
            ms(times[times.len() / 2]),
            ms(times[0]),
            ms(*times.last().unwrap()),
            times.len()
        );
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn config() -> ResolvedConfig {
    let mut lib = PresetLibrary::new();
    // Presety generyczne i stałe presety testowe drukarek (`tests/fixtures/legacy-profiles`:
    // dawne ręcznie pisane Bambu A1, Prusa MK4S, Creality K1/K1 Max) – testy nie zależą od
    // generowanej biblioteki producentów.
    for dir in ["../../profiles/generic", "../../tests/fixtures/legacy-profiles"] {
        assert!(lib.load_dir(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir), Origin::System).is_empty());
    }
    let sel = Selection::new("creality.k1.0.4", &["generic.filament.pla"], Some("generic.process.0.20.0.4"));
    resolve(&lib, Schema::builtin(), &sel).unwrap()
}

fn main() {
    let h = Harness::from_args();
    let cfg = config();
    let p = Params::from_config(&cfg);
    let mesh = mesh::primitives::uv_sphere(Vec3::new(110.0, 110.0, 25.0), 25.0, 160, 160);
    println!("model: UV sphere Ø50 mm, {} triangles; preset creality.k1.0.4, 0.20 mm", mesh.triangles.len());

    let specs = slice::layer_specs(p.first_layer_height, p.layer_height, 50.0);
    h.run("mesh_slicing", || slice::slice_mesh(&mesh, &specs, p.resolution));

    let slices = slice::slice_mesh(&mesh, &specs, p.resolution);
    let walls = |p: &Params| -> Vec<Vec<IslandWalls>> {
        slices
            .iter()
            .zip(&specs)
            .enumerate()
            .map(|(li, (islands, s))| {
                islands.iter().map(|i| regions::make_walls(i, p, s.height, li == 0, false)).collect()
            })
            .collect()
    };
    h.run("walls", || walls(&p));

    let w = walls(&p);
    h.run("surfaces", || regions::classify(&w, &p));

    let surfaces = regions::classify(&w, &p);
    let sparse_spacing = regions::scaled_spacing(p.infill_width, p.layer_height) as f64 / 0.15;
    let solid_spacing = regions::scaled_spacing(p.infill_width, p.layer_height);
    h.run("infill_lines", || {
        let mut n = 0;
        for (li, layer) in surfaces.iter().enumerate() {
            let angle = if li % 2 == 0 { std::f64::consts::FRAC_PI_4 } else { -std::f64::consts::FRAC_PI_4 };
            for s in layer {
                n += infill::lines(&s.sparse, sparse_spacing as i64, angle, 0).len();
                n += infill::lines(&s.solid, solid_spacing, angle, 0).len();
                n += infill::lines(&s.top, solid_spacing, angle, 0).len();
            }
        }
        n
    });
    h.run("infill_gyroid", || {
        let mut n = 0;
        for (layer, s) in surfaces.iter().zip(&specs) {
            for isl in layer {
                n += infill::gyroid(&isl.sparse, 2.4 * sparse_spacing / core_geom::SCALE, s.z).len();
            }
        }
        n
    });

    h.run("slice_total", || slicer::slice(&mesh, &cfg).unwrap());

    let result = slicer::slice(&mesh, &cfg).unwrap();
    let job = gcode::JobInfo::default();
    h.run("gcode_generate", || gcode::generate(&result, &cfg, &job).text.len());
    if h.full {
        let mut stages: Vec<String> =
            result.timings.iter().map(|(s, d)| format!("{} {:.1} ms", s.id(), ms(*d))).collect();
        stages.insert(0, "engine stages (one run):".into());
        println!("{}", stages.join("  "));
    }
}
