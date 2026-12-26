# Building from source

[← README](../README.md)

[Download 0.1.3 Alpha 1](https://github.com/Plyline/Plyline-Slicer/releases/tag/v0.1.3-alpha.1)
for Windows x64 (EXE), Linux x64 or ARM64 (DEB or RPM) and macOS Intel or Apple silicon
(DMG). Compare your download with `SHA256SUMS.txt`. Windows builds lack Authenticode
signatures. The macOS apps use ad hoc signatures and have no Apple notarization.
The operating system may block installation.

## Requirements

- **Rust 1.85+** (the workspace uses edition 2024) – install with [rustup](https://rustup.rs).
- **Node.js** with npm for the Svelte frontend and Tauri CLI. Use 20.19+ on the 20.x line,
  22.12+ on the 22.x line or 24+.
- **Windows:** WebView2 (preinstalled on Windows 10/11) and *Build Tools for Visual Studio* with the
  MSVC C++ toolchain.
- **macOS:** install Xcode Command Line Tools with `xcode-select --install`.
- **Linux:** the Tauri system dependencies – see the
  [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/). On Debian/Ubuntu:

  ```sh
  sudo apt-get install -y libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf
  ```

## Commands

```sh
# all Rust tests (engine, G-code, presets, printer protocols, CLI)
cargo test --workspace

# the command-line tool
cargo build --release -p cli            # target/release/plyline-cli(.exe)

# desktop app, development mode (Vite dev server + hot reload)
cd app
npm ci
npx tauri dev

# desktop app, release build without an installer (from app/)
npx tauri build --no-bundle             # target/release/plyline.exe (Windows) / target/release/plyline (Linux and macOS)
```

Notes:

- In Windows PowerShell 5.1 there is no `&&` – enter the commands on separate lines or separate them
  with `;`.
- `cargo run` alone does not work from the workspace root because the workspace has two binaries.
  Start the app with `npx tauri dev` / `npx tauri build`, which also build the frontend.
  `cargo run -p plyline` in debug mode expects the Vite dev server to be running.
- `npx tauri build` without `--no-bundle` additionally produces installers for the platform – see
  [Installers](#installers).
- Frontend checks: `npm run check` (svelte-check) in `app/`.
- Translation files: `npm run lang` / `npm run lang:check` in `app/` (see [Translations](translations.md)).

## Installers

Two variants, both from `app/`:

| Command | Bundled presets | Use |
|---|---|---|
| `npm run tauri:build` (`tauri build`) | only `profiles/generic` (≈ 5 KB, 13 files) | default **slim** installer; vendor packages are downloaded from the signed preset release in the setup wizard or under *Manufacturers* |
| `npm run tauri:build:full` (`tauri build --config src-tauri/tauri.full.conf.json`) | all of `profiles/` (≈ 19 MB, 11,800 files; ≈ 11.5 MB as zip archives) | **full offline** installer, works without any download |

`src-tauri/tauri.full.conf.json` is a config overlay that replaces the `bundle.resources` entry
for `profiles/generic` with the whole `profiles/` folder. The public key for preset updates
(`profiles/update-keys.pub`) is compiled into the app in both variants. `npx tauri dev` always reads
the repository's `profiles/` directly.

The manual [alpha workflow](../.github/workflows/alpha-builds.yml) builds Linux and macOS
packages from the selected Git tag. It verifies the Linux plugin hash and checks the
application signature, architecture and license files inside the mounted DMG. Download
the artifacts from the workflow run, verify the release checksums and attach the packages
to the matching prerelease. The workflow has read-only repository access.

## Application updates

Users of 0.1.1 and 0.1.2 must install the [0.1.3 alpha](https://github.com/Plyline/Plyline-Slicer/releases/tag/v0.1.3-alpha.1)
manually once. These earlier versions check only GitHub's latest stable release.

Open **About → Update channel** to choose **Stable** or **Alpha**. Changing the channel
saves the choice locally and checks immediately. **Check for updates** also shows skipped
versions and reports connection errors. Release builds check on startup. Development builds
skip these checks.

- **Stable** checks [GitHub Latest](https://github.com/Plyline/Plyline-Slicer/releases/latest).
- **Alpha** checks the 30 most recent GitHub releases for published prereleases with a tag
  like `v0.1.3-alpha.1`, a manifest and a signature. The updater selects the highest numeric
  version and alpha number. It verifies the signed backend version against the tag and
  downloads packages from that same tag. Both channels verify signatures and package hashes.

Alpha builds default to Alpha. Set `VITE_PLYLINE_UPDATE_CHANNEL=alpha` before building
the frontend or desktop installer for an alpha. The alpha workflow sets this automatically.
Other builds default to Stable. An explicit user choice takes precedence. Switching channels
does not downgrade the application. Each backend change needs a higher numeric version,
even if only the alpha number would otherwise change.

Downloads and activation require separate clicks. Translation packs load in place.
A UI update reloads the WebView. Both UI reload and native restart save a temporary project
under the local app data directory in `updates/`, restore the original path and unsaved flag,
and remove the copy after successful restoration. Slice previews and undo history are transient.
If recovery fails, keep the indicated `session-*.3mf` file and open it manually.

A Windows x64 backend update replaces `plyline.exe` in a writable installation on a file system
with hard links. Pause automatic queue dispatch and let transfers and USB prints finish first.
If the new process fails to start, the helper restores the previous executable.
Use an installer for protected directories, other platforms and changes to installed resources,
shortcuts or OS integration. Omit the EXE argument for installer-only native releases.

### Packaging a release

Use the app key matching `app/src-tauri/update-keys.pub`. Keep the private key outside the repo
and separate from the preset key. For a new signing identity, run
`cargo run -p cli -- presets keygen --out <new-private-directory>` and ship its public line
in a trusted build before switching signers. Back up the private key securely.

For a new backend version, keep the workspace, Tauri and npm versions aligned. Build the installer
and package its Windows x64 executable from the repository root in PowerShell.

```powershell
$key = "$HOME/.plyline-keys/app/plyline-update.key"
npm --prefix app run tauri:build -- --bundles nsis
cargo run -p plyline --example package_update -- $key 0 0 target/release/plyline.exe
```

The two integers are the **frontend** and **language** revisions for this exact backend.
Zero omits the corresponding archive. A new EXE already embeds both at revision zero.
For an independent UI fix, keep the same backend version, build the static UI and increment
only the UI revision. For example, the first UI patch uses the following commands.

```powershell
npm --prefix app run build
cargo run -p plyline --example package_update -- $key 1 0 target/release/plyline.exe
```

Keep the original backend executable for that version so older installations can still upgrade.
For a language-only fix, increment the second revision and retain the previously released UI
build and revision. Local user dictionaries take precedence. Set `PLYLINE_NOTES` for optional
release notes. Upload the generated files in `target/update/` together with the installers to
the corresponding release on the selected channel. Include all applicable components. Use a
new release tag for each patch. Never reuse a revision for changed content. The packager verifies
the signature and archives locally and does not publish anything.

## Tests, golden G-code snapshots and benchmarks

### Golden G-code regression tests

`crates/gcode/tests/golden.rs` slices a fixed set of models generated in code
(`mesh::primitives`: a 20 mm cube on the Creality K1, Prusa MK4S and Bambu Lab A1 presets, a cylinder
with gyroid infill and a brim, a spiral vase, an overhang with normal and with tree supports, a bridge,
thin walls with gap fill, three objects with per-object settings and object labels, two filaments
with a prime tower) and checks every result in two ways:

1. **Structural validator** (`crates/gcode/tests/support/mod.rs`, `validate`): every number in a
   command is finite (no NaN/inf), the layer heights (`;Z:`) increase and their count matches the
   sliced layers, the extrusion mode (M82/M83) is set before the first E move, absolute-E resets go
   to `E0` only, there is no extrusion while retracted and no retraction longer than configured,
   the nozzle (M109 or a start macro with `EXTRUDER_TEMP=`) and the bed temperature are set before
   the first extrusion, and every move stays inside the printer's build volume.
2. **Snapshot comparison**: instead of comparing the G-code byte for byte (which breaks on every
   harmless change), a normalized summary is compared with `crates/gcode/tests/golden/<case>.json`:
   per-layer Z, filament (E) and XY path length per feature type (`;TYPE:`), travel length, number
   of retractions and tool changes, the bounding box of all extrusions, the estimated print time and
   total filament (mm, g), and the number of slicing warnings. Numbers may differ by 0.5% (with a small
   absolute floor, e.g. 0.002 mm for Z and the bounding box, 0.5 s for the time); added or removed
   feature types and a different layer count always fail.

```sh
# run only the golden tests
cargo test -p gcode --test golden

# after an intended change of the slicing result: rewrite the snapshots, then review the diff
PLYLINE_UPDATE_GOLDEN=1 cargo test -p gcode --test golden      # bash
$env:PLYLINE_UPDATE_GOLDEN=1; cargo test -p gcode --test golden; Remove-Item Env:PLYLINE_UPDATE_GOLDEN   # PowerShell
git diff crates/gcode/tests/golden
```

A failing test lists every field outside the tolerance with the old and new value and the relative
change. New cases are added as `#[test]` functions in `golden.rs`; the first run with
`PLYLINE_UPDATE_GOLDEN=1` creates their snapshot files, which are committed with the change.

### Benchmarks

`crates/gcode/benches/pipeline.rs` measures the slicing stages on a medium model – a UV sphere,
Ø50 mm, 50 880 triangles, on the `creality.k1.0.4` preset at 0.20 mm. It uses a small built-in
harness (no extra dependencies): one warm-up run, then up to 10 samples within about 5 seconds per
benchmark, printing the median, minimum and maximum.

```sh
cargo bench -p gcode                    # all benchmarks (release profile)
cargo bench -p gcode -- infill          # only benchmarks whose name contains "infill"
cargo bench --workspace --no-run        # just check that the benchmarks compile
```

| Benchmark | What it measures |
|---|---|
| `mesh_slicing` | Cutting the mesh into layer outlines (`slicer::slice::slice_mesh`). |
| `walls` | Perimeters of every island of every layer (`regions::make_walls`), single-threaded. |
| `surfaces` | Classification into sparse / solid / top / bridge regions (`regions::classify`). |
| `infill_lines` | Rectilinear lines (15% sparse, 100% solid and top) for all layers, single-threaded. |
| `infill_gyroid` | Gyroid sparse infill (15%) for all layers, single-threaded. |
| `slice_total` | The whole engine (`slicer::slice`), multi-threaded as in the app. |
| `gcode_generate` | G-code generation with time estimation (`gcode::generate`) for the sliced sphere. |

After the samples, the per-stage durations reported by the engine itself for one run
(`SliceResult::timings`) are printed. The same breakdown is available for any model with
`plyline-cli slice model.stl … --timings` (see [CLI](cli.md#slice)).

Numbers depend on the machine: compare runs on the same computer (before and after a change) rather
than absolute values.

## Where the app keeps its data

| What | Location |
|---|---|
| System presets | `profiles/` of the repository in development builds; bundled with the app in release builds. `SLICER_PROFILES` overrides the directory. |
| User and imported presets | `%APPDATA%\dev.plyline.app\profiles` (Windows), `~/.local/share/dev.plyline.app/profiles` (Linux) |
| Extra languages | `…\dev.plyline.app\lang` |
| Printers, farm queue, history | `printers.json`, `farm.json`, `queue/`, `history.json` in `…\dev.plyline.app` |
| Printer passwords, API keys, access codes | the system credential store |

## Repository layout

| Path | Contents |
|---|---|
| `crates/core-geom` | Geometry: 3D in `f64` mm, 2D in integer nanometres; polygons, ExPolygons, polylines, bounding boxes; offsets and boolean operations via Clipper2. |
| `crates/mesh` | `TriangleMesh`, STL (binary/ASCII), OBJ, 3MF (components in separate `.model` files as in Bambu/Orca projects, transforms, units; writing), STEP import (`step.rs`, cargo feature `step`, on by default: B-rep tessellation with the pure-Rust `truck` crates, AP242 tessellated geometry, assemblies, units), watertightness statistics, generated primitives (cuboid, prism, cylinder, UV sphere) for tests and benchmarks. |
| `crates/config` | Settings schema (`schema/settings.json`), preset files, library with inheritance and compatibility, the resolver (override stack with sources), expression language for formulas, conditions and templates. |
| `crates/slicer` | Slicing engine: layers, adaptive layers, walls, brick layers, medial axis (thin walls, gap fill), region classification, infill patterns, supports and tree supports, prime tower, travel planning, path ordering and seams, calibration models. |
| `crates/gcode` | G-code generator, templates, thumbnails (software renderer, PNG/QOI), object labels, metadata, time estimation; golden G-code regression tests (`tests/golden.rs`, `tests/golden/`) and benchmarks (`benches/pipeline.rs`). |
| `crates/printer-link` | Printer protocols: Moonraker, OctoPrint, PrusaLink (Digest auth), Bambu Lab (MQTT over TLS, FTPS, camera), Creality OS (WebSocket), Marlin USB, Duet / RepRapFirmware (`rr_*` and DSF), Repetier-Server; discovery, machine limits, upload progress. |
| `crates/profiles-io` | Import of OrcaSlicer (`.opc`, JSON, exports) and PrusaSlicer (`.ini` bundles and presets) profiles. |
| `crates/i18n` | Backend message translation (`tr!`, `trn!`). |
| `crates/cli` | `plyline-cli`. |
| `app/src` | Svelte 5 frontend (SvelteKit in SPA mode): `routes/+page.svelte` (main window), `lib/` (viewport, preview, settings, dialogs, device and farm panels, help). |
| `app/src-tauri` | Tauri backend: commands, plate objects, slicing in the background, 3MF projects, printers, print farm, profile import. |
| `profiles/` | System presets. |
| `lang/` | `en.json`, `pl.json`, `example.json`. |
| `docs/` | This documentation; `docs/tools/` contains the scripts that render the images. |

## Third-party licenses

`THIRD-PARTY-LICENSES.md` in the repository root holds the full license texts of every Rust crate
and JavaScript package shipped in the app and `plyline-cli`, grouped by identical text, with the
name and version of each package. It is shown in the app (**About → Third-party licenses**) and is
bundled with the installers next to `LICENSE` and `NOTICE`. Regenerate it after changing
dependencies (`Cargo.lock`, `app/package-lock.json`):

```sh
cargo install cargo-about --locked --features cli   # once
cd app
npm ci
npm run licenses          # rewrites ../THIRD-PARTY-LICENSES.md
npm run licenses:check    # fails when a shipped crate or package (name + version) is missing
```

- Rust: the crate list is `cargo tree -e normal` of the workspace (no build or dev dependencies)
  for Windows x64, Linux x64/arm64 and macOS x64/arm64. Texts come from cargo-about
  (`about.toml`). A dependency under a license that is not in `accepted` in `about.toml` stops the
  generator – check that it is compatible with the AGPL before adding it there.
- JavaScript: the `dependencies` of `app/package.json` (three.js, Tauri API and dialog plugin,
  fonts) with their dependencies, plus the Svelte and SvelteKit client runtime; the texts come
  from the `LICENSE*` files in `node_modules`.
- If cargo-about supplies a blank copyright template, the generator reads the package's
  own license or uses upstream credits. Review these credits when changing versions.
  Check the six MPL source links against the release lockfile and distribute the notices
  alongside the binaries.
- Tauri adds the Linux GStreamer plugin separately. The alpha workflow verifies its
  SHA-256 against [upstream 0.0.2](https://github.com/tauri-apps/tauri-gstreamer-plugin/releases/tag/gst-plugin-tauri-v0.0.2).
  When this changes, review the plugin's Cargo.lock and normal Linux dependencies,
  update the notices in `app/scripts/gst-plugin-tauri-0.0.2.md` and the workflow hashes,
  then run `npm run licenses` again.

Code derived from other slicers (OrcaSlicer, Bambu Studio, PrusaSlicer, CuraEngine) and the origin
of the bundled printer profiles are described in `NOTICE`.

## Continuous integration

`.github/workflows/ci.yml` runs `cargo fmt --check`, clippy, the Rust tests and
`presets validate --strict`, and builds the app (frontend check and build + `cargo build -p plyline`)
on Linux, Windows and macOS runners. The Linux app job also runs `npm run licenses:check`.

## Documentation images

All images in `docs/images/` are generated from the slicer's own output:

```sh
cargo build --release -p cli
python docs/tools/make_images.py --cli target/release/plyline-cli
```

The script (Python 3 + Pillow) generates test models (`docs/tools/models.py`), slices them with the
CLI and renders the G-code (`docs/tools/render_gcode.py`) and meshes (`docs/tools/render_mesh.py`).
The animated GIFs (layer-by-layer build-up: `hero`, `feature-types`, `infill-patterns`,
`brick-layers`, `supports`, `adaptive-layers`, `calibration-tests`) are made by a second script
with the same models and renderers:

```sh
python docs/tools/make_gifs.py --cli target/release/plyline-cli
python docs/tools/make_gifs.py --cli target/release/plyline-cli --only infill-patterns supports
```

Each GIF has one shared 256-colour palette, loops forever and holds its last frame; keep them
under ~2–3 MB (fewer frames or a smaller panel size if a new one grows larger). The still PNGs
stay in `docs/images/` as well.
UI screenshots, when added, go to `docs/images/ui-*.png`.
