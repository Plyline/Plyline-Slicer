# Multi-material printing

[← README](../README.md)

Plyline Slicer can print several filaments in one job: AMS on Bambu Lab printers, CFS on Creality,
MMU on Prusa and other single-nozzle filament changers. The filament count follows from the
filament list when the printer has **Single nozzle for multiple filaments (AMS, MMU, CFS)**
(`single_extruder_multi_material`) enabled; the nozzle temperature then changes with the filament.

## Setting up

1. On the **Filament** card click **+ filament**. Each filament has a number, a colour (click the
   square) and its own filament preset.
2. In the **Objects** list choose each object's filament number next to its name. The 3D view shows
   objects in their filament colours.
3. On a printer with AMS/CFS slots the **Device** tab's *Filaments in the printer* card has
   **Use all**, which sets filaments 1, 2, 3… from the slots (with colours), and **Use** on a
   single slot, which selects the best-matching filament preset (same material, compatible with the
   printer, words from the name such as vendor or "Matte").
4. Slice. The **Filament** colour mode of the [preview](preview.md) shows what each filament prints,
   and the summary lists the usage of each filament and the number of changes.

Edits made in the filament editor (pencil button) apply to filament 1; the other filaments use their presets
and the colour from the list. Extra filaments are saved in the 3MF project.

## Colour painting

