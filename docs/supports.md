# Supports

[← README](../README.md)

![Normal and tree supports under a mushroom-shaped model, building up layer by layer](images/supports.gif)

Enable **Generate support** (`enable_support`) on the process *Support* tab and choose the
**Support type** (`support_type`):

- **normal** – vertical supports under overhangs: a dense interface directly under the model and a
  sparse base below it.
- **tree** – branches that start under the overhang, merge into trunks while going down, avoid the
  model and end on the bed (or on the model). They use less material and are easier to remove.

## How overhangs are detected

A part of a layer counts as an overhang when it sticks out beyond the layer below by more than
`layer height / tan(threshold)`. **Overhang threshold** (`support_threshold_angle`) is measured from
the horizontal like PrusaSlicer's `support_material_threshold`: surfaces sloping less than the
threshold above the horizontal get support (60° supports more than 45°). With 0° the threshold
comes from the line overlap instead, as in OrcaSlicer: a wall is supported where it rests on the
layer below by less than **Threshold overlap** (`support_threshold_overlap`, 50 %) of the outer wall
line width. Tree supports use 30° instead of 0°, like OrcaSlicer.

> **Changed behaviour of 0°.** In earlier Plyline versions an overhang threshold of 0° meant "no
> automatic supports, only painted enforcers". It now means the OrcaSlicer / PrusaSlicer automatic
> detection described above. Presets saved by older versions cannot be told apart, so a slice with
> supports on and a 0° threshold shows a warning. To get supports only under painted enforcers,
> turn **Generate support** off – enforcers still work then. Cura's support angle of 90° ("no
> overhang support") is imported as supports off.

The detected overhangs are then filtered (OrcaSlicer `SupportMaterial.cpp` semantics):

- **Enforce support for first layers** (`enforce_support_layers`) – the bottom N layers get support
  under everything that sticks out, regardless of the angle.
- **Don't support bridges** (`bridge_no_support`) – an overhang that hangs between at least two
  supported places on the layer below is printed as a bridge; only the parts sticking out beyond the
  convex hull of those supports keep their support.
- **Max bridge length** (`max_bridge_length`, OrcaSlicer `remove_bridges_from_contacts`, called from
  `TreeSupport::detect_overhangs`) – tree supports only, as in OrcaSlicer: bridges whose span
  between the supports is shorter than this get no support; longer bridges stay fully supported. The
  span is measured along the bridge (smallest enclosing rectangle; OrcaSlicer uses the axis-aligned
  bounding box, which shortens diagonal bridges). 0 (Plyline default) supports all bridges and
  leaves `bridge_no_support` in charge; OrcaSlicer imports write OrcaSlicer's default 10 mm when the
  profile does not set it. Normal supports use only `bridge_no_support`.
