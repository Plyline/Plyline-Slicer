# Slicing

[← README](../README.md)

This page describes what the slicing engine (`crates/slicer`) does with a model and which settings
control it. Settings are referred to by their **English label** and their **key** (the name used in
presets, formulas, `--set` on the command line and the G-code footer).

![Feature types on the first layer, a middle layer and the top layer](images/feature-types.png)

The engine works in these stages: the mesh is cut into layers → each layer's contours become
islands with holes → walls (perimeters) → the interior is split into sparse infill, solid infill,
top surfaces and bridges → infill patterns → skirt and brim → ordering of islands and paths, seam
placement and travel planning. Supports are added between these steps (see [Supports](supports.md)).
2D geometry uses integer coordinates (nanometres) and Clipper2 for offsets and boolean operations.

## Layers

| Setting | Key | Notes |
|---|---|---|
| Layer height | `layer_height` | Typically 0.1–0.3 mm for a 0.4 mm nozzle. |
| First layer height | `initial_layer_height` | A slightly thicker first layer forgives bed unevenness. |
| Min / Max layer height | `min_layer_height`, `max_layer_height` | Printer (extruder) limits; also the range of adaptive layers. |

### Adaptive layer height

![Fixed vs adaptive layer height on a dome](images/adaptive-layers.png)

With **Adaptive layer height** (`adaptive_layer_height`) the thickness of each layer follows the
slope of the model's surface: steep walls get thick layers (faster), gentle slopes, domes and
roundings get thin layers (no visible steps). The algorithm limits the "stair-step" deviation of the
surface, looks ahead so that a layer does not overshoot a feature above it and smooths the
transitions between layer heights.

- The range comes from the printer's `min_layer_height` / `max_layer_height`.
- **Adaptive layer quality** (`adaptive_layer_quality`, 0–100 %): 0 % – fastest (layers up to the
  maximum, moderately thinner on slopes), 100 % – smoothest (never thicker than `layer_height`,
  thinnest on slopes). 50 % is a reasonable compromise.
- It applies to the whole plate. A `layer_height` set in an object's height range takes precedence.
- In the [preview](preview.md) choose the *Layer height* colour mode to see the result.

## Walls

| Setting | Key | Notes |
|---|---|---|
| Wall loops | `wall_loops` | Number of perimeters. 2–4 is typical. |
| Wall order | `wall_sequence` | `inner_outer`, `outer_inner` or `inner_outer_inner`. |
| Outer / inner wall line width | `outer_wall_line_width`, `inner_wall_line_width` | Formulas default to `=line_width`. |
| Default line width | `line_width` | Default `=nozzle_diameter[0] * 1.125`. |
| Infill/wall overlap | `infill_wall_overlap` | How far the infill reaches into the inner wall (% of the line width). |

Wall order:

- **inner_outer** – from the inside out: better surface, the outer wall rests on its neighbour on overhangs.
- **outer_inner** – outer wall first: more accurate outer dimensions.
- **inner_outer_inner** – the walls from the third inwards first, then the outer wall, then the
  second one. The outer wall is supported and is not pushed outward by its neighbour (needs 3+ walls).

### Thin walls and gap fill (variable-width lines)

![Thin walls and gap fill on a tapering wedge](images/thin-walls.png)

Regular walls have a constant width, so a part that is not a multiple of the line width leaves
something over: a fragment that is too narrow disappears and a gap remains between walls. The
engine computes the **medial axis** of narrow areas (from a Delaunay triangulation of the outline)
together with the local width, and prints such areas with a line running along their middle whose
width follows the thickness of the part. A variable-width line is emitted as short constant-width
segments printed one after another without travel moves.

- **Detect thin walls** (`detect_thin_wall`, on by default) – fragments narrower than an outer wall
  line (thin ribs, tips of stars, strokes of small letters) get one centre line of variable width
  (at least about 80 % of the line width). When off, such fragments are skipped.
- **Gap fill** (`gap_fill`, on by default) – gaps between walls and in sharp corners, where neither
  another perimeter nor infill fits, get a line as wide as the gap (feature *Gap fill*, white in the
  preview). Speed: **Gap fill** (`gap_fill_speed`).

Colour the preview by *Line width* to see the widths change smoothly.

### Brick layers

![Cross-section of regular walls and brick layers](images/brick-layers.png)

