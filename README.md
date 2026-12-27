# Plyline Slicer

_This application is released with the help of AI._

**Open-source FDM slicer for Windows, Linux and macOS.** Import STL, OBJ, 3MF or STEP files, prepare
one or more build plates, inspect the toolpaths and send the job to a printer. Plyline uses Rust
for slicing, G-code and printer communication, with a Tauri 2 desktop app, Svelte 5 interface
and Three.js preview. The interface supports English and Polish.

[Plyline website](https://plyline.dev/) · [Try the slicer demo](https://plyline.dev/demo) ·
[3D printing guides](https://plyline.dev/#guides) · [Calibrate with Plyline One](https://plyline.dev/printer-calibration)

**[Download Plyline Slicer 0.1.4 Alpha 1](https://github.com/Plyline/Plyline-Slicer/releases/tag/v0.1.4-alpha.1)** ·
Choose the Windows x64 installer, a Linux DEB or RPM (x64 or ARM64), or a macOS DMG
(Intel or Apple silicon). The wizard downloads presets for your printers.

**Can't find your printer or nozzle in the setup wizard?**
[Request printer support](https://github.com/Plyline/Plyline-Slicer/issues/new?template=printer-support.yml).

[Usage statistics and crash reports](docs/privacy.md) are optional and off by default. Choose either independently in **About → Statistics and diagnostics**.

**Help test the alpha.** Slice a model you know well and check the layer preview.
[Report a slicing or G-code problem](https://github.com/Plyline/Plyline-Slicer/issues/new?template=slicing.yml)
or [see a sample report and how to share files privately](docs/reporting-bugs.md).

**Upgrading from 0.1.1 or 0.1.2?** Install 0.1.4 manually once. Those versions only check
stable releases. From 0.1.3, open **About → Update channel** to select **Alpha** or **Stable**
and use **Check for updates**. See [application updates](docs/building.md#application-updates).

[Getting started](#first-print) · [Calibration](#calibration-models) · [Saving profiles](#saving-profiles-and-projects) · [Build and install](#building-from-source) · [Documentation](#documentation)

> Plyline is under active development. The vendor presets come from OrcaSlicer and have not yet
> been verified on physical printers by this project. Check the selected machine, nozzle and
> start G-code before printing.

![Sliced part with gyroid infill, built up layer by layer to mid-height](docs/images/hero.gif)

<sub>Walls, gyroid infill and skirt rendered from Plyline’s G-code. [Still image](docs/images/hero.png)</sub>

## First print

1. **Set up your printer.** Choose the manufacturer, model and nozzle in the
   [setup wizard](docs/getting-started.md#first-start-setup-wizard). With a slim installation,
   the wizard downloads presets for the manufacturers you select. The
   [full installer](docs/building.md#installers) includes the
   entire preset library for offline use.
2. **Prepare.** Choose the filament and process. Drag a model into the window or press
   **Ctrl+O**. Press **F** and click a face to lay it on the bed, then **A** to arrange the objects.
3. **Preview.** Press **Ctrl+R** to slice the plate. Use the layer slider to check the first
   layer, supports and bridges. Click a [slowdown badge](docs/preview.md#why-is-a-layer-slower)
   to see which setting limited the speed. **Apply and slice** recalculates the plate.
4. **Export or send.** Save the G-code locally, send it to a [connected printer](docs/printers.md)
   or add it to the [print queue](docs/farm.md#job-queue). Open **Device** for live status.

## Saving profiles and projects

The app calls a reusable printer, filament or process profile a *preset*. Changes affect slicing
immediately. Where you save them determines which future prints use them.

| What you want to keep | Where to save | Result |
|---|---|---|
| Changes to your own profile | **Save** in the process panel or the printer or filament editor | Updates the selected profile under the same name and ID. Edits to other profiles stay pending. |
| A separate variant | **Save as new** and enter a name | Creates a profile that inherits from the selected one. This is how you customise a system profile. |
| Selected Plyline One results | **Enter measurements… → Save to profiles** | Saves pressure advance (PA) and shrinkage to the first filament and compensations to the process. Plyline creates and selects user copies of affected system profiles. |
| The current project | **Ctrl+S** | Saves a 3MF with the plates, models, selected profiles, object settings and pending edits. The profiles in the library stay unchanged. |

For a temporary calibration trial, choose **Apply only**. To keep a test for later, save the
Plyline One plate as part of your 3MF project. Reopening it restores the wizard and PA bands.

Use the pencil on the **Printer** or **Filament** card to edit that profile. With multiple
filaments, the editor works on the first slot. The [preset manager](docs/presets.md#preset-manager)
can rename, duplicate, export and import profiles. A change to a parent profile also affects
[profiles that inherit](docs/presets.md#how-a-value-is-resolved) that setting.

## Features

### Models and toolpaths

- **[Models and plates](docs/getting-started.md#plates)** – Load multi-body STEP assemblies
  or multi-plate 3MF projects, arrange objects across beds and slice, preview or export each
  plate independently. **Shift+A** arranges objects across plates. **Slice all** and
  **Export all plates** handle a whole project.
- **[Local settings](docs/getting-started.md#object-modifiers-and-height-ranges)** – Vary walls,
  infill, speed or layer height by object or height range. Paint seams, support blockers,
  enforcers and colours on the mesh. Start with adaptive layer height or
  [draw and smooth a layer profile](docs/slicing.md#variable-layer-height-manual). Press **P**
  to paint and **Ctrl+Z** to undo a stroke.
- **[Walls and surfaces](docs/slicing.md#walls)** – Choose Arachne variable-width or classic
  walls, staggered brick layers, scarf seams, thin walls, gap fill, fuzzy skin, ironing or
  spiral vase mode. Tune XY contours, holes, shrinkage and elephant foot with the
  [dimensional settings](docs/slicing.md#dimensional-accuracy).
- **[Posts and ribs](docs/slicing.md#top-and-bottom-surfaces)** – When a raised feature has
  full support, Plyline can start its perimeter in the last top layer of the base. The layers
  below keep continuous fill. This requires vertical shells, 100% top density and the same
  filament for the outer wall, solid fill and top surface. Plyline skips the outline if it
  would cross a bridge, sparse infill or a wall of the base.
- **[Infill](docs/slicing.md#infill)** – Choose from patterns including gyroid,
  honeycomb, cubic and lightning. Adjust anchors, rotation, gradual or combined infill,
  solid layers and internal bridges.
- **[Supports](docs/supports.md)** – Choose normal (grid or snug) or tree (organic, slim,
  strong or hybrid) supports. Set top and bottom interfaces, ironing, gaps, bridge filters,
  raft or build-plate-only supports.
- **[Multiple materials](docs/multi-material.md)** – Assign filaments by object, feature or
  painted region. Configure AMS, CFS, MMU or separate nozzles, purge volumes, prime towers,
  ramming, soluble interfaces and material interlocking. IDEX and IQEX support copy and mirror
  modes. [Sequential printing](docs/slicing.md#print-sequence-object-by-object) checks head clearance.

<details>
<summary>More controls for surfaces, bridges, adhesion and filament changes</summary>

| Area | Available controls |
|---|---|
| [Seams](docs/slicing.md#seams) | Aligned, nearest, rear or random placement, seam painting, staggered inner seams, seam gaps, inward approach and exit moves, conditional scarf joints |
| [Overhangs](docs/slicing.md#overhangs) | Slowdown by angle, reversed walls, extra perimeters, curled perimeter detection, printable overhangs, short overhangs as bridges and teardrop ceilings |
| [Bridges](docs/slicing.md#bridges) | Automatic direction, anchors, counterbore bridging, separate thickness and speed for internal bridges over sparse infill, extra bridge layers |
| [Surface finish](docs/slicing.md#ironing) | Monotonic top paths, top and bottom density, line or concentric ironing with angle and inset, per-filament overrides and vase mode smoothing |
| [Holes and fit](docs/slicing.md#dimensional-accuracy) | [Thinner layers at horizontal hole arcs](docs/slicing.md#optimize-horizontal-holes), sag compensation, separate contour and vertical hole compensation, polyholes, first-layer expansion and XY/Z shrinkage |
| [Bed adhesion](docs/slicing.md#skirt-and-brim) | Combined or per-object skirts, draft shields, minimum skirt length, inner and outer brims, ears and object gaps |
| [Purge volumes](docs/multi-material.md#purge-volumes) | Colour-based volume matrix for each filament pair, purging into infill, supports or a sacrificial object, Bambu flush lengths |
| [Prime tower](docs/multi-material.md#prime-tower) | Tower shape, rotation, ribs, spacing, flow, wall filament, change order and temperature at material interfaces |
| [Separate nozzles](docs/multi-material.md#printers-with-separate-nozzles) | Extruder offsets, reach checks, ooze prevention and preheating the next nozzle |

</details>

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

### Preview, G-code and printers

| Task | Tools |
|---|---|
| [Inspect a print](docs/preview.md) | Scrub through layers and individual moves. Show travels, seams and retractions. Colour paths by feature, speed, flow, width, height, layer time, temperature or filament. |
| [Edit a layer](docs/preview.md#pauses-colour-changes-and-custom-g-code-at-a-layer) | Add a pause, colour change, filament switch or custom G-code at a chosen layer. These actions travel with the 3MF project. |
| [Tune motion and flow](docs/gcode.md#print-time-estimation) | Estimate time using acceleration, jerk and Klipper cornering limits. Control adaptive pressure advance, volumetric speed, extrusion smoothing, arc fitting, wipe and Z-hop. |
| [Configure the printer](docs/gcode.md#custom-g-code-and-templates) | Use start and end templates, adaptive bed mesh, time-lapse hooks, build plate temperatures, auxiliary fans and chamber controls. Embed the configuration or run approved post-processing scripts. |
| [Export](docs/gcode.md#output-formats) | Generate G-code for Marlin, Klipper, Prusa, RepRapFirmware and Bambu. Output options include Prusa `.bgcode`, Bambu `.gcode.3mf`, thumbnails, progress commands and object labels for cancellation. |
| [Connect](docs/printers.md) | Use Klipper via Moonraker, OctoPrint, PrusaLink, Bambu Lab LAN, Creality OS, Duet, Repetier-Server or Marlin USB. Cameras, console, macros, files and filament slots depend on the connection. |
| [Run a print farm](docs/farm.md) | Queue copies for one printer or any idle printer with the matching preset. Confirm the bed is clear before the next job, retry failures and review history and notifications. |

<details>
<summary>Firmware, cooling and output options</summary>

- [Motion limits](docs/gcode.md#machine-limits) include per-feature acceleration and jerk,
  Marlin junction deviation and Klipper corner velocity. Tune resonance avoidance on outer walls,
  small-perimeter speed and first-layer infill speed.
- [Retraction](docs/gcode.md#z-hop) supports firmware and tool-change retraction, wipe,
  and normal, slope or spiral Z-hop with height and surface conditions.
- [Cooling](docs/gcode.md#part-cooling-fan) varies with layer time and feature type.
  Configure overhang boost, bridge and ironing fans, kick-start, auxiliary cooling,
  chamber heating and exhaust.
- [Printer-specific output](docs/gcode.md#printer-specific-output) includes Prusa `M862`
  checks, `M73` progress and Bambu LAN filament mapping. [Object labels](docs/gcode.md#object-labels)
  support Klipper `EXCLUDE_OBJECT` and `M486`.
- Use [file name templates](docs/gcode.md#output-file-name), PNG or QOI thumbnails,
  adaptive bed mesh variables, time-lapse hooks and a full embedded configuration.
  [Post-processing scripts](docs/gcode.md#post-processing-scripts) receive PrusaSlicer-compatible
  `SLIC3R_*` environment variables.

</details>

### Preset library and backups

- The [vendor library](docs/presets.md#bundled-system-presets) covers **69 manufacturers,
  446 models and 1,174 printer presets** across nozzle sizes. It also includes 5,136 filament
  presets and 2,661 process presets. Use **My printers** to narrow
  the list. The [manufacturer selector](docs/presets.md#choosing-manufacturers) keeps packages
  required by your own presets.
- Import printers, filaments and processes from
  [OrcaSlicer or PrusaSlicer](docs/presets.md#importing-from-orcaslicer-and-prusaslicer).
  **From file…** also accepts [Cura](docs/presets.md#importing-from-cura) profiles and definitions.
  Search by name or setting key, press **F1** for help and inspect each value’s source.
  [Formulas](docs/presets.md#formulas) can link values such as line width and nozzle diameter.
- [Nozzle and filament checks](docs/gcode.md#nozzle-and-filament-checks) warn about abrasive
  materials and unsuitable temperatures. A standard PLA profile with a 3 HRC setting works
  with a brass nozzle without a wear warning. Filled PLA marked as abrasive still triggers
  the hardness check.
- Review [signed vendor updates](docs/presets.md#preset-updates) before installing.
  Plyline highlights changes to G-code, temperatures and machine limits and takes a
  [configuration snapshot](docs/presets.md#configuration-snapshots) before updates.
  [Git backup](docs/presets.md#backing-up-presets-to-git) can commit changes to your own
  presets, push them to a remote and restore earlier versions.

## Calibration models

Open **Calibration…** in the top bar. Choose **Plyline One** to check several settings in one
print, or select one of eight dedicated tests below.

<table>
<tr>
<td width="55%"><a href="docs/images/plyline-one.png"><img src="docs/images/plyline-one.png" alt="Single-filament G-code render of Plyline One showing six labelled holes, a striped P, two bridges and the pressure advance scale"></a></td>
<td>

**[Plyline One](docs/calibration.md#plyline-one) · 100 × 60 × 48 mm**

Measure the base, rear bar and holes with calipers. Compare the first layer with the middle of
the base to check elephant foot. Pick the cleanest corner from 11 pressure advance bands
(0–0.10). Inspect the 10 and 20 mm bridges and the striped P for fine detail.

Use **Add to plate** with a 0.4 mm nozzle and firmware that supports PA. The model prints
with one filament. The render shows all 240 layers at 0.2 mm.

[3MF model](crates/slicer/assets/Plyline-One.3mf) · [Plate settings](crates/slicer/assets/Plyline-One.json)

</td>
</tr>
</table>

### From a test plate to saved corrections

1. **Check the setup.** Expand **Automatic settings for this plate** to compare the
   [test settings](docs/calibration.md#files-and-setup) with your profile. Plyline uses an
   empty plate or adds one. It sets a base layer height of 0.2 mm, two walls and 15% grid infill and disables
   supports, brim, ironing and adaptive PA on that plate. Opening the source 3MF directly
   skips the wizard.
2. **Inspect the joint.** In Preview, compare layers **19–21**. Layer 19 carries continuous
   fill. On layer 20 (Z = 4 mm), the tower and bridge feet have closed outlines inside the
   base. Layer 21 builds the walls on those outlines. The 10 and 20 mm spans stay open.
3. **Measure the cooled print.** Open **Enter measurements…** and leave unmeasured groups
   blank. Measure the rear bar from the underside of the base. For PA, start at the **top
   of the base where the tower starts**. Enter the height of the cleanest front corner to
   0.01 mm or select a band. See [where to measure](docs/calibration.md#where-to-measure).
4. **Review and save.** Untick any correction you want to skip, then choose
   **Save to profiles**. Check the printer’s PA after the test, especially if the profile
   uses zero. Print again to check the corrections.

### Reading the Plyline One PA scale

The three long marks on the left wall are **20, 30 and 40 mm above the base**. Each short
step spans 2 mm. Entering **29.35 mm** selects the **28–30 mm** band and **PA 0.04**.
The wizard uses the value printed in that band. No need to add the 4 mm base thickness.

| Height above the base | Z in Preview | PA for the next 2 mm |
|---|---|---|
| 20 mm | 24 mm | 0.00 |
| 30 mm | 34 mm | 0.05 |
| 40 mm | 44 mm | 0.10 |

For an older 44 mm print, reopen its saved project. The wizard reads the original bands,
with the first long mark 16 mm above the base. Add a new Plyline One plate to print the
48 mm version.

### Dedicated tests

| [Compare test sections or tiles](docs/calibration.md#calibration-tests) | [Measure a cooled print](docs/calibration.md#measurement-wizards) |
|---|---|
| [![Temperature tower, flow tiles, pressure advance tower and retraction pillars](docs/images/calibration-tests.png)](docs/images/calibration-tests.png) | [![Dimension bars, horizontal holes, elephant foot block and wall thickness box](docs/images/calibration-wizards.png)](docs/images/calibration-wizards.png) |
| Tune temperature, flow, pressure advance or retraction. | Calculate shrinkage, hole and first-layer compensation, or flow from wall thickness. |

The dimensions wizard also offers [X/Y axis checks](docs/calibration.md#printer-axis-calibration-optional)
for Klipper and Marlin. It calculates suggested values for review. It never writes to the printer.

## Reading the preview

| [Feature type](docs/preview.md#feature-colours) | [Print speed](docs/preview.md#why-is-a-layer-slower) |
|---|---|
| [![First, middle and top layers drawn in print order](docs/images/feature-types.gif)](docs/images/feature-types.png) | [![Toolpaths coloured by print speed](docs/images/preview-speed.png)](docs/images/preview-speed.png) |
| Follow the order of walls, infill and top surfaces. | Check where cooling, overhangs or volumetric flow limit the speed. |

The [rendering tools](docs/tools/make_images.py) turn sliced G-code and model meshes into the
illustrations in [`docs/`](docs). The Plyline One render follows the extrusion paths generated
by slicing the [bundled 3MF](crates/slicer/assets/Plyline-One.3mf).

## Documentation

| Page | Contents |
|---|---|
| [Optional statistics and crash reports](docs/privacy.md) | Consent, data collected, retention and deletion |
| [Using the app](docs/getting-started.md) | Tabs, plates, objects, modifiers, projects, keyboard shortcuts |
| [Slicing](docs/slicing.md) | Walls, Arachne wall generator, thin walls, brick layers, seams, scarf seams, overhangs, fuzzy skin, infill, surfaces, bridges, ironing, adaptive and manual variable layer height, compensations, polyholes |
| [Supports](docs/supports.md) | Normal and tree supports, painted enforcers / blockers, settings |
| [Multi-material printing](docs/multi-material.md) | Several filaments, colour painting, prime tower, purge volumes, purging into objects, soluble supports, ramming, interlocking structure, AMS/CFS slots, IDEX copy / mirror modes |
| [Preview](docs/preview.md) | Layer actions, toolpath sliders, colour modes, slowdown explanations, statistics |
| [Presets](docs/presets.md) | Editing and saving profiles, inheritance, formulas, preset manager, Git backup, vendor updates, snapshots, import from OrcaSlicer, PrusaSlicer and Cura |
| [Printers](docs/printers.md) | Connecting printers, sending, Device tab, cameras, machine limits |
| [Print farm](docs/farm.md) | Dashboard, job queue, history, notifications |
| [Calibration](docs/calibration.md) | Plyline One files, automatic settings, PA bands, measurement locations, saving corrections and dedicated tests |
| [G-code](docs/gcode.md) | Flavors, templates, thumbnails, metadata, arc fitting, z-hop, embedded config, post-processing scripts, time estimation |
| [Command line](docs/cli.md) | `plyline-cli` reference |
| [Translations](docs/translations.md) | Language files and adding a new language |
| [Building](docs/building.md) | Requirements, building, tests, repository layout |

## Building from source

Use [stable Rust](https://rustup.rs) with edition 2024 support and [Node.js](https://nodejs.org)
with npm. The project tests the app on Node 22.x (22.12 or later). On Windows, install WebView2 and the Visual Studio
Build Tools with **Desktop development with C++**. On macOS, install the Xcode Command Line Tools. On Linux, install the
[Tauri system dependencies](docs/building.md#requirements).

Run these commands from the repository root to start the desktop app with hot reload.

```sh
cd app
npm ci
npx tauri dev
```

For a release build, run one of these commands from `app/` after `npm ci`.

| Command | Output |
|---|---|
| `npm run tauri:build` | Slim installer with generic presets and on-demand manufacturer downloads |
| `npm run tauri:build:full` | Offline installer with all manufacturer presets |
| `npx tauri build --no-bundle` | Application executable in `target/release/` at the repository root |

Run the checks from the repository root. See [Building](docs/building.md) for platform
details, G-code regression tests and benchmarks.

```sh
cargo test --workspace
npm --prefix app run check
npm --prefix app test
npm --prefix app run lang:check
```

## Command-line usage

The desktop app accepts [startup arguments](docs/getting-started.md#command-line-arguments-of-the-app).
For example, `plyline.exe model.stl --slice` opens and slices a model using the current selection.
Use `--device` to open the printer dashboard or `--help=layer_height` to open help for a setting.

For scripting, run `plyline-cli` from the repository root, where it finds the system presets
in `profiles/`. The examples below use shell line continuations. In PowerShell, put each
command on a single line and omit the trailing backslashes.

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

The [CLI reference](docs/cli.md) also covers mesh checks, resolved settings, the settings schema,
profile validation, building vendor packages and importing profiles from OrcaSlicer and
PrusaSlicer. The `calib` command generates temperature, flow, PA and retraction tests.
The Plyline One measurement wizard runs in the desktop app.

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

The combined application and CLI are distributed under the [GNU Affero General Public
License version 3](LICENSE) (`AGPL-3.0-only`). Original Plyline code is also available
under version 3 or later (`AGPL-3.0-or-later`).

[NOTICE](NOTICE) credits the work adapted from OrcaSlicer, Bambu Studio, PrusaSlicer,
Slic3r, libbgcode and CuraEngine. It also documents the source of the printer presets
and images. [Third-party licenses](THIRD-PARTY-LICENSES.md) lists dependency versions,
license texts and links to the source of the MPL components. These files are installed
with the app and available under **About**.
