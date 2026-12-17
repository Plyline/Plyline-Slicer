# Supports

[← README](../README.md)

![Normal and tree supports under a mushroom-shaped model, building up layer by layer](images/supports.gif)

Enable **Generate support** (`enable_support`) on the process *Support* tab and choose the
**Support type** (`support_type`):

- **normal** – vertical supports under overhangs: a dense interface directly under the model and a
  sparse zig-zag base below it.
- **tree** – branches that start under the overhang, merge into trunks while going down, avoid the
  model and end on the bed (or on the model). They use less material and are easier to remove.

## How overhangs are detected

A part of a layer counts as an overhang when it sticks out beyond the layer below by more than
`layer height / tan(threshold)`. **Overhang threshold** (`support_threshold_angle`) is measured from
the horizontal like PrusaSlicer's `support_material_threshold`: surfaces sloping less than the
threshold above the horizontal get support (60° supports more than 45°; 0° = no automatic support,
only painted enforcers).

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
3. It always keeps **Support/object XY distance** from the model's walls.
4. The **Interface layers** directly under the overhang are dense; below them a sparse base.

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
slopes are carried by the branch tips alone. Branches are printed as an outline plus lines.

## Settings

| Setting | Key | Default | Notes |
|---|---|---|---|
| Generate support | `enable_support` | off | |
| Support type | `support_type` | `normal` | `normal` or `tree` |
| Overhang threshold | `support_threshold_angle` | 45° | From horizontal (0° = only painted enforcers). |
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
