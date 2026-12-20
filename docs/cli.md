# Command-line tool: `plyline-cli`

[← README](../README.md)

`plyline-cli` (cargo package `cli`) slices STL files, generates calibration prints, inspects and
validates presets and imports profiles from other slicers. It uses the same engine, presets and
G-code generator as the desktop app.

```sh
cargo build --release -p cli          # -> target/release/plyline-cli(.exe)
cargo run --release -p cli -- <command> [options]
```

## Global options

| Option | Meaning |
|---|---|
| `--profiles <DIR>` | System preset directory. Default: `profiles` in the current directory, or `$SLICER_PROFILES`. |
| `--user <DIR>` | User preset directory (e.g. the app's `%APPDATA%\dev.plyline.app\profiles`) – makes your own and imported presets available. |
| `--lang <CODE>` | Language of messages: loads `lang/<CODE>.json` (from the current directory or next to the program). Default: English. |

Run the tool from the repository root (or pass `--profiles`) so that it finds the system presets.
Preset ids are listed by `presets list`.

## `slice`

Slices one model – STL, OBJ, 3MF or STEP (`.step` / `.stp`) – to G-code. A file with several
objects (bodies) is sliced as one model, with the objects in their positions from the file. The
model is centred on the bed unless `--keep-position` is given.

```sh
plyline-cli slice model.stl --printer prusa.mk4s.0.4 \
    --filament generic.filament.pla --process generic.process.0.20.0.4 -o model.gcode

plyline-cli slice model.stl --printer creality.k1.0.4 --filament generic.filament.petg \
    --process generic.process.0.20.0.4 \
    --set sparse_infill_pattern=gyroid --set sparse_infill_density=20 --set brim_type=outer
```

| Option | Meaning |
|---|---|
| `--printer <ID>` | Printer preset (required). |
| `--filament <ID>` | Filament preset; repeat for the following extruders/filaments. |
| `--process <ID>` | Process preset. |
| `--set KEY=VALUE` | Override a setting; repeatable. The value is JSON (`0.2`, `true`, `"text"`) or a formula (`"=layer_height*2"`); anything that is not valid JSON is taken as a string. |
| `-o, --output <FILE>` | Output file. Default: next to the model with the `.gcode` extension. |
| `--keep-position` | Keep the model's coordinates instead of centring it on the bed. |
| `--timings` | Also print how long each stage took: loading the model, the slicing engine broken down into its stages (preparation, mesh slicing, perimeters, surface classification, infill and paths, supports, skirt/prime tower/path order/travel), G-code generation and writing the file. |
| `--allow-post-process` | Run the `post_process` scripts of the configuration on the output file (see [Post-processing scripts](gcode.md#post-processing-scripts)). Without it the scripts are skipped with a warning – presets may come from untrusted sources and scripts run arbitrary programs. A failing script is an error and no file is written. |

The tool prints the layer count, the estimated print time (and travel time), filament usage
(m, g, cm³, per filament), the number of filament changes, the cost and the slicing time, plus any
warnings (unsupported settings, template errors…).

## `calib`

Generates a [calibration test](calibration.md#calibration-tests) and slices it straight to G-code, with
the same height ranges as the app.

```sh
plyline-cli calib temperature --start 190 --end 230 --step 5 \
    --printer creality.k1.0.4 --filament generic.filament.pla -o temp-tower.gcode
plyline-cli calib pa --start 0 --end 0.1 --step 0.005 --printer creality.k1.0.4 \
    --filament generic.filament.pla -o pa.gcode --stl pa.stl
```

| Option | Meaning |
|---|---|
| `<KIND>` | `temperature` (`temp`), `flow`, `pa` (`pressure_advance`) or `retraction`. |
| `--start`, `--end`, `--step` | The range of tested values (both ends included). |
| `--printer`, `--filament`, `--process`, `--set` | As in `slice`. |
| `-o, --output <FILE>` | G-code file (required). |
| `--stl <FILE>` | Also save the mesh (without the height ranges). |
| `--allow-post-process` | As in `slice`. |

It prints the instructions for evaluating the print and a table of values with the place to find
each of them (section heights or tile names). The measurement wizards are only available in the app.

## `presets`

```sh
plyline-cli presets list [--kind printer|printer_model|filament|process] [--all]
plyline-cli presets validate [--strict]
plyline-cli presets compatible --printer creality.k1.0.4
plyline-cli presets show generic.process.0.20.0.4
plyline-cli presets bundle --out dist/profiles [--base-url https://example.com/presets] [--sign-key <FILE>] [--generated <UNIX-SECONDS>]
plyline-cli presets keygen --out <DIR outside the repository>
plyline-cli presets build-library --orca <ORCA profiles dir> [--prusa <PrusaSlicer vendor dir or .ini>] [--vendor <NAME>]… --package-version <VERSION> [--source-name "OrcaSlicer 2.5.0"] [--no-covers] -o profiles
```

| Subcommand | What it does |
|---|---|
| `list` | All selectable presets (type, id, name). `--all` also shows base presets (`instantiable: false`). |
| `validate` | Checks every preset against the schema (unknown keys, types, ranges, inheritance, formulas). Exit code 1 on errors; with `--strict` also on warnings. |
| `compatible` | Filaments and processes whose `compatible` condition matches the printer. |
| `show` | One preset with inheritance expanded: the chain, tags, condition and every value with the preset it comes from. |
| `bundle` | Builds the files for [online preset updates](presets.md#preset-updates): one `<vendor>-<version>.zip` per vendor folder of `profiles/` (version from its `_vendor.json`), `printer-catalog.json` (the printer models of every package for the setup wizard of the slim installer – see [Downloading manufacturers](presets.md#downloading-manufacturers-slim-installer)) and `profiles-index.json` with versions, SHA-256 checksums, sizes and change notes, plus the catalog's address, checksum and size. Archive addresses in the index are relative to the index unless `--base-url` is given. Presets are validated first; errors stop the build. The archives are deterministic (same input – same checksum). `--base-url` must point to the same host as the index (the app refuses archives elsewhere). **Signing:** with `--sign-key <FILE>` (a key from `keygen`) – or, without it, the key file's text in the `PLYLINE_UPDATE_KEY` environment variable – the index is signed and `profiles-index.json.sig` is written next to it; without a key a warning is printed and the index is unsigned (the app rejects it from the default source). `--generated` sets the index time in Unix seconds (default: `SOURCE_DATE_EPOCH`, otherwise now); it must grow from release to release, because the app rejects an index older than the newest one it has seen. File names in vendor folders are limited to `A–Z a–z 0–9 . _ -` and space. |
| `build-library` | Generates the bundled [vendor packages](presets.md#bundled-system-presets) (`<out>/<vendor>/`: `_vendor.json`, `printer_model/`, `printer/`, `filament/`, `process/`, `cover/`) from OrcaSlicer's vendor profiles (`resources/profiles`, `.json` files or `.opc` archives) and, with `--prusa`, PrusaSlicer's vendor bundles (`PrusaResearch.ini`), which then replace Orca's Prusa profiles. Base presets are read from `<out>/generic`, which is left unchanged. A vendor folder is replaced only if it already holds a `_vendor.json` or is empty; other folders are refused. `--vendor` (repeatable; Orca name or package id, e.g. `BBL` or `bambu`) limits the build; `--package-version` (required) sets the version written to every `_vendor.json`; a missing `<out>/generic` gives a warning (presets then store full settings); `--source-name` names the source in `source` fields and change notes; `--no-covers` skips model pictures. Output is deterministic and contains no local paths. Prints one line per package, skipped vendors/printers and the vendor keys without an equivalent here. |
| `keygen` | Generates an Ed25519 key pair for signing preset updates: `plyline-update.key` (secret, created with owner-only permissions on Unix) and `plyline-update.pub` (one line to add to `profiles/update-keys.pub`). Refuses a folder inside a Git repository and never overwrites existing files. See [Signing keys](presets.md#signing-keys). |

## `config`

Resolves a printer + filaments + process selection and prints every value with its source
(default, printer, filament, filament override, process, `--set`) and formula:

```sh
plyline-cli config --printer creality.k1.0.4 --filament generic.filament.petg \
    --process generic.process.0.20.0.4 --set layer_height=0.24
```

`--all` also lists values that come from the schema defaults; `--json` prints the resolved
configuration as JSON. Exit code 1 if the configuration has errors.

## `mesh`

```sh
plyline-cli mesh model.stl
plyline-cli mesh part.step
```

Accepts the same formats as `slice` (all objects of the file together). Triangle and vertex count, dimensions, volume, surface area and a watertightness check (open,
non-manifold, flipped edges and degenerate triangles).

## `schema`

Prints the whole settings schema (keys, types, units, ranges, defaults, labels) as JSON.

## `import`

Imports presets from OrcaSlicer or PrusaSlicer, like the import dialog of the app
(see [Presets](presets.md#importing-from-orcaslicer-and-prusaslicer)).

```sh
# list printers (and your own presets) found in the installed OrcaSlicer
plyline-cli import orca
# import one printer with matching filaments and processes into a directory
plyline-cli import orca --printer "Bambu Lab A1 0.4 nozzle" -o imported/
# PrusaSlicer, from an exported config bundle
plyline-cli import prusa --file PrusaSlicer_config_bundle.ini -o imported/
```

| Option (`orca`) | Meaning |
|---|---|
| `--printer <NAME>` | Printer name as in OrcaSlicer; repeatable. Without it the printers are listed. |
| `--orca-system <DIR>` | System profile directory (`.opc` files or vendor directories); repeatable. Default: installation and data of OrcaSlicer on this system. |
| `--orca-user <DIR>` | User preset directory (`…/OrcaSlicer/user`). |
| `--file <FILE>` | Exported file (`.json`, `.orca_printer`, `.orca_filament`, `.zip`); repeatable. All filaments and processes it contains are imported. |
| `--library` | The whole filament library (default: only filaments enabled in OrcaSlicer). |
| `-o, --out <DIR>` | Where to write the presets (default: `--user`). Without it only a summary is printed. |

| Option (`prusa`) | Meaning |
|---|---|
| `--printer <NAME>` | Printer name as in PrusaSlicer; repeatable. Without it the printers are listed. |
| `--prusa-system <DIR>` | Vendor bundle directory (`*.ini`, also a `<vendor>/<version>.ini` repository); repeatable. |
| `--prusa-data <DIR>` | PrusaSlicer data directory with user presets. |
| `--file <FILE>` | PrusaSlicer `.ini` (single preset, config bundle, full config); repeatable. |
| `-o, --out <DIR>` | Output directory (default: `--user`). |

The report lists the number of imported printers, filaments and processes, warnings and the settings
without an equivalent. To make imported presets visible in the app, write them to the app's user
preset directory (`--out` or `--user` pointing at it) and restart the app.
