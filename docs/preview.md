# Preview

[← README](../README.md)

After **Slice plate** (Ctrl+R) the app switches to the **Preview** tab, which shows the toolpaths of
the generated G-code in 3D.

![Preview coloured by speed](images/preview-speed.png)

## What is shown

Every extrusion is drawn as a solid bead with its real line width and layer height (rounded cross
section and rounded joints), so single lines and layers are visible. Travel moves can be shown with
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

## Why is a layer slower?

Paths are often printed slower than the speed set for their line type. The preview shows why, for
every layer and every path. The engine records, for each path, the configured speed of its line type
and the limit that set the final speed (the last one that lowered it, in this order):

| Reason | Colour | Responsible settings |
|---|---|---|
| **Overhangs and bridges** | green (`#46cf6b`) | `overhang_1_4_speed` … `overhang_4_4_speed`, `bridge_speed` (walls over overhangs, when **Slow down for overhangs** is on) |
| **First layer speed** | blue (`#59c2ff`) | `initial_layer_speed` (caps every line of the first layer) |
| **Minimum layer time** | amber (`#f5a524`) | `slow_down_layer_time`, `slow_down_min_speed` (cooling: a layer that would print faster than the minimum time slows down; the fan runs at `fan_max_speed`) |
| **Flow limit** | purple (`#b18cff`) | `filament_max_volumetric_speed` (line width × height × speed may not exceed it) |

Bridges and ironing have their own speeds; they count as *configured*, not as a slowdown.
Acceleration and the printer's maximum feed rates also make short moves slower, but they are part of
the [time estimate](gcode.md#print-time-estimation), not of the speeds above.

- **Reason strip** – a thin strip on the left edge of the layer slider colours every layer by the
  reason that costs it the most time; the stronger the colour, the slower the layer is compared with
  its settings. Layers printed at their configured speeds are left empty.
- **Layer card** – under the legend, for the top visible layer: layer number, Z and layer height, a
  badge such as *Slowed to 27% – Minimum layer time*, the layer time without slowdown and after it,
  the fan speed, a table of the line types in the layer with their configured and actual (slowest)
  speed, and one sentence explaining the reason with this layer's numbers. The arrow collapses it to
  the header and the badge (remembered; in low windows it starts collapsed).
- **Settings popover** – hover the badge, or focus it with the keyboard (it is a button; Enter pins
  it open), to edit the responsible settings as numbers. Each value shows which preset it comes from
  (for example *filament: Generic PLA*). **Apply and slice** changes them like the settings panel
  does (as unsaved changes, for the first filament) and the plate is sliced again; **Open in
  settings** shows and highlights the setting in the process sidebar or the printer / filament
  settings. The popover stays open while the pointer is over it or focus is inside it; **Esc** or a
  click elsewhere closes it.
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
