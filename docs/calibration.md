# Calibration

[← README](../README.md)

Open **Calibration…** on the top bar to choose a model. Plyline includes all nine tests.

| What do you want to check? | Choose |
|---|---|
| Dimensions, holes, elephant foot, bridges and pressure advance in one print | [Plyline One](#plyline-one) |
| Which temperature, flow, pressure advance or retraction value prints best | [Calibration tests](#calibration-tests) |
| How much to correct a dimension, hole, first layer or wall thickness | [Measurement wizards](#measurement-wizards) |

Plyline generates the eight dedicated tests when you add them. For these tests, the app offers
to remove existing objects from the plate. Plyline One uses a separate plate.

## Plyline One

![Plyline One rendered from G-code with horizontal holes in the rear bar, vertical holes beside the striped P, and a marked PA tower behind two bridges](images/plyline-one.png)

*This render follows the G-code for the bundled 100 × 60 × 48 mm model, sliced with the
Creality K1 profile, a 0.4 mm nozzle and generic PLA. It shows 240 layers of 0.2 mm each
in a single filament colour. The skirt is omitted.*

### Files and setup

Choose **Calibration → Plyline One → Add to plate** to enable the automatic settings and
measurement wizard. Plyline uses an empty plate or adds one if needed.

| Bundled file | Contents |
|---|---|
| [Plyline-One.3mf](../crates/slicer/assets/Plyline-One.3mf) | Model geometry, seam marks and 11 PA height ranges. Opening this source file directly skips the wizard. |
| [Plyline-One.json](../crates/slicer/assets/Plyline-One.json) | Settings Plyline applies when slicing the calibration plate. No manual import is needed. |

To keep the wizard for later, add the model through **Calibration…** and save your project as 3MF.

Keep the model upright at 100% scale.
Use a 0.4 mm nozzle and firmware that supports pressure advance. The test uses a base layer
height of 0.2 mm, two walls and 15% grid infill. Select your test material as the first filament and check
temperature and flow first. Expand **Automatic settings for this plate** in the dialog or the
calibration bar to compare the active profile with the test. The changes apply only when slicing
the Plyline One plate, including when you reopen a saved calibration project.

- The test disables supports, raft, brim, draft shield, prime tower, timelapse, vase mode,
  ironing, fuzzy skin, hole reshaping and automatic overhang reshaping. It ignores support and color painting, seam blockers
  and manual layer heights. Your saved model and presets keep their settings.
- If [Optimize horizontal holes](slicing.md#optimize-horizontal-holes) is on, the three horizontal
  holes in the rear bar get thinner layers where printer limits allow. The PA bands retain
  their 0.2 mm layers.
- The PA tower seam stays at the rear. Inspect the front corners. The rear bar has
  its own seam marks on the front face, clear of the two ends used for the 46 mm
  measurement. Adaptive PA, scarf seams and
  extrusion rate smoothing are off. Minimum layer time can slow inner paths while the
  outer wall follows the profile speed and volumetric limits.
- With vertical shells and 100% top density, the outlines of the tower and bridge feet start
  inside the last layer of the base. At 0.2 mm layer height, compare layers 19–21 in Preview.
  Layer 19 supports the outlines, layer 20 contains them at Z = 4.0 mm and layer 21 builds on
  them. The 10 and 20 mm bridge spans stay open.
- Temperature, flow ratio, acceleration, shrinkage and dimensional compensation stay in effect.
  The calculator adjusts the current values. If your usual PA exceeds 0.10, use the separate
  pressure advance tower for a wider range.

### Where to measure

Let the print cool, then choose **Enter measurements…**. Leave unmeasured groups blank.

For **Rear bar X (46 mm)**, approach from the back and place the outside jaws on the two
ends of the bar, halfway up. The revised model leaves 7.5 mm between the bar and the PA
tower and a 1.5 mm margin at the left and rear edges. Earlier plates have the same nominal
dimensions with a narrower gap. Create a new Plyline One plate in 0.1.2 or later to get the
updated bar and seam marks. Keep the jaws clear of the front seams when measuring the 12 mm depth.

| Feature in the render | Nominal size | How to check it |
|---|---|---|
| Base and rear bar | 100 × 60 mm and 46 × 12 mm | Measure X and Y halfway up each part. For elephant foot, also measure X at the first layer. |
| Rear bar height | 20 mm | Measure from the underside of the base to the top of the bar, away from the numbers. |
| Vertical holes beside the P | Ø6, Ø10, Ø15 mm | Measure each diameter along X and Y and enter the average. |
| Horizontal holes in the rear bar | Ø6, Ø10, Ø14 mm | Measure from the rear. Enter width and height separately for all three holes. |
| Bridges below the PA label | 10 and 20 mm | Look underneath for sagging strands. |
| Tower wall and striped P | 0.90 mm wall | Check wall uniformity and the gaps between the stripes. Use the [flow test](#calibration-tests) to tune extrusion. |

### Reading the PA tower

1. Find the sharpest front corner without bulges or gaps. Measure straight up from the
   **top of the 4 mm base** beside the tower. The long marks on the left wall are 20, 30 and
   40 mm above that surface. In Preview they correspond to Z = 24, 34 and 44 mm.
2. Enter the measured height to 0.01 mm with a decimal point or comma. Alternatively, select
   a band. The wizard uses the PA printed at that height. For example, **29.35 mm** selects
   **28–30 mm → 0.04**, while **30.00 mm** starts the next band at **0.05**.
3. Use heights from **20.00 to 41.99 mm**. PA starts at 0.00 and increases by 0.01 every
   2 mm. From 42 mm to the top, the last 2 mm use the preset value. Check the printer's PA
   afterwards. A zero preset can leave the firmware at zero.

For a saved 44 mm model, the wizard reads the original bands from the project. Its long
marks are 16, 26 and 36 mm above the same surface. For the new scale, add a fresh Plyline One
plate from **Calibration**.

Review the proposed changes and click **Save to profiles**. Plyline saves the selected PA and
shrinkage values in the active filament profile and the selected compensations in the active
process profile. For each affected system profile, Plyline creates and selects a user copy.
Other unsaved edits stay pending. Choose **Apply only** to try the corrections before saving.

## Calibration tests

![Calibration test models, printed layer by layer](images/calibration-tests.gif)

<sub>The sliced test models building up; [still image of the models](images/calibration-tests.png).</sub>

| Test | Model | Tested setting | Values | Default range |
|---|---|---|---|---|
| **Temperature tower** | 10 mm sections, hottest at the bottom, each with a 45° overhang; grooves mark the section boundaries | **Nozzle temperature** (`nozzle_temperature`) | up to 12 | current temperature ± 15 °C, step 5 |
| **Flow** | separate 20 × 20 × 3 mm tiles, one flow ratio each (the value is in the object name) | **Flow ratio** (`filament_flow_ratio`) | up to 15 | current ratio ± 8 %, step 0.025 |
| **Pressure advance** | hollow 40 × 40 mm tower (walls only), PA increases every 2 mm | **Pressure advance** (`pressure_advance`) | up to 60 | 0 – 0.1, step 0.005 |
| **Retraction** | two 6 × 6 mm pillars 40 mm apart on a common base, length increases every 5 mm | **Retraction length** (`retraction_length`) | up to 16 | 0.2 – 2 mm step 0.2 (Bowden-like values > 2.5 mm: 1 – 6 mm step 0.5) |

How it works: the tested value is put into the object's **height ranges** (or, for the flow test,
into each tile's object settings). They are ordinary [object modifiers](getting-started.md#object-modifiers-and-height-ranges),
so you can inspect and adjust them before slicing. Temperature, pressure advance and retraction are
written into the G-code at the start of each section; flow changes the extrusion of the paths.
The pressure-advance command depends on the G-code flavor: `SET_PRESSURE_ADVANCE ADVANCE=…`
(Klipper), `M900 K…` (Marlin), `M572 S…` (Prusa), `M572 D0 S…` (RepRapFirmware).

After adding the model a **calibration bar** appears under the top bar with instructions
(*how to evaluate?*). Print the test, then:

1. choose the best section/tile in the bar (**Best value**),
2. click **Apply** – the value goes into the current settings as an unsaved change,
3. save the filament preset (or the printer preset for retraction) to keep it.

Recommended order: temperature → flow → pressure advance → retraction.

What to look for:

- **Temperature** – the lowest section with a smooth overhang, no strings between the tower and the
  overhang, the gloss you like and good layer bonding (try breaking the tower at a groove). Too hot:
  strings, drooping overhang, discoloration. Too cold: matte, rough walls and weak layer bonding.
- **Flow** – look at the top surfaces against the light and run a finger over them. Choose the
  smoothest tile: no gaps between lines (too little flow) and no ridges or rough edges (too much).
- **Pressure advance** – look at the corners and the wall right after them: with too little PA the
  corners bulge and the wall after them is thinner; with too much they are rounded or under-filled and
  gaps appear before the corner. Measure the height of the best spot and read the value from the
  table in the bar. Typical: 0.02–0.1 for direct drive, 0.3–1 for Bowden. After the test the printer
  keeps the last value from the tower unless the filament preset sets its own PA (0 = firmware
  value) – restart the firmware (Klipper: `FIRMWARE_RESTART`) or save the value.
- **Retraction** – the lowest section without strings and hairs between the pillars. More
  retraction than needed only slows the print down and can clog the nozzle.

The same mechanism works in your own models: temperature, pressure advance, retraction length and
speed, and flow set in a height range or in object settings change the G-code from that height on.

From the command line: `plyline-cli calib temperature|flow|pa|retraction` (see [CLI](cli.md#calib)).

## Measurement wizards

![Measurement wizard models](images/calibration-wizards.png)

Print the model with the settings you use every day, let it cool down, click **Enter
measurements…** in the calibration bar and type the values measured with calipers (mm, to 0.01).
The wizard shows the current value, the new value and an explanation for every setting before
anything is applied. **Apply** puts the new values into the unsaved changes – save the filament
preset (shrinkage, flow) or the process preset (compensations) to keep them. Ideally print the test
again to check.

### Dimensions and holes

Model: two bars, 60 × 12 × 20 mm along X and along Y, and three 6 mm high blocks with Ø6, Ø10 and
Ø15 mm vertical holes.

Measure the length and width of both bars, the height (on a bar, above the first layer) and,
optionally, the hole diameters (in two directions, enter the average). For each axis the wizard
solves *measured = scale × nominal + 2 × offset* from the long and short dimension, so scaling
(shrinkage) and the per-side contour error are separated:

| Result | Setting |
|---|---|
| XY scale (average of X and Y) | **Shrinkage (XY)** (`filament_shrink`) |
| Z scale | **Shrinkage (Z)** (`filament_shrinkage_compensation_z`) |
| Per-side contour error | **XY contour compensation** (`xy_contour_compensation`) |
| Hole error after scaling | **XY hole compensation** (`xy_hole_compensation`) |

If the X and Y scales differ by more than 0.3 % the wizard warns that the cause is more likely
mechanical (belts, steps/mm) than filament shrinkage.

#### Printer axis calibration (optional)

Below the results, the collapsible **Printer axis calibration** section computes corrected X/Y
values for the printer firmware from the same per-axis scale (*measured / nominal*, with the
contour error already removed). Choose **Klipper** or **Marlin** and enter the current values:

| Firmware | Current value | New value | Config lines |
|---|---|---|---|
| Klipper | `rotation_distance` from `[stepper_x]` / `[stepper_y]` in `printer.cfg` | old × measured / nominal | `rotation_distance: 39.88` in each section, then `FIRMWARE_RESTART` |
| Marlin | steps/mm from the `M92` line of `M503` | old × nominal / measured | `M92 X80.24 Y80.11` and `M500` (save to EEPROM) |

Only axes with an error above 0.5 % get a new value. **Copy** puts the lines on the clipboard –
nothing is sent to the printer. The wizard explains how to read the result:

- **Both axes within ±0.5 %** – normal shrinkage; leave the axes alone and use the shrinkage setting.
- **X and Y off by a similar amount** (same direction, within 0.3 %) – most likely filament
  shrinkage, not steps; use the shrinkage setting.
- **X and Y off by different amounts** – likely an axis problem (steps, belt, pulley); check belt
  tension first and correct only the axis with the large error.

Do not apply an axis correction together with the shrinkage and compensation values from the same
print – both would correct the same error twice. Correct the axes first, print the test again and
then set shrinkage from the new measurement. Only correct an axis when the error is repeatable
between prints. On CoreXY printers (Bambu Lab, Voron…) both motors move X and Y together, so a
different error in X and Y points to belts rather than steps.

### Horizontal holes

Model: three blocks with Ø6, Ø10 and Ø14 mm holes parallel to the bed, printed without supports.
Measure each hole's width (horizontal) and height (vertical). The top of a horizontal hole is printed
like a bridge and sags, so the hole comes out lower than wide; the average difference becomes
**Horizontal hole sag compensation** (`horizontal_hole_compensation`), which raises ceilings over
empty space. It is applied in whole layers. Very different sag between the holes suggests checking
bridge cooling and bridge speed. Keep **Optimize horizontal holes** at the same setting for the
test and your parts. With optimization enabled, Plyline distributes the correction along the
upper arc of a detected opening. Check the last few layers below the bridge in Preview.

### Elephant foot

Model: a 20 × 20 × 10 mm cube. Measure the width at the very bottom (first layer, with the tips of
the caliper jaws) and at mid-height. Half of the difference is added to **Elephant foot
compensation** (`elephant_foot_compensation`).

### Flow from wall

Model: a 30 × 30 × 15 mm box printed with 2 walls, no infill and no top. Measure the wall thickness
on all four sides at half height and enter the average. The expected thickness of two touching lines
is `outer width + inner width − layer height × (1 − π/4)`; the ratio expected / measured corrects
the **Flow ratio** (`filament_flow_ratio`). A difference over 15 % triggers a warning to re-check the
measurement and the filament diameter.