With regular slicing all perimeters have the same width on every layer, so the seams between
neighbouring perimeters lie exactly above one another and form a vertical plane of weakness.
**Horizontal brick layers** (`brick_layers`) prints **one perimeter fewer, but wider** on every other
layer – e.g. 3 × 0.45 mm alternates with 2 × ~0.65 mm. The width is chosen so that the outer surface
and the boundary of the infill stay in place, and the joints between perimeters alternate like the
joints of a brick wall. The walls are stronger and harder to delaminate.

- Works from 2 walls, best with 3 or more.
- The first layer stays regular.
- Narrow places where the wider perimeters do not fit fall back to regular (thinner) walls.
- The wider lines need more flow – check **Max volumetric speed** (`filament_max_volumetric_speed`).

### Seams

**Seam position** (`seam_position`) decides where each closed perimeter starts and ends:

| Value | Behaviour |
|---|---|
| `aligned` (default) | The seams form one line along the model. |
| `nearest` | The point closest to where the nozzle already is (fewest travel moves). |
| `rear` | The back of the model (largest Y). |
| `random` | A random point on each layer – scatters the seam. |

### Scarf joint seam

With **Scarf joint seam** (`seam_slope_type`) the start and the end of a wall loop are cut at a
slant and overlap, like a scarf joint in woodworking, so the seam almost disappears:

1. The loop starts low – **Scarf start height** (`seam_slope_start_height`, mm above the previous
   layer) – and the nozzle climbs to the top of the layer over **Scarf length**
   (`seam_slope_min_length`), or the whole loop with **Scarf around entire wall**
   (`seam_slope_entire_loop`). The flow follows the height of the gap under the nozzle, changing in
   **Scarf steps** (`seam_slope_steps`).
2. The rest of the loop is printed normally.
3. The nozzle then passes over the ramp again at full height with decreasing flow, adding exactly
   the material the ramp was missing.

`external` applies it to the outer walls of outer contours, `all` also to holes; **Scarf joint for
inner walls** (`seam_slope_inner_walls`) adds the inner walls. The ramp is written as
`G1 X… Y… Z… E…` moves (paths carry a per-point Z offset and flow factor). Not used on the first
layer or in spiral vase mode. The setting applies to the whole plate (object and height-range
overrides are ignored).

### Overhangs

| Setting | Key | What it does |
|---|---|---|
| Slow down for overhangs | `enable_overhang_speed` | On by default (as in Orca). Every wall is split by how much of its line hangs beyond the layer below. |
| Overhang speed 10–25% … 75–100% | `overhang_1_4_speed` … `overhang_4_4_speed` | Speed of each degree; 0 = no change. A wall completely in the air uses `bridge_speed`. |
| Reverse on even layers | `overhang_reverse`, `overhang_reverse_threshold` | Wall loops sticking out beyond the layer below by more than the threshold (% of the line width; 0 = all walls) are printed in the opposite direction on even layers. |
| Extra perimeters on overhangs | `extra_perimeters_on_overhangs` | The part of the infill area that hangs in the air is printed with wall lines parallel to the edge of the supported part, from that edge outwards, instead of bridge infill. |
| Make overhangs printable | `make_overhang_printable`, `make_overhang_printable_angle`, `make_overhang_printable_hole_size` | Changes the model: under every overhang flatter than the angle (from vertical) a cone of material is added, narrowing downwards by `layer height × tan(angle)` per layer. Holes smaller than the hole area stay open; larger holes in the layer above get filled. |

The overhang degree is measured per segment against the outline of the layer below: 10–25%,
25–50%, 50–75%, 75–100% of the line width outside it, or fully in the air. The split pieces keep
their own speed in the G-code and in the [preview](preview.md) coloured by speed. Notes and
simplifications:

- Thin walls (variable-width centre lines) are not classified.
- With fuzzy skin the support outline is grown by the fuzzy thickness, so the jitter is not seen as
  an overhang.
- Overhang walls keep the normal wall flow and fan (no bridge flow or overhang fan).
- Reversal and the overhang split are plate-wide settings; reversal decides per loop (Orca decides
  per island).
- Extra perimeters on overhangs is a simplified version of PrusaSlicer's: it fills the whole
  unsupported part of the infill area (up to 20 mm from the support), also where a bridge could be
  anchored on both sides.

