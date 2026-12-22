# Plyline Slicer

**An open-source FDM slicer for desktop 3D printing – written in Rust, with a Tauri + Svelte interface.**

Plyline Slicer (short: Plyline) turns STL, OBJ, 3MF and STEP models into G-code for FDM printers and sends
the result straight to the printer. The slicing engine, G-code generator and printer connections are
Rust crates; the desktop app is a Tauri 2 shell with a Svelte 5 frontend and a Three.js preview. The
layout follows the familiar Prepare / Preview / Device workflow of OrcaSlicer and Bambu Studio.

> **Status:** under active development. Slicing, G-code, the preview, printer connections and
> calibration all work. The bundled printer presets come from the vendors' OrcaSlicer profiles but
> are not yet verified on real printers by this project. The project has no binary releases yet;
> build it from source.

![Sliced part with gyroid infill, built up layer by layer to mid-height](docs/images/hero.gif)

<sub>A sliced part rendered from the slicer's own G-code by [`docs/tools`](docs/tools): walls,
gyroid infill and skirt, built up layer by layer to mid-height.</sub>

## Features

- **Slicing engine** – Arachne variable-width walls (the default; `wall_generator = classic` keeps
  the previous constant-width walls) with selectable order,
  variable-width thin walls and gap fill,
  *brick layers* (staggered perimeters), seams (aligned, nearest, rear, random) with seam gap,
  staggered inner seams and inward approach / exit moves, scarf joint seams (also conditional),
  wall direction, one wall on the first layer, alternate extra wall, infill-first order, overhang slowdown by degree, overhang wall reversal, extra perimeters on overhangs,
  "make overhangs printable" cones, short overhangs printed as bridges, slowdown for curled
  perimeters, seams kept off overhangs, teardrop ceilings for small cavities, one wall on top surfaces, fuzzy skin (classic or coherent noise, displacement / width modes), counterbore hole bridging, thirteen sparse
  infill patterns including gyroid, cubic, honeycomb, lightning, zigzag/crosszag/lockedzag and lateral lattice/honeycomb, multiline infill, OrcaSlicer-style infill anchors, gradual
  and combined infill, vertical
  shells on slopes, solid infill for small regions, monotonic top surfaces, anchored bridges
  with automatic direction and separate (thick) internal bridges over sparse infill, extra bridge layers, infill rotation templates,
  extra solid layers, top / bottom surface density, seam painting, ironing (lines or concentric, angle, inset, per-filament overrides),
  spiral vase mode with flow ramps and XY smoothing, precise Z height, even-odd slicing, adaptive layer height, XY contour / hole
  compensation, polyholes, small area flow compensation, horizontal-hole sag compensation, elephant-foot compensation and filament shrinkage;
  skirt (combined or per object, several layers, minimum length, draft shield) and brim (outer, inner, ears, object gap);
  printing object by object (OrcaSlicer/PrusaSlicer sequential printing) with print-head clearance checks,
  layer-slider actions in every object and IDEX copy / mirror modes.
  → [Slicing](docs/slicing.md)
- **Supports** – normal supports (grid or snug style) and tree supports (organic, slim, strong,
  hybrid), base / interface patterns, top and bottom interface layers, interface ironing, Z/XY gaps,
  bridge (also by max bridge length) / small-overhang / critical-region filters, a **raft**, a "from build plate only" option
  and support enforcers / blockers painted on the model
  (precise brush that splits triangles under its edge, undo / redo, PrusaSlicer / Orca compatible 3MF).
  → [Supports](docs/supports.md)
