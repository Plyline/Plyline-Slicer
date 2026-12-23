# Presets

[← README](../README.md)

All settings live in **presets** – small JSON files. A slicing job combines one **printer** preset,
one **filament** preset per filament and one **process** preset, plus your unsaved changes.

| Preset type | Contains | Examples of settings |
|---|---|---|
| `printer_model` | A printer model (vendor, model name, available nozzles). Not selectable on its own. | – |
| `printer` | Machine and G-code: bed, kinematics, flavor, nozzle, retraction, limits, start/end G-code | `bed_size_x`, `gcode_flavor`, `nozzle_diameter`, `start_gcode` |
| `filament` | Material: diameter, density, flow, temperatures, cooling, shrinkage, pressure advance | `nozzle_temperature`, `filament_flow_ratio`, `pressure_advance` |
| `process` | Print quality: layers, walls, infill, speeds, supports, adhesion | `layer_height`, `wall_loops`, `enable_support` |

Every setting belongs to exactly one type ("owner"). The full list – type, unit, range, default value
or formula, level and English/Polish labels – is in
[`crates/config/schema/settings.json`](../crates/config/schema/settings.json); `plyline-cli schema`
prints it as JSON.

## How a value is resolved

From the most important to the least important:

1. **your unsaved changes** (in the app, or `--set` on the command line), including object settings
   and height ranges,
2. the **process** preset,
3. the filament's **`overrides`** (filament-specific values of printer settings, e.g. retraction or
   z-hop for PETG),
4. the **filament** preset,
5. the **printer** preset,
6. the **default** from the schema.

Settings marked *per extruder* (nozzle diameter, retraction, temperatures…) are lists with one value
per extruder/filament; with a single-nozzle multi-material printer each filament has its own value.
The app shows the source of every value next to it; `plyline-cli config` prints the same table.

## Formulas

A value starting with `=` is a formula computed from other settings:

```json
"line_width": "=nozzle_diameter[0] * 1.125",
"nozzle_temperature_initial_layer": "=nozzle_temperature - 5",
"support_top_z_distance": "=layer_height"
```

Formulas use the same expression language as compatibility conditions and G-code templates:
arithmetic, comparisons, `&&`, `||`, `!`, `cond ? a : b`, list indexing `x[0]`, regular-expression
matching `=~ /…/` and `!~`, and the functions `min`, `max`, `abs`, `round`, `floor`, `ceil`, `len`,
`contains`, `has_tag` and `interpolate_table`. Cycles between formulas are detected and reported.

## Preset files

```json
{
  "schema": 1,
  "id": "generic.process.0.20.0.4",
  "type": "process",
  "name": "0.20mm Standard @0.4",
  "inherits": "fdm.process.common",
  "compatible": "nozzle_diameter[0] == 0.4",
  "settings": { "layer_height": 0.2, "top_shell_layers": 5 }
}
```

