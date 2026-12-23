# Slicing

[← README](../README.md)

This page describes what the slicing engine (`crates/slicer`) does with a model and which settings
control it. Settings are referred to by their **English label** and their **key** (the name used in
presets, formulas, `--set` on the command line and the G-code footer).

![Feature types on the first layer, a middle layer and the top layer, drawn in print order](images/feature-types.gif)

<sub>The toolpath of three layers drawn in print order (the circle is the nozzle): walls first, then
the infill.</sub>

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
| Precise Z height | `precise_z_height` | Off by default. The difference between the plate height (the tallest object) and the top of the last layer is spread over the last five layers (within the min/max layer height), so the print ends exactly at that height (OrcaSlicer `adjust_layer_series_to_align_object_height`). Layers are shared by all objects, so lower objects are not aligned. Skipped with a warning with adaptive or manual layer heights, when a height range changes the layer height of the top layers, with fewer than six layers, or when the min/max layer height cannot absorb the difference. |
| Slicing mode | `slicing_mode` | `regular` (nested shells are joined), `even_odd` (every other nested outline is a hole – models made of overlapping shells), `close_holes` (all holes filled). |
| Slice gap closing radius | `slice_closing_radius` | Cross-sections are grown by this radius with rounded corners and shrunk back with sharp ones (default 0.049 mm, as in OrcaSlicer's `closing_ex`), closing cracks of slightly broken meshes without cutting off sharp corners. 0 = off. |

### Adaptive layer height

![Fixed vs adaptive layer height on a dome](images/adaptive-layers.gif)

With **Adaptive layer height** (`adaptive_layer_height`) the thickness of each layer follows the
slope of the model's surface: steep walls get thick layers (faster), gentle slopes, domes and
roundings get thin layers (no visible steps). The algorithm limits the "stair-step" deviation of the
surface, looks ahead so that a layer does not overshoot a feature above it and smooths the
transitions between layer heights.

- The range comes from the printer's `min_layer_height` / `max_layer_height`.
- **Adaptive layer quality** (`adaptive_layer_quality`, 0–100 %): 0 % – fastest (layers up to the
  maximum, slopes hardly get thinner), 100 % – smoothest (never thicker than `layer_height`,
  thinnest on slopes). At 50 % the allowed stair step is 0.7 × `layer_height` (e.g. 0.17 mm for
  0.24 mm layers, so a 45° slope gets ~0.24 mm layers); up to 80 % the layers on vertical walls go
  up to `max_layer_height`.
- Small details do not thin the whole plate: at each height a slope counts only if it makes up at
  least 10 % of the outline of that object's cross-section, so a small chamfer, fillet or embossed text next to
  large walls is printed with the thick layers of the rest of the model.
- The height profile is smoothed (Gaussian, a radius of about five layers), so the layers thin out
  gradually before a slope; on the slope itself they stay at most 10 % above what it needs.
- It applies to the whole plate. A `layer_height` set in an object's height range and a manual
  layer height profile (below) take precedence.
- In the [preview](preview.md) choose the *Layer height* colour mode to see the result.

### Optimize horizontal holes

In advanced mode, enable **Process → Quality → Layers → Optimize horizontal holes**
(`horizontal_hole_layers`, off by default). Plyline detects circular openings on flat vertical
faces, even after rotation on the bed. It uses thinner layers near both arcs to shorten the
flat sections and reduce the overhang of the last wall before the bridge. Openings on curved
faces or with irregular rims may go undetected.

The target is 0.08 mm or the printer's minimum layer height, whichever is higher. At a base
height of 0.24 mm, the rest of the model keeps its original layers. If the printer cannot
use thinner layers, the schedule stays unchanged. All objects printed together share the
extra layers, so print time can increase. Check **Layer height** in Preview.

The option works independently of **Adaptive layer height**. It preserves the raft, first
object layer, manual profiles and height ranges, and is inactive in spiral vase mode.
With **Horizontal hole sag compensation** enabled, thin layers extend to the raised roof.
Plyline spreads the correction over the upper arc so the opening narrows progressively
up to the bridge. Flat bridges elsewhere keep their usual compensation.
Use the [horizontal holes test](calibration.md#horizontal-holes) to measure any remaining sag.

### Variable layer height (manual)

Like the *Variable layer height* tool of PrusaSlicer and OrcaSlicer, an object can carry its own
**layer height profile**: the layer height drawn along the object's height. In the **Prepare** tab
select one object and click **Variable layer height** in the object panel. A side panel opens next
to the 3D view (the view stays usable) and the object is coloured by layer height – blue thin,
green medium, orange thick:

- The **chart** shows the layer height (horizontal axis, from `min_layer_height` to
  `max_layer_height` – the object's own values if it changes them, otherwise the plate's; the dashed
  line is the plate's `layer_height`) against Z (vertical axis, aligned with the object's height).
  The shaded strip at the bottom is the plate's first layer.
- **Brush**: hold the **left** mouse button over the chart for thicker layers, the **right** button
  or **Shift** for thinner ones; move the mouse up and down while holding. The mouse wheel (or the
  *Brush* slider) changes the brush radius in mm; the change fades out towards the edge of the brush.
  A click that changes nothing does not create a profile.
- **Adaptive** computes the automatic profile from the slope of the surface of this object only
  (same algorithm as *Adaptive layer height*); the slider next to it sets its quality (higher =
  thinner layers). If the object or its profile changes while it is being computed, the result is
  discarded.
- **Smooth** blurs the profile with a Gaussian filter of the given radius (only when the object
  has a profile). With **keep minimum** the
  smoothing never makes a layer thicker, so thin areas with details stay thin.
- **Reset** removes the profile (the object uses `layer_height` again). **Ctrl+Z / Ctrl+Y** (or the
  arrows in the panel) undo and redo edits while the panel is open (not while typing in a field, in
  an open dialog or while drawing). Scaling the object clears this history.
- The panel shows the resulting number of layers and the number with a uniform layer height.

How the profile is used when slicing:

- The profile is a list of points (Z from the bottom of the object, layer height); the height between
  points is interpolated linearly, like PrusaSlicer's `layer_height_profile`. It is evaluated in the
  middle of each layer.
- **Precedence**: the first layer always has `initial_layer_height`; within the object's height the
  profile wins over a `layer_height` of a height range, over *Adaptive layer height* and over
  `layer_height`. The result is always clamped to `min_layer_height` / `max_layer_height` of the
  object (its own changes over the plate settings), never below 0.011 mm.
- Layers are shared by the whole plate, so at the heights of an object with a profile the other
  objects are printed with the same layers. If several objects have a profile, the thinnest layer
  wins at each height.
- Scaling the object stretches the profile to the new height. Rotating it about X or Y removes the
  profile (the object's bottom and top change); rotating about Z keeps it.
- The profile is saved in the project and in the 3MF as
  `Metadata/Slic3r_PE_layer_heights_profile.txt` (PrusaSlicer) and `Metadata/layer_heights_profile.txt`
  (OrcaSlicer / Bambu Studio), so the profile made in those programs is loaded with their 3MF files
  and theirs read ours. In both files `object_id=` is the 1-based model object number: in
  PrusaSlicer's files the order of `<object>` resources with a mesh (further instances are
  component-only objects pointing at the first one), in Orca's files the order of first appearance in
  `<build>`. For files that do not follow PrusaSlicer's numbering the resource id is tried, then the
  object's ordinal. Profiles are cleaned up (sorted, invalid points dropped) when loading and saving.

## Walls

| Setting | Key | Notes |
|---|---|---|
| Wall loops | `wall_loops` | Number of perimeters. 2–4 is typical. |
| Wall order | `wall_sequence` | `inner_outer`, `outer_inner` or `inner_outer_inner`. |
| Wall generator | `wall_generator` | `arachne` (default, variable width) or `classic` – see below. |
| Outer / inner wall line width | `outer_wall_line_width`, `inner_wall_line_width` | Formulas default to `=line_width`. |
| Default line width | `line_width` | Default `=nozzle_diameter[0] * 1.125`. |
| Infill/wall overlap | `infill_wall_overlap` | How far the infill reaches into the inner wall (% of the line width). |

Wall order:

- **inner_outer** – from the inside out: better surface, the outer wall rests on its neighbour on overhangs.
- **outer_inner** – outer wall first: more accurate outer dimensions.
- **inner_outer_inner** – the walls from the third inwards first, then the outer wall, then the
  second one. The outer wall is supported and is not pushed outward by its neighbour (needs 3+ walls).

**Inner walls first where the outer wall overhangs** (`overhang_inner_walls_first`, on by default):
on an island whose outer wall hangs over the air on this layer (at least one line width of its centre
line outside the layer below – e.g. the ceiling of an engraved letter), the walls are printed
inside-out even with `outer_inner` or `inner_outer_inner`, so the hanging outer line can lean on the
inner ones. Other islands and layers keep `wall_sequence`.

### Wall generator: Arachne and classic

![Classic and Arachne walls on the tip of a tapering wedge](images/arachne-vs-classic.png)

> **Default changed:** Arachne is now the default wall generator. Presets that don't set
> `wall_generator` (built-in, saved and imported ones alike) print thin and tapering parts
> differently than before – fewer gap-fill lines, different wall widths and filament use. Set
> `wall_generator = classic` to keep the previous output.

**Arachne** (`wall_generator = arachne`, the default – as in Cura, PrusaSlicer 2.5+ and OrcaSlicer)
lays out the walls of each island from its skeleton instead of offsetting the outline by a fixed
width. The island is triangulated (constrained Delaunay), the centres of the triangles give the
skeleton nodes with the local thickness, and a *beading strategy* decides how many walls fit at
each point and how wide each one is:

- up to the nominal wall count the walls keep their nominal widths (`outer_wall_line_width`,
  `inner_wall_line_width`); the remainder is spread over the innermost
  `wall_distribution_count` walls,
- thinner parts get fewer, wider or narrower walls – one centre line below about two
  `min_bead_width`, never thinner than `min_feature_size` (thinner parts are dropped;
  `min_feature_size = 0` uses half the line spacing instead, so slivers are not printed),
- where the bead count changes (a part getting thicker) the walls blend over
  `wall_transition_length`; small thickness changes within `wall_transition_filter_deviation`
  do not change the count, and corners sharper than `wall_transition_angle` get a wall that ends in
  the corner,
- the walls become closed loops (constant or variable width) and open lines (odd counts, wall
  ends). A variable-width loop stays one loop through seam placement, scarf seam, overhang
  reversal and fuzzy skin, and is then printed as consecutive constant-width segments with
  matching flow.

Islands in which every wall fits at its nominal width (most of an ordinary print) are printed with
the classic walls – exactly the same G-code in both modes. Only islands with thin or tapering parts
go through the skeleton, which keeps the cost low.

**Classic** (`wall_generator = classic`) offsets the outline by constant-width walls; parts that
don't fit are printed with the thin-wall centre line and gap fill described in the next section.

| Setting | Key | Default | Notes |
|---|---|---|---|
| Wall transitioning threshold angle | `wall_transition_angle` | 10° | Corners sharper than this get an odd/even transition. |
| Wall transitioning filter margin | `wall_transition_filter_deviation` | 25 % | Of the nozzle diameter; hysteresis of the wall count. |
| Wall transition length | `wall_transition_length` | 100 % | Of the nozzle diameter. |
| Wall distribution count | `wall_distribution_count` | 1 | Walls (from the middle) that absorb the width difference. |
| Minimum wall width | `min_bead_width` | 85 % | Of the nozzle diameter. |
| First layer minimum wall width | `initial_layer_min_bead_width` | 85 % | As above, first layer. |
| Minimum feature size | `min_feature_size` | 25 % | Of the nozzle diameter; thinner parts are not printed. |
| Minimum wall length | `min_length_factor` | 0.5 | Open (unclosed) wall lines shorter than this many line spacings are dropped after the wall pieces are stitched, as in OrcaSlicer's `WallToolPaths::removeSmallLines`; the first layer always uses 0.5 and the longest line of an island is kept. |

Comparison (Creality K1, generic PLA, 0.20 mm, 2 walls; *walls* = wall generation time of the
whole model, release build):

| Model | Generator | Walls | Gap fill | Filament | Print time |
|---|---|---|---|---|---|
| Battery holder (423 layers, mostly thick walls) | classic | 7.0 ms | 0.2 mm | 15.33 m | 2 h 53 m |
| | arachne | 12.6 ms | 0 mm | 15.33 m | 2 h 53 m |
| Grille of 30 fins 0.3–1.75 mm | classic | 494 ms | 404 mm | 15.07 m | 2 h 29 m |
| | arachne | 163 ms | 0 mm | 13.69 m | 2 h 7 m |
| Eight tapering blades | classic | 59 ms | 68.6 mm | 6.18 m | 1 h 27 m |
| | arachne | 78 ms | 7.9 mm | 6.08 m | 1 h 16 m |
| Wheel with 0.35–1.0 mm spokes | classic | 67 ms | 69.2 mm | 1.61 m | 20 m |
| | arachne | 55 ms | 0 mm | 1.57 m | 19 m |

Arachne's material use is closer to the real volume of thin parts: classic gap fill overlaps the
walls around it (on a 0.2 → 1.2 mm wedge classic lays down 107 % of the cross-section, Arachne 95 %
– the tip below `min_feature_size` is left out).

Limitations: Arachne is not used for brick layers, spiral vase, layers with
`only_one_wall_top` exposed tops, or islands whose outline can't be triangulated. Every island's
Arachne result is also checked – a line leaving the island (by more than half the outer wall
width), a non-finite or implausible width, or an island that would lose its walls while keeping
its interior – and such islands fall back to classic walls. On very spiky outlines (deep notches
meeting in a thin neck) an Arachne wall may still cut a notch corner by up to that tolerance.
PrusaSlicer `min_bead_width`/`min_feature_size`/`wall_transition_length`/
`wall_transition_filter_deviation` values given in mm (instead of %) are not imported.

### Thin walls and gap fill (variable-width lines)

![Thin walls and gap fill on a tapering wedge](images/thin-walls.png)

With the classic wall generator (and for the gaps Arachne leaves inside the walls), the following
applies. Regular walls have a constant width, so a part that is not a multiple of the line width leaves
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

![Cross-section of regular walls and brick layers](images/brick-layers.gif)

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

**Painted seams.** With the **Paint** tool in *Seam* mode you can mark where the seam should be
(e.g. a sharp edge at the back). On every layer the slicer intersects the painted triangles (or the
painted pieces of triangles split by the brush) with the layer plane; the outer wall then starts at
the point of its loop closest to a painted spot (within 1 mm), choosing among painted spots the one nearest to where the selected `seam_position` would put
it. Layers that do not cross the painted area use `seam_position` as usual. Seam *blockers* (read
from PrusaSlicer / OrcaSlicer projects) move the seam off the blocked area. Seam paint is saved in
3MF as `slic3rpe:custom_seam` / `paint_seam`.

**Seams avoid overhangs.** A wall seam never starts on a stretch that hangs in the air: when the
point chosen by `seam_position` lies outside the layer below (shrunk by a quarter of the outer wall
width), the seam moves to the nearest supported part of the same loop – a corner inside it, or a
point 2 mm into the supported piece (inserted as a new vertex). Loops that hang completely keep the
usual seam; painted seam enforcers take precedence.

### Seam gap, staggered seams and approach moves

| Setting | Key | What it does |
|---|---|---|
| Seam gap | `seam_gap` | Every wall loop ends this far before its seam – mm or % of the nozzle diameter (default `10%`, as in OrcaSlicer), so the end does not pile up on the start. With the scarf joint the end of the overlap is shortened. The gap is cut after the overhang split, so overhang detection still treats the wall as a closed loop. Not applied to skirt, brim or concentric infill. Imports: PrusaSlicer `seam_gap_distance` (missing in older versions = their fixed 15 %), Cura = 0. |
| Staggered inner seams | `staggered_inner_seams` | The seam of each inner wall moves forward along the loop by its distance from the outer wall (at least one line width) – seams of neighbouring walls zigzag instead of lining up (OrcaSlicer `SeamPlacer`). |
| Approach the outer wall from inside | `wipe_before_external_loop` | With at least two walls: the travel to the outer wall ends inside, at a point one nozzle diameter back along the loop turned inwards by a third of the corner angle; the filament is de-retracted there and the nozzle moves to the seam without extruding (OrcaSlicer `GCode::extrude_loop`). |
| Move inwards after the outer wall | `wipe_on_loops` | With at least two walls: after the outer wall a short non-extruding move goes inwards (20 % of the nozzle diameter along the loop, turned inwards by a third of the corner angle – OrcaSlicer `wipe_on_loops`). |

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

**Conditional scarf joint** (`seam_slope_conditional`) keeps the normal seam on loops where it hides
well anyway: a loop with a corner sharper than **Conditional scarf: angle threshold**
(`scarf_angle_threshold`, 155°; measured with arms one line width long, like OrcaSlicer's
`ExtrusionLoop::is_smooth`) or whose seam point lies more than **Conditional scarf: overhang
threshold** (`scarf_overhang_threshold`, % of the line width) outside the layer below. **Scarf joint
speed** (`scarf_joint_speed`, mm/s or % of the wall speed; never faster than the wall) and **Scarf
joint flow ratio** (`scarf_joint_flow_ratio`) apply to the ramp and to the overlapping pass.

### Overhangs

| Setting | Key | What it does |
|---|---|---|
| Detect overhang walls | `detect_overhang_wall` | On by default. Off: walls are never split by overhang – no overhang speeds and no extra perimeters on overhangs. |
| Slow down for overhangs | `enable_overhang_speed` | On by default (as in Orca). Every wall is split by how much of its line hangs beyond the layer below. |
| Overhang speed 10–25% … 75–100% | `overhang_1_4_speed` … `overhang_4_4_speed` | Speed of each degree; 0 = no change. A wall completely in the air uses `bridge_speed`. |
| Reverse on even layers | `overhang_reverse`, `overhang_reverse_threshold` | Wall loops sticking out beyond the layer below by more than the threshold (% of the line width; 0 = all walls) are printed in the opposite direction on even layers. |
| Reverse only internal walls | `overhang_reverse_internal_only` | Only inner wall loops are reversed; the outer wall keeps its direction (OrcaSlicer). |
| Extra perimeters on overhangs | `extra_perimeters_on_overhangs` | The part of the infill area that hangs in the air is printed with wall lines parallel to the edge of the supported part, from that edge outwards, instead of bridge infill. |
| Make overhangs printable | `make_overhang_printable`, `make_overhang_printable_angle`, `make_overhang_printable_hole_size` | Changes the model: under every overhang flatter than the angle (from vertical) a cone of material is added, narrowing downwards by `layer height × tan(angle)` per layer. Holes smaller than the hole area stay open; larger holes in the layer above get filled. |
| Print short overhangs as bridges | `short_overhang_bridge`, `short_overhang_bridge_max_length` | On by default (5 mm). Short wall and single-line (thin wall, gap fill) stretches hanging in the air are printed like a bridge, single lines from their supported end – see below. |
| Slow down for curled perimeters | `slowdown_for_curled_perimeters` | On by default. Slows walls over spots where the overhang edge of the layer below probably curled up and lifts the nozzle for travel moves over them – see below. |
| Teardrop ceilings for small cavities | `ceiling_teardrop`, `ceiling_teardrop_max_depth` | Off by default (changes the model). Small ceilings get a 45° roof – see below. |

The overhang degree is measured per segment against the outline of the layer below: 10–25%,
25–50%, 50–75%, 75–100% of the line width outside it, or fully in the air. The split pieces keep
their own speed in the G-code and in the [preview](preview.md) coloured by speed. Notes and
simplifications:

- Single lines – thin walls (open variable-width centre lines, classic or Arachne) – are classified
  like walls and get the overhang speeds; gap fill only with *print short overhangs as bridges* on
  (bridge-like printing, overhang speeds and curling, see below). A line made of several
  constant-width pieces is classified as one line.
- With fuzzy skin the support outline is grown by the fuzzy thickness, so the jitter is not seen as
  an overhang.
- Overhang walls keep the normal wall flow. Walls completely in the air get the overhang fan
  (`overhang_fan_speed`, like Orca's default `overhang_fan_threshold` of 95%); short overhangs
  printed as bridges get bridge flow, speed and fan.
- Reversal decides per loop (Orca decides per island).
- The overhang split and speeds, reversal and the scarf joint seam can differ per object and per
  height range ([object modifiers](getting-started.md#object-modifiers-and-height-ranges)); a wall
  completely in the air uses that object's `bridge_speed`.
- Extra perimeters on overhangs is a simplified version of PrusaSlicer's: it fills the whole
  unsupported part of the infill area (up to 20 mm from the support), also where a bridge could be
  anchored on both sides.

#### Short overhangs as bridges

The ceiling of a small cavity in a vertical wall – an engraved letter on a calibration cube, a
narrow slot, a small window – is a 1–5 mm stretch of wall printed over the air. Printed as a normal
overhanging wall, the line sags, its ends curl up, and the nozzle catches the curled edges on the
next layer. With **Print short overhangs as bridges** (`short_overhang_bridge`) every run of wall
pieces whose centre line hangs in the air (more than half of the line width beyond the layer below,
with at least one piece 75–100% in the air) that is at most `short_overhang_bridge_max_length` long
and anchored on a supported part of the same wall on both sides **or on one side** (an open line
ending in the air) is printed with bridge parameters: `bridge_flow`, `bridge_speed` (that object's
value with object overrides), the bridge acceleration and the overhang fan. Outer and inner walls
are treated the same; a loop's run may cross the seam. A wall hanging completely (nothing to anchor
on) and longer overhangs keep the normal overhang speeds.

Single lines get the same treatment: thin walls (open lines of the classic or Arachne generator,
also the open variable-width lines of Arachne walls) and gap fill – e.g. the narrow strokes of an
engraved letter near its ceiling or small stubs supported on one side only. A single line whose one
end lies over the layer below and whose other end is at least 0.5 mm out in the air is always
printed **from the supported end towards the free end** (laid like a cantilever from its anchor,
never started in the air); the path ordering keeps that direction instead of starting at the nearer
end. Its hanging stretch up to `short_overhang_bridge_max_length` becomes bridge-like (bridge flow,
speed, acceleration and overhang fan). Wipe never goes back over a hanging piece (it stops at the
start of the overhang), and the curling estimate below includes these lines.

#### Slow down for curled perimeters

A simplified version of PrusaSlicer's curling estimator (Orca: *slow down for curled perimeters*):
on each layer, runs of hanging wall and single-line pieces (as above; a loop's run may cross the
seam) with at least one piece 75–100% in the air and longer than two line widths are assumed to
curl up along their length and at their ends (the setting of the layer where the edge curls
applies). On the next
layer, walls within one line width of such a run are split at its edge and the pieces over it are
printed at `overhang_4_4_speed`, or at half of the normal speed of that wall type when it is 0 (never
faster than the speed already chosen). Travel moves (from the end of the previous path, through the
detour points) that cross a curled spot for more than 0.2 mm retract even inside the island and
lift the nozzle according to the Z-hop settings (`z_hop`, its type and *only lift above / below*
limits); with Z-hop off they only retract. Only the layer directly above is affected; travel moves
are not re-routed around curled spots.

#### Teardrop ceilings

**Teardrop ceilings for small cavities** (`ceiling_teardrop`) changes the model like *make overhangs
printable*, but only under small ceilings of notches: going down from each layer, a cavity is a
notch in the outline of the layer below (outside its outer contour – never a hole) covered by the
layer above. It is reshaped when it is narrower than `ceiling_teardrop_max_depth` (no circle of
that diameter fits in it), no point of it lies deeper than that limit from the open side (the edge
of the layer above), it is at most 15 mm long and at least half of its rim borders the layer below.
The layer below then gets the notch filled except for one layer height from the open side (a 45°
roof); each layer further down the roof moves one layer height deeper, so it ends after the notch
depth. The ceiling of a shallow engraved letter becomes a 45° roof that each layer builds on the
previous one. Enclosed holes (also blind holes from the bed and voids), channels through the part
longer than the limit, large ceilings, bridges, ledges sticking out and parts hanging in the air
stay as they are.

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
The first layer is left smooth unless **Fuzzy skin on the first layer** (`fuzzy_skin_first_layer`)
is on. The random numbers come from a fixed seed (layer, loop, island), so the same model always
gives the same G-code.

**Fuzzy skin noise type** (`fuzzy_skin_noise_type`, OrcaSlicer `FuzzySkin.cpp`): `classic` – the
random offsets above; `perlin`, `billow`, `ridgedmulti` and `voronoi` – coherent noise (a port of
libnoise) sampled at the point's X, Y and layer Z, so neighbouring points and layers form bumps,
ridges or cells instead of grain. **Fuzzy skin feature size** (`fuzzy_skin_scale`, mm; frequency =
1 / size), **noise octaves** (`fuzzy_skin_octaves`) and **noise persistence**
(`fuzzy_skin_persistence`) shape the coherent noise. Unlike libnoise, the octaves are normalised by the sum of their
amplitudes and the noise is clamped to [-1, 1], so a point never moves further than the thickness
(and in the width modes the line is at most thickness + the OrcaSlicer minimum wider). OrcaSlicer's
`ripple` type is not available.
With the Arachne wall generator, **Fuzzy skin generator mode** (`fuzzy_skin_mode`) can also vary the
line width instead of the position (`extrusion`) or do both (`combined`), as in OrcaSlicer; the
classic generator always moves the points (`displacement`).

### Wall direction, count and order options

| Setting | Key | What it does |
|---|---|---|
| Wall direction | `wall_direction` | `ccw` (default): outlines counter-clockwise, holes clockwise; `cw`: the other way round. OrcaSlicer's `auto` imports as `ccw`. |
| Only one wall on the first layer | `only_one_wall_first_layer` | One wall on the first layer, the rest is solid infill (needs at least one bottom layer). |
| Alternate extra wall | `alternate_extra_wall` | One more wall on every odd layer when sparse infill is used (not in spiral vase mode) – walls interlock with the infill. |
| Precise outer wall | `precise_outer_wall` | With `wall_sequence` = `inner_outer`: the first inner wall is placed half an outer plus half an inner *line width* (not spacing) from the outer wall, so it does not push the outer wall outwards (OrcaSlicer `PerimeterGenerator`). Classic walls only – with Arachne it is ignored with a warning. |
| Infill before walls | `is_infill_first` | Sparse and solid infill of each island is printed before its walls (PrusaSlicer `infill_first`); ironing stays last. With different filaments for walls and infill the order applies within each filament; the filament order decides across tool changes (as in OrcaSlicer). |
| Spiral vase: starting / finishing flow ratio | `spiral_starting_flow_ratio`, `spiral_finishing_flow_ratio` | See [Spiral vase](#spiral-vase). |

## Infill

![Sparse infill patterns, layer by layer](images/infill-patterns.gif)

<sub>Each panel steps through the sparse infill of the same block one layer at a time, with the layer
below dimmed: lines alternate direction, grid crosses on every layer, gyroid and cubic shift with
height, honeycomb stacks into vertical cells.
[Still image](images/infill-patterns.png).</sub>

| Setting | Key | Notes |
|---|---|---|
| Infill density | `sparse_infill_density` | 10–20 % for decorative parts, 30–50 % for functional parts. |
| Infill pattern | `sparse_infill_pattern` | See the table below. Default `grid`. |
| Infill direction | `infill_direction` | Angle of infill lines to the X axis (default 45°). |
| Sparse infill rotation template | `sparse_infill_rotate_template` | Angles of consecutive layers instead of `infill_direction`, repeated: `0,90`, `0,45,90,135`; `+15` / `-15` is relative to the previous layer, `25%` = 90°. OrcaSlicer's full metalanguage (`#` repeats, `*` multipliers, sinusoidal/rounding suffixes) is not supported – such a template is ignored with a warning. |
| Extra solid infill layers | `extra_solid_infills` | Sparse infill of these layers becomes solid: `N` – every N-th layer, `N#K` – K layers at the end of every N, `5,10,20` – these layers (from 1). |
| Infill line width | `infill_line_width` | Sparse and solid infill. |

| Pattern | Description |
|---|---|
| `lines` / `rectilinear` | Parallel lines alternating direction by layer. Fastest, weakest across the lines. Both names give the same pattern. |
| `grid` | Two crossing directions in every layer. Fast and strong. |
| `cubic` | Three directions shifting with height – in space, cubes standing on a corner. Similar strength in all directions without lines crossing in one layer. |
| `gyroid` | A wavy minimal surface. Isotropic, good for loads from any side and for flexible filaments. |
| `honeycomb` | Hexagons. Very stiff, slower. |
| `concentric` | Loops parallel to the walls. |
| `zigzag` | Lines joined into a zigzag; the direction alternates every layer, so layers two apart stack exactly. |
| `crosszag` | Zigzag whose lines move by `infill_shift_step` every two layers (opposite directions on even and odd layers), so the layers interlock. |
| `lockedzag` | A crosszag "skin" in a band `skin_infill_depth` wide along the walls and a sparser zigzag "skeleton" (turned by 90°) inside, reaching `infill_lock_depth` into the skin. Each part has its own density and line width (`skin_infill_density`, `skeleton_infill_density`, `skin_infill_line_width`, `skeleton_infill_line_width`). |
| `lateral-lattice` | Two families of lines perpendicular to `infill_direction`, moving sideways with height by tan(`lateral_lattice_angle_1/2`) per mm: seen from the side, a lattice of inclined walls. |
| `lateral-honeycomb` | A honeycomb seen from the side: one or two families of lines perpendicular to `infill_direction`, cell walls inclined at `infill_overhang_angle` (60° = regular hexagons). |
| `lightning` | Branching trees that support only the top surfaces (OrcaSlicer / Cura lightning): grown from the overhangs of each layer downwards, shrinking by `lightning_overhang_angle`, pruned by `lightning_prune_angle` and straightened by `lightning_straightening_angle` (per layer, from the actual layer thickness). The least material; no strength. As in OrcaSlicer one tree set is generated per object from the first lightning settings (object or height range) and clipped to the areas that use the pattern; gradual infill and different densities of height ranges do not change the trees. The supporting radius is at least 1 mm (densities above about 45% behave like 45% with 0.45 mm lines). Cura's lightning density is doubled on import (Cura's supporting radius is half the line distance). |

Pattern options (OrcaSlicer):

| Setting | Key | Default | Notes |
|---|---|---|---|
| Fill multiline | `fill_multiline` | 1 | 1–10 parallel lines for each infill line, at the same density (groups spaced `n` times wider). Straight patterns repeat each line beside itself; curved ones (gyroid, honeycomb, lightning) get rings around each line, as OrcaSlicer's `multiline_fill`. zigzag, crosszag and lockedzag print single lines, as in OrcaSlicer. |
| Align directions to model | `align_infill_direction_to_model` | off | Infill, solid infill (when set), fixed bridge and fixed ironing directions (and absolute angles of the rotation templates) rotate with the object's rotation around Z on the plate (yaw of the placement, rounded to 0.01°; mirroring and tilting handled). Objects without own settings rotated by the same angle are still sliced together. Applied by the app to plate objects; the CLI slices meshes without a placement and ignores it. |
| Symmetric infill Y axis | `symmetric_infill_y_axis` | off | zigzag / crosszag: the pattern is mirrored about the Y axis through the centre of each object's bounding box (as OrcaSlicer). |
| Infill shift step | `infill_shift_step` | 0.4 mm | crosszag / lockedzag shift per two layers. |

### Infill anchors

The ends of sparse infill lines lie on the boundary of the infill area, next to the inner wall. As
in OrcaSlicer / PrusaSlicer (`Fill::connect_infill`), the `grid`, `cubic`, `gyroid` and `honeycomb`
patterns tie these ends to the wall with **anchors** – pieces of extrusion running along the
boundary:

| Setting | Key | Default | Notes |
|---|---|---|---|
| Sparse infill anchor length | `infill_anchor` | `400%` | Longest open anchor at one line end: mm (`2`) or % of the infill line spacing, as in OrcaSlicer's code (`infill_line_width` − layer height·(1 − π/4) at the nominal layer height; `400%` ≈ 1.59 mm for 0.45 mm lines and 0.24 mm layers). `0` = no open anchors. Never longer than `infill_anchor_max`. |
| Maximum infill anchor length | `infill_anchor_max` | `20` | Neighbouring ends are joined along the boundary if that segment is shorter than this (mm or % of the line spacing). `0` = lines are neither joined nor anchored; `1000` or more = the old long connectors (below). |

All line directions of a layer are handled together. The boundary gaps between neighbouring line
ends are taken from the shortest: a gap shorter than `infill_anchor_max` joins the two lines into
one path (never closing a loop); a longer one gets an anchor of up to `infill_anchor` from each side
instead. An end left without a free neighbour gets an anchor towards the longer free side of the
boundary. A join or anchor never runs over another infill line (closer than 0.8 line width) – it
stops before it. The anchored paths are then printed in nearest-end order; gaps between them are
travels.

**Anchors vs. long connectors.** Before anchors, every pair of neighbouring lines of one direction
was connected along the boundary up to two line spacings (at most 15 mm) away; this is still used
with `infill_anchor_max` ≥ 1000 (each direction as its own zigzag, a straight connector when it stays
close to the wall, a connector that would pass the end of another line is not used). Those
connectors double up a narrow band next to the inner wall: on a 15 % grid they were about a quarter
of the whole sparse infill path. The short anchors keep each line end bonded to the wall – the
part that carries load from the infill into the walls – with roughly half of that extra material and
time (on the test part: 43.5 m → 20.6 m of boundary extrusion (OrcaSlicer: 20.9 m), −1 m filament, −4 min, fewer travels). The
long connectors only add a little stiffness to the outer edge of the infill; for parts loaded
through the walls the anchors are enough, `0` is the cheapest and weakest choice.

The `lines` pattern ignores the anchor lengths, as in OrcaSlicer and PrusaSlicer
(`fill_surface_by_lines`): neighbouring lines are connected along the boundary in a zigzag, except
with `infill_anchor_max` = 0 (no connections). `concentric` has no line ends. Internal solid infill
lines are joined by edge connectors of up to three line widths regardless of these settings.

Imports: OrcaSlicer and PrusaSlicer use the same keys and value format (`400%`, `20`; PrusaSlicer's
defaults are `600%` / `50`). Cura's *Connect Infill Lines* (`zig_zaggify_infill`), when set in a
profile, maps to `infill_anchor_max` = `1000` (on: lines joined along the wall without a limit) or
`0` (off: lines end at the wall).

### Infill strength options

| Setting | Key | Default | Notes |
|---|---|---|---|
| Solid infill threshold area | `solid_infill_threshold_area` | 15 mm² | Sparse regions smaller than this (per layer) become solid infill – thin pillars, pins and ribs come out solid. 0 = off. Imported from OrcaSlicer `minimum_sparse_infill_area` and PrusaSlicer `solid_infill_below_area`. |
| Gradual infill steps | `gradual_infill_steps` | 0 (off) | Cura-style gradual infill: the full `sparse_infill_density` is used only within one step below top surfaces; every step further down the density halves, this many times (0–5). |
| Gradual infill step height | `gradual_infill_step_height` | 1.5 mm | Height of one density step. |
| Combine infill | `infill_combination` | off | Sparse infill printed every N layers with lines N layers tall (OrcaSlicer `infill_combination`, PrusaSlicer `infill_every_layers`). |
| Combined infill max layer height | `infill_combination_max_layer_height` | nozzle diameter | As many layers are combined as fit in this height; never more than the nozzle diameter. 0 = nozzle diameter. OrcaSlicer percentages are converted from the nozzle diameter. |

**Gradual infill.** For every point of the sparse area the slicer looks up how far the sparse
infill continues above it. Within `gradual_infill_step_height` of its end (the bottom of a top
shell) the full density is used, one step lower half of it, and so on down to
`density / 2^steps`. Line patterns stay anchored to the bed origin, so the sparser lines continue the
denser ones. Strips of a sparser step narrower than about two lines are merged into the denser step.

**Combined infill.** Layers (from the second one) are grouped while their total height stays
within the limit; the part of the sparse area that is sparse in *all* layers of a group is printed
once, on the top layer of the group, with path height equal to the group height (the G-code extrudes
the matching volume). The rest of each layer's sparse area is printed normally. With 0.2 mm layers
and a 0.4 mm nozzle the default limit (0.4 mm) prints the infill every second layer with 0.4 mm
tall lines; with 0.1 mm layers every fourth. Combined lines are made slightly wider than `infill_line_width` (by (H − h)·(1 − π/4), e.g. 0.45 → 0.49 mm for two 0.2 mm layers) so that they carry as much material as the separate layers would. Line direction alternates per group instead of per layer.

## Top and bottom surfaces

| Setting | Key | Notes |
|---|---|---|
| Top / Bottom shell layers | `top_shell_layers`, `bottom_shell_layers` | Number of solid layers under the top and at the bottom. |
| Top / Bottom shell thickness | `top_shell_thickness`, `bottom_shell_thickness` | Minimum shell thickness in mm (0 = off, default). When the shell layers are thinner than this – thin or adaptive layers – more solid layers are added (as in OrcaSlicer; this also applies when the number of shell layers is 0). |
| Top / Bottom surface pattern | `top_surface_pattern`, `bottom_surface_pattern` | `monotonic`, `monotonic_lines`, `rectilinear` or `concentric`. |
| Top surface line width | `top_surface_line_width` | |
| Ensure vertical shell thickness | `ensure_vertical_shell_thickness` | On by default. See below. |
| Internal solid infill pattern | `internal_solid_infill_pattern` | Pattern of solid infill inside the model; default `monotonic`. |
| Solid infill direction | `solid_infill_direction` | Angle of solid lines (default 45°), rotated by 90° every other layer. A preset that does not set it (older Plyline presets, PrusaSlicer and Cura imports) uses `infill_direction`, as before; OrcaSlicer imports always write it. |
| Solid infill rotation template | `solid_infill_rotate_template` | As the sparse template, for solid layers (top, bottom, internal solid, bridge fallback); a template means no 90° alternation. |
| Top/bottom infill-wall overlap | `top_bottom_infill_wall_overlap` | Overlap of the top surface and of the bottom on the bed with the inner wall (default 25 %, as in OrcaSlicer); other solid infill uses `infill_wall_overlap`. |
| Top / Bottom surface density | `top_surface_density`, `bottom_surface_density` | Spacing of top / first-layer lines; below 100 % the lines are spaced apart. |
| Detect narrow internal solid infill | `detect_narrow_internal_solid_infill` | On by default; off prints narrow solid regions with ordinary zigzag lines (see below). |
| Filter out tiny gaps | `filter_out_gap_fill` | Gap fill lines shorter than this (mm) are dropped. |

The interior of each layer is classified as **sparse infill** (it is also inside the model
`top_shell_layers` above and `bottom_shell_layers` below), **top surface** (exposed from above),
**bridge** (no support from below) or **internal solid infill**. Visible surfaces – top surfaces and
the bottom on the bed – also get a loop along their edge for a clean border.

**Vertical shells** (`ensure_vertical_shell_thickness`). On slopes and steps the walls of
neighbouring layers no longer stack on top of each other, so the shell measured across the slope is
thinner than `wall_loops` lines. With the option on, sparse infill must also lie inside the *infill
area* (inside the walls) of every layer within the shell range, so the interior next to such walls
becomes solid. As in PrusaSlicer, bands narrower than about 2/3 of an infill line (nearly vertical
walls, rounding, first-layer line width, elephant-foot compensation) and tiny fragments are
ignored – the walls already cover them – and sparse strips narrower than 1.2 lines join the solid
band. With the option off only the interior directly under top surfaces /
above bottom surfaces of the neighbouring layers is solid (PrusaSlicer-style horizontal shells).
Imported values: OrcaSlicer `none` → off, `ensure_critical_only` / `ensure_moderate` / `ensure_all` →
on; PrusaSlicer `disabled` → off, `partial` / `enabled` → on.

At the base of a post or rib, vertical shells also close narrow pockets surrounded by solid
infill when the pocket cannot fit one nominal sparse line spacing after the edge inset.
This rule skips 0% infill and pockets wider than 6 mm.

On the last top layer of a base, Plyline starts the outer perimeter of a raised feature one
layer early. The closed outline replaces a strip of solid infill directly under the next wall.
The lower layers of the base keep their continuous fill. This requires vertical shells, 100%
top density and the same filament for the outer wall, solid infill and top surface. Plyline
skips the outline if any part would cross a bridge, sparse infill or a wall of the base.

Surface patterns:

- `monotonic` – straight lines joined into a zigzag along the edge, printed row by row in one
  direction (no seams between bands, even surface sheen);
- `monotonic_lines` – the same row-by-row order, but every line is a separate extrusion with a short
  travel between lines (no connectors at the edge);
- `rectilinear` – a zigzag printed in nearest-end order (fewer travels, less uniform look);
- `concentric` – loops following the outline.

**Narrow internal solid infill** – internal solid regions narrower than 6 mm everywhere (bands along
sloped walls, small pillars) are printed like OrcaSlicer's narrow solid infill: loops following the
region every line spacing, and a variable-width line along the middle where less than two lines
are left, instead of short zigzag lines across the strip. Slivers narrower than 0.4 of a line are
skipped.

### Bridges

Areas without anything underneath (outside the first layer) are printed as **external bridges**
(*Bridge infill*):

- **Direction** – chosen automatically: candidate directions every 10° plus the directions
  perpendicular to the longest edges of the unsupported area are tried, and the one where the
  largest share of line length is anchored on **both** ends wins; among similarly anchored
  directions the one with the shortest lines (straight across the gap) is used. A bridge between
  two pillars therefore runs pillar to pillar, perpendicular to the gap. **Bridge direction**
  (`bridge_angle`, 0 = automatic) forces a fixed direction.
- **Anchoring** – the bridge area is extended by **Bridge anchor length** (`bridge_anchor`, 2 mm)
  into the supported area on each side; the anchor takes precedence over sparse infill there, so the
  lines rest on the pillar or wall over their full anchor length.
- **Small holes** – every unsupported area at least one line wide is bridged, so a small hole
  covered by a layer gets bridge lines anchored around it; only slivers narrower than a line are
  ignored.
- **Density** – **Bridge density** (`bridge_density`, 100 %) spaces the lines apart when lower.
- **Speed, flow, fan** – **Bridges** speed (`bridge_speed`), **Bridge flow ratio** (`bridge_flow`;
  slightly below 1 gives thinner lines that sag less) and **Overhang and bridge fan speed**
  (`overhang_fan_speed`, applied while bridge lines are printed).

The first solid layer printed over sparse infill (under top shells) is an **internal bridge**
(*Internal bridge infill*, `;TYPE:Internal bridge infill`): its lines run across the infill lines
of the layer below (perpendicular to `lines` infill, diagonal to the other patterns – of the two
diagonals the one giving clearly fewer – at least 15 % – longer lines, so the direction does not
flip between similar layers) and it has its
own **Internal bridge density** (`internal_bridge_density`), **Internal bridges** speed
(`internal_bridge_speed`, default 1.5 × `bridge_speed`) and **Internal bridge flow ratio**
(`internal_bridge_flow`); it uses the regular layer fan. With 0 % infill there is nothing below the
solid layer, so it is printed as an external bridge anchored on the walls instead. Only areas
wider than three lines (and larger than a few square lines) become internal bridges, like
OrcaSlicer's filter of small internal bridges: the narrow strip by which a sloped top shell moves
inward every layer rests on the solid infill beside it and is printed as ordinary solid infill.

**Thick bridges** (`thick_bridges`, off) and **Thick internal bridges** (`thick_internal_bridges`,
on, as in OrcaSlicer; PrusaSlicer imports take both from its `thick_bridges`, Cura imports turn
internal ones off) print bridge lines as round strands one nozzle diameter wide and high, spaced
diameter + 0.05 mm (OrcaSlicer `BRIDGE_EXTRA_SPACING`). **Internal bridge direction**
(`internal_bridge_angle`, 0 = automatic) forces the direction of internal bridges. **Don't filter
out small internal bridges** (`dont_filter_internal_bridges`): `disabled` (default) – the filter
above; `limited` – areas wider than 1.5 lines and larger than four square lines; `nofilter` – every
area wider than a line.

**Extra bridge layers** (`enable_extra_bridge_layer`, OrcaSlicer `PrintObject::detect_surfaces_type`
and `bridge_over_infill`): `external_bridge_only` – the interior of the layer above an external
bridge is printed as a bridge too, where it is wider than the wall band (outer + inner walls) and
not next to a top surface; `internal_bridge_only` – the solid or sparse infill above an internal
bridge becomes a second internal bridge, printed across the first one (its direction + 90°, as in
OrcaSlicer); `apply_to_all` – both. Only one extra layer is added. The second external bridge gets
its direction like any bridge (OrcaSlicer also re-classifies it as a plain bottom bridge without a
fixed rotation).

**Bridge counterbore holes** (`counterbore_hole_bridging`, OrcaSlicer `process_no_bridge`, from
SuperSlicer): on the first layer above a counterbore (a wide recess below a smaller hole) the walls
are generated only around the supported part, and the area over the recess is filled (and printed
as a bridge). `partiallybridge` leaves the hole open (no wall around it on that layer);
`sacrificiallayer` closes the hole for one layer (only convex recesses) – drill it out after
printing. Unlike OrcaSlicer, Plyline applies this only when a hole wall of the island actually hangs
in the air, and only to the unsupported area connected to such a hole, so flanges and other
overhangs of the same part keep their walls.

### Ironing

After a top surface is printed, the nozzle passes over it again with dense lines and very little
flow to smooth it (feature *Ironing*).

| Setting | Key | Notes |
|---|---|---|
| Ironing | `ironing_type` | `none`, `top` (all top surfaces), `topmost` (only surfaces with nothing above them), `all` (all solid surfaces). |
| Ironing flow | `ironing_flow` | % of normal flow, 10–20 %. Too little leaves grooves, too much leaves blobs. |
| Ironing line spacing | `ironing_spacing` | Typically 0.1 mm. |
| Ironing (speed) | `ironing_speed` | |
| Ironing pattern | `ironing_pattern` | `rectilinear` (lines) or `concentric` (loops along the outline). |
| Ironing angle | `ironing_angle` | Offset from the direction of the top surface lines of the layer (OrcaSlicer `Layer::make_ironing`; OrcaSlicer imports write its default 0 – along the lines). A preset that does not set it irons at 45° to the lines, as Plyline did before and as PrusaSlicer does. |
| Fixed ironing angle | `ironing_angle_fixed` | `ironing_angle` is absolute (to the X axis), the same on every layer. |
| Ironing inset | `ironing_inset` | Extra distance of the ironed area from the edges, on top of half a line. |
| Per-filament overrides | `filament_ironing_flow`, `filament_ironing_spacing`, `filament_ironing_inset`, `filament_ironing_speed` | Filament values (OrcaSlicer; `nil` in an imported profile = -1) replacing the process values for the filament of the top surface. -1 = use the process value. |

### Spiral vase

**Spiral vase** (`spiral_mode`): after the bottom layers (`bottom_shell_layers`) only one outer wall
is printed and the nozzle rises continuously during each revolution – one spiral without a seam,
retractions or layer jumps. There is no infill and no top. The model needs a single outline at every
height (vases, pots, lampshades).

On the first spiral layer the flow rises from **Spiral starting flow ratio**
(`spiral_starting_flow_ratio`, default 0) to 100 % over one revolution, and after the last spiral
layer one flat loop at the top height is added with the flow falling from 100 % to **Spiral
finishing flow ratio** (`spiral_finishing_flow_ratio`) – a smooth start and an even top edge
(OrcaSlicer `SpiralVase` transition layers; OrcaSlicer applies them only with relative E, Plyline
always).

**Smooth spiral** (`spiral_mode_smooth`, OrcaSlicer `SpiralVase::process_layer`): every point of a
spiral layer is moved toward the nearest point of the previous spiral layer – almost onto it at the
start of the revolution, onto its own position at the end – so sloped walls show no step where the
revolution starts. Only points closer than **Max XY smoothing** (`spiral_mode_max_xy_smoothing`, mm
or % of the nozzle diameter, default 200 %) move; moves shorter than twice the resolution are
dropped. The extrusion follows the shifted length.

## Dimensional accuracy

| Setting | Key | What it does |
|---|---|---|
| Elephant foot compensation | `elephant_foot_compensation` | Shrinks the outline of the first layer by this amount to cancel the squished first layer. |
| Elephant foot compensation layers | `elefant_foot_compensation_layers` | Over how many layers: layer *i* is shrunk by `efc − efc / n · i` (as in OrcaSlicer). |
| XY contour compensation | `xy_contour_compensation` | Offsets outer contours per side; negative shrinks the object. Holes are not changed. |
| XY hole compensation | `xy_hole_compensation` | Enlarges vertical holes per side (holes usually come out small). |
| Horizontal hole sag compensation | `horizontal_hole_compensation` | Raises ceilings over empty space (upper halves of holes parallel to the bed, bridges) by this height, rounded to whole layers. |
| Shrinkage (XY) / (Z) | `filament_shrink`, `filament_shrinkage_compensation_z` | Filament settings. 99.5 % means the print comes out 0.5 % small; the model is scaled by 100 / shrinkage. |
| Polyholes | `hole_to_polyhole`, `hole_to_polyhole_threshold`, `hole_to_polyhole_twisted` | Replaces near-circular vertical holes with regular polygons (see below). |

### Polyholes

With **Convert round holes to polyholes** (`hole_to_polyhole`, PrusaSlicer key) every vertical hole
that is a circle within the detection margin (`hole_to_polyhole_threshold`: mm, e.g. `0.01`, or a
percentage of the radius, e.g. `5%`; at least 8 points, no side spanning more than 45°, so hexagonal
nut traps stay as they are) and continues on the next or previous layer with the same centre and
diameter is replaced by a Nophead polyhole: a regular polygon whose **inscribed** circle has the
largest diameter of the hole along its height, with `max(3, round(2·d·0.4/nozzle))` sides. The
printed hole then has the nominal size, because the wall line cannot cut the polygon's corners the
way it cuts the chords of a circle. **Twisted polyholes** (`hole_to_polyhole_twisted`, on by default)
rotate the polygon by half a side on every other layer. The conversion runs after
`xy_hole_compensation`; the polygon is clipped to the island so it never cuts through a thin wall.

All of these can be measured and set by the [calibration wizards](calibration.md#measurement-wizards).

## Travel moves

| Setting | Key | What it does |
|---|---|---|
| Retract only when leaving the island | `reduce_infill_retraction` | Travel moves that stay inside the model outline are made without retraction or z-hop; any string stays inside. On typical prints most retractions disappear. |
| Avoid crossing walls | `reduce_crossing_wall` | A travel that would cross an outer wall goes around inside the model, along the shortest path past concave corners (A* search). Detours longer than about 3× the straight line become a normal travel with retraction. |
| Max detour length | `max_travel_detour_distance`, `max_travel_detour_percent` | A detour longer than the straight travel by more than this many mm, or by more than this percentage of the straight line, is replaced by a straight travel with retraction (and z-hop). 0 = no limit (OrcaSlicer's default); with both set the stricter one applies. OrcaSlicer's `max_travel_detour_distance` (mm or %) and PrusaSlicer's `avoid_crossing_perimeters_max_detour` are imported into these. |

The area allowed for travel ends at the centreline of the outer wall, so the nozzle never moves over
the outer surface. Travel to other objects and to supports always retracts. Retraction itself is set
per extruder in the printer preset (`retraction_length`, `retraction_speed`, `deretraction_speed`,
`z_hop`, `retract_before_travel`, `retract_on_layer_change`) and can be overridden by a filament.
How and where the nozzle lifts (`z_hop_types`, `retract_lift_above/below`, `retract_lift_enforce`)
is described in [G-code → Z-hop](gcode.md#z-hop).

## Skirt and brim

| Setting | Key | Notes |
|---|---|---|
| Skirt loops / Skirt distance | `skirt_loops`, `skirt_distance` | Outline around everything on the bed (models, their brim, supports, raft, prime tower) that primes the nozzle. 0 loops = no skirt. |
| Skirt type | `skirt_type` | `combined` (default, as OrcaSlicer) – one skirt around the convex hull of all of it; `perobject` – loops around each island (close ones merge), which is how earlier Plyline versions always printed the skirt. Presets without this key now get the combined skirt. |
| Skirt height | `skirt_height` | Number of layers with the skirt (1). |
| Skirt minimum extrusion length | `min_skirt_length` | Loops are added until this much filament (mm) is extruded on the first layer. |
| Skirt start point | `skirt_start_angle` | Each loop starts in this direction from the centre of the models (−135° = front left). |
| Draft shield | `draft_shield` | `enabled` – the skirt is printed on every layer up to the top, a wall against drafts. PrusaSlicer's `limited` is imported as `disabled`. |
| Single loop after first layer | `single_loop_draft_shield` | Above the first layer only the innermost skirt loop is printed. |
| Brim / Brim width | `brim_type`, `brim_width` | `none`, `outer`, `inner` (inside holes), `both`, `ears` (only at sharp corners). No brim with a raft. |
| Brim-object gap | `brim_object_gap` | Gap between the model and the first brim loop (PrusaSlicer `brim_separation`). |
| Brim ears | `brim_ears_max_angle`, `brim_ears_detection_length` | Convex corners sharper than the angle (measured over the detection length on both sides) get a round "ear" of brim loops, radius = brim width − gap − one line. |
| Brim follows compensated outline | `brim_use_efc_outline` | Off (default): the brim starts at the real model outline even with elephant-foot compensation; on: at the shrunk first layer. |

The brim belongs to each object, as in OrcaSlicer: objects with their own `brim_type`, `brim_width`,
`brim_object_gap` or ears settings get their own brim, cut where it would run onto another
object or another object's brim. The inner brim also skips islands that lie inside a hole (e.g. a
part standing inside a ring). Skirt, draft shield and raft are plate-wide; values set on an object
are ignored with a warning. A brim, raft or first-layer support reaching beyond the bed is reported
as a warning.

A raft (`raft_layers` and related keys) is described in [Supports → Raft](supports.md#raft).

## Speeds, flow and cooling

- Speeds per feature: `outer_wall_speed`, `inner_wall_speed`, `sparse_infill_speed`,
  `solid_infill_speed`, `top_surface_speed`, `bridge_speed`, `internal_bridge_speed`,
  `gap_fill_speed`, `support_speed`,
  `support_interface_speed`, `ironing_speed`, `initial_layer_speed`, `initial_layer_infill_speed`,
  `skirt_speed`, `small_perimeter_speed`, `travel_speed` – see [G-code → Speeds on the first layer,
  skirt and small perimeters](gcode.md#speeds-on-the-first-layer-skirt-and-small-perimeters).
- **Max volumetric speed** (`filament_max_volumetric_speed`) caps the speed of every line so the
  hotend is never asked for more mm³/s than it can melt. With **Adaptive volumetric speed**
  (`filament_adaptive_volumetric_speed`, Bambu/OrcaSlicer) the cap is also limited by
  `volumetric_speed_coefficients` – six numbers `a b c d e f`, limit = a·h² + b·w² + c·h·w + d·h +
  e·w + f for layer height h and line width w (OrcaSlicer `calc_max_volumetric_speed`; all zeros = no
  limit; a value ≤ 0 keeps the filament limit). OrcaSlicer applies the formula only to features whose
  speed is 0 (automatic); Plyline has no automatic speeds, so it caps every line.
- **Extrusion rate smoothing** (`max_volumetric_extrusion_rate_slope`, mm³/s², 0 = off; a port of
  OrcaSlicer's / PrusaSlicer's `PressureEqualizer`): the volumetric flow may change at most this
  fast. The G-code of each layer is scanned forward and backward and moves at a flow change are split
  into segments of **Smoothing segment length** (`max_volumetric_extrusion_rate_slope_segment_length`,
  0.5–5 mm, default 3) with stepped speeds – a ramp instead of a jump. **Smooth outer walls only**
  (`extrusion_rate_smoothing_external_perimeter_only`) limits it to outer and overhanging walls.
  Bridges, ironing, the wipe tower, scarf seams, spiral layers and custom G-code are never changed,
  and arc fitting is off (with a warning). Differences from OrcaSlicer: smoothing works within a layer (OrcaSlicer
  also ramps across the layer change); PrusaSlicer's separate positive / negative slopes are imported
  as one slope (the positive one) with 5 mm segments. The time estimate and the preview (speed and
  flow colours per segment) follow the smoothed speeds.
- Accelerations: `default_acceleration` (0 = do not emit acceleration commands),
  `outer_wall_acceleration`, `inner_wall_acceleration`, `top_surface_acceleration`,
  `bridge_acceleration`, `sparse_infill_acceleration`, `internal_solid_infill_acceleration`,
  `travel_acceleration`, `initial_layer_acceleration` – see [G-code → Accelerations per
  feature](gcode.md#accelerations-per-feature).
- Jerk per feature: `default_jerk` and `*_jerk` – see [G-code → Jerk per
  feature](gcode.md#jerk-per-feature).
- **Flow ratios** (process, as OrcaSlicer's `extrusion_mm3_per_mm`): `print_flow_ratio` multiplies
  every line except the prime tower (on top of the filament's `filament_flow_ratio` and the object's
  flow), `top_solid_infill_flow_ratio` top surfaces, `bottom_solid_infill_flow_ratio` the bottom
  surface (solid infill of the first layer). With **Set other flow ratios** (`set_other_flow_ratios`)
  also `outer_wall_flow_ratio`, `inner_wall_flow_ratio`, `overhang_flow_ratio` (walls hanging in the
  air, on top of `bridge_flow`), `sparse_infill_flow_ratio`, `internal_solid_infill_flow_ratio`,
  `gap_fill_flow_ratio`, `support_flow_ratio`, `support_interface_flow_ratio` and
  `first_layer_flow_ratio` (every first-layer line except skirt and brim).
- **Line widths**: internal solid infill has its own `internal_solid_infill_line_width` (default:
  `line_width`); sparse infill and bridges use `infill_line_width`.
- **Adaptive pressure advance** (filament, OrcaSlicer keys): with `adaptive_pressure_advance` the
  pressure advance follows each line's volumetric flow (mm³/s, after all slowdowns) and acceleration,
  interpolated from `adaptive_pressure_advance_model` – rows `PA,flow,acceleration` separated by `;`
  or new lines. As in Orca: a monotone cubic (PCHIP) curve flow → PA for every acceleration with at
  least two measurements, then between the accelerations; outside the measurements the nearest value;
  rounded to 0.001. It is recalculated when the line type changes (with
  `adaptive_pressure_advance_overhangs` also when the speed or flow changes within one type) and
  written with the flavor's pressure advance command (`SET_PRESSURE_ADVANCE`, `M900 K`, `M572`).
  `adaptive_pressure_advance_bridges` > 0 is a fixed value for bridges and walls hanging in the air.
  Without enough measurements the fixed `pressure_advance` is used (with a warning); layers whose
  pressure advance comes from a height range or the PA calibration keep that value.
- Cooling (filament): `fan_min_speed`, `fan_max_speed`, `overhang_fan_speed`,
  `disable_fan_first_layers`; layers shorter than **Slow down if layer time below**
  (`slow_down_layer_time`) are slowed down (not below `slow_down_min_speed`) and get the maximum fan.
- **Small area flow compensation** (`small_area_infill_flow_compensation`, OrcaSlicer key) lowers
  the flow of short solid and top-solid infill paths. The multiplier is interpolated linearly from
  `small_area_infill_flow_compensation_model` – `length,factor` pairs separated by `;` or new lines
  (Orca's default model: 0 at 0 mm … 1 at 10 mm) – using the length of the whole extrusion path.

## Print sequence (object by object)

`print_sequence` = `by_layer` (default) prints all objects of the plate layer by layer;
`by_object` prints every object completely before the next one starts (OrcaSlicer "By object",
PrusaSlicer `complete_objects`). The implementation follows OrcaSlicer's `GCode::_do_export` and
`Print::sequential_print_clearance_valid` (OrcaSlicer source, `src/libslic3r/GCode.cpp`,
`Print.cpp`, `PrintConfig.cpp`).

- **Slicing.** Each object is sliced on its own, as if it were alone on the plate: its own layer
  heights, first layer (speed, temperatures, fan, `first_layer_*`), brim, raft and supports. The
  layers are then concatenated in print order. Per-layer features that count from the first layer
  (first-layer speeds, fan delay, "full fan at layer", cooling) restart for every object, like in
  Orca where the layer index of each object starts again.
- **Between objects** the nozzle retracts, writes `;PRINT_NEXT_OBJECT`, moves up to the top of the
  tallest object printed so far plus the Z-hop height (at least 2 mm – Orca adds only the Z-hop),
  travels over the next object's first move (or the centre of its first layer) and goes down to its
  first layer only there. The first-layer bed and nozzle temperatures of the next object are set
  unless `printing_by_object_gcode` sets them itself – without waiting, like Orca, unless the
  temperature rises by more than 5 °C (then `M190`/`M109`; Orca does not wait, which starts the
  first layer on a cooler nozzle or bed). Then `printing_by_object_gcode` is inserted; after any
  non-empty snippet Plyline writes `G90`, lifts to the safe height again and travels back over the
  next object, because the snippet or a macro in it may have moved the head.
- **Safe height for custom G-code.** From the second object on, tool changes, time-lapse G-code and
  the end of the print first lift to that safe height. Their `layer_z` and `toolchange_z` are at least
  the safe height (Orca passes the layer height, so a time-lapse park move to `{layer_z + 0.4}` would
  sweep over a finished object), and afterwards the head travels back at the safe height and goes
  down over the next path. The end G-code starts above the tallest object, also when the last object
  is lower. `max_layer_z` is the highest layer printed so far in every template (as in Orca).
- **Templates.** `layer_num` counts through the whole print (the second object starts at the number
  after the last layer of the first), `layer_z` restarts at the bottom for each object;
  `total_layer_count` is the sum of all objects' layers. `printing_by_object_gcode` gets
  `current_object_idx` (0-based print position of the next object), `layer_num`, `layer_z` and
  `max_layer_z`.
- **Skirt.** `skirt_type` = `combined` – one skirt around all objects, printed with the first
  object (Orca does the same). `perobject` – every object gets its own skirt. A draft shield is
  always per object.
- **Prime tower** is not printed (Orca disables it in this mode); a warning says so.
- **Layer-slider actions** (pause, colour change, filament switch, custom G-code) apply in every
  object that reaches their height, at that object's layer of this height – a pause at 5 mm pauses
  once in each object taller than 5 mm. Pauses, colour changes and custom G-code first lift to the
  safe height above the finished objects (their `layer_z` is at least that height, as for tool
  changes) and go down again over the next path. A warning notes that the actions repeat per object.
  PrusaSlicer and OrcaSlicer ignore slider actions in this mode altogether
  (`ToolOrdering::assign_custom_gcodes` runs only for layer-by-layer printing). A colour change stays
  in effect for the following objects, so their bottom part is printed in the new colour until their
  own change at that height.
- **Progress and time.** `M73`, the time estimate and the layer list cover the whole print in its
  real order. In the preview the layer slider follows the print order: first all layers of the first
  object, then the next object from its first layer (Z goes back down), and the layer card shows the
  object's name.

**Order and collisions.** Objects are printed in the order of the object list (plate order). Before
slicing – and live in the plate view – Plyline runs Orca's checks:

| Setting | Key | Notes |
|---|---|---|
| Extruder clearance radius | `extruder_clearance_radius` | Convex outlines of the objects, grown by their outer brim (with the brim gap) or raft expansion – from each object's own settings – and by the per-object skirt, then by half of this radius minus 0.1 mm, must not overlap. Orca uses the model outline only. When all objects are lower than `nozzle_height`, only the nozzle tip (4 mm) counts. |
| Height to rod | `extruder_clearance_height_to_rod` | A taller object is moved after all objects that the X gantry passes over while it is printed (the Y band of the parts above this height, widened by `extruder_clearance_dist_to_rod`); the list order is kept otherwise and a warning names the moved object. |
| Height to lid | `extruder_clearance_height_to_lid` | An object taller than this must be printed last. Only the last object may reach `max_print_height`. |
| Distance to rod | `extruder_clearance_dist_to_rod` | Horizontal reach of the gantry from the nozzle (Y). As in Orca, the widened range never reaches past the object's own footprint, so this mostly matters for objects whose tall part is narrower than their base. |
| Nozzle height | `nozzle_height` | Height of the nozzle tip below the rest of the head. |

Errors ("… is too close to other objects", "… is too tall …") stop slicing and name the objects.
**Arrange** keeps at least the clearance radius (plus a per-object skirt) between objects when
printing object by object. `print_order` (Orca's object order within a layer: `default`,
`as_obj_list`, `best_of`, `snake`) is imported; only `default` is used when printing layer by layer
(other values give an "unsupported" note), and printing object by object always uses the list order.

## Multi-material regions

Objects with colours painted on them are split into regions per filament on every layer before
walls are generated; each region is then sliced like a separate object part with its filament,
while top / bottom surfaces and shells are detected on the whole object. The region depth
(`mmu_segmented_region_max_width`), interlocking (`mmu_segmented_region_interlocking_depth`) and the
rules at corners, thin parts and painted top / bottom surfaces are described in
[Multi-material printing](multi-material.md#colour-painting). Within a layer the regions are grouped by
filament (the loaded filament first), and every change goes through the prime tower.

## Limitations

- **Print sequence** `by_object`: the horizontal and vertical collision checks follow OrcaSlicer, but
  the per-object skirt width ignores loops added for `min_skirt_length`, supports reaching outside
  the model outline (e.g. tree support bases without a raft) are not part of the footprint, and
  `print_order` other than `default` is not applied when printing layer by layer.
- **Binary G-code** (`binary_gcode`) is written without compression and without MeatPack encoding
  (both optional in the format) – see [G-code](gcode.md#prusa-binary-g-code-bgcode).
- **Colour painting** uses a simplified segmentation: the band of a painted face is bounded by angle
  bisectors at its corners and half the wall thickness, not by a full Voronoi diagram of the outline
  like in PrusaSlicer, so complex concave outlines can split slightly differently.
- Unknown pattern or wall-order values fall back to `grid` / `inner_outer` with a warning.