- **Per-object settings and height ranges** – different walls, infill, layer height, scarf seam or
  overhang slowdown for one object or for a slice of it. → [Using the app](docs/getting-started.md#object-modifiers-and-height-ranges)
- **Variable layer height editor** – draw the layer height along an object's height with a brush,
  start from the adaptive profile, smooth it; the object is coloured by layer height while editing and
  the profile is exchanged with PrusaSlicer / OrcaSlicer 3MF files. → [Slicing](docs/slicing.md#variable-layer-height-manual)
- **Multi-material** – several filaments on one nozzle (AMS, CFS, MMU) or separate nozzles with a
  prime tower, purge volumes per filament pair (matrix in mm³ or mm, calculated from colours),
  purging into infill, supports or sacrificial objects, Bambu `flush_length` (or purging by the
  printer outside the tower, grab length, long retraction before the cut), ooze prevention,
  soluble supports (interface only or whole) without a gap, filaments per object and per feature
  (outer / inner walls, infill, solid infill, top and bottom surfaces, painted colour depth),
  colour painting on the model (brush or smart fill, PrusaSlicer / Orca compatible 3MF), ramming
  before filament changes on MMU printers (with optional high extruder current), manual filament
  changes, prime tower line flow / spacing / speed and bed exclude areas, OrcaSlicer tower types 1 / 2 with
  cone / rib walls, rotation, entry gaps, no sparse layers, wall filament and material interface
  temperatures, priming all filaments, cyclic change order, stamping and multi-tool ramming, optional interlocking structure between touching
  materials, IDEX / IQEX copy and mirror modes (OrcaSlicer-compatible mode table, zones and preview
  copies), extruder offsets and per-nozzle reach checks (Bambu Lab H2D). → [Multi-material printing](docs/multi-material.md)
- **G-code preview** – layer and toolpath sliders, colouring by feature, speed, volumetric flow,
  line width, layer height, layer time, nozzle temperature or filament, time and filament per feature;
  a layer card explains why a layer is slower than its configured speed (cooling, first layer, flow
  limit, overhangs, small perimeters, resonance avoidance) and lets you change the responsible
  settings in place; pauses, filament colour changes (`M600`), filament switches and custom G-code
  at a chosen layer from the layer slider (PrusaSlicer / Orca 3MF compatible). → [Preview](docs/preview.md)
- **Accurate time estimates** – a motion planner with accelerations, Marlin-style jerk or Klipper's
  `square_corner_velocity` / `minimum_cruise_ratio`. → [G-code](docs/gcode.md#print-time-estimation)
- **G-code features** – flavors for Marlin, Klipper, Prusa, RepRapFirmware and Bambu; PrusaSlicer/Orca
  compatible start/end G-code templates (`{if}`, expressions, variables) and OrcaSlicer hooks
  (file start, time-lapse and extrusion role change G-code, adaptive bed mesh variables); Orca
  machine features – time-lapse type and farthest-point photo, power loss recovery, Bambu first
  layer scan, clumping detection, preheating the next nozzle, printer cost per hour; a
  **file name template** for saving and sending (`filename_format`); PNG/QOI thumbnails;
  PrusaSlicer-style metadata; **Bambu Lab `.gcode.3mf`** packages (thumbnails, slice info, AMS
  mapping when sent over LAN); Prusa **`M862` printer checks**, `M73` progress and **binary
  `.bgcode`**; object labels for Klipper `EXCLUDE_OBJECT` (KAMP) and `M486`; arc
  fitting (`G2`/`G3`); accelerations and jerk per feature (OrcaSlicer rules, Klipper
  `SQUARE_CORNER_VELOCITY` / `ACCEL_TO_DECEL`, Marlin junction deviation) and machine limits;
  OrcaSlicer-style **adaptive pressure advance** (PA from flow and acceleration measurements), flow
  ratios per feature, extrusion rate smoothing (pressure equalizer), adaptive volumetric speed, small-perimeter, first-layer infill, skirt and Z travel speeds, resonance
  avoidance for outer walls; wipe while retracting; normal, slope and spiral z-hop with height and top/bottom-surface conditions;
  OrcaSlicer-style cooling (fan by layer time, ramp-up, overhang threshold, interface/ironing/internal
  bridge fans, kick-start), build plate types with per-filament plate temperatures, firmware and
  tool-change retraction, nozzle hardness and temperature range warnings;
  auxiliary (side) part cooling fan with an overhang boost, chamber temperature control and exhaust fan
  (OrcaSlicer keys, `M106 P2`/`M141`/`M106 P3` or Klipper's native commands);
  the full configuration embedded at the end of the file; **post-processing scripts** (PrusaSlicer
  compatible `SLIC3R_*` environment, one-time confirmation of scripts from untrusted presets, scripts
  with hidden Unicode/control characters refused).
  → [G-code](docs/gcode.md)
- **Presets** – a bundled **vendor library generated from OrcaSlicer's profiles**: 69 manufacturers,
  446 printer models and 1,174 printers (one per nozzle, all Bambu Lab, Prusa and Creality models
  included) with the vendors' filaments and processes, model pictures and accessories (auxiliary fan,
  chamber heating, exhaust fan, tool changers, high-flow nozzles), regenerated with
  `plyline-cli presets build-library`; printer / filament / process presets with inheritance, formulas, compatibility
  conditions and per-filament overrides; import of printers, filaments and processes from
  **OrcaSlicer** and **PrusaSlicer**, and of **Cura** profiles (`.curaprofile`, `.inst.cfg`) and
  printer definitions (`.def.json`); **choice of manufacturers** – only the vendors you use are
  loaded (set by the setup wizard, changeable in the preset manager; presets you rely on keep their
  vendor loaded); a **slim installer** that ships only the generic presets and downloads vendor
  packages on demand from the signed preset release (the wizard lists every manufacturer's printers
  from a signed printer catalog; missing packages after an upgrade are offered for download), plus
  an optional full offline installer; a **preset manager** (rename, duplicate, delete, export/import,
  **backup to a Git repository** with commit-on-change, push and restore – in an empty or
  Plyline-created folder, with repository hooks and unsafe Git settings blocked), **online updates of
  the vendor presets** (Ed25519-signed index with rollback protection, opt-out daily check, a
  per-preset change review before installing – G-code, temperatures, machine limits and firmware
  commands highlighted –, SHA-256-verified and validated packages, reset to the bundled presets, own
  update server possible) with **configuration snapshots** (taken before every update and by hand,
  restore with one click, previous folders kept as backups) and a **first-start setup wizard** (language, printers
  picked from the vendor library by vendor, model and nozzle with search and model pictures, import,
  network printer); the printer list shows only *My printers*.
  → [Presets](docs/presets.md)
- **Printer connections** – Klipper (Moonraker), OctoPrint, PrusaLink, Bambu Lab (LAN), Creality OS,
  Duet (RepRapFirmware 3, standalone or SBC), Repetier-Server and Marlin over USB: network discovery,
  upload with progress, live status, cameras, console, files, macros, filament slots and Klipper machine limits. → [Printers](docs/printers.md)
- **Print farm** – a dashboard of all printers, a job queue that only sends to idle printers with a
  confirmed clear bed, print history and system notifications. → [Print farm](docs/farm.md)
- **[Calibration](#calibration-models)** – Plyline One combines dimensions, holes and pressure
  advance in one print. Separate temperature, flow, pressure advance and retraction tests, plus caliper
  wizards for shrinkage, holes, horizontal holes, elephant foot and flow, and printer X/Y axis
  correction (Klipper `rotation_distance`, Marlin `M92`).
  → [Calibration](docs/calibration.md)
- **Command-line tool** – `plyline-cli` slices, generates calibration models, inspects and validates
  presets and imports profiles. → [CLI](docs/cli.md)
- **English and Polish interface**, automatic system-language selection, additional languages as
  plain JSON files. → [Translations](docs/translations.md)
- **3MF projects** – models, positions, presets and unsaved setting changes in one file that
  PrusaSlicer, OrcaSlicer and Bambu Studio can also open (geometry).
- **Multiple plates** – several plates in one project (Orca-style grid of beds), per-plate slicing,
  preview, export and sending, per-plate slice cache, *Slice all* / *Export all plates* (one file per
  plate, also `.gcode.3mf` / `.bgcode`), *Arrange all plates* that spreads objects over new plates; plates are read from and written
  to OrcaSlicer / Bambu Studio 3MF projects. → [Using the app](docs/getting-started.md#plates)
- **STEP import** – CAD files (`.step` / `.stp`, AP203 / AP214 / AP242) are tessellated on load,
  with units and assembly placements; each body becomes an object. Pure Rust, no CAD kernel needed.
  → [Using the app](docs/getting-started.md#step-files)

<table>
<tr>
<td width="50%"><img src="docs/images/infill-patterns.gif" alt="Infill patterns, layer by layer"></td>
<td width="50%"><img src="docs/images/supports.gif" alt="Normal and tree supports building up"></td>
</tr>
<tr>
<td><img src="docs/images/brick-layers.gif" alt="Brick layers cross-section, layer by layer"></td>
<td><img src="docs/images/adaptive-layers.gif" alt="Adaptive layer height"></td>
</tr>
</table>

## Calibration models

Open **Calibration…** in the top bar. Choose **Plyline One** to check several settings in one
print, or select a dedicated test to fine-tune one setting.

<table>
<tr>
<td width="55%"><a href="docs/images/plyline-one.png"><img src="docs/images/plyline-one.png" alt="Plyline One with six labelled holes, a striped P, two bridges and a pressure advance tower"></a></td>
<td>

**[Plyline One](docs/calibration.md#plyline-one) · 100 × 60 × 44 mm**

Measure the base, rear bar and holes with calipers. Compare the first layer with the middle of
the base to check elephant foot. Pick the cleanest corner from 11 pressure advance bands
(0–0.10). Inspect the 10 and 20 mm bridges and the striped P for fine detail.

Use **Add to plate** for automatic settings and the measurement wizard. The colours highlight
features in the render. The model prints with one filament.

[3MF model](crates/slicer/assets/Plyline-One.3mf) · [Plate settings](crates/slicer/assets/Plyline-One.json)

</td>
</tr>
</table>

| [Compare test sections or tiles](docs/calibration.md#calibration-tests) | [Measure a cooled print](docs/calibration.md#measurement-wizards) |
|---|---|
| [![Temperature tower, flow tiles, pressure advance tower and retraction pillars](docs/images/calibration-tests.png)](docs/images/calibration-tests.png) | [![Dimension bars, horizontal holes, elephant foot block and wall thickness box](docs/images/calibration-wizards.png)](docs/images/calibration-wizards.png) |
| Tune temperature, flow, pressure advance or retraction. | Calculate shrinkage, hole and first-layer compensation, or flow from wall thickness. |

## Screenshots

<!-- UI screenshots of the desktop app go to docs/images/ui-*.png (e.g. ui-prepare.png,
     ui-preview.png, ui-device.png) and are referenced here once they exist. -->

The [rendering tools](docs/tools/make_images.py) turn sliced G-code and model meshes into the
illustrations in [`docs/`](docs). The Plyline One render uses the bundled 3MF geometry.

## Documentation

| Page | Contents |
|---|---|
| [Using the app](docs/getting-started.md) | Tabs, plates, objects, modifiers, projects, keyboard shortcuts |
| [Slicing](docs/slicing.md) | Walls, Arachne wall generator, thin walls, brick layers, seams, scarf seams, overhangs, fuzzy skin, infill, surfaces, bridges, ironing, adaptive and manual variable layer height, compensations, polyholes |
| [Supports](docs/supports.md) | Normal and tree supports, painted enforcers / blockers, settings |
| [Multi-material printing](docs/multi-material.md) | Several filaments, colour painting, prime tower, purge volumes, purging into objects, soluble supports, ramming, interlocking structure, AMS/CFS slots, IDEX copy / mirror modes |
| [Preview](docs/preview.md) | G-code preview, sliders, colour modes, statistics |
| [Presets](docs/presets.md) | Printer / filament / process presets, inheritance, formulas, preset manager, Git backup, online preset updates and snapshots, import from OrcaSlicer, PrusaSlicer and Cura |
| [Printers](docs/printers.md) | Connecting printers, sending, Device tab, cameras, machine limits |
| [Print farm](docs/farm.md) | Dashboard, job queue, history, notifications |
| [Calibration](docs/calibration.md) | Plyline One files, print settings, calibration tests and measurement wizards |
| [G-code](docs/gcode.md) | Flavors, templates, thumbnails, metadata, arc fitting, z-hop, embedded config, post-processing scripts, time estimation |
| [Command line](docs/cli.md) | `plyline-cli` reference |
| [Translations](docs/translations.md) | Language files and adding a new language |
| [Building](docs/building.md) | Requirements, building, tests, repository layout |

## Building from source

Requirements:

- [Rust](https://rustup.rs) 1.85 or newer (edition 2024)
- [Node.js](https://nodejs.org) 20 or newer with npm
- **Windows:** WebView2 (included in Windows 10/11) and Build Tools for Visual Studio (MSVC, "Desktop development with C++")
- **Linux:** the Tauri system dependencies (WebKitGTK etc.) – see the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)

```sh
# tests of all Rust crates (including the golden G-code regression tests)
cargo test --workspace

# slicing benchmarks (see docs/building.md)
cargo bench -p gcode

# desktop app in development mode (hot reload of the frontend)
cd app
npm install
npx tauri dev

# release build without an installer
cd app
npx tauri build --no-bundle
# -> target/release/plyline.exe (Windows) or target/release/plyline (Linux)
```

On Windows PowerShell 5.1 there is no `&&`; run the commands on separate lines. Plain `cargo run`
does not work from the repository root (the workspace has two binaries) – start the app with
`npx tauri dev` / `npx tauri build`, which also build the frontend. More details, including the
command-line tool and where the app keeps its data, are in [docs/building.md](docs/building.md).

## Command-line usage

`plyline-cli` is the `cli` package of the workspace. Run it from the repository root, where it finds
the system presets in `profiles/`:

```sh
cargo run --release -p cli -- presets list
cargo run --release -p cli -- presets compatible --printer prusa.mk4s.0.4
cargo run --release -p cli -- slice model.stl --printer prusa.mk4s.0.4 \
    --filament generic.filament.pla --process generic.process.0.20.0.4 -o model.gcode
cargo run --release -p cli -- slice model.stl --printer creality.k1.0.4 \
    --filament generic.filament.petg --process generic.process.0.20.0.4 \
    --set sparse_infill_density=20 --set brim_type=outer
cargo run --release -p cli -- calib temperature --start 190 --end 230 --step 5 \
    --printer creality.k1.0.4 --filament generic.filament.pla -o temp-tower.gcode
```

Subcommands: `slice`, `calib`, `presets list|validate|compatible|show|bundle`, `config`, `mesh`, `schema`
and `import orca|prusa`. See [docs/cli.md](docs/cli.md) for all options.

## Repository structure

```
crates/
  core-geom     2D/3D geometry, integer (nanometre) coordinates for layers, polygon clipping (Clipper2)
  mesh          triangle meshes, STL / OBJ / 3MF reading and writing, STEP import, watertightness checks
  config        settings schema, presets, inheritance, override stack, formula language
  slicer        slicing engine: layers, walls, infill, supports, calibration models
  gcode         G-code generator, templates, thumbnails, object labels, time estimation
  printer-link  printer connections (Moonraker, OctoPrint, PrusaLink, Bambu Lab, Creality, Duet, Repetier, Marlin USB)
  profiles-io   import of OrcaSlicer, PrusaSlicer and Cura profiles
  i18n          translation of backend messages (engine, printers, CLI)
  cli           plyline-cli
app/
  src/          Svelte 5 frontend (SvelteKit SPA) with the Three.js viewport
  src-tauri/    Tauri 2 backend (commands, projects, printers, print farm)
profiles/       system presets (printers, filaments, processes)
lang/           interface translations (en.json, pl.json, example.json template)
docs/           documentation, images and the scripts that render them
```

## Translations

The interface is available in English and Polish and follows the system language automatically
(it can also be chosen in the header). Every text is keyed by its English original, so a new
language is a single JSON file: copy [`lang/example.json`](lang/example.json), set the language code
and name in the header, translate the values and put the file in the `lang` folder of the app data
directory (or next to the program). See [docs/translations.md](docs/translations.md).

## License

Copyright (C) 2026 Damian Owczarek (dowczarek@proton.me).

Plyline Slicer is licensed under the [GNU Affero General Public License v3.0 or later](LICENSE)
(AGPL-3.0-or-later). Some algorithms and file formats were implemented from the source code of
OrcaSlicer, Bambu Studio, PrusaSlicer and CuraEngine (all AGPL-3.0); [NOTICE](NOTICE) lists them,
explains how the licenses combine (the program as a whole is distributed under AGPL-3.0) and
describes the origin of the bundled printer profiles. The full license texts of all third-party
Rust crates, JavaScript packages and fonts are in
[THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) (regenerated with `npm run licenses`, see
[docs/building.md](docs/building.md#third-party-licenses)). The license, the notices and the
third-party license texts are shown in the app under **About** (the ⓘ button in the header) and
are installed with the app.
