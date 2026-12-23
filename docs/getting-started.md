# Using the app

[← README](../README.md)

Plyline Slicer has three tabs at the top of the window:

| Tab | What it is for |
|---|---|
| **Prepare** | Add models, arrange them on the bed, choose the printer, filament(s) and process, edit settings. |
| **Preview** | Inspect the sliced toolpaths layer by layer, see print time and filament usage. See [Preview](preview.md). |
| **Device** | Printers on your network or USB: status, camera, control, files, dashboard and job queue. See [Printers](printers.md) and [Print farm](farm.md). |

The header shows the project name (an amber dot marks unsaved changes) and holds icon buttons for
**Add model**, **Open / Save** (3MF projects), **Calibration**, the language selector, the **Setup
wizard** (magic wand), **Help** and **About** (ⓘ: version, author, license and third-party
components),
followed by the amber **Slice plate** button, **Export G-code** and **Send** (to a printer). Hover
over an icon to see its name and shortcut. The header is also the window's title bar: drag it to
move the window, double-click it to maximize, and use the minimize / maximize / close buttons at its
right end.

The window has three columns: the **setup panel** on the left (printer, filaments, objects), the
**3D view** in the middle with a floating vertical toolbar, and the **process panel** on the right
(process preset, setting tabs and the settings list). The interface animates its transitions
(tabs, panels, dialogs, the slicing progress); with *reduce motion* enabled in the operating system,
animations are switched off.

## First start: setup wizard

On the first start (no presets of your own yet) the **setup wizard** opens. It has five steps; each
can be skipped and everything can be changed later. The wizard is also available any time from the
magic-wand button in the header (*Setup wizard…*).