### One wall on top surfaces

**Only one wall on top surfaces** (`only_one_wall_top`): where a layer is not covered by the next
one (a top surface), only the outer wall is printed and the space of the inner walls goes to the top
infill; the inner walls only go around the covered part. Exposed areas narrower than
**One wall threshold** (`min_width_top_surface`, default 3 × inner wall line width) keep all walls.

### Fuzzy skin

**Fuzzy skin** (`fuzzy_skin`) resamples the wall with points about **Fuzzy skin point distance**
(`fuzzy_skin_point_distance`) apart and moves each of them sideways by a random amount up to
**Fuzzy skin thickness** (`fuzzy_skin_thickness`) in both directions – a matte, textured surface.
`external` – outer walls of outer contours, `all` – also around holes, `allwalls` – every wall.
The first layer is left smooth. The random numbers come from a fixed seed (layer, loop, island), so
the same model always gives the same G-code.

## Infill

![Sparse infill patterns](images/infill-patterns.png)

| Setting | Key | Notes |
|---|---|---|
| Infill density | `sparse_infill_density` | 10–20 % for decorative parts, 30–50 % for functional parts. |
| Infill pattern | `sparse_infill_pattern` | See the table below. Default `grid`. |
| Infill direction | `infill_direction` | Angle of infill lines to the X axis (default 45°). |
| Infill line width | `infill_line_width` | Sparse and solid infill. |

| Pattern | Description |
|---|---|
| `lines` / `rectilinear` | Parallel lines alternating direction by layer. Fastest, weakest across the lines. Both names give the same pattern. |
| `grid` | Two crossing directions in every layer. Fast and strong. |
| `cubic` | Three directions shifting with height – in space, cubes standing on a corner. Similar strength in all directions without lines crossing in one layer. |
| `gyroid` | A wavy minimal surface. Isotropic, good for loads from any side and for flexible filaments. |
| `honeycomb` | Hexagons. Very stiff, slower. |
| `lightning` | Only where it supports top surfaces: branching trees that are pruned downwards at 45° towards the walls. The least material and time – for decorative models. |
| `concentric` | Loops parallel to the walls. |

Straight infill lines are printed **monotonically** (each line starts only after its neighbour in
the previous row, from the corner row onwards) and neighbouring lines are joined into zig-zags along
the boundary where the connector stays inside the area; curved patterns go to the nearest end.

## Top and bottom surfaces

| Setting | Key | Notes |
|---|---|---|
| Top / Bottom shell layers | `top_shell_layers`, `bottom_shell_layers` | Number of solid layers under the top and at the bottom. |
| Top / Bottom surface pattern | `top_surface_pattern`, `bottom_surface_pattern` | `monotonic`, `monotonic_lines`, `rectilinear` or `concentric`. |
| Top surface line width | `top_surface_line_width` | |

The interior of each layer is classified as **sparse infill** (it is also inside the model
`top_shell_layers` above and `bottom_shell_layers` below), **top surface** (exposed from above),
**bridge** (no support from below) or **internal solid infill**. Visible surfaces – top surfaces and
the bottom on the bed – also get a loop along their edge for a clean border.

Surface patterns:

- `monotonic` – straight lines joined into a zigzag along the edge, printed row by row in one
  direction (no seams between bands, even surface sheen);
- `monotonic_lines` – the same row-by-row order, but every line is a separate extrusion with a short
  travel between lines (no connectors at the edge);
- `rectilinear` – a zigzag printed in nearest-end order (fewer travels, less uniform look);
- `concentric` – loops following the outline.

### Bridges

Areas without anything underneath (outside the first layer) are printed as **bridges**:

- The direction is chosen automatically (in 15° steps) so that the most line ends rest on the
  material of the layer below – the lines span the gap.
- Bridge lines are anchored about 2 mm into the supported area on each side.
- **Bridges** speed (`bridge_speed`), **Bridge flow ratio** (`bridge_flow`; slightly below 1 gives
  thinner lines that sag less) and **Overhang and bridge fan speed** (`overhang_fan_speed`).

### Ironing

After a top surface is printed, the nozzle passes over it again with dense lines and very little
flow to smooth it (feature *Ironing*).

