# G-code

[← README](../README.md)

The G-code generator (`crates/gcode`) turns the sliced toolpaths into a G-code file. This page
covers flavors, custom G-code templates, thumbnails and metadata, the embedded configuration and the
print-time estimate.

## Flavors

**G-code flavor** (`gcode_flavor`, printer preset):

| Flavor | Differences |
|---|---|
| `marlin2` (default) | `M204 S` accelerations, `M900 K` pressure advance, `M486` object labels. |
| `klipper` | `SET_VELOCITY_LIMIT ACCEL=` accelerations, `SET_PRESSURE_ADVANCE`, `EXCLUDE_OBJECT_DEFINE/START/END` object labels, `SET_PRINT_STATS_INFO TOTAL_LAYER/CURRENT_LAYER`, Klipper motion model in the time estimate. |
| `prusa` | `M572 S` pressure advance, `M486` with object names, [`M862` printer checks](#prusa-printer-checks-m862) at the start, `M73` progress; optional [binary `.bgcode`](#prusa-binary-g-code-bgcode). |
| `reprapfirmware` | `M204 P… T…` accelerations, `M572 D0 S` pressure advance, `M486`. |
| `bambu` | Marlin-style G-code without object labels, with the Bambu `HEADER_BLOCK`, `M73` progress and `M73 L` layer numbers; exported and sent as a [`.gcode.3mf` package](#bambu-lab-gcode3mf). |

Other G-code related printer settings: **Relative E distances** (`use_relative_e`, `M83` vs `M82`),
retraction and z-hop (per extruder, can be overridden by filaments), **Default acceleration**
(`default_acceleration`, 0 = no acceleration commands), and the fan (see
[Part cooling fan](#part-cooling-fan)).

### Part cooling fan

The fan follows OrcaSlicer's cooling rules (`CoolingBuffer::apply_layer_cooldown`), per filament:

- off for the first `disable_fan_first_layers` layers; with `full_fan_speed_layer` it then ramps up
  linearly and reaches full speed on that layer;
- `fan_max_speed` on layers printing faster than the layer's minimum time (`slow_down_layer_time`,
  the longest of the layer's filaments – the same value the slowdown uses); between that and
  `fan_cooling_layer_time` the speed goes down linearly to `fan_min_speed`; on longer layers
  `fan_min_speed` with `reduce_fan_stop_start_freq` (*keep fan always on*, default on), otherwise
  off. `fan_cooling_layer_time` defaults to `slow_down_layer_time`, which keeps the previous
  step (maximum on short layers, otherwise minimum) for existing presets; presets imported from
  OrcaSlicer or PrusaSlicer get their value (60 s when not set there). The layer time is the time
  before the slowdown (Orca compares the slowed-down time);
- `overhang_fan_speed` (with `enable_overhang_bridge_fan`) on bridges and on walls overhanging at
  least `overhang_fan_threshold` of the line width (`95%` – the default – means walls fully in the
  air and short overhangs printed as bridges; `0%` every outer wall);
- internal bridges get `internal_bridge_fan_speed` (-1 = the overhang fan), support interfaces
  `support_material_interface_fan_speed` and ironing `ironing_fan_speed` (-1 = layer speed).

Short layers are slowed down to `slow_down_layer_time`, down to `slow_down_min_speed`;
with `dont_slow_down_outer_wall` the outer walls keep their speed and the rest of the layer slows
down more. `slow_down_layers` (process) raises the speed gradually from `initial_layer_speed`
(walls) or `initial_layer_infill_speed` (other lines) over that many layers; the preview marks it as
*gradual speed-up*. **Fan kick-start** (`fan_kickstart`, printer, seconds) runs the fan at 100%
before dropping to the target speed, for `fan_kickstart` × the increase (as Orca's fan mover): on a
normal fan change only when the speed rises by more than 10%, for an overhang fan moved earlier on
every increase – counted from the earlier command, so a short kick-start can end inside the lead.
A later overhang can still be moved earlier past the end of a kick-start. With `fan_speedup_overhangs`
(default on) only the overhang fan is moved earlier by the speed-up time below; off – every fan
increase inside a layer.

### Fan speed-up before overhangs

A fan needs a moment to spin up. **Fan speed-up time** (`fan_speedup_time`, printer setting,
default 0.5 s, OrcaSlicer's key; 0 = off) moves the `M106` that raises the fan for an overhang or a
bridge back in the G-code by that time: the move during which that moment falls is split in two
(`G0`/`G1` moves with X and Y; arcs, Z and E-only moves are not split – the command goes before
them), and the command is inserted between the halves. Time is counted from the feed rates without
acceleration, like Orca. The command never moves past the previous fan change, a filament change,
custom G-code or the start of the layer, so on a busy layer it may come less early. After the
overhang the fan returns to the layer speed right before the next non-overhang path – unless the
next overhang (or bridge) of the same layer follows within 5 mm of printing or within the speed-up
time (estimated from the feature speeds): then the fan stays up across the short gap, so a wall
alternating between hanging and almost-hanging pieces does not toggle the fan and lose the lead.
The preview's per-layer fan shows the overhang fan on layers with bridges, short overhangs printed
as bridges and walls or single lines fully in the air.

### Auxiliary fan, chamber temperature and exhaust fan

These follow OrcaSlicer's keys, so imported Orca / Bambu Studio presets keep working. Each is off
unless the printer preset says the hardware exists.

**Auxiliary (side) part cooling fan** – printer `auxiliary_fan` (Creality K1 / K1 Max presets: on).
Command: `auxiliary_fan_command` = `m106_p2` → `M106 P2 S0-255` (Orca, Bambu, stock Creality firmware,
Klipper configs that map `M106 P2` to the side fan) or `set_fan_speed` →
`SET_FAN_SPEED FAN=<auxiliary_fan_name> SPEED=0.00-1.00` (Klipper `[fan_generic]`; only with the
`klipper` flavor – other flavors always get `M106 P2`). The fan is set to 0 before the start G-code
(clears a fan left running by the previous print), stays at 0 for `disable_fan_first_layers`, then
runs at the active filament's `additional_cooling_fan_speed` (updated after a filament change) and
is set to 0 right before the end G-code. **Side fan on overhangs** (`additional_fan_overhang_speed`,
filament, 0 = off) raises it on the same paths as the overhang fan (bridges, walls fully in the air,
short overhangs printed as bridges), with the same lead (`fan_speedup_time`) and the same hold
across short gaps; the speed there is the higher of the two settings. When both fans go up at the
same overhang, both commands are inserted at the same place. Unchanged values are never repeated.
The preview's layer card shows the layer's strongest side-fan speed for printers with the fan.

**Chamber temperature** – printer `support_chamber_temp_control`; filament
`activate_chamber_temp_control` + `chamber_temperature` (> 0). The highest temperature of the
filaments used is set **before the start G-code**, unless the start G-code (after template
expansion) already starts a line (comments ignored) with `M141`, `M191` or
`SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=<chamber_fan_name>` (any letter case) – so Orca-style
`M191 S[chamber_temperature]` (imported as `{chamber_temperature[0]}`) or
`{overall_chamber_temperature}` in the start G-code take over. `overall_chamber_temperature` is, as in
OrcaSlicer, the highest `chamber_temperature` of the filaments used whether or not they activate
chamber control; `chamber_minimal_temperature` (PrusaSlicer CORE One start G-code) is a filament's
`chamber_temperature` when it has `chamber_temp_wait`, otherwise 0. Command:
`chamber_temp_command` = `m141` → `M141 S<t>` (Marlin, RepRapFirmware, Prusa CORE One, Bambu; Klipper
needs `M141` / `M191` macros) or `set_temperature_fan_target` →
`SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=<chamber_fan_name> TARGET=<t>` (Klipper only). By default
it only sets the target; the filament option `chamber_temp_wait` waits for it (`M191 S<t>`, or
`TEMPERATURE_WAIT SENSOR="temperature_fan <name>" MINIMUM=<t-1>`) – the target is still set before
the start G-code, but the wait is placed **right after** it, so a `START_PRINT` macro has already
started heating the bed (waiting before it could hang). Note that the Creality K1 `M191`
macro heats the **bed to 100 °C** to warm the chamber, which is why waiting is never the default. The
temperature is not reset at the end of the print (OrcaSlicer sends `M141 S0` there).

**Exhaust fan (air filtration)** – printer `support_air_filtration` (Creality K1 / K1 Max: on);
filament `activate_air_filtration`, with `activate_air_filtration_during_print` /
`during_print_exhaust_fan_speed` (set after the start G-code) and
`activate_air_filtration_on_completion` / `complete_print_exhaust_fan_speed` (set after the end
G-code), the highest value of the filaments used – as in Orca. If it ran during the print and no
filament sets an after-print speed, it is set to 0 after the end G-code. If no used filament
activates filtration it is set to 0 after the start G-code (a fan left running by the previous print
is switched off, like the auxiliary fan). Command: `exhaust_fan_command` =
`m106_p3` → `M106 P3 S0-255` or `set_fan_speed` → `SET_FAN_SPEED FAN=<exhaust_fan_name>` (Klipper only).

Klipper fan names (`auxiliary_fan_name`, `chamber_fan_name`, `exhaust_fan_name`) may only contain
letters, digits, `_` and `-`; any other name falls back to the standard `M106` / `M141` command.

| Printer preset | Flavor | Auxiliary fan | Chamber | Exhaust |
|---|---|---|---|---|
| Creality K1 / K1 Max | `klipper` | `M106 P2` (or `SET_FAN_SPEED`) | off (`M141` / `SET_TEMPERATURE_FAN_TARGET` when enabled) | `M106 P3` (or `SET_FAN_SPEED`), only with filaments that enable it |
| Bambu Lab A1 | `bambu` | – | – | – |
| Prusa MK4S | `prusa` | – | – | – |
| Generic | `marlin2` | – (`M106 P2` when enabled) | – (`M141`/`M191` when enabled) | – (`M106 P3` when enabled) |

### Accelerations per feature

With `default_acceleration` > 0 an acceleration command (`M204 S`, Klipper `SET_VELOCITY_LIMIT
ACCEL=`, RepRapFirmware `M204 P… T…`) is written whenever the acceleration changes – never twice in
a row with the same value:

| Lines | Key (process) |
|---|---|
| everything on the first layer | `initial_layer_acceleration` |
| outer wall | `outer_wall_acceleration` |
| inner walls | `inner_wall_acceleration` |
| top surface | `top_surface_acceleration` |
| bridges, internal bridges, walls hanging completely in the air | `bridge_acceleration` (default 50% of the outer wall, as in OrcaSlicer) |
| sparse infill | `sparse_infill_acceleration` |
| internal solid infill | `internal_solid_infill_acceleration` |
| travel moves | `travel_acceleration` |
| everything else (gap fill, supports, ironing, skirt…) | `default_acceleration` |

0 in any of them means `default_acceleration`. Travel moves on the first layer use
`initial_layer_travel_acceleration` (default: `travel_acceleration`). The time estimate uses the same
values.

With **Set accel_to_decel** (`accel_to_decel_enable`, Klipper) every acceleration command also sets
`ACCEL_TO_DECEL` = `accel_to_decel_factor` × acceleration and `MINIMUM_CRUISE_RATIO` = 1 − factor
(as OrcaSlicer does): `SET_VELOCITY_LIMIT ACCEL=5000 ACCEL_TO_DECEL=2500 MINIMUM_CRUISE_RATIO=0.5`.
The time estimate then uses this cruise ratio.

### Jerk per feature

With **Default jerk** (`default_jerk`, process) > 0 the jerk is set per line type like the
acceleration – the same rules as OrcaSlicer: `initial_layer_jerk` for every line of the first layer,
`outer_wall_jerk`, `inner_wall_jerk`, `top_surface_jerk`, `infill_jerk` (sparse and solid infill,
bridges, ironing), `default_jerk` for everything else; travel moves use `travel_jerk`, except short
travels (shorter than `retract_before_travel`) to an outer wall, which use `outer_wall_jerk`. 0 in a
line type means `default_jerk`. Commands: Marlin, Prusa and RepRapFirmware `M205 X… Y…` (Bambu adds
`Z… E…` from the machine limits); Klipper `SQUARE_CORNER_VELOCITY=` in the same `SET_VELOCITY_LIMIT`
as the acceleration:

```gcode
SET_VELOCITY_LIMIT ACCEL=5000 SQUARE_CORNER_VELOCITY=9
```

With machine limits written to the G-code the jerk is capped by `machine_max_jerk_x` /
`machine_max_jerk_y`. The time estimate uses the jerk (Klipper: square corner velocity) set before
each move.

**Junction deviation** (Marlin): `default_junction_deviation` > 0 writes `M205 J…` at the start of the
first layer, capped by `machine_max_junction_deviation`; like OrcaSlicer only with the `marlin2`
flavor, machine limits written to the G-code and `machine_max_junction_deviation` > 0.

### Speeds on the first layer, skirt and small perimeters

- On the first layer walls and brim are capped by `initial_layer_speed`, all other lines (infill,
  gap fill, supports, prime tower) by `initial_layer_infill_speed` (default: the same value); travel
  moves use `initial_layer_travel_speed` (default: `travel_speed`).
- `skirt_speed` > 0 prints the skirt at that speed on every layer (0 = first layer speed).
- **Small perimeters**: wall loops no longer than a circle with the radius `small_perimeter_threshold`
  (0 = off) – holes, small details – print at `small_perimeter_speed` (default: half of the outer
  wall speed). Overhanging and bridging parts of such a loop keep their own speeds. Importing a
  PrusaSlicer profile sets the threshold to its fixed 6.5 mm.
- **Resonance avoidance** (`resonance_avoidance`, printer): an outer wall slower than
  `max_resonance_avoidance_speed` drops to `min_resonance_avoidance_speed` when its speed is in the
  lower half of the band, or rises to the upper speed in the upper half (if the filament's maximum
  volumetric speed allows) – the OrcaSlicer rule. Walls faster than the band, overhangs and the first
  layer (where the speed must stay at or below the first layer speed) are not changed.
- `travel_speed_z` > 0 sets the speed of Z moves (layer change, z-hop); 0 = `machine_max_speed_z`.

All of them show as slowdown reasons in the [preview](preview.md#why-is-a-layer-slower).

### Machine limits

With **Emit limits to G-code** (`emit_machine_limits_to_gcode`, printer, on by default) the printer
limits are written at the start: for Klipper `SET_VELOCITY_LIMIT SQUARE_CORNER_VELOCITY=…
MINIMUM_CRUISE_RATIO=…` after the start G-code (from `machine_square_corner_velocity` and
`machine_min_cruise_ratio`); for Marlin and Prusa `M201` / `M203` / `M204 P… R… T…` / `M205`
(accelerations, speeds, print / retract / travel acceleration – `machine_max_acceleration_retracting`
for `R` –, jerk – `machine_max_*`) before the start G-code, plus `M205 J…` when
`machine_max_junction_deviation` > 0 and `M205 S… T…` when `machine_min_extruding_rate` or
`machine_min_travel_rate` > 0 (as PrusaSlicer); for RepRapFirmware `M201`, `M203`, `M204 P… T…` and
`M566` (mm/min). Nothing is written for Bambu.

### Moving off the print at the end

With **Move off the print before the end G-code** (`end_move_away`, on by default) the nozzle, after
the last layer and the final retraction, travels sideways at the same height to 3 mm outside the
outline of the top layer – along the X or Y axis towards the nearest edge that still lies on the bed
(1 mm from its border) – and only then runs the end G-code, which usually lifts Z. Lifting straight
up over the print can leave a small dot of oozed filament on the top surface. The move is marked
`;END_MOVE_AWAY` in the G-code. Turn it off if your end G-code (or the printer's `END_PRINT` macro)
already moves the nozzle away.

### Wipe

With **Wipe while retracting** (`wipe`, per extruder, a filament can override it) every retraction
after a printed line moves the nozzle back along that line by `wipe_distance` (default 1 mm) at
`wipe_speed` (% of the travel speed, lowered if the filament would otherwise be pulled back faster than
`retraction_speed`; with `role_based_wipe_speed` – at the speed of the line printed just before, as
in OrcaSlicer). `retract_before_wipe` (default 100%) of the retraction is done in place first,
the rest during the wipe move – as in PrusaSlicer and OrcaSlicer. If the last line is shorter, the
wipe is shorter and the remaining retraction is done in place. The wipe never moves back over a
wall stretch that hangs in the air (more than half of the line beyond the layer below, or a short
overhang printed as a bridge): it stops where the overhang ends and the rest of the retraction is
done in place. `retract_restart_extra` adds (or, negative, removes) filament after each
deretraction (counted in the filament used). With **firmware retraction** (`use_firmware_retraction`)
retractions are `G10` and `G11` (length and speed set in the firmware), without wipe or extra length;
as in Orca a retraction is made even when `retraction_length` (or a filament's override) is 0, and a
`G10` before a filament change is always followed by `G11` before printing again. On printers with
separate nozzles (not `single_extruder_multi_material`) the current nozzle is retracted to
`retract_length_toolchange` (default: `retraction_length`, i.e. nothing extra; imported Orca and
PrusaSlicer printers keep their value, usually 10 mm) before switching, and that length plus
`retract_restart_extra_toolchange` is pushed back when the nozzle prints again; these three can be
overridden by filaments (Orca `filament_retract_*`). With `ooze_prevention` an idle nozzle is kept
at the filament's `idle_temperature` (0 = print temperature + `standby_temperature_delta`).
The order is: retraction, wipe, z-hop,
travel. The moves are marked:

```gcode
G1 E-0.56 F2400
;WIPE_START
G1 X132.022 Y164.109 E-0.24 F20000
;WIPE_END
G1 Z0.736 F1200
```

The wipe counts as travel in the time estimate. The preview draws travel moves from the end of the
printed line, without the short wipe move; retraction markers stay where the retraction started.

## Printer-specific output

### Output formats

**Export G-code** offers the formats for the sliced plate, the recommended one first:

| Printer | Formats | Sent to the printer as |
|---|---|---|
| `bambu` flavor | `.gcode.3mf` (default), `.gcode` | `.gcode.3mf` (Bambu Lab LAN) |
| `prusa` flavor with **Binary G-code** (`binary_gcode`) | `.bgcode` (default), `.gcode` | `.bgcode` (PrusaLink) |
| everything else | `.gcode` | `.gcode` |

Post-processing scripts always run on the text G-code; the package is built afterwards from the
processed text. The packaging code is in `crates/gcode/src/package/`.

### Prusa printer checks (M862)

With the `prusa` flavor the file starts with the same checks as the start G-code of PrusaSlicer's
Prusa profiles (`resources/profiles/PrusaResearch.ini`), built from **Printer model**
(`printer_model`, the PrusaSlicer model code, e.g. `MK4S`) and the nozzle diameter:

| `printer_model` | Lines |
|---|---|
| `MK4S`, `MK3.9`, `MK3.9S`, `MK3.5`, `COREONE` | `M862.1 P0.4 A0 F0` (nozzle), `M862.3 P "MK4S"` (model), `M862.5 P2` (G-code level), `M862.6 P"Input shaper"` |
| `MK4IS` / `MINIIS` / `XLIS` | as above, model check `"MK4"` / `"MINI"` / `"XL"` |
| `MK4`, `MINI`, `XL` (without input shaper) | `M862.1 P0.4 A0 F0`, `M862.3 P "MK4"` |
| `XL2`, `XL5`, `XL2IS`, `XL5IS` | `M862.1 T<n> P<d> A0 F0` for every used tool, `M862.3 P "XL"` (+ IS lines) |
| `…MMU3` (e.g. `MK4SMMU3`) | as the base model + `M862.6 P"MMU3"` |
| `MK3S`, `MK3`, `MK2.5S`, … (8-bit firmware) | `M862.3 P "MK3S"`, `M862.1 P0.4` |

The firmware compares them with the printer and warns (or refuses) on a mismatch. The block is
skipped when the start G-code already contains `M862.3` (e.g. a profile imported from PrusaSlicer,
whose `[printer_model]` is filled in on import) and when `printer_model` is empty. The `A` and `F`
flags come from the settings like in PrusaSlicer: `A1` when the filament of that extruder is
**Abrasive** (`filament_abrasive`, needs a hardened nozzle), `F1` when the printer has a **High-flow
nozzle** (`nozzle_high_flow`); `A0 F0` is a standard nozzle with a standard filament. `printer_model` is also written to the metadata (`; printer_model = MK4S`) and is available in
custom G-code as `{printer_model}`.

### Progress (M73)

With the `prusa` and `bambu` flavors `M73 P<percent> R<minutes left>` is written before every layer
(from the time estimate) and `M73 P100 R0` before the end G-code, so the printer display shows the
progress and remaining time. Bambu also gets `M73 L<layer>` and a `; HEADER_BLOCK_START … ;
HEADER_BLOCK_END` block with the print time, layer count, filament usage and maximum height.
**Disable M73** (`disable_m73`, printer setting) leaves out the `M73 P… R…` lines (Bambu layer
numbers stay).

### Z offset and line numbers

**Z offset** (`z_offset`, printer setting) is added to every Z coordinate written to the G-code
(layer changes, Z-hops, scarf ramps, spiral vase); the preview, time estimate and `;Z:` comments use
the sliced heights. It is also available to custom G-code as `{z_offset}`. **Add line numbers**
(`gcode_add_line_number`) prefixes every command (not comments) with `N<number> `. OrcaSlicer only
declares this option (developer mode) without using it and PrusaSlicer has no such option, so there
is no reference output: Plyline writes plain line numbers without `*checksums` and without
`M110 N0`. It is meant for printing from a file (SD card, host upload), not for streaming over a
serial line that expects checksums.

A Z offset that puts the first layer at or below Z = 0 gives a warning.

### Bambu Lab .gcode.3mf

Bambu printers (X1, P1, A1, H2D…) print from a 3MF package. The layout follows Bambu Studio's
“Export plate sliced file” (`src/libslic3r/Format/bbs_3mf.cpp`, `store_bbs_3mf` with the
`SkipModel | WithGcode` strategy):

| File | Content |
|---|---|
| `[Content_Types].xml`, `_rels/.rels` | 3MF package types; relations to the model and the plate thumbnails |
| `3D/3dmodel.model` | 3MF model without geometry (`<resources/>`, `<build/>`), title = first object |
| `Metadata/plate_1.gcode` | the plate G-code (after post-processing scripts) |
| `Metadata/plate_1.gcode.md5` | MD5 of the G-code, 32 upper-case hex digits |
| `Metadata/plate_1.png`, `plate_1_small.png` | thumbnails 512×512 and 128×128 (stored uncompressed) |
| `Metadata/model_settings.config` (+ `_rels`) | plate 1 → `gcode_file`, `thumbnail_file` |
| `Metadata/slice_info.config` | `printer_model_id`, `nozzle_diameters`, `prediction` (s), `weight` (g), `first_layer_time`, `support_used`, `label_object_enabled`, the objects and every used filament (`id`, `tray_info_idx`, `type`, `color`, `used_m`, `used_g`) |
| `Metadata/project_settings.config` | selected settings in Bambu Studio keys (printer model, presets, nozzle, layer heights, filament types / colours / densities / temperatures, `filament_ids`) |

`printer_model_id` comes from **Printer model** (`printer_model`, e.g. `Bambu Lab A1`), or from the
printer preset name: X1 Carbon `BL-P001`, X1 `BL-P002`, X1E `C13`, P1P `C11`, P1S `C12`, P2S `N7`,
A1 mini `N1`, A1 `N2S`, H2D `O1D`, H2D Pro `O1E`, H2S `O1S`, H2C `O1C2` (model IDs from Bambu
Studio's `resources/profiles/BBL/machine/*.json`). `tray_info_idx` is the ID of Bambu's generic
filament of the same type (`GFL99` Generic PLA, `GFG99` PETG, `GFB99` ABS, `GFB98` ASA, `GFU99`
TPU…), which the printer uses for AMS checks. When a G-code without slicing data is packaged (e.g.
from the print queue), the metadata is read from its header and footer and the package has no
thumbnails. Sending to the printer: see [Printers](printers.md#starting-a-bambu-print).

### Prusa binary G-code (.bgcode)

With **Binary G-code** (`binary_gcode`, printer preset) and the `prusa` flavor the export defaults to
`.bgcode` – the format of Prusa firmware 5.1+ (MK4/MK4S, MK3.9, MK3.5, MINI, XL, CORE One), documented
in [libbgcode](https://github.com/prusa3d/libbgcode/blob/main/doc/specifications.md). The text G-code
is converted like libbgcode's `from_ascii_to_binary`:

- file header `GCDE`, version 1, CRC32 block checksums;
- file metadata (`Producer`, `Produced on`), printer metadata (`printer_model`, `filament_type`,
  `nozzle_diameter`, temperatures, `max_layer_z`, filament used, estimated time…), one block per
  thumbnail (PNG / QOI from the `; thumbnail begin` comments), print metadata, slicer metadata (the
  `; prusaslicer_config` block);
- the G-code in blocks of up to 64 KiB split at line ends.

Blocks are stored without compression and without MeatPack encoding; both are optional in the
specification, so files are larger than PrusaSlicer's (which uses Heatshrink + MeatPack).

## Structure of a file

```gcode
; generated by Plyline Slicer 0.1.0 on 2026-12-14 at 19:03:39 UTC
; thumbnail begin 96x96 2444            (PNG/QOI thumbnails, base64)
; ...
; estimated printing time (normal mode) = 19m 56s
; filament used [mm] = 1307.89
; filament used [g] = 3.9
; total layers count = 100
; max_z_height: 20
EXCLUDE_OBJECT_DEFINE NAME=cube.stl CENTER=110.000,110.000 POLYGON=[[100.000,100.000],...]
SET_PRINT_STATS_INFO TOTAL_LAYER=100
START_PRINT EXTRUDER_TEMP=215 BED_TEMP=60          (your start G-code)
G90
M83
;LAYER_CHANGE
;Z:0.2
;HEIGHT:0.2
;TYPE:External perimeter
;WIDTH:0.45
G1 X... Y... E...
...
; prusaslicer_config = begin                         (metadata for hosts and printers)
; slicer_config = begin                              (every setting used for slicing)
```

- `;LAYER_CHANGE`, `;Z:`, `;HEIGHT:`, `;TYPE:` and `;WIDTH:` comments use the PrusaSlicer names,
  so G-code viewers and post-processing scripts understand them.
- Extrusion is computed from the line cross-section (width × layer height with rounded sides), the
  filament diameter and the flow ratio; speeds are capped by **Max volumetric speed**.

### Heating

**Bed temperature and build plates.** Printers with interchangeable plates
(`support_multi_bed_types`; Bambu Lab printers imported from OrcaSlicer) have a plate selector in the
printer card (`curr_bed_type`: Cool Plate, Engineering Plate, Smooth High Temp Plate, Textured PEI
Plate, Textured Cool Plate, Cool Plate SuperTack). The bed temperature (first layer and the rest)
then comes from the filament's setting for that plate – `cool_plate_temp`, `eng_plate_temp`,
`textured_plate_temp`, `textured_cool_plate_temp`, `supertack_plate_temp` and their
`_initial_layer` variants; the Smooth High Temp Plate uses `bed_temperature`. When only one of the
two is 0 the other is used for both; a filament with 0 for both does not support the plate: the
slicer warns and uses `bed_temperature` (Orca reports any filament with 0 as unsupported). With several filaments
`bed_temperature_formula` picks the first printed filament (`by_first_filament`) or the hottest
filament on the first layer (`by_highest_temp`, for the first and the other layers), as in Orca; the
`.gcode.3mf` metadata uses the same temperature. Templates get Orca's `curr_bed_type`
names and the per-plate `bed_temperature`, `bed_temperature_initial_layer` and
`bed_temperature_initial_layer_single`; the `.gcode.3mf` package records the plate type.

### Nozzle and filament checks

Plyline treats `required_nozzle_HRC` values from 0 to 3 as the standard range for ordinary
filaments. In that range, the wear check uses 40 HRC if `filament_abrasive` is enabled and
skips the warning otherwise. A requirement above 3 HRC takes precedence. The slicer compares
it with `nozzle_hrc` or the hardness assigned to `nozzle_type` (hardened steel 55, stainless
steel 20, tungsten carbide 85, brass 2). An unknown hardness skips the comparison.

Plyline also warns when the print
temperature is outside `nozzle_temperature_range_low`–`_high`, and – like Orca's
`check_multi_filaments_compatibility` – when a filament's print temperature is outside another used
filament's range (a range not set comes from Orca's table by filament type, e.g. PLA 180–240 °C). `temperature_vitrification` feeds the template variables (0 = by
filament type).

If the start G-code calls a `START_PRINT` / `PRINT_START` macro, the program adds no heating of its
own. Otherwise, like PrusaSlicer, it heats the bed and nozzle (`M140`/`M104`, then `M190`/`M109`)
before the start G-code – but only for the heaters the start G-code does not already set itself.

## Custom G-code and templates

Printer preset: **Start G-code** (`start_gcode`), **End G-code** (`end_gcode`), **Before layer change
G-code** (`before_layer_change_gcode`), **After layer change G-code** (`layer_change_gcode`), **Tool
change G-code** (`toolchange_gcode`), **Pause G-code** (`pause_gcode`), **Colour change G-code**
(`color_change_gcode`), **Custom G-code template** (`template_custom_gcode`) – the last three for the
[layer slider actions](preview.md#pauses-colour-changes-and-custom-g-code-at-a-layer) –, **File start G-code**
(`file_start_gcode`), **Time-lapse G-code** (`time_lapse_gcode`), **Extrusion role change G-code**
(`change_extrusion_role_gcode`). Filament preset: **Filament start / end G-code**
(`filament_start_gcode`, `filament_end_gcode`).

Text in braces is an expression in the same language as [formulas](presets.md#formulas):

```gcode
M190 S{bed_temperature_initial_layer[0]}
M109 S{nozzle_temperature_initial_layer[0]}
G1 Z{layer_z + 0.2}
{if filament_type[0] == "PETG"}M221 S95{elsif filament_type[0] =~ /TPU|FLEX/}M221 S105{else}M221 S100{endif}
START_PRINT EXTRUDER_TEMP={nozzle_temperature_initial_layer[0]} BED_TEMP={bed_temperature_initial_layer[0]}
```

- Any setting key can be used (per-extruder settings are lists: `nozzle_temperature[0]`).
- `{if …}…{elsif …}…{else}…{endif}` blocks, `cond ? a : b`, `=~ /regex/`, `interpolate_table(…)`
  and the other functions work as in PrusaSlicer and OrcaSlicer.
- **Variables** available in templates: `layer_num`, `layer_z`, `total_layer_count`, `max_layer_z`,
  `initial_extruder` / `initial_tool`, `current_extruder`, `extruded_weight_total`,
  `first_layer_print_min`, `first_layer_print_max`, `first_layer_print_size`,
  `first_layer_center_no_wipe_tower`, `print_bed_min`, `print_bed_max`, `print_bed_size`,
  `curr_bed_type`, `outer_wall_volumetric_speed`, `overall_chamber_temperature`; tool change G-code also gets `next_extruder`,
  `previous_extruder` and related variables.
- **PrusaSlicer/OrcaSlicer names** are accepted as aliases so that pasted start G-code works, e.g.
  `temperature`, `first_layer_temperature`, `first_layer_bed_temperature`, `first_layer_height`,
  `perimeters`, `fill_density`, `retract_length`, `retract_lift`, `extrusion_multiplier`,
  `min_fan_speed`, `max_fan_speed`. Common Orca-only variables (`z_offset`, `filament_notes`,
  `has_wipe_tower`, …) have sensible values.
- **Vendor G-code from OrcaSlicer** (Bambu Lab, Prusa, Snapmaker, Qidi, …) renders without errors:
  Orca's per-filament and per-nozzle names (`initial_no_support_filament_id`, `next_filament_id`,
  `current_hotend`, `filament_map`, `flush_temperatures`, `nozzle_temperature_range_low/high`,
  `temperature_vitrification`, `bed_mesh_probe_count`, `adaptive_bed_mesh_min/max`, `year`/`month`/…),
  `name_single` (first extruder's value) and, for the bed/first-layer box and nozzle temperatures,
  `name_0` (= `name[0]`) forms, `%` (remainder), unary `+`, `one_of(…)`, `is_nil(…)`, `size(…)`,
  `int(…)`, `digits(…)`/`zdigits(…)` (width at most 64) and `random(a, b)` (here deterministic: the
  middle of the range). `is_extruder_used`, `total_toolchanges` and `toolchange_count` come from the
  sliced job. An index past the end of a per-extruder value (a filament/nozzle setting, `filament_map`,
  `is_extruder_used`, …) gives the first element, as OrcaSlicer does for single-extruder printers;
  for other lists and your own variables it is an error. `scan_first_layer` and `timelapse_type`
  come from the settings (see [Machine features](#machine-features-orcaslicer)); with recording off
  `timelapse_type` is −1, so neither Orca's traditional (0) nor smooth (1) timelapse branch runs.
  The cut retractions come from the settings: `long_retraction_when_cut` /
  `retraction_distance_when_cut` (printer extruder settings, overridable by the filament) and
  `long_retraction_when_ec` / `retraction_distance_when_ec` (filament) – as in OrcaSlicer, in the tool
  change G-code they belong to the filament being unloaded (`current_filament_id` is the old
  filament there), in the filament start G-code to the new one. `flush_temperatures` and
  `flush_volumetric_speeds` come from `filament_flush_temp` / `filament_flush_volumetric_speed`
  (0 = the filament's highest temperature or printing temperature / maximum volumetric speed).
  `year`, `month`, `day`, `hour`, `minute`, `second` and `timestamp` use `SOURCE_DATE_EPOCH` when it is
  set (reproducible output), otherwise the current time. Conditions may span several lines and
  `{if(…)}` works without a space; a plain `{…}` expression must close on the same line.
- **PrusaSlicer macros**: a block may hold several statements separated by `;` or new lines –
  `local x = …` (until the end of this G-code snippet), `global x = …` (shared by all snippets of the
  file, e.g. set in start G-code and used in tool-change G-code, as on the Prusa XL and CORE One INDX),
  plain assignments (`x = …`, `e_retracted[0] = …`), `if … then … elsif … then … else … endif` (also on
  one line: `{if a then "x" else "y" endif}`; a block is a macro only when it starts with `if … then`) and string
  expressions that are written to the output (`"G1 F" + speed + "\n"`).
- Template errors (unknown variable, unbalanced `{if}`) are reported as slicing warnings.

### More hooks (OrcaSlicer)

- **File start G-code** (`file_start_gcode`) is written at the very top of the file, before the
  header and thumbnails. Print statistics are available as in OrcaSlicer: `print_time` (e.g.
  `1h23m`), `print_time_day`/`_hour`/`_minute`/`_sec`, `print_time_total_sec`, `used_filament` and `used_filament_length` (m), `extruded_volume` (mm³), `total_weight` (g), `total_cost`,
  `total_toolchanges`, `total_layer_count`.
- **Time-lapse G-code** (`time_lapse_gcode`) is inserted on every layer. On printers with a moving
  bed (`kinematics` = cartesian, imported from Orca's `printer_structure` = `i3`) it comes at the
  end of the layer; otherwise (CoreXY, delta) and in spiral vase mode right after the move to the
  new layer and before the after layer change G-code. OrcaSlicer (`GCode::process_layer`) uses the
  same rule for non-Bambu printers – layer change unless the structure is i3 and not spiral vase;
  for i3 it inserts the snapshot after the walls, before the infill of the first region with
  infill, which Plyline simplifies to the end of the layer. The nozzle is retracted first (not in
  spiral vase, which has no retractions). Afterwards the head position, feed rate and acceleration
  are treated as unknown, so the next move sets them again. Z is taken from the last absolute
  `G0`/`G1 Z` of the snippet; when the snippet moves Z relatively (`G91`) or homes (`G28`), Plyline
  moves back to the layer height right after it, and a snippet left in relative mode is followed by
  `G90`. Variables: `layer_num`, `layer_z`, `max_layer_z`, `timelapse_pos_x`/`timelapse_pos_y` (0),
  `has_timelapse_safe_pos` (false), `clear_to_x0` (false), `timelapse_inline_photo`,
  `farthest_point_timelapse_enabled`, `most_used_physical_extruder_id` and
  `curr_physical_extruder_id`. For the Bambu Lab flavor it is inserted only when **Timelapse**
  (`timelapse_type`) is traditional or smooth – the firmware takes the photo when the printer
  records a time-lapse.
- **Extrusion role change G-code** (`change_extrusion_role_gcode`) follows every `;TYPE:` comment,
  with `extrusion_role` and `last_extrusion_role` in OrcaSlicer's names (`ExternalPerimeter`,
  `Perimeter`, `InternalInfill`, `SolidInfill`, `TopSolidInfill`, `BottomSurface` – solid infill
  of the first layer, `BridgeInfill`, `GapFill`, `Ironing`, `Skirt`, `Brim`, `SupportMaterial`,
  `SupportMaterialInterface`, `WipeTower`; `Mixed` before the first one), `layer_num` and
  `layer_z`. Note that OrcaSlicer passes `layer_num` here counted from 1 (`m_layer_index + 1` in
  `GCode::extrude_entity`), while the layer change hooks count from 0 – Plyline does the same, so
  snippets copied from Orca behave identically.
- **Between objects G-code** (`printing_by_object_gcode`, PrusaSlicer `between_objects_gcode`)
  runs when printing object by object, after the head has risen above the printed objects and moved
  over the next one, before it goes down to its first layer. Variables: `current_object_idx`
  (0-based position of the next object), `layer_num` (global, of the next object's first layer),
  `layer_z`, `max_layer_z`. Afterwards Plyline always writes `G90` and returns over the next object
  at the safe height. In this mode `layer_z` / `toolchange_z` of tool-change, time-lapse and end
  G-code are at least the safe height above the printed objects. See
  [Print sequence](slicing.md#print-sequence-object-by-object).
- **Manual filament change** (`manual_filament_change`): no `T` commands are written (not even the
  first tool select); the tool change G-code (e.g. `M600`) handles the swap. On printers with separate
  nozzles the wait for the new nozzle's temperature names it explicitly (`M109 T1 S…`), since
  without `T` the active tool does not change.

### Machine features (OrcaSlicer)

- **Timelapse** (`timelapse_type`: none, traditional, smooth; Orca has no "none" and defaults to
  traditional – Plyline defaults to none, so imported Bambu Lab G-code records nothing unless you
  turn it on). Smooth recording without the prime tower gives Orca's warning; Plyline does not force a
  tower layer on every layer as Orca does for smooth recording.
- **Timelapse photo at the farthest point** (`farthest_point_timelapse`, Bambu Lab H2D/H2C): with
  Bambu Lab G-code (the firmware takes the photo in place, the head does not move away – other
  firmware gets the normal layer photo) and traditional recording on a printer with a fixed bed, the photo is taken during printing, right after
  the extrusion that ends within 0.5 mm of the layer's point farthest from the camera at (0, 0) (outer
  walls first, otherwise infill and support), when the most used head prints it
  (`timelapse_inline_photo` = true). If the point is not reached, the photo is taken at the end of the
  layer, as in Orca (`GCode::compute_farthest_point`, `check_and_insert_timelapse`).
- **Power loss recovery** (`enable_power_loss_recovery`) at the start of the second layer: Bambu Lab
  `M1003 S1/S0`, Marlin 2 `M413 S1/S0` (`; set Power-loss Recovery`; Prusa has its own power panic and,
  as in Orca, gets no command); "enable" is turned off
  again before the end G-code. "printer_configuration" writes nothing. When printing object by object
  Orca also turns it off after every object; Plyline turns it off once at the end.
- **First layer scan** (`scan_first_layer`, Bambu Lab only): before the second layer a retraction,
  `M976 S1 P1 ; scan model before printing 2nd layer` and `M400 P100`.
- **Clumping detection** (`enable_wrapping_detection`, Bambu Lab H2D): the printer's
  `wrapping_detection_gcode` once per layer after a retraction, before the first line of the layer
  (variables `layer_num`, `layer_z`, `max_layer_z`, `most_used_physical_extruder_id`,
  `curr_physical_extruder_id`); objects whose outline box touches `wrapping_exclude_area` give a
  warning. Orca also keeps the prime tower on the first `wrapping_detection_layers` layers; Plyline
  does not.
- `in_head_wrap_detect_zone` is true when the first layer's bounding box reaches into
  `head_wrap_detect_zone` (Orca also uses the object outlines).
- **Preheat** (`preheat_time`, `preheat_steps`): with ooze prevention on a printer with separate
  nozzles, `M104 S<temp> T<n> ; preheat T<n> time: <s>s` is inserted the given time before each
  change to another nozzle (Prusa XL – `PRINTER_MODEL_XL` in the printer notes – `M104.1 T<n> P<s> S<temp>`
  in each step; RepRapFirmware `G10 P<n> S<temp> R<temp>`, since an unselected tool heats to its standby
  temperature); it never goes back past the previous change to that nozzle or
  `G28`/`G29`/`PRINT_START`/`START_PRINT`, and Plyline's own standby command of the nozzle inside that
  window becomes `; removed M104` (only when a preheat line is inserted) – as Orca's `GCodeProcessor`
  does. Changes between filaments of the same nozzle get nothing. The temperature is the one the tool
  change sets; the time of each line comes from its length and feed rate, scaled to the estimated
  layer time.
- **Printer cost per hour** (`time_cost`) is added to the print cost (`total_cost`); the footer's
  "total filament cost" stays the filament only.
- **Moving bed mass** (`machine_max_force_Y`, `machine_bed_mass_Y`): the after layer change G-code
  gets `curr_y_acceleration_limit` = force × 10⁶ / (bed mass + printed mass) (at most
  `machine_max_acceleration_y`), `curr_accumulated_mass`, `previous_layer_mass` and `curr_layer_mass`.
  `machine_max_printed_mass` warns about a heavier print (purged filament excluded).
- **Pellet printers** (`pellet_modded_printer`): the filament diameter is √(4·k/π) from the filament's
  `pellet_flow_coefficient`.
- `filament_printable` (bit mask of extruders) warns when a filament is printed by an extruder it is
  not printable in (printers with two or more extruders, as Orca). `filament_extruder_compatibility`
  is only stored, as in Orca.
- Belt printers (`belt_printer`) and parallel printheads (`support_parallel_printheads`) are not
  supported: slicing gives a warning and the G-code is generated for a flat bed and one head.

### Adaptive bed mesh

Start G-code templates get the adaptive mesh variables computed like OrcaSlicer: the first layer
outline grown by **Adaptive bed mesh margin** (`adaptive_bed_mesh_margin`) and clipped to
**Bed mesh min / max** (`bed_mesh_min`, `bed_mesh_max`, the probe-able area, `X,Y`) gives
`adaptive_bed_mesh_min` / `adaptive_bed_mesh_max`; `bed_mesh_probe_count` uses
**Bed mesh probe distance** (`bed_mesh_probe_distance`, at least 3 points per axis) and
`bed_mesh_algo` is `lagrange` for 6 points or fewer, otherwise `bicubic` (Klipper then needs at
least 4 points per axis). `bed_mesh_min`, `bed_mesh_max` and `bed_mesh_probe_distance` themselves
are lists (`bed_mesh_min[0]`).

```gcode
BED_MESH_CALIBRATE mesh_min={adaptive_bed_mesh_min[0]},{adaptive_bed_mesh_min[1]} mesh_max={adaptive_bed_mesh_max[0]},{adaptive_bed_mesh_max[1]} ALGORITHM={bed_mesh_algo} PROBE_COUNT={bed_mesh_probe_count[0]},{bed_mesh_probe_count[1]}
```

### Output file name

**File name format** (`filename_format`, process preset; PrusaSlicer `output_filename_format`) is a
template for the G-code file name used when saving and sending, as in OrcaSlicer. Besides all
settings it can use `input_filename_base` / `input_filename` (the first object on the plate),
`plate_number`, `num_objects`, `num_filaments`, `filament_name` (up to `@`),
`printing_filament_types`, `initial_tool`, the print statistics above and the date variables:

```
{input_filename_base}_{filament_type[initial_tool]}_{layer_height}mm_{print_time}.gcode
```

The name is made safe on every system: characters not allowed in file names become `_`, trailing
dots and spaces are dropped, a leading dot and Windows device names (`CON`, `NUL`, `AUX`, `PRN`,
`COM1`–`COM9`, `LPT1`–`LPT9`, also with an extension) get a `_` prefix, and the part before the
extension is cut to 200 characters. `input_filename_base` drops only a model extension (`.stl`,
`.3mf`, `.obj`, `.step`, `.stp`, `.amf`, `.ply`). The `.gcode`, `.bgcode` or `.gcode.3mf` extension
is chosen by the save dialog (other extensions in the template stay in the name). The default
(`{input_filename_base}.gcode`) keeps the old naming from the objects on the plate (with
`_plate_N` when there are several plates). If the template has an error the object name is used and
the error is shown as a slicing warning. **Export all plates** uses the template too – each plate
is named after slicing, in the folder chosen in the dialog; with several plates `_plate_N` is
added when the template uses neither `plate_number` nor `plate_name`, so the files do not overwrite
each other.

## Thumbnails

**G-code thumbnails** (`thumbnails`, printer preset) uses the PrusaSlicer syntax
`WIDTHxHEIGHT/FORMAT`, comma-separated:

| Printer | Typical value |
|---|---|
| Klipper / Creality | `96x96/PNG, 300x300/PNG` |
| Prusa MK4 / Core One | `16x16/QOI, 313x173/QOI, 440x240/QOI, 480x240/QOI, 300x300/PNG` |

PNG and QOI are supported; an empty value disables thumbnails. The thumbnails are rendered by a
built-in software renderer (z-buffer, shading, anti-aliasing) from the plate's meshes, in the
filament colour (`filament_colour`).

## Metadata

The header and the `; prusaslicer_config` block use the PrusaSlicer-compatible format, so
**Moonraker / Mainsail / Fluidd / KlipperScreen**, **OctoPrint** and **Prusa** printers show the
thumbnail, estimated time, filament length and weight, filament type and name, layer and first
layer height, first-layer temperatures, nozzle diameter and object height. With the `klipper` flavor
`SET_PRINT_STATS_INFO` makes Mainsail and Fluidd show "layer X of Y".

Moonraker recognises only a fixed list of slicers, so the header also carries the line
`; metadata format: PrusaSlicer via Plyline Slicer <version> on <date>`. Without it older Moonraker
versions (such as the one on the Creality K1) would skip the thumbnail, time and filament data.
Mainsail and Fluidd therefore list the slicer as "PrusaSlicer", version "via Plyline Slicer
<version>".

### Object labels

With **Label objects** (`label_objects`, on by default) every object gets a name and an outline
(convex hull):

- **Klipper:** `EXCLUDE_OBJECT_DEFINE` before the start G-code and `EXCLUDE_OBJECT_START/END` around
  the object's paths – cancel a single object during the print, and **KAMP** adaptive bed meshing
  (`BED_MESH_CALIBRATE ADAPTIVE=1`), Smart Park and adaptive purge. Requires `[exclude_object]` in
  `printer.cfg`. The definitions come *before* the start G-code, so KAMP already knows them.
- **Marlin / Prusa / RepRapFirmware:** `M486` object cancelling.

The outline is simplified with **Object outline tolerance** (`exclude_object_tolerance`, 0.1 mm by
default; Orca's Douglas–Peucker simplification of the instance hull).

## Arc fitting

With **Arc fitting** (`enable_arc_fitting`, process, off by default) runs of at least three
extrusion segments that lie on one circle are written as a single `G2` (clockwise) or `G3`
(counter-clockwise) move with `I`/`J` relative to the start point. A point may deviate from the
circle by at most `resolution` (min. 0.0125 mm) and a chord midpoint by 4× that, the angle must
advance in one direction, the radius is 0.5–2000 mm and one arc spans at most 270°, so straight
lines, polygons and nut-trap hexagons stay as lines. Coordinates are fitted after rounding to the
output precision, so the firmware sees a consistent centre. `E` is computed from the arc length
with the same flow as the straight segments, so the material amount stays the same (within 0.1 % on
a tessellated circle). Spiral vase layers are not fitted.

The time estimator treats an arc as its original segments scaled to the arc length; the preview
still uses the slicer's paths. The firmware must support arcs: **Klipper** needs a `[gcode_arcs]`
section in `printer.cfg`, **Marlin** must be built with `ARC_SUPPORT`; Prusa, Bambu and
RepRapFirmware support them out of the box. PrusaSlicer's `arc_fitting = emit_center` imports as
enabled.

## Z-hop

After a retraction for a travel move the nozzle lifts by `z_hop` (printer, per extruder, can be
overridden by the filament):

| Setting | Key (OrcaSlicer) | Values |
|---|---|---|
| Z hop type | `z_hop_types` | `normal` – straight up, travel, straight down (default); `slope` – Z rises with the start of the travel at `travel_slope` degrees until it reaches the lift height (a short travel rises along its whole length), then goes straight down at the end; `spiral` – one helical turn in place (`G2 Z… I… J…`, radius from `travel_slope`) before the travel, needs arc support in the firmware; `auto` – slope when travelling over a top surface, normal elsewhere. |
| Z hop slope angle | `travel_slope` | Climb angle for slope and spiral lifts, default 3°. |
| Only lift Z above / below | `retract_lift_above`, `retract_lift_below` | Lift only when the layer Z is ≥ above and ≤ below (below 0 = no limit). |
| Lift Z on surfaces | `retract_lift_enforce` | `all` (default); `top_only` – only when the travel starts from top-solid infill or ironing, or passes over the top surface of the current layer; `bottom_only` – only on the first layer; `top_and_bottom`. |

Top surfaces are taken from the top-solid infill and ironing paths of the current layer (a 1 mm grid
including the line width). Orca's `filament_*` overrides of these keys and PrusaSlicer's
`retract_lift_top` (`Only on top` / `All surfaces`) and `travel_ramping_lift` (→ `slope`) are
imported. With several filaments each one uses its own values (after a tool change the lift of the
new filament applies). The time estimator includes the ramps and helices.

Travel moves that cross a spot where an overhang edge of the layer below probably curled up
([slow down for curled perimeters](slicing.md#slow-down-for-curled-perimeters)) always retract and
lift – by `z_hop`, at least 0.2 mm, regardless of the conditions above.

## Embedded configuration

At the end of the file, between `; slicer_config = begin` and `; slicer_config = end`, the program
writes **every setting** used for slicing (after resolving presets, overrides, formulas and your
changes), one `; key = value` per line. The file thus documents exactly how it was made and can be
compared with another G-code with a plain diff.

## Post-processing scripts

*Process → Others → Post-processing scripts* (`post_process`) runs your own programs on the
finished G-code, as in PrusaSlicer and OrcaSlicer. Each non-empty line is one command (lines starting
with `#` are comments):

```text
python3 /home/me/scripts/add_timelapse.py --frames 30
"C:\Program Files\Python312\python.exe" C:\scripts\fix.py
```

- The line is split into a program and arguments like a shell command line: `"…"` groups words with
  spaces (on Linux and macOS also `'…'`, and `\` escapes the next character; on Windows `\` is kept
  as a path separator). The program is started directly, not through a shell – to run a Python script
  name the interpreter (`python`, `python3`) first.
- The path of a **temporary copy of the G-code** is appended as the last argument. The script edits
  that file in place; scripts run one after another in the order of the lines.
- Environment variables (compatible with PrusaSlicer scripts):
  - `SLIC3R_PP_OUTPUT_NAME` – the final file name (the full path when saving, the upload name when
    sending to a printer),
  - `SLIC3R_PP_HOST` – `File` when saving or queuing in the print farm, the printer type
    (`Moonraker`, `Octoprint`, `Prusalink`, …) when sending to a printer,
  - `SLIC3R_<KEY>` – every resolved setting, e.g. `SLIC3R_LAYER_HEIGHT=0.2`,
    `SLIC3R_NOZZLE_DIAMETER=0.4` (per-extruder values separated by commas, booleans as `1`/`0`).
- Scripts run when you **save** the G-code, **send** it to a printer and **add it to the print farm
  queue** – the uploaded file is always the post-processed one. The preview and statistics show the
  G-code before post-processing.
- If a script cannot be started, exits with a non-zero code or runs longer than 10 minutes, the
  error (with the last lines of the script's output) is shown and **nothing is saved or sent**; an
  existing file at the destination is left untouched.

**Safety.** A script can run any program with your permissions, so the app only runs scripts you
trust:

- Scripts you type into an **empty** post-processing field, or changes to scripts you had already
  approved, are trusted at once (when you leave the field).
- Scripts that come from a system preset, an imported OrcaSlicer/PrusaSlicer preset, an imported
  preset file or a Git backup restore – and edits to such scripts that you have not approved yet –
  are shown in a confirmation dialog the first time you save or send. After you allow them, the
  SHA-256 hash of the script text is remembered in `settings.json` in the app data folder and the
  same scripts run without asking again. Any change to the script text needs a new confirmation.
- In the dialog, characters that could hide what really runs are shown as visible codes: control
  characters and invisible Unicode characters as `\u{202E}`, a tab as `\t`, more than three spaces
  in a row as `␣×N`, and lines longer than 200 characters are cut with `… (+N chars)`.
- Scripts containing control characters (other than tab) or invisible Unicode formatting
  characters – text-direction overrides and isolates (U+202A–U+202E, U+2066–U+2069, U+200E,
  U+200F, U+061C), zero-width characters (U+200B–U+200D, U+2060, U+FEFF), Unicode line/paragraph
  separators and similar – **cannot be approved at all**; retype the scripts in the settings
  editor.
- More than 20 commands cannot be approved in the dialog: check the scripts in the settings
  editor, clear the field and paste or type them again.
- While the scripts run, the G-code is written to a new, randomly named temporary file (created
  exclusively, never reusing an existing file or link) next to the destination – so the final
  rename is atomic – or, when sending, in a private temporary folder.

`post_process` is imported from OrcaSlicer (a list of commands) and PrusaSlicer (one text with a
command per line). The command-line tool only runs the scripts with `--allow-post-process`
(see [Command line](cli.md#slice)).

## Ramming before a filament change

On single-nozzle multi-material printers with **Ramming before filament change (MMU)**
(`enable_filament_ramming`) every change on the prime tower looks like PrusaSlicer's wipe tower
output (all moves are in the tower, see [Multi-material printing](multi-material.md#ramming-mmu)):

```gcode
;TYPE:Wipe tower
; CP TOOLCHANGE UNLOAD (ramming)
G1 X131.5 Y112.4 E0.5302 F4170      ; old filament, speed from filament_ramming_parameters
...
G1 E-15 F6000                       ; unloading_speed_start
G1 E-55.3 F5400                     ; 70 % of the way to the cooling tube
G1 E-15.8 F2700
G1 E-7.9 F1620
G1 X140.2 E5 F6600                  ; cooling moves (filament_cooling_moves)
G1 X131.5 E-5 F...
...
G1 E2 F2000                         ; to the parking position (all unload moves: −parking_pos_retraction)
T1                                  ; or the tool change G-code
G1 X131.5 Y112.4 F...               ; back to the lane
; CP TOOLCHANGE LOAD
G1 E18 F180                         ; loading_speed_start
G1 X... E63 F...                    ; loading_speed, moving along the lane
G1 X... E9 F...
```

Each 0.25 s step of the ramming profile extrudes `speed × 0.25` mm³ along the lane at the matching
feed rate (lane width × layer height), so the total ramming volume is the sum of the profile speeds
× 0.25 s (about 20.6 mm³ for PrusaSlicer's default profile). Ramming E counts as used filament;
the unload / load moves do not. `filament_toolchange_delay` adds `G4 S<n>` (and its time to the
estimate). The unload moves add up to exactly −`parking_pos_retraction` (with PrusaSlicer's defaults
91.5 + 5/2 mm to the cooling tube, then 2 mm forward to the parking position at 92 mm), and the
load moves to `parking_pos_retraction` + `extra_loading_move`. With the `bambu` flavor or without
the prime tower no ramming is generated.

## Print time estimation

The time estimate replays the generated moves through a motion planner with acceleration and
deceleration (forward and backward passes), using the printer's machine limits:

- speeds per axis (`machine_max_speed_x/y/z/e`), accelerations (`machine_max_acceleration_*`,
  including *extruding* and *travel*), and the `M204` accelerations from the process;
- **Marlin-style junctions** (jerk, `machine_max_jerk_x/y/z/e`, or the per-feature jerk set in the
  G-code) for all flavors except `klipper`;
- **Klipper's model** for the `klipper` flavor: junction speed from
  **Square corner velocity** (`machine_square_corner_velocity`) via junction deviation, the
  **Minimum cruise ratio** (`machine_min_cruise_ratio`, formerly `max_accel_to_decel`), XY speed
  limited by `max_velocity` as a vector (not per axis), `M204` not clipped to `max_accel`, and
  Klipper's `max_accel` used when no `M204` is set;
- layer slow-down for cooling, filament change load/unload times and retractions are included.

Results: total time, travel time, time and filament **per feature**, the speed of every path (used by
the preview colour modes), filament usage in mm, g and cm³, and the cost when `filament_cost` is set.
For Klipper printers the **Fetch limits** button reads the real limits from the printer – see
[Machine limits from Klipper](printers.md#machine-limits-from-klipper).