- **Ignore small overhangs** (`support_remove_small_overhang`, on) – overhangs that touch each other
  across layers are grouped; a group that is nowhere wider than two line widths (its largest
  inscribed circle, measured after OrcaSlicer's dilate-by-one-line / erode-by-one-line step) gets no
  support, unless it starts in the air (a "sharp tail") or reaches more than 3 mm beyond the layer
  below (a cantilever). OrcaSlicer compares the axis-aligned bounding box instead, which keeps long
  diagonal slivers; the inscribed width drops them in any direction.
- **Tree: critical regions only** (`support_critical_regions_only`, tree supports) – only sharp tails
  and cantilevers are supported.
- **Normal support expansion** (`support_expansion`) – grows the overhang area (staying inside the
  model's outline) or shrinks it.

## Painted enforcers and blockers

With the **Paint** tool in the *Prepare* view (brush icon, key **P** – see
[Using the app](getting-started.md#painting-seams-and-supports)) you can paint directly on the
model:

- **Support enforcer** – every part of a layer inside the painted area that sticks out beyond the
  layer below gets support, regardless of **Overhang threshold**. Enforcers also work with
  **Generate support** off: then *only* the painted places get support (automatic overhang detection
  stays off), using the remaining support settings (type, gaps, interface…).
- **Support blocker** – overhangs inside the painted area are dropped, so no support is generated
  under it (useful for small overhangs that print fine on their own).

For each layer the slicer takes the part of every painted triangle that lies within the layer's
thickness, projects it onto the bed and widens it by half a support line; enforcers add that area to
the layer's overhangs, blockers subtract it. The brush splits mesh triangles crossed by its edge into
smaller pieces, and the slicer uses exactly those painted pieces, so the painted area follows the
brush stroke even on a coarse mesh.

Paint is saved in the 3MF project in the PrusaSlicer (`slic3rpe:custom_supports`) and
OrcaSlicer / Bambu Studio (`paint_supports`) triangle attributes, and is read back from projects of
those programs. Split triangles are stored as the same triangle splitting trees those programs use,
so partially painted triangles keep their exact shape in both directions.

## Normal supports

1. The support area grows downward from each overhang, starting **Top Z distance** below the model.
2. It continues down to the bed – or to the model, stopping **Bottom Z distance** above it.
3. It always keeps **Support/object XY distance** from the model's walls (**First layer XY
   distance**, `support_object_first_layer_gap`, on the first layer).
4. The **Interface layers** directly under the overhang are dense; below them a sparse base. A
   support standing on the model gets **Bottom interface layers** (`support_interface_bottom_layers`,
   -1 = as many as at the top) spaced by `support_bottom_interface_spacing`.
5. **Support style** (`support_style`): **grid** (the default for normal supports, as in OrcaSlicer
   and PrusaSlicer) rounds the area out to blocks of a regular grid turned by `support_angle` – one
   block per base line spacing – so the support is boxy, stable and quick to slice; **snug** follows
   the overhang outline.
6. On the bed the first support layer is a dense flange with an outline: density
   `raft_first_layer_density` (90 %), lines perpendicular to the base, grown by
   `raft_first_layer_expansion` (2 mm, in small steps so it never crosses the model) – OrcaSlicer
   does the same when there is no raft.

### Patterns

- **Base pattern** (`support_base_pattern`): `rectilinear` (lines along `support_angle`),
  `rectilinear-grid` (turned by 90° every layer), `honeycomb`, `lightning`, `hollow` (only walls). `default` =
  rectilinear for normal supports, hollow for tree supports (rectilinear for tree_hybrid). `lightning`
  (as OrcaSlicer's `TreeSupport`) works only for tree supports in the tree_slim / tree_strong /
  tree_hybrid styles: the support base gets its wall and lightning trees inside, grown from the
  parts of each layer not covered by the base one layer up (inset by two support line widths),
  density from `support_base_pattern_spacing` (doubled), 45° angles; other supports use rectilinear.
- **Support wall loops** (`tree_support_wall_count`, 0–2): walls around the support body. 0 = auto:
  tree branches get one wall, two in trunks larger than π·2.5² mm² (as OrcaSlicer); normal supports
  none (one with the hollow pattern).
- **Interface pattern** (`support_interface_pattern`): `rectilinear` (perpendicular to the base;
  for the snug style turned by −45° like OrcaSlicer), `rectilinear_interlaced` (±45° every layer),
  `grid`, `concentric`; `auto` = concentric with a zero top Z distance, rectilinear otherwise.
- **Interface loop** (`support_interface_loop_pattern`) – a loop along the outline of the top
  interface layer.
- **Iron support interface** (`support_ironing`, `support_ironing_pattern`, `support_ironing_flow`,
  `support_ironing_spacing`) – irons the top interface layer at the end of the support block; the
  interface is then printed solid. The lines show as *Ironing* in the preview and use the interface
  filament.
- **Avoid interface filament for base** (`support_interface_not_for_body`, on) – when the support
  base has no filament of its own, it is printed with another filament of the layer, not the
  interface one.

## Tree supports

Tips are placed under the overhang (after the interface layers) on a grid with spacing
**Tree: tip distance** plus points along the overhang edge. Each tip then descends layer by layer:

- it moves towards its nearest neighbour, at most `layer height × tan(branch angle)` per layer, and
  nearby branches merge into a thicker trunk;
- it is pushed away from the model walls by the XY distance plus its own radius;
- when it hits a top surface of the model it ends there (with *Only from build plate* the whole
  branch is removed instead);
- its diameter grows downwards according to **Tree: diameter growth angle**, up to **Tree: max
  branch diameter**.

An interface is generated only under wide overhangs (wider than about 2 mm); narrow ones and gentle
slopes are carried by the branch tips alone. Branches are hollow by default (walls only, see
*Patterns* above).

Tree styles (`support_style`):

- **tree_organic** (the `default` for tree supports, as in OrcaSlicer) – uses the organic keys:
  `tree_support_branch_angle_organic` as the maximum angle, `tree_support_angle_slow` as the angle at
  which branches move towards each other, `tree_support_branch_diameter_organic` (trunks up to five
  times that). The tip density scales `tree_support_branch_distance` by
  √(line width · 100 / `tree_support_top_rate` × `tree_support_branch_distance_organic` / 1.5),
  i.e. like OrcaSlicer's tip grid relative to its defaults. OrcaSlicer places tips on a much denser
  grid and merges them through influence areas; Plyline's simpler branch model starts from the
  sparser grid instead.
- **tree_slim** – the classic keys (`tree_support_branch_angle`, `tree_support_branch_distance`,
  `tree_support_branch_diameter`).
- **tree_strong** – branches attract each other from half the distance, so fewer merge and more
  trunks reach the bed.
- **tree_hybrid** – overhangs larger than 10 × 10 mm (OrcaSlicer's threshold) get normal supports,
  the rest branches.

On the bed, the first support layer (flange and tree brims) is cut back where it would overlap
the object's brim. (OrcaSlicer only keeps the support away from the object and its brim gap, and
cuts the brim around the support instead.)

Trunks standing on the bed get a brim: **Tree: automatic brim width** (`tree_support_auto_brim`, on)
sizes it from the branch height (2–12 mm from the trunk axis, OrcaSlicer's formula); otherwise
`tree_support_brim_width`. No tree brim is printed on a raft.

## Raft

**Raft layers** (`raft_layers`, process *Adhesion* tab) prints a base under the models and their
supports, following OrcaSlicer (`Slicing.cpp`, `SupportCommon.cpp`):

- The lower half of the layers (rounded down) is the **base** – sparse lines with the support base
  spacing and pattern, support filament, shown as *Support*. The upper half is the **interface** –
  dense lines with the support interface spacing, interface filament, shown as *Support interface*;
  each interface layer is turned by 90° (±45° around the interface direction).
- The first raft layer has the first-layer height, line width and temperature and is denser
  (`raft_first_layer_density`) and wider (`raft_first_layer_expansion`), with an outline. The other
  raft layers are `max(layer height, ¾ × nozzle diameter)` thick.
- The raft covers, as in OrcaSlicer's `generate_raft_base`: the object's first layer grown by
  `raft_expansion` (1.5 mm) together with the interface of supports standing on the raft, all grown
  by another 0.5 mm when there is more than one raft layer, plus the support base columns as they
  are.
- The model starts **Raft contact Z distance** (`raft_contact_distance`, 0.1 mm) above the raft – 0
  when the support interface has no gap (top Z distance 0, e.g. a soluble interface). Its first layer
  has the normal layer height and is printed like any other layer (no elephant-foot compensation, no
  first-layer speed or width).
- Supports stand on the raft; the prime tower and the skirt include it. No brim is printed with a
  raft (as in OrcaSlicer) – a slice with both shows a warning.
- The raft is plate-wide: `raft_layers` set on a single object is ignored, with a warning.
- When the raft, the first support layer (flange, tree brims) or the brim reach beyond the bed, the
  slice shows a warning with their extent (rectangular and round beds).

Cura's raft (`adhesion_type = raft`) is imported as `1 + raft_interface_layers +
raft_surface_layers` layers, with `raft_airgap` → contact distance and `raft_margin` → expansion.

## Settings

| Setting | Key | Default | Notes |
|---|---|---|---|
| Generate support | `enable_support` | off | |
| Support type | `support_type` | `normal` | `normal` or `tree` |
| Overhang threshold | `support_threshold_angle` | 45° | From horizontal (0° = by line overlap, see above). |
| Threshold overlap | `support_threshold_overlap` | 50 % | Used with a 0° threshold. |
| Support style | `support_style` | `default` | `grid`, `snug`, `tree_slim`, `tree_strong`, `tree_hybrid`, `tree_organic`. |
| Base pattern | `support_base_pattern` | `default` | See *Patterns*. |
| Pattern angle | `support_angle` | 0° | Direction of the base lines (interface perpendicular). |
| Interface pattern | `support_interface_pattern` | `auto` | See *Patterns*. |
| Bottom interface layers | `support_interface_bottom_layers` | 0 | -1 = as the top. |
| Bottom interface spacing | `support_bottom_interface_spacing` | 0.5 mm | |
| First layer XY distance | `support_object_first_layer_gap` | 0.2 mm | |
| Don't support bridges | `bridge_no_support` | off | |
| Max bridge length | `max_bridge_length` | 0 mm | Tree supports; 0 = support all bridges |
| Ignore small overhangs | `support_remove_small_overhang` | on | |
| Enforce support for first layers | `enforce_support_layers` | 0 | |
| Normal support expansion | `support_expansion` | 0 mm | |
| Support wall loops | `tree_support_wall_count` | 0 (auto) | |
| First layer density / expansion | `raft_first_layer_density`, `raft_first_layer_expansion` | 90 %, 2 mm | First support (or raft) layer on the bed. |
| Only from build plate | `support_on_build_plate_only` | off | No supports standing on the model. |
| Top Z distance | `support_top_z_distance` | `=layer_height` | Gap between the support top and the model; larger = easier removal, rougher underside. |
| Bottom Z distance | `support_bottom_z_distance` | `=support_top_z_distance` | Gap between the model and a support standing on it. |
| Support/object XY distance | `support_object_xy_distance` | 0.35 mm | |
| Interface layers | `support_interface_layers` | 2 | Dense layers right under the model. |
| Interface spacing | `support_interface_spacing` | 0.5 mm | Smaller = smoother surface under the overhang. |
| Base pattern spacing | `support_base_pattern_spacing` | 2.5 mm | Larger = less material, weaker support. |
| Support line width | `support_line_width` | `=line_width` | |
| Tree: branch angle | `tree_support_branch_angle` | 40° | Max tilt of branches from vertical. |
| Tree: tip distance | `tree_support_branch_distance` | 5 mm | Spacing of branch tips under an overhang. |
| Tree: tip diameter | `tree_support_tip_diameter` | 0.8 mm | Smaller tips leave smaller marks. |
| Tree: max branch diameter | `tree_support_branch_diameter` | 5 mm | |
| Tree: diameter growth angle | `tree_support_branch_diameter_angle` | 5° | How quickly branches thicken downwards. |
| Tree: critical regions only | `support_critical_regions_only` | off | |
| Tree (organic) keys | `tree_support_branch_angle_organic`, `tree_support_angle_slow`, `tree_support_branch_diameter_organic`, `tree_support_branch_distance_organic`, `tree_support_top_rate` | 40°, 25°, 2 mm, 1 mm, 30 % | Used by the organic style. |
| Tree brim | `tree_support_auto_brim`, `tree_support_brim_width` | on, 3 mm | |
| Raft | `raft_layers`, `raft_contact_distance`, `raft_expansion` | 0, 0.1 mm, 1.5 mm | See *Raft*. |

OrcaSlicer's `independent_support_layer_height` is not used: supports are always printed on the
object layers.

Related: **Support** and **Support interface** speeds (`support_speed`, `support_interface_speed`)
and, for multi-material printers, **Support filament** / **Support interface filament**
(`support_filament`, `support_interface_filament`) – e.g. a soluble or "releasing" filament for the
interface (see [Multi-material printing](multi-material.md)).

### Soluble supports

With a soluble filament (`filament_soluble`) either as the **interface only** or as the **whole
support**, the interface touches the model without a gap and is printed solid – the top Z distance
and the interface spacing are ignored, as in OrcaSlicer. A whole soluble support also has no bottom
Z distance. See [Soluble supports](multi-material.md#soluble-supports).

## Tips

- Supports are a plate-wide setting; to support only one object (or only one spot), leave
  supports off and paint an enforcer there.
- Use a top Z distance equal to the layer height for easy removal; reduce it (or add interface
  layers) when the underside surface matters.
- Tree supports work best for organic shapes and models with few, localised overhangs; normal
  supports for large flat overhangs.
- In the preview, supports are cyan (*Support*) and dark blue (*Support interface*).