| Setting | Key | Notes |
|---|---|---|
| Ironing | `ironing_type` | `none`, `top` (all top surfaces), `topmost` (only surfaces with nothing above them), `all` (all solid surfaces). |
| Ironing flow | `ironing_flow` | % of normal flow, 10–20 %. Too little leaves grooves, too much leaves blobs. |
| Ironing line spacing | `ironing_spacing` | Typically 0.1 mm. |
| Ironing (speed) | `ironing_speed` | |

### Spiral vase

**Spiral vase** (`spiral_mode`): after the bottom layers (`bottom_shell_layers`) only one outer wall
is printed and the nozzle rises continuously during each revolution – one spiral without a seam,
retractions or layer jumps. There is no infill and no top. The model needs a single outline at every
height (vases, pots, lampshades).

## Dimensional accuracy

| Setting | Key | What it does |
|---|---|---|
| Elephant foot compensation | `elephant_foot_compensation` | Shrinks the outline of the first layer by this amount to cancel the squished first layer. |
| XY contour compensation | `xy_contour_compensation` | Offsets outer contours per side; negative shrinks the object. Holes are not changed. |
| XY hole compensation | `xy_hole_compensation` | Enlarges vertical holes per side (holes usually come out small). |
| Horizontal hole sag compensation | `horizontal_hole_compensation` | Raises ceilings over empty space (upper halves of holes parallel to the bed, bridges) by this height, rounded to whole layers. |
| Shrinkage (XY) / (Z) | `filament_shrink`, `filament_shrinkage_compensation_z` | Filament settings. 99.5 % means the print comes out 0.5 % small; the model is scaled by 100 / shrinkage. |

All of these can be measured and set by the [calibration wizards](calibration.md#measurement-wizards).

## Travel moves

| Setting | Key | What it does |
|---|---|---|
| Retract only when leaving the island | `reduce_infill_retraction` | Travel moves that stay inside the model outline are made without retraction or z-hop; any string stays inside. On typical prints most retractions disappear. |
| Avoid crossing walls | `reduce_crossing_wall` | A travel that would cross an outer wall goes around inside the model, along the shortest path past concave corners (A* search). Detours longer than about 3× the straight line become a normal travel with retraction. |

The area allowed for travel ends at the centreline of the outer wall, so the nozzle never moves over
the outer surface. Travel to other objects and to supports always retracts. Retraction itself is set
per extruder in the printer preset (`retraction_length`, `retraction_speed`, `deretraction_speed`,
`z_hop`, `retract_before_travel`, `retract_on_layer_change`) and can be overridden by a filament.

## Skirt and brim

| Setting | Key | Notes |
|---|---|---|
| Skirt loops / Skirt distance | `skirt_loops`, `skirt_distance` | Outline around all models that primes the nozzle. 0 loops = no skirt. |
| Brim / Brim width | `brim_type`, `brim_width` | `none`, `outer`, `inner` (inside holes), `both`. |

## Speeds, flow and cooling

- Speeds per feature: `outer_wall_speed`, `inner_wall_speed`, `sparse_infill_speed`,
  `solid_infill_speed`, `top_surface_speed`, `bridge_speed`, `gap_fill_speed`, `support_speed`,
  `support_interface_speed`, `ironing_speed`, `initial_layer_speed`, `travel_speed`.
- **Max volumetric speed** (`filament_max_volumetric_speed`) caps the speed of every line so the
  hotend is never asked for more mm³/s than it can melt.
- Accelerations: `default_acceleration` (0 = do not emit `M204`), `outer_wall_acceleration`,
  `travel_acceleration`, `initial_layer_acceleration`.
- Cooling (filament): `fan_min_speed`, `fan_max_speed`, `overhang_fan_speed`,
  `disable_fan_first_layers`; layers shorter than **Slow down if layer time below**
  (`slow_down_layer_time`) are slowed down (not below `slow_down_min_speed`) and get the maximum fan.

## Limitations

- **Print sequence** `by_object` (`print_sequence`) is not supported yet; objects are always printed
  layer by layer (the slicer reports it as an unsupported feature).
- **Wipe while retracting** (`wipe`) and **Binary G-code** (`binary_gcode`) are not implemented yet.
- Unknown pattern or wall-order values fall back to `grid` / `inner_outer` with a warning.
- Scarf seam, overhang reversal and the overhang speed split use the plate settings; per-object and
  height-range values of these keys are ignored.