1. **Welcome** – choose the interface language (or *Automatic*, the system language).
2. **Printers** – pick one or more printers from the bundled vendor library. The vendor list on the
   left shows the number of models per vendor (and a badge with how many you picked); the right side
   shows that vendor's models with a picture (when the vendor package has one) and a button per
   nozzle size (0.2 / 0.4 / 0.6 / 0.8 mm …) – each button selects one printer preset. The search
   field matches vendor, model and nozzle together, e.g. `k1 max 0.6` shows only the K1 Max with its
   0.6 mm nozzle (`0,6` and `0.6mm` work too); *Escape* clears the search. *Selected* lists the
   printers you picked so far. Long result lists show the first models with a *Show more* button.
   The chosen printers form the **My printers** group of the printer list. The picker always shows
   every manufacturer – with the default (slim) installer also those whose presets are not
   installed yet: their printers come from the printer catalog of the signed preset release, carry a
   *download* mark and a placeholder picture, and the note under the picker names the packages that
   will be downloaded (with their size). Finishing the wizard loads only the presets of the
   manufacturers you picked printers from (plus the generic ones) – a faster start and shorter lists.
   **Without a connection** the picker shows only what is installed (on a slim installation: none
   of the vendor printers) and says so; import your profiles from another slicer in the next step,
   or finish without a printer and download manufacturers later in the preset manager. Nothing is
   saved before *Start slicing*; pick no printer (or skip the wizard) to keep all manufacturers. Change it later in the preset manager under *Manufacturers*
   (see [Choosing manufacturers](presets.md#choosing-manufacturers)).
3. **Import** – optionally import printers, filaments and processes from OrcaSlicer / PrusaSlicer
   (installations are found automatically) or from a Bambu Studio data folder – the same import
   dialog as on the *Printer* card (see [Presets](presets.md#importing-from-orcaslicer-and-prusaslicer)).
4. **Network** – optionally add a printer on your network (Klipper, OctoPrint, PrusaLink, Bambu Lab,
   Creality, Duet, Repetier-Server) with the usual printer dialog. Nothing is contacted until you press *Find printers on
   the network* or *Test connection* yourself.
5. **Done** – a summary; with several printers chosen, pick the one to start with. *Start slicing*
   selects that printer with a matching filament (generic PLA if available) and process (0.20 mm if
   available). If presets of chosen printers still have to be downloaded, the button reads
   *Download and start slicing*: the packages are downloaded and checked first (with progress), then
   the filament and process are chosen. A package that fails is reported and its printers are
   unselected, so you can retry or pick others. With no printer chosen the button reads *Finish
   without a printer*.

Finishing or skipping the wizard is remembered in `setup.json` in the app data directory, so it does
not open again by itself.

### My printers

The printer list on the *Printer* card shows only **your** printers – the ones chosen in the wizard,
your own saved printer presets and imported printers (plus the currently selected one) – never the
whole vendor library. Its last entry, **Add or remove printers…**, opens the same printer picker in a
window: change the selection and press *Save*; a newly added printer becomes the selected one (a
printer of a manufacturer that is turned off turns that manufacturer on). A
printer you remove while it is selected stays in the list until you switch to another one. The
preset manager and the network printer dialog use the same list.

## Basic workflow

1. **Choose presets**: the *Printer* and *Filament* cards in the left panel and the *Process* card
   in the right panel (see [Presets](presets.md)). The pencil button on a card edits that preset in
   a dialog; the import (arrow) button on the *Printer* card imports printers from OrcaSlicer or
   PrusaSlicer, and the list button next to it opens the [preset manager](presets.md#preset-manager).
2. **Add models** – *Add model…* (Ctrl+O) or drag STL, OBJ, 3MF or STEP files onto the window. A
   3MF with several objects (including Bambu Studio / OrcaSlicer projects whose parts live in
   separate `.model` files) is loaded as several objects; so is a STEP file with several bodies
   (see [STEP files](#step-files)).
3. **Arrange** – select an object and move, rotate or scale it with the gizmo (W / E / S), lay it on
   a face (F, then click the face) or let the program arrange all objects (A). Objects always rest
   on the bed; objects outside the printable area are reported before slicing. Optionally paint
   seams and supports on the model (P, see [below](#painting-seams-and-supports)).
4. **Adjust the process** – the process settings are grouped in tabs: *Quality*, *Strength*,
   *Speed*, *Support*, *Filaments* and *Others*.
5. **Slice plate** (Ctrl+R) – slicing runs in the background: the button fills up with the
   percentage done and the view shows the current stage (walls, infill, supports, writing G-code…);
   afterwards the app switches to the preview and a short notice shows the slicing time, print
   time, weight and layer count.
6. **Export G-code…** saves the file; **Send to printer…** uploads it to a connected printer
   (optionally starting the print) or adds it to the [job queue](farm.md).

## STEP files

STEP files (`.step`, `.stp`) from CAD programs – Fusion, SolidWorks, Onshape, FreeCAD, CATIA,
Shapr3D and others – are opened like any other model. The exact CAD surfaces (B-rep) are converted
to triangles on load with a chordal deviation of 0.02–0.05 mm (finer for small models), which is
well below what an FDM printer can reproduce.

- **Bodies and assemblies** – every solid body becomes a separate object, named after its part
  in the file; a part used several times in an assembly is loaded once per use. Positions and
  rotations from the assembly are applied to each body before the objects are arranged on the bed.
- **Units** – millimetres, centimetres, metres and inches are converted to millimetres.
- **Tessellated AP242 files** (e.g. CATIA “tessellated” exports) are read directly.
- **Limitations** – STEP files that contain only drawings, wireframes or point clouds cannot be
  loaded. Unusual surface types (e.g. offset surfaces) are skipped, and some complex surfaces
  (threads, fillets on free-form surfaces) may come out with small gaps: the app then reports
  how many faces could not be converted, or that the mesh is not watertight. Colours and PMI
  (dimensions, tolerances) are ignored.

## Painting seams and supports

The **Paint** tool (brush icon in the vertical toolbar, key **P**) marks parts of the model surface.
Its panel (bottom-left, in place of the object panel) has four modes:

| Mode | Effect |
|---|---|
| **Seam** | The outer wall starts and ends in the painted area wherever a layer crosses it. |
| **Support enforcer** | Painted overhangs get support even below the overhang threshold – and even with supports switched off. |
| **Support blocker** | No support under the painted area. |
| **Erase** | Removes paint of every kind. |

Click or drag over a model to paint; hold **Shift** to erase the current kind. Dragging off the
model rotates the view as usual. **Brush** sets the radius in mm: the part of the surface within
the radius of the pointer is painted (0 = the whole triangle under the pointer); a ring on the model
shows the brush. The brush is precise: mesh triangles crossed by its edge are split into smaller
pieces (only where you paint – the rest of the mesh stays as it is), so even a coarse mesh with large
faces gets a clean round stroke. **Clear seam** / **Clear supports** remove the paint of the
selected objects. The painted area is shown in magenta (seam), green (enforcer) and red (blocker).

Every stroke (mouse down to mouse up) and every *Clear* is one step of the paint history:
**Ctrl+Z** undoes it, **Ctrl+Y** or **Ctrl+Shift+Z** redoes it (while the Paint tool is active), and
the arrow buttons in the panel header do the same. The last 50 steps are kept.

Paint is sent to the slicer with the plate, saved in the 3MF project and compatible with PrusaSlicer
and OrcaSlicer / Bambu Studio, both ways, including the split triangles (see [Supports](supports.md#painted-enforcers-and-blockers)
and [Slicing](slicing.md#seams)).

### Painting colours

The **Colour** mode of the Paint panel paints filaments on the model (multi-material printing, like
PrusaSlicer's *Multimaterial painting* and OrcaSlicer's *Color painting*):

- pick a filament from the swatches – one per filament of the project, in its colour – or the
  dashed **Erase** swatch (back to the object's own filament);
- **Brush** paints with the sphere brush like the other modes (Shift erases);
- **Smart fill** paints with one click the surface around the clicked face, spreading over edges
  where the surface bends by at most **Angle** (0–90°) between neighbouring faces (as in
  PrusaSlicer / OrcaSlicer) – a flat face, a whole cylinder side, a rounded area; it does not cross
  non-manifold edges;
- **Clear colours** removes the colour paint of the selected objects;
- a warning appears when the plate has paint with a filament number above the number of filaments
  (the last filament is used for it).

Painted areas are shown in the filament colours, under the seam and support paint. Strokes and fills
are steps of the same paint history (Ctrl+Z / Ctrl+Y). Colours are saved in the project and in 3MF
for PrusaSlicer (`slic3rpe:mmu_segmentation`) and OrcaSlicer / Bambu Studio (`paint_color`), and read
from both (filament numbers up to 96, encoded like Bambu Studio; OrcaSlicer reads up to 32 and
PrusaSlicer up to 16). How the colours become printed regions: [Multi-material printing](multi-material.md#colour-painting).

## Settings panel

Each setting shows where its value comes from – *default*, *printer*, *filament*,
*filament ⟶ override*, *process* or *unsaved* (changed by you) – and a reset button (circular arrow) that restores the
value from the preset. Values starting with `=` are formulas (marked ƒ), e.g. `=nozzle_diameter * 1.125`;
typing a plain number replaces the formula.

Settings are grouped in sections that start collapsed; click a section header to open it. The
app remembers which sections you opened. Large categories are split into smaller sections – the
**Quality** tab has *Layers*, *Line widths*, *Seam*, *Scarf seam*, *Dimensional accuracy and holes*,
*Bridges*, *Overhangs*, *Fuzzy skin* and *Precision and contours*. A dot next to a section name
marks unsaved changes inside it.

The **Simple / Advanced / Expert** list hides less-used options; the search field always searches
all settings and opens every section with a match. The **?** next to a setting, or **F1** while a setting field has focus, opens its
description in the built-in help, which also has topic pages with illustrations.

Unsaved changes apply immediately to slicing. Use **Save** to update your own preset or
**Save as new** to create a [new preset](presets.md#saving-your-own-presets).

## Object modifiers and height ranges

Select an object and the **Object modifiers** panel appears in the bottom-right corner of the view:

- **Object settings** – settings that replace the plate settings for this object only, e.g.
  4 walls and 40 % infill for one part. Available are quality, wall and infill settings
  (`wall_loops`, `sparse_infill_density`, `sparse_infill_pattern`, `top_shell_layers`, line widths,
  `ironing_type`, the scarf joint seam `seam_slope_*`, overhang reversal `overhang_reverse`, …) and
  the overhang slowdown (`enable_overhang_speed`, `overhang_1_4_speed` … `overhang_4_4_speed`).
- **Height ranges** – settings applied only between two heights of the object (mm from the bed),
  e.g. denser infill under a thread or thinner layers on a rounded top.

Notes:

- Layers are shared by the whole plate, so a **Layer height** set in a range applies at that height
  to all objects.
- Settings that concern the whole print – first layer, supports, skirt, seam position, speeds
  (except the overhang speeds), temperatures – are always plate-wide. Temperature, pressure advance, retraction length/speed and
  flow set in a range or in object settings *are* written to the G-code from that height on; the
  calibration tests use exactly this mechanism.
- The layer height along an object's height can also be drawn by hand: **Variable layer height**
  in the object panel, see [Slicing → Variable layer height (manual)](slicing.md#variable-layer-height-manual).
- An object with modifiers is marked ⚙ in the object list. If objects with different settings
  overlap, the common part is printed twice and the app warns about it.

## Plates

A project can hold several plates, like in OrcaSlicer and Bambu Studio. Each plate is one print:
its own objects on a full copy of the bed. The plates lie next to each other in the 3D view (a grid
with a gap of 1/5 of the bed size, as in Orca); every plate has its bed grid and a header at its back
left corner with the plate name, the number of objects and small buttons:

- **Plate N** – makes the plate *active* and moves the camera to it. Slicing, the preview, *Export
  G-code…* and *Send to printer…* always work on the active plate (its objects, in the coordinates of
  its bed). The active plate has an accent outline and the print-volume box. Clicking an object or an
  empty spot of another plate's bed also makes that plate active.
- **Slice** – slices this plate. **Arrange** – arranges only this plate. **Lock** – *Arrange all
  plates* leaves a locked plate as it is. **Delete** – removes the plate together with its objects
  (with a question if it has any); later plates move one number down.

**Add plate** is in the toolbar and in the *Objects* card. To move an object to another plate, drag it
onto that plate's bed (on release it belongs to the plate under its centre, that plate becomes active
and the object stays selected; dropped in the gap it stays on its plate and is reported as outside
the print area), or pick the plate in the small *P1, P2…* list of the object row (with several objects
selected, all of them move). Moved objects are put in free spots next to the objects already on the
target plate – the rest of that plate is not rearranged. Nothing can be moved onto a locked plate.
The object list is grouped by plate.

**Arrange** (A) arranges the active plate; **Arrange all plates** (Shift+A) arranges every unlocked
plate and moves objects that do not fit onto further plates, adding plates as needed (up to 36). On a
round bed the objects are packed inside the square inscribed in the circle, so none ends up over the
edge.

Slice results are kept per plate: switching back to a plate that has not changed (objects, settings
and the presets themselves) shows its preview and G-code at once, without slicing it again. Editing,
importing, updating or restoring presets invalidates the kept results. Each result stays with the
plate it was sliced for – switching plates while a plate is being sliced never makes *Export* or
*Send* use another plate's G-code; they always take the active plate's own result (and refuse a
result that no longer matches the plate). With more than one plate the header also has **Slice all
plates** and **Export all plates…**, which saves one file per plate in the same format choice as a
single export (`name_plate_1.gcode`, or `name_plate_1.gcode.3mf` for Bambu Lab and
`name_plate_1.bgcode` for Prusa printers with binary G-code); if some of these files already exist, it
asks once, listing them, before replacing them. Plates with objects outside the print area are
skipped with a notice. A single G-code export of the active plate is named `…_plate_N` too.

## Projects

**Save** (Ctrl+S, *save as*: Ctrl+Shift+S) writes a 3MF project: meshes with their transforms in the
standard `<build>` section, plus `Metadata/slicer_project.json` with the selected presets, unsaved
setting changes, object modifiers, layer height profiles, extra filaments and a thumbnail; seam and support paint is stored
on the mesh triangles. PrusaSlicer, OrcaSlicer and Bambu Studio can open the geometry (and the
paint) of such a project.

With several [plates](#plates) the project JSON stores the plates (name, lock) and each object's
plate, with its position relative to that plate's bed. For OrcaSlicer / Bambu Studio the objects in
`<build>` stand on their plates in Orca's plate grid, and `Metadata/model_settings.config` lists the
plates (`<plate>` with `plater_id`, `plater_name`, `locked` and `<model_instance>` entries with
`object_id` / `instance_id`, the format of Orca's `bbs_3mf.cpp`). A project with a single plate is
saved exactly as before; older projects open as one plate. PrusaSlicer has a single bed, so it shows
the objects of further plates next to its bed.

Opening an **OrcaSlicer / Bambu Studio project with several plates** creates the same plates: each
object goes to the plate listed in `model_settings.config`, placed relative to that plate's bed (the
plate grid is computed from the bed size in `Metadata/project_settings.config`, `printable_area`).
If an object of a plate does not fit the current printer's bed, that plate is arranged. The file's
plates replace the project's plates only when the project is blank (a single unnamed, unlocked, empty
plate); otherwise they are added after the existing ones. Plates beyond the limit of 36 are not
created: their objects go to the last plate, which is then arranged, and a notice says so. A dot next to *Save* and in the window title
marks unsaved changes, and the app asks before closing with unsaved changes. **Open…**
(Ctrl+Shift+O) loads a project; if its presets are missing, the current ones are used.

## Keyboard shortcuts

| Key | Action |
|---|---|
| F1 | Help (on a setting field: that setting's description) |
| Ctrl+O | Add model |
| Ctrl+S / Ctrl+Shift+S | Save project / save as |
| Ctrl+Shift+O | Open project |
| Ctrl+R | Slice the active plate |
| W / E / S / F | Move / rotate / scale / lay on face |
| P | Paint seam, supports and colours |
| Ctrl+Z / Ctrl+Y, Ctrl+Shift+Z (Paint tool) | Undo / redo a paint stroke |
| A | Arrange the active plate |
| Shift+A | Arrange all plates (objects that do not fit go to new plates) |
| Ctrl+A, Esc | Select all objects of the active plate, deselect |
| Ctrl+D, Delete | Duplicate, delete selection |
| ↑ / ↓ (preview) | Previous / next layer |
| ← / → (preview) | Move the nozzle along the toolpaths of the layer |
| Double-click / Esc (camera) | Enlarge / close the printer camera |

## Command-line arguments of the app

```sh
plyline.exe model.stl [more models…] [--slice] [--device] [--help=<setting_key>|--help=#<topic>]
```

Models given on the command line (STL, OBJ, 3MF or STEP) are added to the plate; `--slice` slices immediately, `--device`
opens the Device tab and `--help=` opens the help at a setting (e.g. `--help=brick_layers`) or a
topic (e.g. `--help=#supports`).
