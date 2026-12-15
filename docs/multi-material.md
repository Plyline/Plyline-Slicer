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
| Support filament | `support_filament` | 0 = whatever is loaded (no extra changes). |
| Support interface filament | `support_interface_filament` | E.g. a soluble or "releasing" filament (PETG under PLA). |

Within a layer the islands are grouped by filament: the filament currently loaded is printed first,
then the others in ascending order, which keeps the number of changes low.

## Prime tower

After every filament change the new filament purges the rest of the previous one in a tower next to
the models instead of in the model.

| Setting | Key | Notes |
|---|---|---|
| Prime tower | `enable_prime_tower` | On by default. |
| Purge volume per filament change | `prime_volume` | mm³. Dark → light colour changes need more (100–300 mm³); Bambu printers flush the nozzle themselves, so less is enough. |
| Prime tower width | `prime_tower_width` | Depth follows from the purge volume. |
| Prime tower brim width | `prime_tower_brim_width` | |
| Prime tower X / Y | `wipe_tower_x`, `wipe_tower_y` | −1 = automatic: as close to the models as possible in free space. |

Layers without a change get a sparse tower layer so the tower keeps growing.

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

## Tool change G-code

On a change the program inserts **Tool change G-code** (`toolchange_gcode`) from the printer preset,
with variables such as `next_extruder` and `previous_extruder`, or just `T<n>` when it is empty. The
load/unload times (`machine_load_filament_time`, `machine_unload_filament_time`) are added to the
time estimate. The printer must understand `T` commands: Bambu with AMS and Creality with CFS do;
Klipper without a filament changer reports an unknown command – write your own `toolchange_gcode`.

When sending to a Bambu Lab printer, a multi-filament job is started with the AMS mapping
filament 1 → slot 1, 2 → slot 2, …
