# Preview

[← README](../README.md)

After **Slice plate** (Ctrl+R) the app switches to the **Preview** tab, which shows the toolpaths of
the generated G-code in 3D.

![Preview coloured by speed](images/preview-speed.png)

## What is shown

Every extrusion is drawn as a solid bead with its real line width and layer height (rounded cross
section and rounded joints), so single lines and layers are visible. With extrusion rate smoothing
(`max_volumetric_extrusion_rate_slope`) the **speed** and **flow** colours are per segment, so the
speed ramps between lines are visible. Travel moves can be shown with
the **travel moves** checkbox (light blue lines).

Under the legend, **Show** adds markers for the visible layer range:

- **seams** (white dots, drawn slightly in front of the bead so they are not hidden by it) – where every outer wall loop starts, i.e. the seam position chosen by
  `seam_position`, seam painting or the scarf joint seam;
- **retractions** (bright pink dots) – every place the G-code retracts the filament before a travel.

## Layer and toolpath sliders

- The vertical **layer range slider** sets the lowest and highest visible layer – use it to look
  inside the model. **↑ / ↓** move the top layer.
- The horizontal **toolpath slider** under the view plays back the top layer path by path; the
  **Nozzle** marker shows where the nozzle is, with the feature, speed, line width and nozzle
  temperature of the current path. **← / →** step along the paths. The label shows the
  path count and the print time of the layer.

## Pauses, colour changes and custom G-code at a layer

Like PrusaSlicer and OrcaSlicer, the layer slider can insert actions at the start of a layer. Move
the top handle to the layer and click **+** under its height; the menu offers:

- **Print pause** – the printer pauses at this layer (e.g. to insert magnets or nuts), with an
  optional message shown on the display (`M117`). Inserts the printer's **Pause G-code**
  (`pause_gcode`).
- **Change filament colour** – the printer stops for a manual filament swap (`M600`), the print
  continues with the chosen colour. Inserts **Colour change G-code** (`color_change_gcode`). With
  several filaments you pick which filament changes colour.