| Field | Meaning |
|---|---|
| `id`, `type`, `name` | Unique id, preset type, display name. |
| `inherits` | Parent preset; only the differences are stored. Chains are expanded (`plyline-cli presets show <id>`). |
| `instantiable: false` | A base preset that is not offered in the lists (e.g. `fdm.process.common`). |
| `tags` | Printer tags such as `vendor:prusa`, `model:k1`, `nozzle:0.4`, used by `has_tag(…)` in conditions. |
| `printer_model` | (printer) the `printer_model` preset the printer belongs to. |
| `metadata` | (printer_model) `vendor` and `model` (names shown in the setup wizard's printer picker), `nozzles` (available nozzle sizes, informational) and optionally `cover` – a small PNG/JPEG/WebP picture of the model, a path relative to the vendor package folder (e.g. `cover/k1max.png`; letters, digits, `._-` and `/` only, no Windows device names, at most 1 MiB and 512 px per side; the file must stay inside the package after resolving links). Missing or invalid pictures fall back to an icon. The picker offers one nozzle button per `printer` preset of the model. |
| `compatible` | (filament, process) a condition evaluated against the printer, e.g. `nozzle_diameter[0] == 0.4`. |
| `settings` | Values of settings owned by this preset type. |
| `overrides` | (filament) values of printer settings that this filament changes, e.g. `"z_hop": 0.4`. |
| `verified` | `true` for presets checked on a real printer; absent/`false` means approximate values (shown as *unverified* in the app). |
| `source`, `maintainer` | Where the values come from and who maintains them (informational). |

## Compatibility

When you choose a printer, the filament and process lists show only presets whose `compatible`
condition is true for that printer (or that have no condition). `plyline-cli presets compatible
--printer <id>` lists them. Imported presets use tags such as `orca:<printer>` / `prusa:<printer>`
so that they match the printer they were imported with.

## Bundled system presets

The `profiles/` directory holds one **vendor package** per printer manufacturer
(`profiles/<vendor>/`) next to `profiles/generic` (common bases `fdm.*.common`, generic **PLA, PETG,
ABS, ASA, TPU** filaments and **0.12 / 0.16 / 0.20 / 0.28 mm** processes for 0.4 mm nozzles).
`plyline-cli presets validate` checks all presets; `$SLICER_PROFILES` (or `--profiles` in the CLI)
points to another system preset folder.

**What the installer contains.** The default (**slim**) installer ships only `profiles/generic`
(about 5 KB instead of 19 MB in 11,800 files); the vendor packages are downloaded on demand from the
signed preset release – in the setup wizard and under *Manufacturers* (see
[Downloading manufacturers](#downloading-manufacturers-slim-installer)). The **full offline
installer** bundles every package as before (`npm run tauri:build:full`, see
[Building](building.md#installers)). Development builds (`npx tauri dev`) always read the repository's
`profiles/`.

The vendor packages – **69 vendors, 446 printer models, 1,174 printers** (one per nozzle size),
**5,136 filament presets** and **2,661 process presets** – are generated from the
vendor profiles shipped with **OrcaSlicer 2.5.0** (AGPL-3.0; see `NOTICE`): all Bambu Lab models
(A1, A1 mini, A2L, P1P, P1S, P2S, X1, X1 Carbon, X1E, H2C, H2D, H2D Pro, H2S, X2D), Prusa (MK3S,
MK3.5, MK4, MK4S – also HF and MMU3 –, MINI, XL, XL 5T, CORE One, CORE One L, CORE One INDX),
Creality (K1, K1 Max, K1C, K1 SE, K2, K2 Plus, K2 Pro, Hi, Ender, CR, Sermoon…) and every other manufacturer Orca includes (Anycubic, Elegoo, Flashforge,
Qidi, Snapmaker, Sovol, Voron, Ratrig, …). Each `_vendor.json` names the source version and the
command that built the package. The values are the vendors' own, but they have not been checked on a
real printer by this project (`verified` is absent).

Layout of a package:

| Folder | Contents |
|---|---|
| `printer_model/` | One preset per model (`<vendor>.model.<model>`) with `metadata.vendor`, `metadata.model`, `metadata.nozzles` and `metadata.cover`. |
| `printer/` | One printer per model and nozzle, id `<vendor>.<model>.<nozzle>` (e.g. `bambu.a1.0.4`, `prusa.mk4s.0.4`, `creality.k1max.0.4`), tags `vendor:<vendor>`, `model:<vendor>.<model>`, `nozzle:<size>`. Shared values sit in non-selectable bases (`<vendor>.printer.…`). |
| `filament/`, `process/` | The vendor's filaments and processes; `compatible` uses the tags, e.g. `has_tag('vendor:bambu') and has_tag('model:bambu.a1') and nozzle_diameter[0] == 0.4`. Identical presets for several printers are stored once. |
| `cover/` | Model pictures (`<model>.png`), Orca's `<model>_cover.png` downscaled to 96 px (at most 30 KB each). |

Accessories the vendor data describes are kept: auxiliary (side) fan, chamber temperature control,
exhaust / air filtration fan, several extruders or tool heads (Prusa XL and CORE One INDX, Bambu
H2D/H2C/X2D, Snapmaker J1/U1, IDEX printers), high-flow nozzles, thumbnail formats, `printer_model`
codes for Prusa's `M862.3` check and the G-code flavor (Bambu printers get the `bambu` flavor with
`.gcode.3mf` output; Prusa Buddy printers `prusa`, the MK3S `marlin2`). Vendor start, end,
layer-change and tool-change G-code works as written in OrcaSlicer, including PrusaSlicer macro blocks
(`local`/`global` variables, `if … then … endif`) – see [G-code templates](gcode.md#custom-g-code-and-templates).

A few accessories Orca's profiles leave out are added by the generator: the auxiliary fan on Bambu Lab
X1, X1 Carbon, X1E, P1S, P2S, H2D, H2D Pro, H2S, H2C and X2D, and chamber temperature control on the
Creality K1, K1 Max and K1C (also with CFS). The K1 family uses its stock `[temperature_fan chamber_fan]`
through `SET_TEMPERATURE_FAN_TARGET` – not `M141`/`M191`, whose K1 macros heat the bed – so a filament
with chamber control on (e.g. Creality's CR-PLA, 35 °C) sets the temperature at which the chamber fan
starts venting; the chamber is not heated and nothing waits for it.

**Regenerating.** With OrcaSlicer installed:

```sh
plyline-cli presets build-library --orca "C:/Program Files/OrcaSlicer/resources/profiles" \
    --package-version 2.3.0 --source-name "OrcaSlicer 2.5.0" -o profiles
```

`--vendor <name>` limits the build to some vendors, `--prusa <dir>` adds PrusaSlicer's vendor bundles
(`PrusaResearch.ini`), which then replace Orca's Prusa profiles, and `--no-covers` skips pictures.
`--package-version` is required – raise it with every regeneration so installed copies and online
updates pick up the change. The output is deterministic and byte-identical on every computer (same
input – same files and ids; change notes name the source folders as `<OrcaSlicer>/resources/profiles`,
never local paths); the command lists what it skipped and the vendor keys that have no equivalent here.
**Ids** come from each preset's own name only: printers `<vendor>.<model>.<nozzle>`, other presets
`<vendor>.<kind>.<name slug>`. When two names give the same id, the name that sorts first keeps it and
the others get the start of the SHA-256 of their full name (`…_8ecb6a`), so adding or removing other
presets never renames existing ones. Model pictures larger than 4096 px per side are skipped. Printers
whose vendor assigns its filaments only to other models (e.g. older Sovol models, Ultimaker S5) get the
generic filaments, as in OrcaSlicer. Not included: OrcaSlicer's `OrcaArena`, `Custom` and
`OrcaFilamentLibrary` (Orca's generic filament library – `profiles/generic` already provides generic
filaments, and its ~1,000 presets would mostly duplicate the vendors' own), and printers without a
nozzle diameter.

Newer versions of these packages can be installed online – see [Preset updates](#preset-updates).

### Choosing manufacturers

Loading all 69 packages takes about half a second at every start and fills every list with
presets you never use. You can choose the **manufacturers** whose presets Plyline loads:

- The **setup wizard** does it for you: finishing it turns on exactly the manufacturers of the
  printers you picked and of the filament and process it selects (plus `generic`). Nothing is saved
  before you press *Start slicing* – skipping or closing the wizard changes nothing, and so does
  finishing it without a printer from the vendor library (none, or only imported printers). The
  printer picker in the wizard and in *Add or remove printers…* always offers **every** installed
  manufacturer (the wizard also the ones not installed yet – see
  [Downloading manufacturers](#downloading-manufacturers-slim-installer)); saving *Add or remove printers…* with a printer of a manufacturer that is off turns
  that manufacturer on.
- **Preset manager → Manufacturers** lists all installed packages (name from `_vendor.json`, number of
  printers, size, version; *downloaded* for a package that is not bundled with the app, *update …
  available* when the preset release has a newer version – install it under *Updates & snapshots*)
  with search and *Select all*, and below them the manufacturers of the preset release that are
  **not installed** (number of printers when the release publishes a printer catalog, download
  size, version). *Apply* downloads the checked not-installed packages, turns them on, saves the
  choice and reloads the preset library without restarting. Checking every installed manufacturer
  means “all” (also packages added later).

The choice is stored as `enabled_vendors` in `settings.json` in the app data directory. Without it –
a new installation before the wizard finishes, or an upgrade from an older version – every
manufacturer is loaded, so nothing changes until you choose. `generic` (shared bases and generic
filaments and processes) is always loaded.

Turning a manufacturer off never breaks anything you use:

- A package that one of **your presets** is based on (a saved or imported preset inheriting from one
  of its presets, also through another package) or that holds a printer from **My printers** is
  still loaded. The Manufacturers list marks it *loaded – presets need it* and names the presets;
  delete or change those presets and it stops loading at the next start or reload.
- Manufacturers of the presets **selected right now** (printer, filaments, process) stay turned on
  when you apply – the list shows a note before you apply and names them afterwards.
- Presets of other manufacturers simply disappear from the lists; turning the manufacturer back on
  brings them back unchanged.

[Preset updates](#preset-updates) follow the choice: updates are offered only for loaded packages,
so manufacturers that are off do not remind you of updates (the updates panel marks them *off*;
an installed update stays installed and is used again when you turn the manufacturer back on).
Packages of the release that are not installed at all are never offered as updates – they are
listed under *Manufacturers* as *not installed* (on a slim installation that is every
manufacturer).

Startup time, measured on the bundled library (release build, warm disk cache, Windows 11,
`cargo test -p plyline --release vendor_selection_timing -- --ignored --nocapture`):

| Manufacturers loaded | Presets | Library load |
|---|---|---|
| all 69 | 11,286 | 564 ms |
| Prusa, Bambu Lab, Creality | 3,833 | 199 ms |
| Prusa | 826 | 44 ms |

The printer catalog of the wizard is built from the printer and model files of all packages only
(2,033 presets, about 150 ms the first time it is opened), not from the whole library.

### Downloading manufacturers (slim installer)

The slim installer contains only `generic`. Everything else comes from the same signed preset
release as [preset updates](#preset-updates) and is installed into the vendor cache with the same
checks (signed index, SHA-256 and size of every archive from the index, network rules, archive
safety checks, schema validation, manifest). There is no other download path.

- **Package list.** Opening *Manufacturers* or the setup wizard downloads the release index
  (`profiles-index.json` + signature) – metadata only, kept for 10 minutes – and shows every package
  as *installed*, *update available* or *not installed*. Without a connection (or with a server
  error) the installed packages stay fully manageable and a note says the others cannot be listed
  right now (*Refresh* tries again).
- **Printer catalog.** A release built by this version also publishes `printer-catalog.json`
  (about 150 KB for 69 manufacturers, 446 models and 1,174 printers): the printer models of every
  package (vendor, model id and name, nozzles with their printer preset ids and names) without
  pictures. The signed index lists its SHA-256 and size; a catalog that does not match is ignored.
  It lets the wizard show **every** manufacturer's printers without downloading any package. Models
  of packages that are not installed show a placeholder picture and a *download* mark; pictures of
  installed packages are shown as usual. A release without a catalog (such as `profiles-2026.12.20`)
  still works: the Manufacturers list has no printer counts and the wizard offers the
  not-installed manufacturers as buttons that download the package right away.
- **Downloading.** Packages are downloaded only after you act – *Download and apply* under
  *Manufacturers*, *Download and start slicing* in the wizard, *Download* in the missing-presets
  bar – and only exactly the entries you saw (id, version and checksum): the app downloads the
  signed index again and refuses if any of them changed. Progress is shown per package; a failed
  package is reported by name and the others are installed. New packages replace nothing, so no
  snapshot is taken. A downloaded package has no bundled copy, so *Reset to bundled* is not offered
  for it – turn the manufacturer off instead.
- **Upgrading from a full installation.** After an update from a build that bundled every package,
  the packages that are not in the vendor cache disappear from the app folder. Packages installed
  earlier as updates are still in the vendor cache and are used directly. At startup the app checks
  which packages are still needed – manufacturers in your choice, packages your own presets are
  based on, *My printers* and the current selection (the id prefix, `prusa.…` → `prusa`) – and, if
  any is missing, downloads the release index and shows a bar **“Presets for X, Y are missing”**
  with a **Download** button. Nothing is downloaded until you press it. Your presets are never
  changed or removed meanwhile: a preset whose base preset is missing stays in the library and the
  load diagnostics name it (“Your preset … is based on `…`, which is not installed”); it works again
  as soon as the package is downloaded.

## Saving your own presets

Open the printer or filament editor with the pencil on its card. Edit the process in the right
panel. After you change a value, the save controls appear at the bottom of that editor. With
several filaments loaded, the editor changes the first slot.

- **Save** updates your selected user preset in place, keeping its name, ID and parent.
  Presets that inherit the changed settings also use the new values.
- **Save as new** asks for a name and creates a user preset that inherits from the selected one.
  It stores only the differences for that preset type. This is the save option for system presets.
- **Discard changes** drops pending edits for that preset type. Other edits stay pending.

The app remembers the selected presets between sessions. **Ctrl+S** saves a
[3MF project](getting-started.md#projects) with pending changes. To save only the corrections
selected in [Plyline One](calibration.md#plyline-one), use **Save to profiles** in the wizard.

User presets are plain JSON files in the app data directory:

| System | Location |
|---|---|
| Windows | `%APPDATA%\dev.plyline.app\profiles` |
| Linux | `~/.local/share/dev.plyline.app/profiles` |

The lists group presets into **My printers** (printers chosen in the setup wizard), **Custom**
(your own), **Imported** and **System**. The printer list shows only your printers (see
[My printers](getting-started.md#my-printers)); *Add or remove printers…* at its end picks more from
the vendor library.

## Preset manager

The list button on the *Printer* card opens the **preset manager** with all your own presets
(saved and imported) in three tabs: **Printers**, **Filaments** and **Processes**. Each row shows the
system preset it is based on (and the user preset in between, if it inherits from another of yours),
the number of stored settings and the date of the last change; presets selected right now are marked
*in use*.

- **Search** filters by name and base preset.
- **Sort / group**: by name, by last modified, or grouped by compatible printer (filaments and
  processes; only your printers – *My printers* – are checked, and presets compatible with all of
  them are in *All printers*) or by base preset (printers).
- **Rename** (pencil, or double-click the name) changes the display name; the id stays the same, so
  projects and presets based on it keep working. Two presets of the same type cannot share a name.
- **Duplicate** makes a copy named "… (copy)" and starts renaming it.
- **Delete** (per row, or for all selected presets) asks for confirmation. A preset that other
  presets of yours are based on can only be deleted together with them. If a deleted preset is in
  use, the app switches to its base preset (or the first compatible one).
- **Export…** writes the selected presets to one `.json` file (`"format": "plyline-presets"`),
  together with your presets they are based on. **Import…** reads such a file (or a single preset
  file from the profiles folder): identical presets are skipped, presets whose id or name is already
  taken get a new one, and presets whose base preset is missing are reported and skipped.
- **Show folder** opens the user presets folder in the file manager.
- **Git backup** versions your presets in a Git repository (see below).
- **Manufacturers** chooses whose presets are loaded (see [Choosing manufacturers](#choosing-manufacturers)).
- **Updates & snapshots** checks for and installs newer vendor presets and takes or restores
  configuration snapshots (see [Preset updates](#preset-updates) and
  [Configuration snapshots](#configuration-snapshots)).

### Backing up presets to Git

**Git backup** in the preset manager opens a bar with the backup actions. It uses the `git` program
installed on your computer (from [git-scm.com](https://git-scm.com) or your package manager); without
it the app says so and does nothing.

- **Back up to Git…** asks for a folder the first time and remembers it. The folder must be
  **empty** or one that Plyline created earlier: in an empty folder the app runs `git init` and adds a
  `.plyline-backup` marker file (committed with the presets, it lists the files the app wrote). All
  your printer, filament and process presets are then written as `printer/<id>.json`,
  `filament/<id>.json` and `process/<id>.json` (when two ids map to the same file name, the second
  gets `-2`, `-3`…). Files of presets you have deleted are removed – only files listed in the marker,
  so anything else you put in the folder stays. Then the app runs `git add -A` and
  `git commit -m "Presets backup <date and time UTC>"`. When nothing has changed since the last
  backup no commit is made, so the history only contains real changes. If Git has no user configured,
  the commit is made as `Plyline <plyline@localhost>` (passed with `-c` for this one command, your Git
  configuration is not changed). **Change folder…** picks another folder.
- **Folder requirements (safety).** Git settings inside a repository can run programs, so the app
  refuses a folder that:
  - is not empty and has no Git repository yet, or has a repository without the `.plyline-backup`
    marker (choose an empty folder instead);
  - has a `.git/config` with anything other than the basic repository settings, `user.name` /
    `user.email`, `remote.<name>.url` / `pushurl` / `fetch` and `branch.<name>.remote` / `merge`
    (for example `core.fsmonitor`, `core.hooksPath`, `core.sshCommand`, `filter.*`,
    `credential.*`, `include.*`, `url.*` or `http.*` settings are refused);
  - contains a `.gitattributes` file anywhere, or uses a symbolic link for `printer/`, `filament/` or
    `process/`.

  Every `git` command also runs with the repository's hooks and file-system monitor switched off
  (`core.hooksPath` points to an empty folder of the app, `core.fsmonitor=false`) and with the
  `ext::` transport disabled. Local commands ignore the system-wide Git configuration; your own
  user configuration (`~/.gitconfig`: identity, credential helper, SSH settings) is used as usual.
- **Push** appears when the repository has a remote (`git remote add origin <url>`). It runs
  `git push` (setting the upstream branch on the first push; the remote name may only contain
  letters, digits, `.`, `_` and `-`). The app never pushes on its own – only
  when you click the button. Authentication is handled by Git (credential manager, SSH keys); the app
  cannot answer a password prompt.
- **Restore from Git folder…** imports the presets from such a folder (for example a clone of your
  backup repository on another computer) in the same way as **Import…**: identical presets are
  skipped, presets whose id or name is already taken are added under a new name, and unreadable
  files are listed. Symbolic links and files larger than 2 MB are skipped.

Post-processing scripts in restored presets must be confirmed once before they run (see
[Post-processing scripts](gcode.md#post-processing-scripts)).

## Preset updates

The bundled system presets are split into **vendor packages** – the folders of `profiles/`
(`prusa`, `bambu`, `creality`, …, `generic`). Each has a `_vendor.json` with its id (the folder name),
version and change notes:

```json
{ "vendor": "prusa", "version": "1.0.0", "name": "Prusa Research", "changelog": "…" }
```

Newer versions of a package can be installed without updating the app, similar to PrusaSlicer's
configuration updates.

- **Where updates come from.** An index file, `profiles-index.json`, lists the packages with version,
  SHA-256 checksum, size, change notes and the address of a `.zip` archive. The default source is the
  latest release of the separate presets repository
  [damian5602/plyline-profiles](https://github.com/damian5602/plyline-profiles)
  (`https://github.com/damian5602/plyline-profiles/releases/latest/download/profiles-index.json`);
  while no release publishes it, a check simply reports that nothing is published (HTTP 404). **Update
  source** in the panel below accepts your own `https://` server or a local folder
  (`file:///C:/mirror/profiles-index.json`; on Windows only drive-letter paths, no network shares).
  The release workflow builds these files with `plyline-cli presets bundle` (see
  [CLI](cli.md#presets)).
- **Signed index.** The index is signed with Ed25519 (`profiles-index.json.sig` next to it) and the
  app checks the signature **before reading the index**, with the public keys built into the app
  (`profiles/update-keys.pub`). The archives are covered by the SHA-256 checksums inside the signed
  index, so a compromised download server cannot slip in a different package. **A build without a
  key has online updates disabled** – the panel says *not configured*. The index also carries the
  time it was generated: the app remembers the newest index (and the highest package versions) seen
  from each source and rejects an older index or one that lowers a package version, so an attacker
  cannot replay an old, correctly signed index to roll presets back or freeze them.
- **Own sources.** A custom source must be signed with a trusted key as well. For a mirror you control
  you can tick **Allow an unsigned custom source** (shown with a red warning; packages are then marked
  *unsigned*). Plain `http://` is accepted only together with that option (with a warning) – otherwise
  only `https://` and `file://`.
- **Network rules.** At most 3 redirects, never from `https` to `http`; archive addresses must be
  relative to the index or on the same host with the same scheme; addresses on loopback, private,
  link-local and similar networks are refused (also when a host name resolves to one), except the
  host of a custom source you set yourself (a mirror in your LAN). Timeouts and size limits apply.
- **When the app checks.** At startup at most once a day (the time of the last check is remembered,
  also after a failed check, so an unreachable server is not asked again and again), and whenever you
  click **Check for updates**. Startup checks never show errors and are skipped when updates are not
  configured or another update operation is running. The startup check can be turned off. The request
  only downloads the index – nothing about you or your presets is sent.
- **Nothing is installed without your consent – and you see what changes.** When a newer package is
  available, a bar at the top of the window lists the packages (**What's new** shows their change
  notes); **Review changes…** downloads and checks the packages and shows, per package:
  - a **red warning** if new or changed G-code contains commands that change the printer's firmware
    settings – `M500`–`M504` (EEPROM), `M502` (factory reset), `M997` (firmware update), `M92`,
    `M205`, `M301`, `M303`, `M851`, `M906`, `M913` and Klipper's `SAVE_CONFIG` – with the preset,
    the key and the line,
  - a warning when post-processing scripts change (they still need your approval before they run –
    see [Post-processing scripts](gcode.md#post-processing-scripts)),
  - added, removed and changed presets with every changed value (old → new); start/end and other
    G-code, post-processing, temperatures and machine limits are highlighted and listed first,
  - **presets of other vendors and your own presets that change through inheritance** (for example
    your filament based on a generic one whose temperature changed).

  The comparison uses the effective values after `inherits` is expanded. Names, change notes and
  values come from the network and are shown as plain text: control and bidirectional characters are
  removed from names and notes (which are cut to 200 / 4,000 characters) and shown as visible
  `\u{…}` codes in values. **Install reviewed updates** installs exactly the reviewed packages: the
  app downloads the signed index again and refuses if any id, version or checksum differs. **Skip
  these versions** hides them until a newer version appears, × hides the bar until the next check.
- **Before installing**, a [snapshot](#configuration-snapshots) of your configuration is taken.
- **Checks.** Every archive must match the size and SHA-256 checksum from the index and is rejected as
  a whole if any entry has an unsafe name – outside the package folder (absolute, `..`, drive
  letters, backslashes), hidden, a Windows device name (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`,
  `LPT1`–`LPT9`, also with an extension), ending in `.` or a space, characters other than
  `A–Z a–z 0–9 . _ -` and space, deeper than 8 levels – is a symbolic link, is neither a `.json` file nor a model picture
  (`.png`/`.jpg`/`.jpeg`/`.webp` with a valid PNG/JPEG/WebP header, at most 1 MB and 512 px per side), is
  larger than 2 MB, or if the archive unpacks to more than 64 MB / 10,000 files. Versions have at most
  4 numeric parts, each at most 9999. Its `_vendor.json` must name the same vendor and version as the
  index, and every preset is validated against the schema together with the other system presets
  (errors reject the package). Only then is the vendor's folder replaced (unpacked next to it and
  renamed), so a failed update leaves the previous version untouched.
- **Which version is used.** Installed packages are stored per user in the *vendor cache*
  (`%APPDATA%\dev.plyline.app\vendor-cache\<vendor>` on Windows,
  `~/.local/share/dev.plyline.app/vendor-cache/<vendor>` on Linux) with a manifest
  (`<vendor>.manifest.json`: version, archive checksum and the checksum of every file). Each time the
  presets are loaded the package is compared with its manifest; a changed, added or missing file makes
  the app ignore the installed package (marked *installed update ignored*) and use the bundled one. A
  cached package replaces the bundled one of the same vendor **only while its version is newer**;
  after an app update that bundles a newer version, the bundled one is used again. Packages of other
  vendors are not affected. A cached package of a vendor that is not bundled at all (slim installer)
  is used directly. An index entry can require a minimum app version (`min_app_version`);
  older apps skip it. **Reset to bundled** next to an updated vendor removes the installed package
  (after a snapshot) and goes back to the presets shipped with the app; it is not offered for a
  downloaded package without a bundled copy.

The **Updates & snapshots** button in the preset manager shows the package versions in use (marked
*updated* when it comes from the vendor cache), **Check for updates**, the list of available updates
(tick the ones to review), the change review and install, the startup-check switch and the update
source. Installing, restoring, taking snapshots and the startup check never run at the same time.

### Signing keys

Updates from the default source work only in builds that contain the project's public key. One-time
setup for the maintainer:

1. **Generate a key pair outside the repository** (the command refuses a folder inside a Git
   repository and never overwrites files):

   ```sh
   cargo run -q -p cli -- presets keygen --out ~/.plyline-keys
   ```

   This writes `plyline-update.key` (secret) and `plyline-update.pub` (public).
2. **Add the public key** – copy the `plyline-ed25519-pub …` line from `plyline-update.pub` into
   `profiles/update-keys.pub` and commit it. The file may list several keys (one per line, `#`
   comments).
3. **Keep the secret key on the maintainer's computer only** – releases are signed locally (below),
   so the key is never uploaded to GitHub. Keep an offline backup of `plyline-update.key` (password
   manager / encrypted drive) and never commit it.

### Publishing vendor presets

The vendor packages are published from the separate presets repository
[damian5602/plyline-profiles](https://github.com/damian5602/plyline-profiles) (`profiles/<vendor>/`
plus README, LICENSE and NOTICE). With a local clone next to this repository (`../plyline-profiles`)
and the signing key, one command publishes a release:

```sh
PLYLINE_UPDATE_KEY_FILE=~/.plyline-keys/plyline-update.key scripts/publish-profiles.sh profiles-2026.12.20
```

The script validates the presets (`presets validate --strict`), copies `profiles/` into the clone and
commits the changes, builds one archive per vendor, the printer catalog (`printer-catalog.json`) and
the index with absolute addresses for the tag
(`presets bundle --base-url https://github.com/damian5602/plyline-profiles/releases/download/<tag>`),
signs the index, pushes the commit and tag and creates the GitHub release (as a draft, uploads the
files, then publishes it). It refuses a tag that already has a release – published files are never
replaced. The index time is the commit's time (`SOURCE_DATE_EPOCH`), so it grows from release to
release. `--dry-run` does everything locally without a key (unsigned files in `../plyline-profiles/dist`)
and pushes nothing. `PLYLINE_PROFILES_DIR` and `PLYLINE_PROFILES_REPO` override the clone and the
GitHub repository.

**Key rotation:** generate a new pair, add the new public line to `profiles/update-keys.pub` next to
the old one, release the app, then sign new releases with the new key. Remove the old public key once
no supported app version needs it. If the secret key leaks, remove its public line and release a new
app version immediately. To sign by hand: `plyline-cli presets bundle --out dist --sign-key
~/.plyline-keys/plyline-update.key`.

Formats (text): public key `plyline-ed25519-pub <base64 32 bytes> [comment]`; signature
`plyline-ed25519-sig <key id> <base64 64 bytes>` (one line per signing key; the key id is the first 8
bytes of the SHA-256 of the public key, hex). Ed25519 is implemented with the pure-Rust
`ed25519-dalek` crate in both the app (verification, `verify_strict`) and the CLI (signing).

### Index format

```json
{
  "format": "plyline-profiles-index",
  "version": 2,
  "generated": 1765800000,
  "vendors": [
    {
      "id": "prusa",
      "name": "Prusa Research",
      "version": "1.0.1",
      "url": "prusa-1.0.1.zip",
      "sha256": "…64 hex digits…",
      "size": 4821,
      "changelog": "New values for the MK4S",
      "min_app_version": "0.2.0"
    }
  ],
  "catalog": {
    "url": "printer-catalog.json",
    "sha256": "…64 hex digits…",
    "size": 146866
  }
}
```

`generated` is the time the index was built (Unix seconds, required). `catalog` (optional, added
for the slim installer) points to the printer catalog with its SHA-256 and size, covered by the
index signature; older apps ignore the field, and the app works without it. The archive contains the vendor
folder's files (`_vendor.json`, `printer/…json`, …) at its root. Versions are dotted numbers (`1.2.3`,
a leading `v` and a `-suffix` are ignored).

The printer catalog (compact JSON, at most 8 MB):

```json
{
  "format": "plyline-printer-catalog",
  "version": 1,
  "packages": [
    {
      "id": "creality",
      "version": "2.2.0",
      "vendors": [
        {
          "name": "Creality",
          "models": [
            {
              "id": "creality.model.k1max",
              "model": "K1 Max",
              "cover": false,
              "nozzles": [{ "nozzle": 0.4, "printer": "creality.k1max.0.4", "name": "Creality K1 Max 0.4 nozzle" }]
            }
          ]
        }
      ]
    }
  ]
}
```

Package ids follow the vendor id rules, model and printer ids may only use `A–Z a–z 0–9 . _ -`,
names are at most 200 characters (control and invisible characters are removed before display),
every model needs 1–64 nozzles of 0–10 mm, and a catalog has at most 20,000 models; anything else
rejects the whole catalog.

## Configuration snapshots

A snapshot stores your presets (the `.json` files of the user preset folder), the installed vendor
packages (the vendor cache with their model pictures and manifests) and the selected printer, filaments and process,
with the time, the reason and the package versions. Snapshots are taken automatically before
installing preset updates, before resetting a vendor to the bundled presets and before restoring
another snapshot, and by hand with **Take snapshot** (preset manager → **Updates & snapshots**). The
last **20** are kept, older ones are deleted. A snapshot fails (and nothing is saved) when a folder
cannot be read or a preset file cannot be copied; other files in the preset folder (not presets,
hidden files) are listed in the snapshot as *not included*.

**Restore** replaces your presets and the vendor cache with the ones from the snapshot (the current
state is saved as a new snapshot first, so a restore can be undone) and selects the presets that were
selected then, if they are still available. Nothing is deleted: the current folders are renamed to
`profiles.bak-<time>` and `vendor-cache.bak-<time>` next to them (the last 3 of each are kept), so
files that were not part of the snapshot can be copied back; the confirmation lists them. A snapshot
whose folders are missing is not restored. Snapshots live in the `snapshots` folder of the app data
directory (`snapshots/<id>/snapshot.json`, `profiles/`, `vendor-cache/`).

## Importing from OrcaSlicer and PrusaSlicer

The import (arrow) button on the *Printer* card opens the import dialog. It finds installed copies of
OrcaSlicer and PrusaSlicer automatically: their vendor profiles (well over a thousand printers each)
and your own presets.

- **Printers** – select your printer (your own printers are pre-selected and shown in bold). It is
  imported with the vendor's matching filaments and processes; from OrcaSlicer also the filaments
  you have enabled there.
- **Your filaments and processes** – presets you created in the other program, e.g. "PLA Hyper".
  All are imported by default; untick the ones you do not want.
- **From file…** – presets exported from OrcaSlicer (`.json`, `.orca_printer`, `.orca_filament`,
  `.zip`) or PrusaSlicer (`.ini`: a single preset, a config bundle from *Export Config Bundle* or a
  full config from *Export Config*), and Cura profiles and printer definitions (see
  [Importing from Cura](#importing-from-cura)).
- **Choose folder…** – another copy of the program (portable version, data directory, a directory
  with vendor profiles).

What the importer handles:

- OrcaSlicer system profiles in the binary `.opc` format (Orca 2.3+) and the older per-vendor JSON
  directories, user presets, `inherits`, `include` and renamed presets (`renamed_from`),
  `compatible_printers` and `compatible_printers_condition`;
- PrusaSlicer vendor bundles (`.ini` from the installation, from `vendor/` in the data directory, or
  a `<vendor>/<version>.ini` repository – the newest version is used), user presets, multiple
  inheritance (`inherits = a; b`) and abstract `*name*` sections;
- mapping of keys, enumerations, percentages and `[placeholder]` G-code variables to this program's
  schema; the bed size from `printable_area`;
- start/end G-code with `{if}…{endif}` blocks, `cond ? a : b`, `=~ /…/` patterns and PrusaSlicer/Orca
  variables;
- auxiliary fan, chamber and exhaust settings ([details](gcode.md#auxiliary-fan-chamber-temperature-and-exhaust-fan)):
  Orca's `auxiliary_fan`, `additional_cooling_fan_speed`, `support_chamber_temp_control`,
  `activate_chamber_temp_control`, `chamber_temperature`, `support_air_filtration`,
  `activate_air_filtration(_during_print/_on_completion)` and the exhaust fan speeds keep their keys;
  Bambu Studio's `chamber_temperatures` becomes `chamber_temperature` with control enabled. From
  PrusaSlicer 2.8+ (which sets `chamber_temperature` with `M141` and waits for
  `chamber_minimal_temperature` with `M191`): a filament's `chamber_temperature` enables chamber
  control without waiting; a filament with only `chamber_minimal_temperature` gets it as the target
  with waiting on; with both, the target is `chamber_temperature` and there is no wait (Plyline can
  only wait for the target, and waiting for a higher temperature than PrusaSlicer would could take
  very long). Only printers with a chamber in PrusaSlicer's profiles (CORE One, CORE One L –
  `printer_model` `COREONE…`) get `support_chamber_temp_control`; their start G-code sets the chamber
  itself, so nothing is added.
- multi-material and printer hooks: Orca 2.4's per-feature filaments (`outer_wall_filament_id`,
  `inner_wall_filament_id`, `sparse_infill_filament_id`, `internal_solid_filament_id`,
  `top_surface_filament_id`, `bottom_surface_filament_id` – 0 = the object's filament) map to
  `outer_wall_filament` … `bottom_surface_filament`; the older 1-based keys are imported only when
  they are not "1" (the old "default"). `purge_in_prime_tower`, `grab_length`, the long retraction
  on cut (`filament_long_retractions_when_cut` / `filament_retraction_distances_when_cut` become
  filament overrides), `filament_flush_temp`, `filament_flush_volumetric_speed`,
  `bed_exclude_area` (point list → `XxY,…`), the bed mesh limits, `time_lapse_gcode`,
  `file_start_gcode`, `change_extrusion_role_gcode`, `manual_filament_change`,
  `machine_tool_change_time`, the wipe tower extra flow / spacing / purge speed and
  `filename_format` (PrusaSlicer: `output_filename_format`) keep their meaning.
- speeds, jerk, flow ratios and adaptive pressure advance ([details](gcode.md#speeds-on-the-first-layer-skirt-and-small-perimeters)):
  Orca's `initial_layer_infill_speed`, `small_perimeter_speed` / `small_perimeter_threshold`,
  `skirt_speed`, `initial_layer_travel_speed`, `travel_speed_z`, `role_based_wipe_speed`, the
  `*_jerk` keys, `accel_to_decel_*`, `*_junction_deviation`, `resonance_avoidance`, the machine limits
  `machine_max_acceleration_retracting` / `machine_min_*_rate`, `internal_solid_infill_line_width`,
  `print_flow_ratio` and the other `*_flow_ratio` keys and `adaptive_pressure_advance*` keep their
  keys; percentages (small perimeters of the outer wall speed, first-layer travel of the travel
  speed / acceleration, internal bridges of the bridge speed) become values – or a formula such as
  `=bridge_speed * 1.5` when the base value is inherited from a parent preset. Orca's
  `fuzzy_skin = disabled_fuzzy` ("Disabled", also for painted areas) becomes `none` (Plyline has no
  fuzzy skin painting). Adaptive pressure advance is turned off for filaments with
  `enable_pressure_advance` off. From PrusaSlicer: `first_layer_infill_speed`,
  `solid_infill_extrusion_width`, `small_perimeter_speed` (a percentage of `perimeter_speed`; the
  threshold is set to PrusaSlicer's fixed 6.5 mm radius), `travel_speed_z` and the machine limits.
  Orca's extrusion rate smoothing (`max_volumetric_extrusion_rate_slope*`) and the skin/skeleton
  infill widths (`skin_infill_*`, `skeleton_infill_*`) are imported under the same names – see
  [Slicing](slicing.md#infill).

- build plates and cooling: Orca's `default_bed_type` (name or number) becomes `curr_bed_type` and
  Bambu Lab printers (`BBL` vendor) get `support_multi_bed_types`; filament plate temperatures,
  `fan_cooling_layer_time`, `reduce_fan_stop_start_freq`, `full_fan_speed_layer`,
  `overhang_fan_threshold`, special-line fan speeds, nozzle type/hardness, temperature ranges and
  retraction details keep their keys; the filament overrides `filament_retract_restart_extra`,
  `filament_retract_length_toolchange` and `filament_retract_restart_extra_toolchange` (`NaN` = not
  set) override the printer values. PrusaSlicer's `fan_below_layer_time` and `fan_always_on` become
  `fan_cooling_layer_time` and `reduce_fan_stop_start_freq`.
- printing object by object ([details](slicing.md#print-sequence-object-by-object)): Orca's
  `print_sequence`, `extruder_clearance_radius`, `extruder_clearance_height_to_rod`,
  `extruder_clearance_height_to_lid`, `extruder_clearance_dist_to_rod`, `nozzle_height`,
  `printing_by_object_gcode` and `print_order` (`best_of` and `snake` become `default`) keep their
  keys. From PrusaSlicer: `complete_objects` → `print_sequence`, `extruder_clearance_height` → both
  `extruder_clearance_height_to_rod` and `extruder_clearance_height_to_lid` (PrusaSlicer's rule: only
  the last object may be taller), `between_objects_gcode` → `printing_by_object_gcode`,
  `extruder_clearance_radius`.

- printer and machine features ([details](gcode.md#machine-features-orcaslicer)): `timelapse_type`
  (`0`/`2` → traditional, `1` → smooth), `farthest_point_timelapse`, `scan_first_layer`,
  `enable_power_loss_recovery` (also the old `1`/`0`), `enable_wrapping_detection`,
  `wrapping_detection_gcode`, `wrapping_exclude_area` and `head_wrap_detect_zone` (moved with the bed
  like `bed_exclude_area`), `preheat_time`, `preheat_steps`, `hotend_heating_rate` /
  `hotend_cooling_rate`, `exclude_object_tolerance`, `best_object_pos` (where Arrange puts the
  objects), `preferred_orientation` (rotation of loaded models), `time_cost`, `notes`,
  `filament_notes`, `filament_printable`, `filament_extruder_compatibility`, `pellet_modded_printer`,
  `pellet_flow_coefficient`, `machine_bed_mass_Y`, `machine_max_force_Y`, `machine_max_printed_mass`,
  `belt_printer`, `support_parallel_printheads` and `parallel_printheads_count` keep their keys.
- printer connections: for **your own** Orca / PrusaSlicer printers with a network connection
  (`host_type`, `print_host`; Klipper printers with "Octo/Klipper" become Moonraker, `crealityprint`
  becomes Creality) the import summary offers **Add to My printers**. API keys and passwords
  (`printhost_apikey`, `printhost_password`, `user:password@` in the address) are never imported – only
  the PrusaLink user name; only `http(s)://` or plain `host[:port]` addresses are accepted, and
  connections already in My printers are not offered again;
  bundled system presets never give connections, and connection settings are never written into
  presets. Bambu Lab printers are offered only with `bbl_use_printhost`.
- skipped on purpose: the bed texture and model files (`bed_custom_texture`, `bed_custom_model` –
  files of Orca's vendor folders), the H2C nozzle rack planning (`enable_pre_heating`,
  `machine_prepare_compensation_time`, `machine_hotend_change_time`, `filament_preheat_temperature_delta`,
  `group_algo_with_time`, `extruder_max_nozzle_count`), extruder variants and flush data sets
  (`extruder_type`, `extruder_variant_list`, `filament_extruder_variant`, `print_extruder_id`,
  `print_extruder_variant`, `default_nozzle_volume_type`, `nozzle_flush_dataset`), `extruder_colour`,
  `filament_adhesiveness_category` (Bambu wipe tower blocks), `wrapping_detection_layers` (forced
  prime tower), AMS drying (`filament_dev_*`), `use_3mf`, `upward_compatible_machine`,
  `calib_flowrate_topinfill_special_order`, `printer_agent` and the belt / parallel printhead geometry
  (`belt_slice_rotation*`, `belt_printer_infinite_y`, `build_plate_tilt_*`, `gcode_remap_*`,
  `parallel_printheads_bed_exclude_areas`).

Imported presets get ids `orca.*` / `prusa.*` and tags `source:orca` / `source:prusaslicer`. Settings
without an equivalent are skipped (the report lists them) and missing values are taken from the
generic presets. Importing the same printer again updates its presets.

The same import is available from the command line: `plyline-cli import orca|prusa` (see
[CLI](cli.md#import)).

## Importing from Cura

**From file…** in the same import dialog also accepts files from Ultimaker Cura:

| File | What it is | Imported as |
|---|---|---|
| `.curaprofile` | *Preferences → Profiles → Export*: a ZIP with the global profile and one container per extruder (`quality_changes`) | a **process** preset, plus a **filament** preset when the profile changes temperatures, cooling or retraction |
| `.inst.cfg` | a single Cura instance container: `quality_changes`, `user`, `quality`… (grouped by profile name), or `definition_changes` (the *Machine Settings* of a printer) | a process (+ filament) preset; `definition_changes` → a **printer** preset |
| `.def.json` | a printer definition from Cura's `resources/definitions` (and extruder definitions from `resources/extruders`); select the whole chain (e.g. `creality_ender3` + `creality_base`) to get all values | a **printer** preset (bed size and shape, origin, nozzle, G-code flavor, machine limits, start/end G-code) |

The profiles and printers appear in **Your filaments and processes** (marked *Cura*); untick the ones
you do not want.

How the values are converted:

- A Cura profile stores only what differs from the printer's quality profile, so the process preset
  **inherits from the closest system process** – the one with the nearest layer height
  (`layer_height`, or the profile's quality type when it does not change it: *super/high/fine* ≈
  0.12 mm, *draft/low/fast* ≈ 0.28 mm, others 0.2 mm) for the same nozzle. The filament preset
  inherits from the system filament of the material guessed from the profile/file name (PLA, PETG,
  ABS, ASA, TPU, …; PLA otherwise). Only values that differ from the base preset are stored.
- **Formulas** (`wall_thickness = =line_width * 3`, `=extruderValue(…)`) are evaluated with a small
  safe evaluator: numbers, strings, `+ - * / // % **`, comparisons, `and/or/not`, `a if c else b`,
  `min`, `max`, `round`, `abs`, `int`, `math.ceil`/`floor`/…, references to other settings,
  `extruderValue`, `extruderValues` and `resolveOrValue` (single extruder). Settings that the profile
  does not change but that Cura derives from changed ones use Cura's `fdmprinter` formulas – e.g.
  `speed_print = 80` also sets the wall (40), infill (80) and top/bottom (40) speeds, and
  `wall_thickness` gives the number of walls. Formulas that cannot be evaluated (unknown functions or
  settings from plugins) are skipped and listed in the notes. Hostile input is limited: formulas up
  to 64 KiB and 64 nesting levels, chains of settings referring to each other up to 100 levels,
  results must be finite numbers (`inf`/`nan` are rejected). In a `.curaprofile`, at most 64
  archive entries of up to 4 MiB each are read; entries that are not Cura containers are skipped
  and listed instead of failing the whole import.
- Main mappings: `wall_line_count`/`wall_thickness` → `wall_loops`; `top_layers`/`bottom_layers` (or
  the thicknesses) → shell layers; `infill_sparse_density`, `infill_pattern` (cubic/tetrahedral/quarter
  cubic → cubic, triangles/tri-hexagon/cross/lightning → grid, zigzag → rectilinear); `speed_*`,
  `acceleration_*` (skipped when the profile or printer turns acceleration control off);
  `material_print_temperature(_layer_0)` → nozzle temperatures; `material_bed_temperature(_layer_0)`;
  `material_flow` → flow ratio; `cool_fan_speed_min/max`, `cool_min_layer_time`, `cool_min_speed`;
  `support_enable`, `support_structure` (normal/tree), `support_type` (build plate only),
  `support_angle` (Cura measures it from vertical, so it becomes `90° − angle`; at least 1°, because 0° means
  the OrcaSlicer overlap rule here; Cura's 90° = no overhang support → supports off, painted
  enforcers only), support distances, interface layers (`support_roof_height ÷ layer height`) and
  line spacing; `adhesion_type` (brim → brim type from `brim_location`, skirt, none, raft → `raft_layers` =
  1 + `raft_interface_layers` + `raft_surface_layers`, `raft_airgap`, `raft_margin`); `brim_gap`;
  `draft_shield_enabled`; `z_seam_type` (back → rear, shortest → nearest, sharpest corner → aligned);
  `ironing_*`; `inset_direction`; `zig_zaggify_infill` (*Connect Infill Lines*, only when set in the
  profile: on → `infill_anchor_max` = `1000`, off → `0`); `xy_offset` and `xy_offset_layer_0` (→ elephant-foot compensation);
  `magic_spiralize`; `print_sequence`; prime tower. Retraction (`retraction_amount`, speeds, z-hop,
  minimum travel) is stored as **filament overrides**; other printer settings in a profile are only
  imported with a printer definition.
- Start/end G-code: Cura variables `{material_print_temperature}`, `{material_bed_temperature_layer_0}`,
  `{machine_depth}`… become `{nozzle_temperature[0]}`, `{bed_temperature_initial_layer[0]}`,
  `{bed_size_y}`…; `{key, 1}` selects the extruder. Unknown variables are kept and listed in the notes.
- Values of extruders other than the first are skipped (with a note). Settings without an equivalent
  are listed in the report.

Imported presets get ids `cura.process.<name>`, `cura.filament.<name>`, `cura.printer.<name>` and the
tag `source:cura`. Profiles with the same name saved for different printers are separate entries
(“Fine (creality_ender3)”); ids that would collide within one import, or with your own preset from
another source, get a numeric suffix (`…_2`) – re-importing the same profile updates its preset. A profile imported together with its printer definition is compatible with that
printer (`has_tag('cura:<printer>')`); a profile that sets the nozzle size is limited to that nozzle.
When a printer definition is imported too, its values (e.g. `speed_print` of `creality_base`) count
as part of the profile, like in Cura.
