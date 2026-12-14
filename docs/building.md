# Building from source

[← README](../README.md)

Plyline Slicer is a desktop application for **Windows** and **Linux**. There are no binary releases
yet, so it is built from source.

## Requirements

- **Rust 1.85+** (the workspace uses edition 2024) – install with [rustup](https://rustup.rs).
- **Node.js 20+** with npm (for the Svelte frontend and the Tauri CLI).
- **Windows:** WebView2 (preinstalled on Windows 10/11) and *Build Tools for Visual Studio* with the
  MSVC C++ toolchain.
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
npm install
npx tauri dev

# desktop app, release build without an installer
cd app
npx tauri build --no-bundle             # target/release/plyline.exe (Windows) / target/release/plyline (Linux)
```

Notes:

- In Windows PowerShell 5.1 there is no `&&` – enter the commands on separate lines or separate them
  with `;`.
- `cargo run` alone does not work from the workspace root because the workspace has two binaries.
  Start the app with `npx tauri dev` / `npx tauri build`, which also build the frontend.
  `cargo run -p plyline` in debug mode expects the Vite dev server to be running.
- `npx tauri build` without `--no-bundle` additionally produces installers for the platform.
- Frontend checks: `npm run check` (svelte-check) in `app/`.
- Translation files: `npm run lang` / `npm run lang:check` in `app/` (see [Translations](translations.md)).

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
| `crates/mesh` | `TriangleMesh`, STL (binary/ASCII), OBJ, 3MF (components in separate `.model` files as in Bambu/Orca projects, transforms, units; writing), watertightness statistics. |
| `crates/config` | Settings schema (`schema/settings.json`), preset files, library with inheritance and compatibility, the resolver (override stack with sources), expression language for formulas, conditions and templates. |
| `crates/slicer` | Slicing engine: layers, adaptive layers, walls, brick layers, medial axis (thin walls, gap fill), region classification, infill patterns, lightning, supports and tree supports, prime tower, travel planning, path ordering and seams, calibration models. |
| `crates/gcode` | G-code generator, templates, thumbnails (software renderer, PNG/QOI), object labels, metadata, time estimation. |
| `crates/printer-link` | Printer protocols: Moonraker, OctoPrint, PrusaLink (Digest auth), Bambu Lab (MQTT over TLS, FTPS, camera), Creality OS (WebSocket), Marlin USB; discovery, machine limits, upload progress. |
| `crates/profiles-io` | Import of OrcaSlicer (`.opc`, JSON, exports) and PrusaSlicer (`.ini` bundles and presets) profiles. |
| `crates/i18n` | Backend message translation (`tr!`, `trn!`). |
| `crates/cli` | `plyline-cli`. |
| `app/src` | Svelte 5 frontend (SvelteKit in SPA mode): `routes/+page.svelte` (main window), `lib/` (viewport, preview, settings, dialogs, device and farm panels, help). |
| `app/src-tauri` | Tauri backend: commands, plate objects, slicing in the background, 3MF projects, printers, print farm, profile import. |
| `profiles/` | System presets. |
| `lang/` | `en.json`, `pl.json`, `example.json`. |
| `docs/` | This documentation; `docs/tools/` contains the scripts that render the images. |

## Continuous integration

`.github/workflows/ci.yml` runs `cargo fmt --check`, clippy, the Rust tests and
`presets validate --strict`, and builds the app (frontend check and build + `cargo build -p plyline`)
on Linux, Windows and macOS runners.

## Documentation images

All images in `docs/images/` are generated from the slicer's own output:

```sh
cargo build --release -p cli
python docs/tools/make_images.py --cli target/release/plyline-cli
```

The script (Python 3 + Pillow) generates test models (`docs/tools/models.py`), slices them with the
CLI and renders the G-code (`docs/tools/render_gcode.py`) and meshes (`docs/tools/render_mesh.py`).
UI screenshots, when added, go to `docs/images/ui-*.png`.