Instead of (or in addition to) a filament per object, filaments can be painted on the model with the
**Colour** mode of the Paint tool ([Using the app](getting-started.md#painting-colours)). When slicing,
each layer of a painted object is split into regions, one per filament (multi-material
segmentation, a simplified version of PrusaSlicer's `MultiMaterialSegmentation`):

- the outline of the layer is divided into short pieces; a piece gets the colour of the painted
  triangle it lies on (where the layer plane cuts the painted part of the mesh), unpainted pieces
  keep the object's filament;
- a painted piece takes a band of the inside of the layer up to **Painted colour depth**
  (`mmu_segmented_region_max_width`, 3 mm by default; 0 = up to the middle of the model, like
  PrusaSlicer's default). At corners neighbouring faces split the inside along the bisector of the
  angle (at very sharp corners each face's band ends square). In a thin wall the band goes through
  the whole wall, unless the opposite face is painted with another colour – then each takes half
  (at least one line width);
- a painted top surface colours the layers below it to the top shell thickness, a painted bottom
  the layers above it to the bottom shell thickness; on a sloped surface each layer gets only the
  part of the surface that lies within that thickness above (top) or below (bottom) it;
- with a limited depth, the core of an island gets the filament that covers most of its outline
  (a fully painted model is printed fully in that filament); **Painted colour interlocking depth**
  (`mmu_segmented_region_interlocking_depth`) makes the band shallower on every other layer so the
  colours interlock;
- pieces of a region narrower than a line – including leftovers of the object's filament between
  bands – join the neighbouring region with the longest common border, so there are no holes and
  no fragments too narrow to print; parts of the model that are themselves thinner than a line keep
  their colour.

Each region gets its own walls and infill, all in its filament (painting overrides the walls / infill
filaments below). Top and bottom surfaces and shells follow the whole object, not the region
borders, so there is no extra solid infill where the colours meet inside the model. Painting the
object's own filament prints the painted region (walls and infill) fully in it, like any other
colour – so with all lines of the object in that filament it changes nothing. A filament number
above the number of filaments uses the last one (the Paint panel and the slicer warn about it).
Spiral vase mode ignores colour paint (with a warning).

## Filament per feature

| Setting | Key | Notes |
|---|---|---|
| Filament (object) | `extruder` | Usually set in the object list. |
| Walls filament | `wall_filament` | 0 = the object's filament. |
| Sparse infill filament | `sparse_infill_filament` | 0 = the object's filament. |
| Solid infill filament | `solid_infill_filament` | Solid infill and top/bottom surfaces. |
| Outer wall filament | `outer_wall_filament` | 0 = the walls filament. |
| Inner wall filament | `inner_wall_filament` | Inner walls and gap fill; 0 = the walls filament. |
| Top surface filament | `top_surface_filament` | Top surfaces and ironing; 0 = the solid infill filament. |
| Bottom surface filament | `bottom_surface_filament` | Solid infill of the first layer; 0 = the solid infill filament. |
| Support filament | `support_filament` | 0 = whatever is loaded (no extra changes). |
| Support interface filament | `support_interface_filament` | E.g. a soluble or "releasing" filament (PETG under PLA). |

The outer/inner wall and top/bottom surface filaments follow OrcaSlicer 2.4 (`outer_wall_filament_id`
… `bottom_surface_filament_id`, imported under these names). As in OrcaSlicer, the "bottom surface"
is the solid infill on the bed (Orca's `erBottomSurface`, solid non-bridge bottom surfaces); the
bottom shell layers above it are internal solid infill and bottoms of overhanging parts higher up
are bridges, both using the solid infill filament.

**Painted colour on top and bottom surfaces** goes **Top / Bottom colour penetration layers**
(`top_color_penetration_layers`, `bottom_color_penetration_layers`, as in OrcaSlicer) deep into the
model, counting the surface layer; 0 = the number of top / bottom shell layers (the previous
behaviour). Fewer layers mean fewer filament changes, more give a more opaque colour.

Within a layer the islands are grouped by filament: the filament currently loaded is printed first,
then the others in ascending order, which keeps the number of changes low.

## Soluble supports

Mark a filament as soluble (`filament_soluble`, e.g. PVA or BVOH) and use it for supports in one of
two ways:

- **Soluble interface only** – `support_interface_filament` = the soluble filament, the support base
  stays in the model's (cheaper) filament. Needs at least one interface layer
  (`support_interface_layers`).
- **Whole support soluble** – `support_filament` = the soluble filament. The interface follows it
  unless `support_interface_filament` is set to another filament.

As in OrcaSlicer, a soluble interface touches the model without a gap and is printed solid: the top
Z distance and the interface spacing are ignored, with no need to edit them by hand. When the whole
support is soluble the bottom Z distance (support standing on the model) is zero as well.

Warnings are shown when the support filament number is beyond the filament list (the last filament
is used), when a soluble
support is used on a single-nozzle printer with the prime tower off (the soluble filament would mix
into the model), and when the interface filament is soluble but there are no interface layers.

## Prime tower

After every filament change the new filament purges the rest of the previous one in a tower next to
the models instead of in the model.

| Setting | Key | Notes |
|---|---|---|
| Prime tower | `enable_prime_tower` | On by default. |
| Purge volume per filament change | `prime_volume` | mm³. Used when no purge matrix is set (and by Bambu printers and printers with separate nozzles, see below). 45 mm³ ≈ 19 mm of 1.75 mm filament. |
| Prime tower width | `prime_tower_width` | Depth follows from the purge volume. |
| Prime tower brim width | `prime_tower_brim_width` | |
| Prime tower X / Y | `wipe_tower_x`, `wipe_tower_y` | −1 = automatic: as close to the models as possible in free space. |
| Extra flow / spacing of purge lines | `wipe_tower_extra_flow`, `wipe_tower_extra_spacing` | %, 100 = normal. As in OrcaSlicer's `WipeTower2`: purge lines are `extra_flow` × wider and spaced `extra_flow` × `extra_spacing` × the normal spacing (no extra spacing on the first layer); the purged volume stays the same, the tower gets deeper. |
| Maximum purge speed | `wipe_tower_max_purge_speed` | mm/s (default 90, as in OrcaSlicer). The tower is printed at the sparse infill speed but not faster than this. |
| Excluded bed area | `bed_exclude_area` | Printer setting: polygon `XxY,…` (e.g. the Bambu waste chute) in the bed's coordinates (with the bed origin in the centre, negative values for the left / front half). Imported points move with the bed when OrcaSlicer's `printable_area` starts elsewhere. The automatic tower placement avoids its bounding box; objects whose first layer touches the polygon give a warning. |

Layers without a change get a sparse tower layer so the tower keeps growing: the outline of the
unused part plus straight lines at most `wipe_tower_bridging` apart (OrcaSlicer `finish_layer`).

### Tower shape and details

The tower settings follow OrcaSlicer's `WipeTower2` (and `WipeTower` for type 1); PrusaSlicer uses
the same names.

| Setting | Key | Notes |
|---|---|---|
| Prime tower type | `wipe_tower_type` | Printer setting. `type2` (default, PrusaSlicer-style) purges the matrix volume on the tower. `type1` (Bambu Lab, always used with the `bambu` flavor) leaves the flush volume to the printer (`flush_length` in the tool change G-code) and only primes `filament_prime_volume` of the new filament on the tower; `purge_in_prime_tower` is ignored, and line spacing comes from `prime_tower_infill_gap` (%) instead of `wipe_tower_extra_spacing` / `wipe_tower_extra_flow`. |
| Wall type | `wipe_tower_wall_type` | `rectangle` (default in Plyline; OrcaSlicer's default is `rib`), `cone` – a stabilization cone, radius tan(`wipe_tower_cone_angle` / 2) × tower height at the bottom, shrinking to the top and filled on the first layer (when the cone doesn't fit on the bed the tower is printed without it, with a warning), `rib` – diagonal ribs `wipe_tower_rib_width` wide reaching `wipe_tower_extra_rib_length` past the corners at the bottom; the tower becomes square with the same area and the rib corners are rounded (`wipe_tower_fillet_wall`, 2 mm). |
| Rotation | `wipe_tower_rotation_angle` | Degrees around the tower's front-left corner; placement and the skirt use the rotated outline. |
| Gaps at entry points | `prime_tower_skip_points` | On by default: the wall has a 2.5-line gap where each change enters the tower (not with the cone wall). |
| No sparse layers | `wipe_tower_no_sparse_layers` | The tower is printed only on layers with a change, each tower layer directly on the previous one – the nozzle moves down to it (slicing warns). It retracts before rising from the tower and the tool change G-code runs at the layer height. Not used in IDEX copy / mirror modes. |
| Tower wall filament | `wipe_tower_filament` | 1, 2, … – the change to this filament also prints the wall, brim and sparse part; 0 = the first change to a non-soluble, non-support filament. PrusaSlicer's `wipe_tower_extruder` is imported as this. |
| Material interface | `enable_tower_interface_features` | Tower type 2: on every layer with a change (OrcaSlicer `WipeTower2`); type 1: when the new filament's type (`filament_type`) was not printed on the layer below (OrcaSlicer `Contact` layers). There the new filament purges at `filament_tower_interface_print_temp` (−1 = top of the filament's range, `M109`), `filament_tower_interface_purge_volume` mm longer, after a pre-extrusion of `filament_tower_interface_pre_extrusion_length` mm over `…_dist` mm at F600; then back to the print temperature – `M104`, or `M109` when the interface temperature is lower (immediately with `enable_tower_interface_cooldown_during_tower`). The interface temperature is capped at `nozzle_temperature_range_high`; the pre-extrusion runs along the first purge line, inside the tower. The next tower layer prints at most 20 mm/s. |
| Priming all filaments | `single_extruder_multi_material_priming` | Type 2 only: before the first layer every used filament is primed in a short zigzag on the front edge of the bed (sections min(0.9 × bed width / filaments, 60 mm) wide), ending with the first filament of the print. Skipped with a warning when the lines would overlap the objects (with skirt, brim and margin) or the tower, or don't fit on the bed, and in IDEX copy / mirror modes. When the printer purges (`purge_in_prime_tower` off) the last filament only primes and the flush goes to the tool change G-code. |
| Change order | `toolchange_ordering` | `cyclic`: every layer except the first starts with filament 1 – the same order on every layer at the cost of extra changes. |
| Interface shells | `interface_shells` | Solid top / bottom shells where painted regions or modifier regions of different filaments meet inside the object. |
| Support filament | `filament_is_support` | Never purged into infill or objects and avoided for the tower wall and "any filament" parts. |

Imported, no effect yet: `prime_tower_enable_framework` (the Plyline tower already has the full depth
on every layer), `prime_tower_flat_ironing` and `filament_tower_ironing_area`. Not imported on
purpose (no slicing effect in OrcaSlicer, or Bambu-firmware / rotary-hotend specific):
`wiping_volumes_extruders` (PrusaSlicer files: converted to the purge matrix),
`filament_flush_temp_fast`, `support_fast_purge_mode`, `filament_preheat_temperature_delta`,
`support_object_skip_flush`, `deretract_speed_extruder_change` and the `*_nc` variants.

Tool change G-code variables (as in OrcaSlicer): `is_prime_tower_interface`,
`filament_tower_interface_purge_volume`, `filament_tower_interface_print_temp`,
`filament_cooling_before_tower` (per filament, 0 on the first layer and at an interface) and the
global `has_single_extruder_multi_material_priming`.

## Purge volumes

How much has to be purged depends on the pair of filaments: going from black to white needs several
times more than from white to black. The **purge volume matrix** (`flush_volumes_matrix`, as in
OrcaSlicer) holds one volume for each pair *from → to*. Edit it with **Purge volumes…** on the
Filament card (shown with two or more filaments):

- the table shows the volumes in **mm³** or in **mm of filament** (using each filament's diameter);
- **Calculate from colours** fills it with OrcaSlicer's formula (`calc_flush_vol_rgb`: hue/saturation
  distance and luminance difference of the two colours, at least 60 mm³, plus the printer's
  **Nozzle volume** `nozzle_volume`; transparent colours count as white). As in OrcaSlicer, a change
  *to* a soluble filament gets 230 mm³ and a change *from* it at least 700 mm³. OrcaSlicer's
  measured colour datasets and the purge reduction for the long retraction on cut are not used;
- **Multiplier** (`flush_multiplier`) scales the whole matrix;
- **No matrix** clears it – every change then purges `prime_volume` (in mm mode shown as mm of
  filament 1).

Adding or removing a filament adds or removes its row and column. A matrix of another size than the
filament list is ignored (with a warning) and `prime_volume` is used. A matrix entry smaller than the
minimal purge is not raised to it.

| Setting | Key | Notes |
|---|---|---|
| Purge volumes | `flush_volumes_matrix` | mm³, row by row (row = previous filament). Empty = `prime_volume`. |
| Purge volume multiplier | `flush_multiplier` | |
| Minimal purge on the prime tower | `filament_minimal_purge_on_wipe_tower` | Filament setting, mm³ (default 15). |
| Purge into infill | `flush_into_infill` | Per object. |
| Purge into supports | `flush_into_support` | Plate-wide; on by default (as in OrcaSlicer). |
| Purge into this object (sacrificial) | `flush_into_objects` | Per object. |

### Purging into infill, supports and objects

Instead of printing the whole purge on the tower, part of it can go where the mixed colour is not
seen. The order follows OrcaSlicer / PrusaSlicer: right after a change the minimal purge of the new
filament is printed on the tower, then sacrificial objects (`flush_into_objects`), then the sparse
infill of objects with `flush_into_infill`, then supports printed with the current filament
(`flush_into_support`, support filament 0), and whatever is left goes to the tower. Whole infill
areas / objects are taken, so the purge may be slightly larger than the matrix value. The purge
extrusions are printed right after the change, before the rest of the layer.

Only infill that cannot be seen from the outside is used: the object needs at least two walls and
all walls of that island in the layer – including walls painted in another filament – must already
be printed before the change, so the mixed colour cannot show through a thin wall. The purged volume
is counted with the filament's flow ratio and a 10 % safety margin; whatever is missing goes to the
tower, so the purge is never short. Solid infill and top/bottom surfaces are never used. Soluble filaments are
never purged into objects, and nothing is purged into objects without the prime tower – also when the
tower does not fit on the bed.

The per-object options are in the object's settings (**+ setting → Multi-material**). In the preview
the purge extrusions keep their line type and are coloured as **Purge into objects** in the line type
view; that legend entry hides or shows them. The summary shows how much filament was purged on the
tower, into objects and by the printer.

### Bambu Lab printers

Bambu printers flush the nozzle themselves in the change G-code. The `flush_length` variable of the
tool change G-code is the matrix volume (in mm of filament) minus what was purged into infill,
supports and objects, and `flush_length_1` … `flush_length_4`, `old_filament_e_feedrate` and
`new_filament_e_feedrate` are filled as in OrcaSlicer. The tower then gets `prime_volume`. The
filament statistics count what the change G-code actually extrudes: the sum of `flush_length_1` …
`flush_length_4` when the G-code uses them (0 below half a 135 mm³ segment, as in OrcaSlicer),
otherwise `flush_length`.

Printers whose extruder pushes out filament while grabbing a new one (Bambu Lab H2 series,
**Grab length** `grab_length`) purge `grab_length` × 2.4 mm³ less, as in OrcaSlicer
(`GCode::set_extruder`: `wipe_volume = max(0, wipe_volume - grab_length[new_extruder] * 2.4)`);
the value of the (single) nozzle is used.
**Long retraction when cut** (`long_retractions_when_cut`, `retraction_distances_when_cut`, printer
extruder settings that a filament may override) and **on extruder change** (`long_retractions_when_ec`,
`retraction_distances_when_ec`, filament) are passed to the tool change G-code as
`long_retraction_when_cut`, `retraction_distance_when_cut`, `long_retraction_when_ec` and
`retraction_distance_when_ec` for the filament being unloaded – the bundled Bambu G-code uses them in
`M620.11`. `flush_temperatures` and `flush_volumetric_speeds` come from **Flush temperature** /
**Flush volumetric speed** of each filament (`filament_flush_temp`, `filament_flush_volumetric_speed`).
The printer's own nozzle change on the H2D (`M620.1`… in the vendor G-code) runs from the tool
change G-code; Plyline does not model the two nozzles separately (no per-nozzle filament grouping).

### Purging outside the tower

With **Purge in the prime tower** off (`purge_in_prime_tower`, printer setting, OrcaSlicer) on a
single-nozzle printer the slicer doesn't purge: the full flush volume is passed to the tool change
G-code as `flush_length` (the whole matrix volume minus `grab_length` × 2.4 mm³), and the printer /
firmware or the vendor's G-code must purge – e.g. into a chute next to the filament cutter. The tower
only gets `prime_volume` and nothing is purged into infill or objects (as in OrcaSlicer). When the
print changes filament but neither the tool change G-code (`toolchange_gcode`) nor the filament start
/ end G-code uses `flush_length`, slicing warns that colours may mix. With `wipe_tower_type` = `type1`
the printer always purges this way (OrcaSlicer ignores `purge_in_prime_tower` for type 1) and the
tower gets `filament_prime_volume` of each new filament (`prime_volume` when the filament doesn't set it). This
also applies to non-Bambu printers set to `type1`, as in OrcaSlicer (`Print::_make_wipe_tower`).

### Printers with separate nozzles

On printers with several toolheads (IDEX, tool changer – **Single extruder multi-material** off) the
filaments do not mix: the matrix is not used and the tower (if on) only primes the nozzle with
`prime_volume` after each change. **Ooze prevention** (`ooze_prevention`) sets the idle nozzle to its
temperature plus `standby_temperature_delta` (−5 °C by default, as in PrusaSlicer); the nozzle is
heated back and waited for (`M109`) after the change. Without ooze prevention the program waits only
when the temperature changes.

**Tool change time** (`machine_tool_change_time`) is added to the time estimate of every change
between separate nozzles / toolheads; on single-nozzle printers each change adds the filament
load and unload times instead – the same split as OrcaSlicer's `GCodeProcessor` (tool change time
on an extruder change, load/unload on a filament change in the same nozzle). For copy and mirror
printing see [IDEX / IQEX copy and mirror modes](#idex--iqex-copy-and-mirror-modes).

**Extruder offset** (`extruder_offset`, `XxY` per nozzle): as in OrcaSlicer, every X/Y coordinate
printed by that nozzle is written as *position − offset* (travels, extrusions, arcs, wipes). The
preview stays in model coordinates. Leave it at `0x0` when the firmware applies tool offsets
(Klipper / RepRapFirmware tool changers, IDEX firmware).

**Nozzle reach** (Bambu Lab H2D and similar): `extruder_printable_area` (polygon `XxY,XxY,…` per
nozzle, empty = whole bed) and `extruder_printable_height` (mm, 0 = printer height). After slicing,
a filament whose toolpaths (every point and every segment) leave the area of its nozzle, or go
higher than its height, gives a warning – the same check as OrcaSlicer's G-code processor. A
non-zero offset that moves a filament's toolpaths off the bed, or an offset not written as `XxY`,
also gives a warning. Filament *N* is printed by extruder *N*;
`physical_extruder_map` (template variable of the same name) tells which physical nozzle that is.

### IDEX / IQEX copy and mirror modes

Printers with independent toolheads (OrcaSlicer's IMEX model: **IDEX** – two carriages on one gantry,
**IQEX** – two gantries with two carriages each, **dual gantry**) can print the same part with
several toolheads at once. Plyline follows OrcaSlicer: the slicer prints only the zone of the
primary toolhead and the **firmware** drives the other toolheads with a copy or a mirror image after
a mode command. The printer preset describes the hardware and the modes:

| Setting | Key | Meaning |
|---|---|---|
| Independent toolheads | `is_imex` | Enables the modes. |
| Gantries / toolheads per gantry | `imex_gantry_count`, `imex_tools_per_gantry` | Zone grid: IDEX 1 × 2, IQEX 2 × 2, dual gantry 2 × 1. |
| Tool layout | `imex_tool_layout` | Where T0 sits: `front-left`, `front-right`, `rear-left`, `rear-right`. |
| Collision clearance X / Y | `imex_nozzle_clearance_x`, `imex_nozzle_clearance_y` | Strip next to a mirror zone that must stay empty (carriages move towards each other). |
| Carriage margin | `imex_carriage_margin` | Advisory band next to the strip (drawn only). |
| Firmware-managed zones | `imex_firmware_managed_zones` | In copy / mirror modes the G-code is moved so that the centre of the primary zone is (0, 0). |
| Mode names / tools / G-code | `imex_mode_names`, `imex_mode_active_tools`, `imex_mode_gcodes` | One mode per line. Tools: `tool:role` with roles `P` primary, `C` copy, `M` mirror, `S` second colour on the primary gantry (e.g. `0:P,1:M`). G-code: one line per mode, `\n` for a line break inside a mode. |

The mode (`imex_parallel_mode`, a name from `imex_mode_names`; `primary` = one toolhead) is chosen in
the **IDEX mode** list under the printer. In a copy or mirror mode:

- the bed is split into zones (two toolheads: the half of the bed on T0's side); the primary zone is
  outlined, the other toolheads' zones are shaded and the collision strip of a mirror mode is red.
  Models must stay inside the primary zone and outside the strip – otherwise the object list marks
  them and the plate is not sliced (as OrcaSlicer's plate check). Slicing also stops with an error
  when the skirt, brim or prime tower leaves the zone, because the other carriage repeats every move;
- the preview shows the copy / mirror image printed by the other toolheads;
- the mode G-code (`imex_mode_gcode`, e.g. `SET_PRINT_MODE MODE=COPY` or `M605 S2`) is written just
  before the start G-code; the start G-code sees `imex_mode` and `imex_mode_index`;
- no first `T` command is written (the mode selects the tools); the secondary toolheads are heated
  and waited for when the start G-code does not heat itself, get their own pressure advance
  (`SET_PRESSURE_ADVANCE … EXTRUDER=extruder1`, `M572 D1`, `M900 … T1`) and temperature from the
  second layer (`M104 T1 S… ; set IMEX tool temperature`), and follow later changes of the layer
  temperature or pressure advance (height ranges, temperature tower). After the end G-code they are
  turned off (`M104 T1 S0`). Each secondary toolhead uses the filament assigned to it
  (`physical_extruder_map`), or the primary filament when none is;
- the filament must be printed by the mode's primary toolhead (through `physical_extruder_map`);
  a multi-colour print is refused (slicing error) unless the mode has a span tool (`S`) on the
  primary gantry, every filament has its own toolhead and only the primary and span toolheads are
  used – then tool changes are written normally, as in OrcaSlicer;
- an unknown mode, or a mode without tools, prints in the primary mode with a warning.

Tool numbers: as in OrcaSlicer, the `T` command names the filament, while heater commands
(`M104/M109 T`), pressure advance in copy / mirror modes and `extruder_offset` name the physical
toolhead from `physical_extruder_map`. With firmware-managed zones the object outlines
(`EXCLUDE_OBJECT_DEFINE`) and the first-layer area variables (`first_layer_print_min/max`, adaptive
bed mesh) use the same shifted frame as the moves; `print_bed_min/max` stay in bed coordinates.

Differences from OrcaSlicer: the mode is a print setting (one for the whole project) rather than a
setting of each plate; a single-filament print whose filament is mapped to a toolhead other than the
mode's primary is refused (OrcaSlicer prints with that toolhead as primary); there is no manual
per-plate filament map (`imex_head_filament_map`) and the zone colours are fixed (`imex_viz_theme` is
ignored).

Printing object by object works in copy and mirror modes too (OrcaSlicer does not block it): every
object must lie in the primary zone (the same check as layer by layer), the travel between objects
stays inside it, and the move away from the print at the end stays in the primary zone outside the
carriage collision strip.

### Manual filament change

**Manual filament change** (`manual_filament_change`): no `T` commands are written, not even the
first tool select; put `M600` (or your pause macro) in the tool change G-code to swap by hand.

## Ramming (MMU)

Single-nozzle changers that pull the filament back up the tube (Prusa MMU and similar) need a clean,
thin filament tip, or it jams in the feeder. With **Ramming before filament change (MMU)**
(`enable_filament_ramming`, printer settings; set automatically for PrusaSlicer printers with
`single_extruder_multi_material` on import) each change on the prime tower runs PrusaSlicer's
sequence (`WipeTower::toolchange_Unload` / `toolchange_Load`):

1. **Ramming** – the old filament is extruded along a lane at the start of the change's band on the
   tower, with the volumetric speeds of `filament_ramming_parameters` (one value per 0.25 s; the
   first two numbers are the lane's line width and spacing in % of the tower line). One lane size
   serves all filaments: the widest line and spacing of their profiles and a length for the largest
   ramming volume, so every filament's ramming fits (a ramming cut short would be reported). The
   tower gets deeper by the lanes it needs.
2. **Unloading** – 15 mm at `filament_unloading_speed_start`, then the rest of the way to the
   cooling tube (`cooling_tube_retraction` + `cooling_tube_length` / 2) at `filament_unloading_speed`,
   slowing down to 50 % and 30 %.
3. **Cooling** – `filament_cooling_moves` moves of ± `cooling_tube_length`, accelerating from
   `filament_cooling_initial_speed` to `filament_cooling_final_speed`, while the head moves along the
   lane and back to where it started (X at most 50 mm/s).
4. Optional pause `filament_toolchange_delay`, then the filament is parked: the whole unload
   retracts exactly `parking_pos_retraction` (the last move goes from the cooling tube to the
   parking position, as PrusaSlicer's `retract(-cooling_tube_length/2 + parking_pos_retraction -
   cooling_tube_retraction)`).
5. The tool change G-code / `T<n>`, then **loading** of the new filament by
   `parking_pos_retraction` + `extra_loading_move` (20 % at `filament_loading_speed_start`, 70 % at
   `filament_loading_speed`, 10 % slowly), and the normal purge.

With **High extruder current on filament swap** (`high_current_on_filament_swap`, as in PrusaSlicer)
the extruder motor current is raised for the ramming (`M907 E750`, RepRapFirmware `M906 E750`) and
restored (`550`) once the new filament has been purged; not for Klipper.

**Stamping** (`filament_stamping_distance`, `filament_stamping_loading_speed`, OrcaSlicer): between
the cooling moves (from the second one) the filament tip is pushed back `filament_stamping_distance`
+ `cooling_tube_length` / 2 towards the nozzle (the last 5 mm fast) and pulled out again; the unload
still ends exactly at the parking position.

On printers with **separate nozzles** the old filament can be rammed on the tower before the tool is
parked: with tower type 2 `filament_multitool_ramming` (`filament_multitool_ramming_volume` at
`filament_multitool_ramming_flow`, double-width line, OrcaSlicer `WipeTower2::set_extruder`), with
type 1 `filament_change_length` mm at `filament_ramming_volumetric_speed` (−1 = max volumetric speed),
cooling to `filament_pre_cooling_temperature` during the ramming (the nozzle is always reheated with `M109` when it is used again) and travelling back for
`filament_ramming_travel_time` seconds. There is no unload to a cooling tube – just the normal
tool change retraction.

Ramming needs the prime tower; it is not used with the `bambu` G-code flavor (the AMS cuts the
filament itself). Details of the G-code: [G-code](gcode.md#ramming-before-a-filament-change).

## Interlocking structure

Materials that do not bond well to each other (PLA with TPU, PLA with PETG) can be locked together
mechanically. Where two objects printed with different filaments touch, **Interlocking structure
between filaments** (`interlocking_beam`) replaces a band on both sides of the shared boundary with
interleaved beams of both materials, like Cura's *Interlocking structure* and OrcaSlicer's
`interlocking_beam`.

The band is covered by a grid of square cells, two beam widths wide and rotated by the orientation.
Each cell gives one beam width to each filament; the beams run along one grid axis for
*beam layers* layers and along the other for the next *beam layers*, so the materials hook into each
other in all directions. The area only moves between the two materials – every layer keeps its
total area – and the structure stays inside: cells closer to an outer surface (sides, bottom or top)
than the boundary avoidance are left out.

| Setting | Key | Notes |
|---|---|---|
| Interlocking structure between filaments | `interlocking_beam` | Off by default. |
| Interlocking beam width | `interlocking_beam_width` | 0.8 mm; a cell is two beams wide. |
| Interlocking direction | `interlocking_orientation` | 22.5° – an angle not parallel to the boundary makes the beams cross it. |
| Interlocking beam layers | `interlocking_beam_layer_count` | 2; a cell is twice as many layers tall. |
| Interlocking depth | `interlocking_depth` | 2 cells from the boundary on each side. |
| Interlocking boundary avoidance | `interlocking_boundary_avoidance` | 2 cells from the outer surfaces, in XY and Z. |

The structure needs enough room: with the defaults a cell is 1.6 mm, so the shared face must be
larger than about 2 × 3.2 mm plus a cell in each direction, and the parts need at least 8 layers of
material above and below. Only whole objects with different filaments are interlocked (the
**Filament** of each object); the feature filaments (walls, infill) do not change that. The setting
is plate-wide; spiral vase mode ignores it.

## Switching filament at a layer

On the [layer slider of the preview](preview.md#pauses-colour-changes-and-custom-g-code-at-a-layer)
**+ → Switch to filament N** prints everything from that layer up with filament N (PrusaSlicer's
tool change in single-material objects). It is a normal filament change: the tool change G-code,
purging into the prime tower (the tower reaches that height) or into infill / objects, and the
statistics per filament. Supports and the raft keep their own filaments (supports set to *any*
filament print with the current one). Several switches can follow each other; a switch to a filament
the printer does not have is ignored with a warning. As in PrusaSlicer and OrcaSlicer, switches work
only when the objects print with one filament: with colour painting or filaments set per object,
height range or feature they are ignored with a warning. **Change filament colour** on the same menu is a manual
swap in the same nozzle (`M600`), without a tool change.

## Tool change G-code

On a change the program inserts **Tool change G-code** (`toolchange_gcode`) from the printer preset,
with variables such as `next_extruder` and `previous_extruder`, or just `T<n>` when it is empty. The
load/unload times (`machine_load_filament_time`, `machine_unload_filament_time`) are added to the
time estimate. The printer must understand `T` commands: Bambu with AMS and Creality with CFS do;
Klipper without a filament changer reports an unknown command – write your own `toolchange_gcode`.

When sending to a Bambu Lab printer, a multi-filament job is started with the AMS mapping
filament 1 → slot 1, 2 → slot 2, …