- **Switch to filament N** (printers with several filaments) – from this layer up, everything is
  printed with filament N: a normal tool change with purging and the prime tower (see
  [Multi-material printing](multi-material.md#switching-filament-at-a-layer)).
- **Custom G-code…** – your own G-code for this layer; **Custom G-code template** inserts the
  printer's `template_custom_gcode` (shown when the printer has one).

Each layer holds one action. If several land on the same layer (an imported project, or after the
layer heights changed) only the first by height is used – in the G-code, in the filament switches
and on the slider – and the preview offers to **Remove** the others. When printing object by object
an action applies in every object that reaches its height (one marker per object on the slider,
which follows the print order) – see [Print sequence](slicing.md#print-sequence-object-by-object). A marker on the left of the slider shows each action (orange = pause, the new
colour, the filament colour, violet = custom G-code). Hover a marker for its description, click it to
jump to the layer; on that layer the **+** button becomes **✎** with **Delete** in the menu. Adding,
changing or deleting an action slices the plate again.

The action is written right after the move to the new layer (after the after-layer-change G-code and
temperature changes), before the first line of the layer: the program retracts first – the nozzle is
already at the new layer height, above the print – and marks the place for G-code viewers
(`;PAUSE_PRINT`, `;COLOR_CHANGE,T0,#RRGGBB`, `;CUSTOM_GCODE`; Bambu Lab: `; PAUSE_PRINTING`…). After
a colour change the nozzle is treated as freshly loaded (no extra un-retraction, as in PrusaSlicer).
The pause time is not added to the time estimate (as in OrcaSlicer).

When **Pause G-code** / **Colour change G-code** are left at the default (or empty, as in many
OrcaSlicer profiles), the command follows the G-code flavor: Klipper `PAUSE` / `M600` (needs an
`M600` macro), Bambu Lab `M400 U1` for both (for an AMS colour change use *Switch to filament*),
RepRapFirmware `M226` / `M600`, others `M601` / `M600` (PrusaSlicer defaults). The templates know
`layer_num`, `layer_z`, `max_layer_z` and `color_change_extruder` (filament from 0). On Klipper,
`PAUSE` / `RESUME` and `M600` must exist as macros in `printer.cfg` (the Mainsail / Fluidd configs
include `PAUSE` and `RESUME`; `M600` usually has to be added).

In the **Filament** colour mode the preview shows the colours after each colour change, and the
legend splits the filament usage of that filament by colour (from which layer, metres and grams).
Actions are saved per plate in the 3MF project and also in the files PrusaSlicer
(`Metadata/Prusa_Slicer_custom_gcode_per_print_z.xml`, first plate) and OrcaSlicer / Bambu Studio
(`Metadata/custom_gcode_per_layer.xml`, all plates) read; opening their projects imports the
actions – a plate that already has actions keeps them and the imported ones are added. Custom
G-code from an imported file is listed in a warning (first line of each) so it does not end up in
the print unnoticed; colours other than `#RRGGBB` are dropped. An action above the last layer (e.g. after scaling the model down) is skipped – the preview
shows a warning with a **Remove** button.

## Why is a layer slower?

Paths are often printed slower than the speed set for their line type. The preview shows why, for
every layer and every path. The engine records, for each path, the configured speed of its line type
and the limit that set the final speed. When several limits lower a path (for example the first layer
speed and the minimum layer time on the first layer), the reason is the one that took away the
largest share of the speed; a path held at `slow_down_min_speed` still counts as cooling.

| Reason | Colour | Responsible settings |
|---|---|---|
| **Overhangs** | green (`#46cf6b`) | `overhang_1_4_speed` … `overhang_4_4_speed` (walls over overhangs, when **Slow down for overhangs** is on) |
| **First layer speed** | blue (`#59c2ff`) | `initial_layer_speed` (caps walls, brim and skirt of the first layer), `initial_layer_infill_speed` (caps the other first-layer lines) |
| **Minimum layer time** | amber (`#f5a524`) | `slow_down_layer_time`, `slow_down_min_speed` (cooling: a layer that would print faster than the minimum time slows down; the fan runs at `fan_max_speed`) |
| **Flow limit** | purple (`#b18cff`) | `filament_max_volumetric_speed` (line width × height × speed may not exceed it) |
| **Small perimeters** | pink (`#ff6fb1`) | `small_perimeter_speed`, `small_perimeter_threshold` (wall loops no longer than a circle of that radius – holes, thin details) |
| **Resonance avoidance** | yellow (`#e5e05a`) | `min_resonance_avoidance_speed`, `max_resonance_avoidance_speed` (printer, when `resonance_avoidance` is on: outer walls in the lower half of the band drop to its lower speed) |

Bridges and ironing have their own speeds; they count as *configured*, not as a slowdown.
Acceleration and the printer's maximum feed rates also make short moves slower, but they are part of
the [time estimate](gcode.md#print-time-estimation), not of the speeds above.

- **Reason strip** – a thin strip on the left edge of the layer slider colours every layer by the
  reason that costs it the most time; the stronger the colour, the more that reason lengthens the
  whole layer. Layers printed at their configured speeds are left empty.
- **Layer card** – under the legend, for the top visible layer: layer number, Z and layer height, a
  badge such as *Slowed to 27% – Minimum layer time*, the layer time without slowdown and after it,
  the fan speed (the strongest on the layer, including the overhang fan over bridges) and, on printers
  with an auxiliary fan, the side fan speed, a table of the line types in the layer with their configured and actual (slowest)
  speed, and one sentence explaining the reason with this layer's numbers. The arrow collapses it to
  the header and the badge (remembered; in low windows it starts collapsed). The percentage is for the
  whole layer: its time without that reason divided by its actual time (for the minimum layer time,
  the layer time without slowdown divided by the time after it), so *27%* means the layer takes
  about 3.7× longer because of it.
- **Settings popover** – hover the badge to show it, or click it (Enter / Space with the keyboard)
  to pin it open, and edit the responsible settings as numbers. Each value shows which preset it
  comes from (for example *filament: Generic PLA*). **Apply and slice** changes them like the
  settings panel does (as unsaved changes) and the plate is sliced again; **Open in settings** closes
  the popover and shows and highlights the setting in the process sidebar or the printer / filament
  settings. The flow limit shows the value of the filament that printed the slowed lines; for
  filament 2 and higher it is read-only with a note (the settings panel edits only filament 1 – change
  it in that filament's preset). The minimum layer time always comes from filament 1, as in the
  engine. A hover-opened popover stays open while the pointer is over the badge or the popover, or
  focus is in its fields; **Esc** (focus returns to the badge), clicking the pinned badge again or a click
  elsewhere closes it.
- **Legend** – in the *Speed*, *Volumetric flow* and *Layer time* modes the legend lists the slowdown
  reasons with their colours and the number of layers slowed by each.
- **Nozzle marker** – for a slowed path it shows *actual / configured* mm/s and the reason.

## Colour modes

| Mode | Colours by |
|---|---|
| **Line type** | Feature (see the table below) |
| **Filament** | Filament number and colour (multi-material) |
| **Speed** | Actual speed of each path in mm/s, after volumetric-flow limits and short-layer slow-down |
| **Volumetric flow** | mm³/s |
| **Line width** | mm – shows variable-width thin walls and gap fill |
| **Layer height** | mm – shows [adaptive layers](slicing.md#adaptive-layer-height) |
| **Layer time** | s – shows layers slowed down for cooling |
| **Temperature** | °C – nozzle temperature set when each path is printed (see below) |

Numeric modes use a blue → green → yellow → red gradient with the range shown in the legend.

### Temperature

The *Temperature* mode shows the nozzle target temperature exactly as the G-code sets it
(`M104` / `M109`) at the moment each path is printed:

- the first layer uses **Nozzle temperature – initial layer**
  (`nozzle_temperature_initial_layer`), later layers **Nozzle temperature**,
- in multi-material prints every path uses the temperature of its own filament,
- height-range and per-object overrides of `nozzle_temperature` – including the
  [temperature tower](calibration.md) – change the colour section by section.

Use it to check that a temperature tower steps through the expected values and that the first
layer is printed hotter (or cooler) than the rest.

### Feature colours

| Feature | G-code `;TYPE:` | Colour |
|---|---|---|
| Outer wall | `External perimeter` | orange (`#f0a04b`) |
| Inner wall | `Perimeter` | yellow (`#e6dc5a`) |
| Gap fill | `Gap fill` | white (`#ffffff`) |
| Sparse infill | `Internal infill` | red (`#c85050`) |
| Solid infill | `Solid infill` | purple (`#a05adc`) |
| Top surface | `Top solid infill` | pink (`#f050a0`) |
| Bridge | `Bridge infill` | blue (`#50a0f0`) |
| Internal bridge | `Internal bridge infill` | slate blue (`#7a8ce6`) |
| Support | `Support material` | cyan (`#4fc3c8`) |
| Support interface | `Support material interface` | dark blue (`#2878aa`) |
| Ironing | `Ironing` | light red (`#ff9a9a`) |
| Skirt / Brim | `Skirt/Brim` | green (skirt `#5ac878`, brim `#3ca064`) |
| Wipe tower | `Wipe tower` | grey (`#9aa4b0`) |

## Statistics

The legend lists, for every feature, its **time**, **share of the print time** and **filament
used**, plus a row for *Travel, retractions*. The arrow next to the mode selector collapses the
legend to a single line with the print time and weight (in low windows it starts collapsed; your
choice is remembered). The summary shows:

- **Print time** – from the motion-planner estimate (see
  [G-code → print time estimation](gcode.md#print-time-estimation)),
- **Filament** – length and weight (from the filament density),
- **Filament changes** and per-filament usage for multi-material prints,
- **Cost** – when a filament price is set (`filament_cost`),
- **Layers** count.

The same numbers are written into the G-code header, so printers and hosts show the same estimate.

## Tips

- The plate is sliced automatically when you open the *Preview* tab and again after every change
  made while the preview is open (settings, presets, objects). A quick series of changes produces
  a single slice; after a slicing error the app waits for the next change.
- When you enter the preview the layers build up one by one (about 1–2.5 s). Moving the layer slider
  stops the animation; untick **animation** under the legend to turn it off (it is also skipped when
  the system asks for reduced motion).
- The layer range chosen with the slider is kept when the plate is sliced again after a change; a
  range that ends at the top layer keeps ending at the top layer. Opening a project or replacing the
  plate resets it.
- Use the *Layer time* mode, the reason strip and the layer card to find layers that will be slowed
  down by **Slow down if layer time below** (`slow_down_layer_time`).
- Use *Volumetric flow* to check that fast moves stay under the filament's
  **Max volumetric speed** (`filament_max_volumetric_speed`).
