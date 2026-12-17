// SPDX-License-Identifier: AGPL-3.0-or-later
// Pomoc (F1): tematy i opisy ustawień. Składnia tekstu: akapity rozdzielone pustą linią,
// linie „- ” to lista, **pogrubienie**, `kod`, [[klucz_ustawienia]] i [[#temat]] to odnośniki,
// akapit [[img:nazwa]] to ilustracja z help-images.ts.
// Teksty są po angielsku i tłumaczone przez t() przy każdym odczycie (gettery), więc zmiana
// języka działa bez przeładowania. Tłumaczenia: lang/<kod>.json (klucz = tekst angielski).

import { figure } from "./help-images";
import { t } from "./i18n.svelte";

/** Akapity tematu (każdy tłumaczony osobno) → jeden tekst. */
const md = (...blocks: string[]) => blocks.join("\n\n");

export const CATEGORY: Record<string, string> = {
  get "printer.general"() { return t("General"); },
  get "printer.extruder"() { return t("Extruder"); },
  get "printer.limits"() { return t("Machine limits"); },
  get "printer.gcode"() { return t("G-code"); },
  get "filament.basic"() { return t("Basic"); },
  get "filament.temperature"() { return t("Temperatures"); },
  get "filament.cooling"() { return t("Cooling"); },
  get "filament.gcode"() { return t("G-code"); },
  get "process.quality"() { return t("Quality"); },
  get "process.walls"() { return t("Walls and shells"); },
  get "process.infill"() { return t("Infill"); },
  get "process.speed"() { return t("Speeds"); },
  get "process.acceleration"() { return t("Accelerations"); },
  get "process.support"() { return t("Supports"); },
  get "process.adhesion"() { return t("Adhesion"); },
  get "process.advanced"() { return t("Advanced"); },
  get "process.multimaterial"() { return t("Multi-material"); },
};

export interface HelpTopic {
  id: string;
  title: string;
  body: string;
}

export const TOPICS: HelpTopic[] = [
  {
    id: "start",
    get title() { return t("Getting started"); },
    get body() {
      return md(
        t("The program is organized into three tabs at the top of the window: **Prepare**, **Preview** and **Device**."),
        t("- **Prepare** – add models (the “Add model…” button, Ctrl+O, or drag STL/OBJ/3MF/STEP files onto the window), arrange them on the bed, and choose the printer, filament and process on the left.\n- **Slice plate** (Ctrl+R) – the program splits the models into layers and generates G-code. After slicing it switches to the preview.\n- **Preview** – layers and toolpaths colored by feature type, speed or line width; layer and nozzle-movement sliders, print time and filament usage.\n- **Save** (Ctrl+S) saves a 3MF project: models with their positions, the selected presets and unsaved setting changes. The file can also be opened in PrusaSlicer, Orca and Bambu Studio (geometry only). A dot next to “Save” and in the window title means there are unsaved changes.\n- **Export G-code…** saves the file, and **Send to printer…** sends it over the network (see [[#device]])."),
        t("Settings are layered: defaults → printer preset → filament → process → your unsaved changes. Every value shows where it comes from (see [[#settings]])."),
      );
    },
  },
  {
    id: "keys",
    get title() { return t("Keyboard shortcuts"); },
    get body() {
      return md(
        t("- **F1** – help; when the cursor is in a setting field, opens that setting's description.\n- **Ctrl+O** – add model.\n- **Ctrl+S** – save project (3MF), **Ctrl+Shift+S** – save as, **Ctrl+Shift+O** – open project.\n- **Ctrl+R** – slice plate.\n- **W / E / S / F** – move, rotate, scale, “lay flat” (Prepare tab).\n- **A** – arrange objects on the bed.\n- **Ctrl+A** – select all, **Esc** – deselect.\n- **Ctrl+D** – duplicate selection, **Delete** – delete selection.\n- In the preview: **↑ / ↓** change the layer, **← / →** move the nozzle along the toolpaths.\n- Printer camera: double-click or ⛶ – enlarge, **Esc** – close."),
      );
    },
  },
  {
    id: "settings",
    get title() { return t("Settings, presets and formulas"); },
    get body() {
      return md(
        t("Every setting belongs to one preset type: **printer** (machine and G-code), **filament** (material, temperatures, cooling) or **process** (quality, walls, infill, speeds, supports)."),
        t("The tag to the right of a value tells where it comes from: *default*, *printer*, *filament*, *process* or *unsaved* (changed by you). The ↺ button restores the value from the preset."),
        t("**Formulas.** A value starting with `=` is calculated from other settings, e.g. `=line_width` or `=nozzle_diameter * 1.125`. Such fields are marked with ƒ. Typing a plain number replaces the formula."),
        t("**Levels.** The “Simple / Advanced / Expert” list hides less frequently used options. Search always looks through all of them."),
        t("The **?** sign next to a setting name opens its description in this window."),
      );
    },
  },
  {
    id: "supports",
    get title() { return t("Supports"); },
    get body() {
      return md(
        t("Enable [[enable_support]] and choose [[support_type]]:"),
        t("- **normal** – classic vertical supports under overhangs: a dense interface directly under the model and a sparser base.\n- **tree** – tree supports: branches merge into trunks, avoid the model and use less material. An interface is generated only under wide overhangs; gentle slopes get just the branch tips."),
        "[[img:support_types]]",
        "[[img:overhang]]",
        "[[img:support_gap]]",
        t("Key parameters: [[support_threshold_angle]] (from which angle an overhang needs support), [[support_top_z_distance]] (the gap that lets the support be broken off), [[support_object_xy_distance]] and [[support_on_build_plate_only]]."),
      );
    },
  },
  {
    id: "paint",
    get title() { return t("Painting seams and supports"); },
    get body() {
      return md(
        t("The **Paint** tool (brush icon in the toolbar on the left of the view, key **P**) marks parts of the model surface. Choose a mode in the panel, then click or drag over the model; hold **Shift** to erase. Dragging off the model rotates the view as usual."),
        t("- **Seam** – the outer wall starts and ends in the painted area wherever a layer crosses it (e.g. on a sharp edge at the back). Elsewhere the seam follows [[seam_position]].\n- **Support enforcer** – painted overhangs get support even when they are steeper than [[support_threshold_angle]]. Enforcers work even with [[enable_support]] off – then only the painted places get support.\n- **Support blocker** – no support under the painted area.\n- **Erase** – removes paint of every kind."),
        t("The **Brush** slider sets the radius in mm: the part of the surface within the radius of the pointer is painted (0 = the whole triangle under the pointer). Triangles crossed by the edge of the brush are split into smaller pieces, so the stroke follows the brush precisely even on a coarse mesh. **Ctrl+Z** undoes the last stroke, **Ctrl+Y** (or **Ctrl+Shift+Z**) redoes it – also with the arrow buttons in the panel. **Clear** removes the paint of the selected objects."),
        t("Paint is saved in the 3MF project and is compatible with PrusaSlicer and OrcaSlicer / Bambu Studio both ways, including triangles split by the brush."),
      );
    },
  },
  {
    id: "modifiers",
    get title() { return t("Modifiers and height ranges"); },
    get body() {
      return md(
        t("Each object can have **its own settings**, different from the rest of the plate. Select an object – the **Object modifiers** panel appears in the bottom-right corner of the view."),
        t("- **Object settings** – e.g. 4 walls and 40% infill only for this part, while the rest of the plate stays unchanged. Quality, wall and infill settings are available ([[wall_loops]], [[sparse_infill_density]], [[sparse_infill_pattern]], [[top_shell_layers]], line widths, [[ironing_type]]…).\n- **Height ranges** – settings applied only between two heights of the object (in mm from the bed), e.g. denser infill under a thread or thinner layers ([[layer_height]]) on a rounded top. Layers are shared by the whole plate, so a layer height from a range applies at that height to all objects."),
        t("An object with modifiers is marked with ⚙ in the list. Modifiers are saved in the project (Ctrl+S). Settings that concern the whole print – first layer, supports, skirt, seam, speeds, temperatures – are always shared."),
        t("If objects with different settings overlap, the common part will be printed twice – the program will warn you about it."),
      );
    },
  },
  {
    id: "import",
    get title() { return t("Importing profiles from OrcaSlicer and PrusaSlicer"); },
    get body() {
      return md(
        t("The **⇩** button on the *Printer* card opens the preset import from OrcaSlicer and PrusaSlicer. The program finds the installed programs by itself: vendor profiles (over a thousand printers in each) and your own presets. Each printer shows which program it comes from."),
        t("- **Printers** – select your printer (your own printers are selected initially and shown in bold). It comes with the vendor's matching filaments and processes, and from Orca also the filaments you have enabled there.\n- **Your filaments and processes** – presets you created, e.g. “PLA Hyper”. All of them are imported by default; uncheck the ones you don't want.\n- **From file…** – presets exported from Orca (`.json`, `.orca_printer`, `.orca_filament`) or from PrusaSlicer (`.ini`: a single preset, a config bundle from *Export Config Bundle* or a full config from *Export Config*). Printers they contain appear in the list, and filaments and processes among your presets.\n- **Choose folder…** – another copy of the program, e.g. a portable version, a data directory or a directory with vendor profiles."),
        t("Imported presets are listed in a separate **Imported** group (your presets saved in this program are in the **User** group). Settings with no equivalent in this program are skipped, and missing ones are taken from the generic presets. Start and end G-code is carried over together with `{if}…{endif}` blocks, `condition ? a : b` expressions, `=~ /…/` patterns and PrusaSlicer and Orca variables. Importing the same printer again updates its presets."),
      );
    },
  },
  {
    id: "calibration",
    get title() { return t("Calibration tests"); },
    get body() {
      return md(
        t("The **Calibration…** button on the top bar adds a ready-made test model to the plate. The value being tested is set in the object's height ranges (or in the settings of the individual objects), so you can see it and adjust it in the object settings. The default range is based on the current filament settings."),
        t("- **Temperature tower** – 10 mm sections, hottest at the bottom, each with a 45° overhang; grooves mark the section boundaries ([[nozzle_temperature]]).\n- **Flow** – separate 20 × 20 mm tiles, each with a different flow ratio; judge the top surface ([[filament_flow_ratio]]).\n- **Pressure advance** – a hollow 40 × 40 mm tower, PA increases every 2 mm; judge the corners ([[pressure_advance]]). The command depends on the printer firmware: `SET_PRESSURE_ADVANCE` (Klipper), `M900 K` (Marlin), `M572` (RepRapFirmware, Prusa).\n- **Retraction** – two pillars on a common base, the retraction length increases every 5 mm; judge the strings between the pillars ([[retraction_length]])."),
        t("After printing, choose the best section in the calibration bar (below the top bar) and click **Apply** – the value goes into the current settings; save the filament preset (or the printer preset – for retraction) to keep it. Order: temperature first, then flow, pressure advance and retraction."),
        t("The same ranges also work in your own models: temperature, pressure advance, retraction length and speed, and flow set in a height range or in the object settings change the G-code from that height on."),
      );
    },
  },
  {
    id: "travel",
    get title() { return t("Travel moves"); },
    get body() {
      return md(
        t("A travel move is a nozzle movement without extrusion. On every travel over empty space the filament is retracted (retraction, [[retraction_length]]) and the nozzle lifts ([[z_hop]]) so it doesn't pull strings or catch on the print – this costs time."),
        t("- [[reduce_infill_retraction]] – travel moves that don't leave the model are done without retraction. On a typical print most retractions disappear (e.g. from almost 2000 to about 150 on a dome).\n- [[reduce_crossing_wall]] – a travel move that would cross an outer wall goes around it inside the model."),
        t("The area allowed for travel ends at the centerline of the outer wall, so the nozzle never moves over the model's outer surface. Travel moves to other objects and to supports always retract."),
      );
    },
  },
  {
    id: "thin",
    get title() { return t("Thin walls and gaps (variable-width lines)"); },
    get body() {
      return md(
        t("Regular walls have a constant width, so where the model is not a multiple of the line width something is left over: a fragment that is too narrow disappears, and a gap remains between the walls."),
        "[[img:thin]]",
        t("- **Thin walls** ([[detect_thin_wall]]) – a fragment narrower than a wall line (the tip of a star, a thin rib, a stroke of a letter) is printed with a line running along its middle; the line width changes with the thickness of the fragment.\n- **Gap fill** ([[gap_fill]]) – a gap between walls or in a sharp corner gets a line as wide as the gap (white in the preview, type “Gap fill”)."),
        t("The program determines the middle and width of narrow areas from their medial axis (a triangulation of the outline). A variable-width line is split into short constant-width segments printed one after another without travel moves. In the preview colored by line width you can see the width change smoothly."),
        t("**Wall generator** ([[wall_generator]]): with **arachne** (default, as in Cura, PrusaSlicer 2.5+ and OrcaSlicer) the walls themselves change width to fill the part – a thin rib gets one or two walls as wide as needed, and where the part gets thicker another wall appears with a short transition. Gap fill is then rarely needed. With **classic** the walls have a constant width and the leftovers are filled as above. Parts where all walls fit at their normal width are identical in both modes."),
      );
    },
  },
  {
    id: "brick",
    get title() { return t("Brick layers"); },
    get body() {
      return md(
        t("With regular slicing all perimeters (walls) have the same width on every layer, so the seams between neighboring perimeters lie exactly one above another. They form a vertical plane of weakness in the wall: the print delaminates more easily along it."),
        "[[img:brick]]",
        t("The [[brick_layers]] option turns the perimeters into a “brick wall”: on every other layer **one perimeter fewer** is printed, but wider. E.g. 3 × 0.45 mm alternates with 2 × ~0.65 mm. The width is chosen so that the outer surface and the infill boundary stay in place. The seams between perimeters then alternate, like the joints in a brick wall."),
        t("- Works from 2 walls ([[wall_loops]]); gives the best results with 3 or more.\n- The first layer stays regular.\n- In very narrow places where the wider perimeters don't fit, regular ones are used.\n- A wider line needs more flow: check [[filament_max_volumetric_speed]]."),
      );
    },
  },
  {
    id: "scarf",
    get title() { return t("Scarf joint seam"); },
    get body() {
      return md(
        t("A normal wall loop starts and ends at one point – a small blob or gap (the seam) stays there. With the **scarf joint seam** ([[seam_slope_type]]) the beginning and the end of the loop are cut at a slant, like a scarf joint in carpentry, and overlap:"),
        t("- the loop starts low – [[seam_slope_start_height]] above the previous layer – and the nozzle rises to the top of the layer over [[seam_slope_min_length]] (or the whole loop – [[seam_slope_entire_loop]]); the flow grows with the height of the gap, in [[seam_slope_steps]] steps;\n- the rest of the loop is printed normally;\n- at the end the nozzle passes over the ramp once more at full height with decreasing flow – it adds exactly the material that the ramp was missing."),
        t("In the G-code the ramp is a series of `G1 X… Y… Z… E…` moves. The first layer and spiral vase layers have no ramp. Works best with [[seam_position]] = aligned or rear."),
      );
    },
  },
  {
    id: "metadata",
    get title() { return t("Thumbnails and G-code metadata"); },
    get body() {
      return md(
        t("At the beginning of the G-code file the program writes metadata in a PrusaSlicer-compatible format. Thanks to this Klipper (Moonraker, Mainsail, Fluidd, KlipperScreen), OctoPrint and Prusa printers show:"),
        t("- a model thumbnail – sizes and formats from [[thumbnails]], e.g. `96x96/PNG, 300x300/PNG` (Creality/Klipper) or `16x16/QOI, 313x173/QOI, 440x240/QOI, 480x240/QOI, 300x300/PNG` (Prusa MK4/Core One); PNG and QOI are supported;\n- estimated time, filament usage (mm and g), filament type and name, layer and first layer height, first layer temperatures, nozzle diameter and object height;\n- the layer count: with the **klipper** flavor the `SET_PRINT_STATS_INFO TOTAL_LAYER` / `CURRENT_LAYER` commands are added, so Mainsail and Fluidd show “layer X of Y”."),
        "[[img:kamp]]",
        t("**Object labels** ([[label_objects]]) – each object on the plate gets a name and an outline:"),
        t("- **Klipper**: `EXCLUDE_OBJECT_DEFINE` (before the start G-code) and `EXCLUDE_OBJECT_START/END` around the object's toolpaths. Lets you cancel a single object during the print, and **KAMP** uses the outlines for adaptive bed meshing (`BED_MESH_CALIBRATE ADAPTIVE=1`), Smart Park (parking next to the print while heating) and adaptive purge. Requires `[exclude_object]` in printer.cfg.\n- **Marlin / Prusa / RepRapFirmware**: `M486` (object cancelling)."),
      );
    },
  },
  {
    id: "device",
    get title() { return t("Device: network printers"); },
    get body() {
      return md(
        t("The **Device** tab connects to printers on the local network:"),
        t("- **Klipper (Moonraker)** – full support: status, camera, motion and temperature control, console with printer responses, files with thumbnails, history, macros, emergency STOP.\n- **OctoPrint** – status, camera, control, console (without responses), files.\n- **PrusaLink** – status, upload, pause, resume, cancel.\n- **Bambu Lab (LAN)** – status (with layers, chamber temperature and HMS messages), camera (X1 and H2D after enabling “LAN Only Liveview” on the printer), upload with print start, pause, resume, cancel, G-code console and control. Requires the serial number and access code from the printer screen; newer firmware requires LAN mode with developer mode enabled. G-code is sent as a `.gcode.3mf` package (plate G-code with MD5, thumbnail and filament list, as exported by Bambu Studio) over FTPS and started with the `project_file` command. Filaments are matched to the AMS slots by type and colour (exact colour first); a single filament that matches the external spool better, or matches nothing, prints from the external spool; without type information filament 1 → slot 1, 2 → slot 2… The printer profile must have a start G-code intended for Bambu.\n- **Creality (stock firmware)** – K1/K2/Ender-3 V3/Hi without root: status, upload with start, pause, resume, cancel, G-code console, camera (MJPEG, port 8080). No password – like Creality Print on the local network. Add a rooted printer with Moonraker as Klipper.\n- **Marlin over USB** – a printer on a cable: G-code is sent line by line with line numbers and checksums (resent on transmission errors), status with temperatures, layer and progress, console with responses, pause (stops sending), cancel (turns off heating), emergency STOP. The program must stay open until the print finishes; don't change this printer's settings during the print.\n- **Duet (RepRapFirmware)** – Duet 2/3 with RepRapFirmware 3, standalone or with a Raspberry Pi (SBC, detected automatically): status with temperatures, progress, layers and time left, upload with print start, pause, resume, cancel, console with printer responses, files, camera from Duet Web Control settings, emergency STOP. Password only if set with M551.\n- **Repetier-Server** – status, upload with print start, pause, resume, cancel, G-code console (without responses), files, camera. Requires an API key; with several printers on one server enter the printer slug."),
        t("**Adding:** “+ Add” → “Search for printers on the network” (mDNS, subnet scan for the Creality port 9999, Bambu Lab announcements and USB ports) or enter the IP address. The API key and password are stored in the system credential store, not in a file."),
        t("**Filaments in the printer:** for Bambu Lab (AMS slots and external spool holder), Creality (CFS in the K2 and external spool holder) and Klipper with Spoolman (active spool) the card shows the material, color, name and remaining amount. **Use** selects the filament preset in the slicer that best matches the spool (same material, compatibility with the selected printer, words from the name such as the vendor or “Matte”)."),
        t("**Sending:** after slicing use “Send to printer…”. If the printer has an assigned preset different from the one used for slicing, the program warns you before sending."),
        t("**Safety:** motion commands are blocked during a print. The **STOP** button sends an immediate emergency stop (M112) without asking; the firmware must be restarted afterwards."),
      );
    },
  },
  {
    id: "multimaterial",
    get title() { return t("Multi-color printing"); },
    get body() {
      return md(
        t("Several filaments in one print (AMS in Bambu, CFS in Creality, MMU in Prusa, printers with multiple toolheads):"),
        t("- On the **Filament** card click **+ filament** – each filament has a number, a color (click the square) and a preset.\n- In the **Objects** list choose the object's filament number next to its name. The 3D view shows objects in their filament colors.\n- In the **Device** tab the **Use all** button sets filaments 1, 2, 3… according to the AMS/CFS slots (with colors).\n- On a filament change the program inserts the tool change G-code from the printer settings (or just `T1`, `T2`…) and prints a **prime tower** ([[enable_prime_tower]], [[prime_volume]]).\n- Preview: the **Filament** color mode shows what each filament prints, and the summary shows the usage of each and the number of changes.\n- The filament for walls, infill and supports can be set separately ([[wall_filament]], [[support_interface_filament]])."),
        t("**Purge volumes.** Each change purges the amount from the purge matrix (**Purge volumes…** on the Filament card: from → to, in mm³ or mm of filament, calculated from the colours on request) times [[flush_multiplier]]; without a matrix every change purges [[prime_volume]]. At least [[filament_minimal_purge_on_wipe_tower]] always goes to the tower. With [[flush_into_infill]], [[flush_into_support]] or [[flush_into_objects]] part of the purge is printed into the sparse infill, the supports or a sacrificial object instead of the tower, right after the change; the preview shows it as **Purge into objects** and the summary splits the purge into tower, objects and printer."),
        t("**Soluble supports.** Mark the filament as soluble ([[filament_soluble]]) and choose it for the support interface only ([[support_interface_filament]] – cheaper, the base stays in the model filament) or for the whole support ([[support_filament]]). The interface then touches the model without a gap and is printed solid, as in OrcaSlicer – no need to change the gaps by hand. A single nozzle needs the prime tower, otherwise the soluble filament mixes with the model."),
        t("**Printers with separate nozzles** (IDEX, tool changer – [[single_extruder_multi_material]] off) do not mix filaments: the tower only primes the nozzle with [[prime_volume]] after a change and the purge matrix is not used. [[ooze_prevention]] lowers the idle nozzle's temperature by [[standby_temperature_delta]]."),
        t("Filament setting changes in the editor (✎) apply to filament 1; the others use the settings of their presets and the color from the list."),
        t("The printer must support `T` commands: Bambu with AMS and Creality with CFS handle them by themselves; Klipper without a filament changer will report an unknown command – in that case enter your own [[toolchange_gcode]]."),
      );
    },
  },
  {
    id: "farm",
    get title() { return t("Dashboard, job queue and history"); },
    get body() {
      return md(
        t("The **Dashboard** (the first item in the printer list in the **Device** tab) shows all printers at once: state, progress, layer, time remaining and temperatures. Clicking a name opens the details and controls. A background monitor refreshes the state every few seconds, also while you work in another tab. Marlin printers over USB are polled only after the connection is opened, because opening the port resets the board."),
        t("**Queue:** after slicing choose “Send to printer…” → **To queue**. A job can go to a specific printer or to **any printer with the preset** used for slicing (assign the preset in the printer settings), also in several copies. With **Send automatically** enabled, the program uploads and starts the job when a printer is idle."),
        t("**Empty plate:** after a print finishes or is cancelled, the printer waits for the **✓ Plate empty** confirmation. The queue will never start a print on a plate with the previous print still on it."),
        t("**History** records the prints of all printers (including those started from the printer screen) while the program is open: start, duration, time estimated by the slicer, filament usage and result."),
        t("System **notifications**: print finished, error, pause (e.g. filament change), queued job started and upload error. You can turn them off on the dashboard."),
      );
    },
  },
  {
    id: "camera",
    get title() { return t("Camera"); },
    get body() {
      return md(
        t("The camera address is taken from the printer settings (Moonraker: camera list, OctoPrint: camera settings). It can also be entered manually in the printer edit window, e.g. `http://192.168.1.50:8080/?action=stream`."),
        t("The preview works in **adaptive mode**: the program downloads successive snapshots (`?action=snapshot`) and shows each one only after it is fully downloaded. So there is no stuttering and no gray or black bands from incomplete frames of the MJPEG stream. The counter in the corner shows the actual frame rate. When the camera doesn't provide snapshots, the regular stream is used."),
      );
    },
  },
  {
    id: "preset-updates",
    get title() { return t("Preset updates and snapshots"); },
    get body() {
      return md(
        t("The built-in printer, filament and process presets come in vendor packages (Prusa, Bambu Lab, Creality, generic). Newer versions of a package can be downloaded without updating the program: **Preset manager → Updates & snapshots → Check for updates**. At startup the program checks by itself at most once a day (this can be turned off there); when something new is available, a bar at the top of the window lists the packages with their change notes. Nothing is installed until you confirm."),
        t("Before installing, the program takes a **snapshot** of your configuration: your own presets, the installed package versions and the selected presets. Every downloaded package is checked (SHA-256 checksum, allowed file types, every preset validated) before it replaces the previous version. An installed package is used only while it is newer than the one built into the program."),
        t("Snapshots can also be taken by hand and restored from the same panel; restoring first saves the current state as another snapshot. The last 20 snapshots are kept. **Update source** lets you point to your own server or a folder (`file://…`) with a `profiles-index.json` file."),
      );
    },
  },
];

/** Opisy ustawień (klucz → tekst w tej samej składni co tematy). */
export const SETTING_HELP: Record<string, string> = {
  // Wiele filamentów
  get extruder() { return t("Which filament from the list on the left the object is printed with. It's most convenient to set it in the object list (the number field next to the name). See [[#multimaterial]]."); },
  get wall_filament() { return t("Filament for walls (perimeters); 0 = the object's filament. Lets you e.g. print the walls in one color and the inside with a cheaper filament."); },
  get sparse_infill_filament() { return t("Filament for sparse infill; 0 = the object's filament."); },
  get solid_infill_filament() { return t("Filament for solid infill and top and bottom surfaces; 0 = the object's filament."); },
  get support_filament() { return t("Filament for supports; 0 = current (supports are printed with whatever filament is in the nozzle at the moment – no extra changes). A soluble filament here makes the whole support soluble: it touches the model without gaps (top and bottom), and the interface uses it too unless set separately."); },
  get support_interface_filament() { return t("Filament for the support interface touching the model; 0 = current. A soluble or “releasing” filament (e.g. PETG under PLA) makes supports easier to remove. With a soluble filament (soluble interface only, the base in a cheaper filament) the interface touches the model without a gap and is printed solid – the top Z distance and the interface spacing are ignored."); },
  get enable_prime_tower() { return t("Prime tower: after each filament change the new filament flushes the remains of the previous one in a tower next to the models instead of in the model. Without it the first millimeters of the new color may be mixed with the old one."); },
  get prime_volume() { return t("How much filament (mm³) to purge after each change when no purge matrix is set ([[flush_volumes_matrix]]). Going from a dark to a light color needs more (100–300 mm³); 45 mm³ ≈ 19 mm of 1.75 mm filament. Bambu printers flush the nozzle themselves – the tower gets this volume. Printers with separate nozzles always prime this volume."); },
  get flush_volumes_matrix() { return t("Purge volume (mm³) for each pair of filaments: row = previous filament, column = next one, row by row. Edit it with **Purge volumes…** on the Filament card – there you can also see it in mm of filament and calculate it from the colours (OrcaSlicer formula). Empty = every change purges [[prime_volume]]. Not used by printers with separate nozzles."); },
  get nozzle_volume() { return t("Volume of the nozzle and hotend between the filament cutter and the nozzle tip (mm³), as in OrcaSlicer. **Calculate from colours** in the purge volumes adds it to every value, because that much of the old filament is always left in the nozzle. 0 = not added."); },
  get flush_multiplier() { return t("Multiplies all values of the purge matrix, e.g. 1.2 when a colour still shows through after the change."); },
  get flush_into_infill() { return t("Part of the purge is printed into this object's sparse infill instead of the prime tower – right after the change, so the mixed colour ends up inside the model. Only infill that cannot be seen from outside is used: the object needs at least 2 walls, and the walls of the layer must already be printed in another filament, so thin walls never show the mixed colour. Not with soluble filaments."); },
  get flush_into_support() { return t("Part of the purge is printed into supports printed with the current filament (support filament 0), instead of the prime tower. Supports are removed anyway, so the mixed colour does not matter."); },
  get flush_into_objects() { return t("The whole object is a sacrificial one: it is printed with whatever filament is being purged, so the purge fills it instead of the prime tower. Use it for a throw-away part (e.g. a test piece) – its colour will be mixed. Needs the prime tower."); },
  get filament_minimal_purge_on_wipe_tower() { return t("At least this much of the new filament (mm³) goes to the prime tower after a change, even when the rest of the purge goes into infill, supports or objects – the tower layer has to be printed and the first, most mixed extrusion should stay off the model."); },
  get ooze_prevention() { return t("Printers with separate nozzles: the nozzle that is not printing is cooled by the standby temperature difference, so it does not ooze, and heated back before its next use."); },
  get standby_temperature_delta() { return t("How much the idle nozzle's temperature changes with ooze prevention (negative = cooler), as in PrusaSlicer."); },
  get prime_tower_width() { return t("Tower width (X). The depth follows from the purge volume."); },
  get prime_tower_brim_width() { return t("Brim around the tower on the first layer – a tall, narrow tower detaches easily."); },
  get wipe_tower_x() { return t("Tower position (bottom-left corner). -1 = automatic, as close to the models as possible in free space; the program moves a tower that overlaps a model."); },
  get wipe_tower_y() { return t("Tower position (bottom-left corner). -1 = automatic."); },
  get mmu_segmented_region_max_width() { return t("How deep a painted colour reaches into the model from the painted surface. Inside that, the object's own filament is used (or the colour painted on most of the outline). 0 = to the middle of the model, like PrusaSlicer's default; a few millimetres saves filament changes and purging in large models."); },
  get mmu_segmented_region_interlocking_depth() { return t("Every other layer the painted region is this much shallower, so the colours interlock vertically. 0 = off; ignored when the colour depth is 0 or not larger than this."); },
  get interlocking_beam() { return t("Where objects printed with different filaments touch, interleaved beams of both materials are generated across the boundary so the parts lock together mechanically. Useful for materials that do not bond well (e.g. PLA with TPU or PETG). The structure stays inside the model, away from its outer surfaces."); },
  get interlocking_beam_width() { return t("Width of one interlocking beam. A cell of the structure is two beams wide – one of each filament."); },
  get interlocking_orientation() { return t("Rotation of the interlocking grid. An angle that is not parallel to the boundary makes the beams cross it."); },
  get interlocking_beam_layer_count() { return t("Height of a beam in layers. After this many layers the beams turn by 90°, so the two materials hook into each other."); },
  get interlocking_depth() { return t("How far from the boundary between the filaments the structure reaches, in cells (one cell = two beam widths)."); },
  get interlocking_boundary_avoidance() { return t("Distance of the structure from the outer surfaces of the model (sides, bottom and top), in cells. Keeps the interleaved beams invisible."); },
  get single_extruder_multi_material() { return t("A single nozzle fed with successive filaments by a feeder (AMS, CFS, MMU). The number of filaments then follows from the filament list, and the nozzle temperature changes together with the filament. Turn off for printers with multiple toolheads (IDEX, tool changer)."); },
  get machine_load_filament_time() { return t("Time to load filament on a change – for print time estimation."); },
  get machine_unload_filament_time() { return t("Time to unload filament on a change – for print time estimation."); },
  get enable_filament_ramming() { return t("Before a filament change on a single-nozzle multi-material printer (Prusa MMU and similar), the old filament is pushed out in quick, increasing bursts on the prime tower so its tip forms a thin, clean point, then pulled back through the cooling tube and moved back and forth to cool. Needs the prime tower. Not used with Bambu Lab printers – the AMS cuts the filament itself."); },
  get cooling_tube_retraction() { return t("Distance from the nozzle tip to the middle of the cooling tube. After ramming the filament is pulled back this far."); },
  get cooling_tube_length() { return t("Length of the cooling tube – the distance of the back-and-forth cooling moves."); },
  get parking_pos_retraction() { return t("Distance from the nozzle tip to where the filament is parked when unloaded. Loading the next filament pushes it this far (plus the extra loading distance)."); },
  get extra_loading_move() { return t("Added to the loading distance: negative loads a little less (so the filament does not ooze), positive a little more."); },
  // Drukarka – ogólne
  get bed_shape() { return t("Shape of the build surface: rectangular or circular (delta printers)."); },
  get bed_size_x() { return t("Bed width along X. For a circular bed – its diameter. Used to check whether the model fits on the bed."); },
  get bed_size_y() { return t("Bed depth along Y."); },
  get bed_origin() { return t("Where the X0 Y0 point is: in a corner of the bed (most Cartesian and CoreXY printers) or in the center (delta, some RepRapFirmware machines)."); },
  get max_print_height() { return t("Maximum print height. A model taller than this value will be rejected when slicing."); },
  get kinematics() { return t("The printer's motion system. Informational – affects time estimation and axis limits."); },
  get gcode_flavor() { return t("The firmware's G-code dialect. **klipper** adds `SET_PRINT_STATS_INFO` and `EXCLUDE_OBJECT` labels (KAMP, object cancelling); **marlin2**, **prusa** and **reprapfirmware** use `M486`. **prusa** also starts the file with the `M862` printer checks (from [[printer_model]]) and adds `M73` progress; **bambu** adds the Bambu header block and `M73` progress and layer numbers, and the export offers the `.gcode.3mf` package. Also affects the acceleration syntax. See [[#metadata]]."); },
  get extruder_count() { return t("Number of extruders (toolheads) the printer has, available to G-code templates. Multicolour printing follows the filament list: each filament gets its own tool number (T0, T1…); whether the filaments share one nozzle is set by “Single nozzle for multiple filaments”."); },
  get use_relative_e() { return t("Extrusion in relative coordinates (`M83`). Recommended for Klipper and newer Marlin – lower risk of rounding errors in long prints."); },
  get binary_gcode() { return t("Binary G-code (.bgcode) for Prusa printers (MK4/MK4S, MK3.9, MK3.5, MINI, XL, CORE One with firmware 5.1+) – the G-code export then offers .bgcode first and PrusaLink uploads get .bgcode. Metadata, thumbnails and configuration are stored in binary blocks."); },
  get printer_model() { return t("Printer model as the firmware knows it, e.g. `MK4S`, `MK3.9`, `COREONE`, `XLIS` (Prusa – checked with `M862.3` at the start of the G-code together with the nozzle diameter, G-code level and input shaper) or `Bambu Lab A1`, `Bambu Lab X1 Carbon` (Bambu – the printer model ID in the .gcode.3mf). Also available in custom G-code as `{printer_model}`."); },
  get thumbnails() { return t("Thumbnails stored in the G-code, in PrusaSlicer syntax: `WIDTHxHEIGHT/FORMAT`, separated by commas, e.g. `96x96/PNG, 300x300/PNG`. Formats: PNG and QOI (Prusa printers). An empty value disables thumbnails. See [[#metadata]]."); },
  get printer_notes() { return t("Any notes about the printer. They don't go into the G-code."); },
  get fan_speedup_time() { return t("Starts the part cooling fan this many seconds before an overhang or a bridge, so it is already spinning at [[overhang_fan_speed]] when the hanging line begins (fans need a moment to speed up). The fan command is moved back along the moves of the same layer (time estimated without acceleration, a move is split where needed), but not past the previous fan change, a filament change or custom G-code. 0 = the fan changes exactly where the overhang starts. OrcaSlicer: *fan speed-up time*."); },
  get fan_speedup_overhangs() { return t("Move only the overhang fan command earlier by [[fan_speedup_time]] (on). Off: every fan increase inside a layer – support interface, ironing, internal bridges – is moved earlier too. OrcaSlicer: *only overhangs*."); },
  get fan_kickstart() { return t("When the part cooling fan speeds up, it first runs at 100% and then drops to the target speed – for fans that do not start at a low speed. The 100% lasts this many seconds of moves times the increase (from 0 to 50% – half of it), as in OrcaSlicer's fan mover; for a normal fan change only when the speed rises by more than 10%, for an overhang fan moved earlier ([[fan_speedup_time]]) on every increase, counted from the earlier command. 0 = off. OrcaSlicer: *fan kick-start time*."); },
  get auxiliary_fan() { return t("The printer has an auxiliary part cooling fan (a side blower, e.g. Creality K1, Bambu Lab X1/P1). It is switched off at the print start (it may still be running after the previous print), stays off for [[disable_fan_first_layers]], then runs at the filament's [[additional_cooling_fan_speed]] (changed with the filament), is raised on overhangs by [[additional_fan_overhang_speed]] and switched off before the end G-code. OrcaSlicer: *auxiliary part cooling fan*."); },
  get auxiliary_fan_command() { return t("How the auxiliary fan is controlled: **m106_p2** – `M106 P2 S0-255` (OrcaSlicer, Bambu Lab, stock Creality firmware and Klipper configurations that map `M106 P2` to the side fan); **set_fan_speed** – `SET_FAN_SPEED FAN=<name> SPEED=0-1`, Klipper's native command for a `[fan_generic]` named in [[auxiliary_fan_name]]. The Klipper command is only used with the Klipper G-code flavor; other flavors always get `M106 P2`."); },
  get auxiliary_fan_name() { return t("Name of the auxiliary fan in the Klipper configuration (`[fan_generic auxiliary]` → `auxiliary`), used by `SET_FAN_SPEED` when [[auxiliary_fan_command]] is **set_fan_speed**."); },
  get support_chamber_temp_control() { return t("The printer can control the chamber temperature (a heater, or an exhaust fan that keeps the chamber at a target). With filaments that have [[activate_chamber_temp_control]], the highest [[chamber_temperature]] of the filaments used is set before the start G-code – unless the start G-code already sets it itself (`M141`, `M191` or `SET_TEMPERATURE_FAN_TARGET`, e.g. with `{chamber_temperature[0]}` or `{overall_chamber_temperature}`). It is not reset at the end. OrcaSlicer: *support controlling chamber temperature*."); },
  get chamber_temp_command() { return t("How the chamber temperature is set: **m141** – `M141 S<t>` (`M191 S<t>` when waiting; Marlin, RepRapFirmware, Prusa CORE One, Bambu Lab and Klipper with `M141`/`M191` macros); **set_temperature_fan_target** – Klipper's `SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=<name> TARGET=<t>` for a `[temperature_fan]` named in [[chamber_fan_name]] (waiting: `TEMPERATURE_WAIT`). The Klipper command is only used with the Klipper G-code flavor."); },
  get chamber_fan_name() { return t("Name of the chamber `[temperature_fan]` in the Klipper configuration (`[temperature_fan chamber_fan]` → `chamber_fan`), used when [[chamber_temp_command]] is **set_temperature_fan_target**."); },
  get support_air_filtration() { return t("The printer has an exhaust (air filtration) fan, e.g. Bambu Lab X1/P1S or Creality K1. With filaments that have [[activate_air_filtration]] it runs at [[during_print_exhaust_fan_speed]] after the start G-code and at [[complete_print_exhaust_fan_speed]] after the end G-code (the highest value of the filaments used), like OrcaSlicer; if it ran only during the print, it is switched off after the end G-code. Without filaments that use it, it is switched off after the start G-code (it may still be running after the previous print)."); },
  get exhaust_fan_command() { return t("How the exhaust fan is controlled: **m106_p3** – `M106 P3 S0-255` (OrcaSlicer, Bambu Lab, stock Creality firmware); **set_fan_speed** – Klipper's `SET_FAN_SPEED FAN=<name> SPEED=0-1` for the fan named in [[exhaust_fan_name]]. The Klipper command is only used with the Klipper G-code flavor."); },
  get exhaust_fan_name() { return t("Name of the exhaust fan in the Klipper configuration (`[fan_generic exhaust_fan]` → `exhaust_fan`), used when [[exhaust_fan_command]] is **set_fan_speed**."); },
  get support_multi_bed_types() { return t("The printer has several interchangeable build plates (Bambu Lab, Prusa, Creality…). A plate type selector appears in the printer card and the bed temperature comes from the filament's temperature for that plate ([[curr_bed_type]]). Off: always [[bed_temperature]]. Bambu Lab printers imported from OrcaSlicer have it on."); },
  get curr_bed_type() { return t("The build plate on the printer (printers with [[support_multi_bed_types]]): **cool_plate**, **engineering_plate**, **high_temp_plate** (smooth PEI – uses [[bed_temperature]]), **textured_plate** (textured PEI), **textured_cool_plate**, **supertack_plate**. The bed temperature comes from the filament's setting for this plate (e.g. [[cool_plate_temp]]); when only the first-layer or the other-layers value is 0 the other one is used for both; a filament with 0 for both does not support the plate – a warning is shown and [[bed_temperature]] is used. Also the `curr_bed_type` variable in G-code templates (OrcaSlicer names, e.g. `Textured PEI Plate`). Choose it in the printer card. OrcaSlicer: *bed type* (`default_bed_type` in printer profiles)."); },
  get bed_temperature_formula() { return t("Bed temperature with several filaments: **by_first_filament** – of the first printed filament; **by_highest_temp** – the highest of the filaments printed on the first layer (only they touch the bed). OrcaSlicer: *bed temperature type*."); },

  // Ekstruder
  get nozzle_diameter() { return t("Nozzle diameter. The default line widths and layer height limits depend on it."); },
  get nozzle_high_flow() { return t("A high-flow nozzle (e.g. Prusa HF). Prusa printers check it before printing (`M862.1 … F1`) and warn when the G-code was sliced for a different nozzle."); },
  get nozzle_type() { return t("Nozzle material: **hardened_steel** (55 HRC), **stainless_steel** (20 HRC), **tungsten_carbide** (85 HRC), **brass** (2 HRC), **undefine** – unknown, not checked. An abrasive filament ([[filament_abrasive]], [[required_nozzle_HRC]]) on a softer nozzle gives a warning when slicing. OrcaSlicer: *nozzle type*."); },
  get nozzle_hrc() { return t("Nozzle hardness in HRC, compared with [[required_nozzle_HRC]] of the filaments. 0 = from [[nozzle_type]]. OrcaSlicer: *nozzle HRC*."); },
  get min_layer_height() { return t("The smallest reasonable layer height for this nozzle (warning below it)."); },
  get max_layer_height() { return t("The largest layer height for this nozzle – usually about 75% of its diameter."); },
  get retraction_length() { return t("How many millimeters of filament to pull back before a travel move so the nozzle doesn't ooze. Direct drive: 0.4–1 mm, Bowden: 3–6 mm."); },
  get retraction_speed() { return t("Speed of pulling the filament back during retraction."); },
  get deretraction_speed() { return t("Speed of pushing the filament back out after a retraction. 0 = same as [[retraction_speed]]."); },
  get z_hop() { return t("Lifting the nozzle during a travel move after a retraction – the nozzle doesn't catch on the print. 0 = disabled. Too much can cause stringing."); },
  get z_hop_types() { return t("How the nozzle lifts for a travel move: **normal** – straight up, travel, straight down; **slope** – Z rises together with the start of the travel at the [[travel_slope]] angle (less stopping, no vertical scratch mark); **spiral** – one helical turn in place (a `G2` arc with a Z move) before the travel; **auto** – slope over top surfaces, normal elsewhere. Spiral needs arc support in the firmware: Klipper with a `[gcode_arcs]` section in printer.cfg, Marlin built with `ARC_SUPPORT` (Prusa and Bambu firmware have it)."); },
  get travel_slope() { return t("Climb angle of the slope and spiral lift (degrees above horizontal). A small angle spreads the lift over a longer part of the travel (slope) or a wider helix (spiral). Typically 3°."); },
  get retract_lift_above() { return t("The nozzle lifts ([[z_hop]]) only when the current layer is at or above this height. 0 = from the first layer. Useful to skip z-hop on the first layers, where it only costs time."); },
  get retract_lift_below() { return t("The nozzle lifts only when the current layer is at or below this height. 0 = no upper limit."); },
  get retract_lift_enforce() { return t("Where z-hop is used: **all** – on every retracted travel; **top_only** – only when the travel starts from or passes over a top surface of the current layer (protects visible top surfaces from scratches, saves time elsewhere); **bottom_only** – only on the first layer; **top_and_bottom** – both. [[retract_lift_above]] and [[retract_lift_below]] still apply."); },
  get retract_before_travel() { return t("Retract only before travel moves longer than this value. Shorter travels are done without it."); },
  get retract_on_layer_change() { return t("Retract on every layer change – reduces the risk of a blob where the nozzle moves up to the next layer."); },
  get end_move_away() { return t("After the last layer the nozzle first moves sideways at the same height to just outside the outline of the top layer (3 mm past its edge, towards the nearest edge that is still on the bed), and only then the end G-code lifts it. Lifting straight up over the print can leave a small dot of oozed filament on the top surface. Turn off if the end G-code already moves the nozzle away itself."); },
  get wipe() { return t("While retracting, the nozzle moves back along the path it has just printed by [[wipe_distance]] and retracts the part of the filament left after [[retract_before_wipe]] on the way – the ooze ends up on the print instead of a blob or a string at the end of the path. In the G-code the move is marked `;WIPE_START` … `;WIPE_END`; the time estimate counts it as travel."); },
  get wipe_distance() { return t("How far the nozzle moves back along the last path while wiping. Typically 1–2 mm. If the last path is shorter, the wipe is shorter and the rest of the retraction is done in place."); },
  get retract_before_wipe() { return t("Part of the retraction done in place before the wipe move; the rest is retracted during the wipe. 100% = the whole retraction first, then only the wipe move."); },
  get retract_restart_extra() { return t("Extra filament pushed after a retraction, on top of the retracted length (negative = less). Helps when the first millimetres after a travel are thin. OrcaSlicer/PrusaSlicer: *extra length on restart*."); },
  get retract_length_toolchange() { return t("Printers with separate nozzles (not [[single_extruder_multi_material]]): before switching to another nozzle the filament of the current one is pulled back to this length, and pushed back (with [[retract_restart_extra_toolchange]]) when this nozzle is used again – the idle nozzle does not ooze. Default: [[retraction_length]] (no extra retraction; imported OrcaSlicer/PrusaSlicer printers keep their value, there usually 10 mm). OrcaSlicer/PrusaSlicer: *retraction length (toolchange)*."); },
  get retract_restart_extra_toolchange() { return t("Extra filament pushed when a nozzle is used again after [[retract_length_toolchange]]."); },
  get use_firmware_retraction() { return t("Retract with `G10` and restore with `G11`; the length and speed are set in the firmware (Klipper `[firmware_retraction]`, Marlin `M207`/`M208`), so a retraction is made even when [[retraction_length]] (or a filament's override) is 0 – as in OrcaSlicer. No wipe, [[retract_restart_extra]] is ignored. After a filament change a pending `G10` is followed by `G11` before printing. OrcaSlicer/PrusaSlicer: *use firmware retraction*."); },

  // Limity
  get machine_max_speed_x() { return t("Maximum X axis speed allowed by the firmware. Used for time estimation."); },
  get machine_max_speed_y() { return t("Maximum Y axis speed."); },
  get machine_max_speed_z() { return t("Maximum Z axis speed – also used for layer change and z-hop moves."); },
  get machine_max_speed_e() { return t("Maximum extruder speed."); },
  get machine_max_acceleration_x() { return t("Maximum X axis acceleration in the firmware."); },
  get machine_max_acceleration_y() { return t("Maximum Y axis acceleration."); },
  get machine_max_acceleration_z() { return t("Maximum Z axis acceleration."); },
  get machine_max_acceleration_e() { return t("Maximum extruder acceleration."); },
  get machine_max_acceleration_extruding() { return t("Acceleration limit while printing. Used for time estimation when [[default_acceleration]] = 0."); },
  get machine_max_acceleration_travel() { return t("Acceleration limit for travel moves."); },
  get machine_max_jerk_x() { return t("Jerk (instant speed change without braking) of the X axis. In Klipper it corresponds to square_corner_velocity."); },
  get machine_max_jerk_y() { return t("Y axis jerk."); },
  get machine_max_jerk_z() { return t("Z axis jerk."); },
  get machine_max_jerk_e() { return t("Extruder jerk."); },
  get filament_shrink() { return t("Filament shrinkage in XY after cooling: 99.5% means the print comes out 0.5% smaller. The model is scaled up by 100/shrinkage. The “Dimensions and holes” wizard (Calibration…) calculates it."); },
  get filament_shrinkage_compensation_z() { return t("Filament shrinkage along Z – like XY shrinkage, for the model height."); },
  get xy_contour_compensation() { return t("Offset of the outer contours in XY [mm per side]. A negative value shrinks the object when the filament spreads and the outer dimensions come out too large. Doesn't change holes."); },
  get xy_hole_compensation() { return t("Enlargement of vertical holes in XY [mm per side]. A positive value enlarges holes, which usually come out too small."); },
  get horizontal_hole_compensation() { return t("Raises ceilings over empty space (the upper half of holes parallel to the bed, bridges) by the given height – compensates for their sagging, which makes a horizontal hole come out oval. Rounded to whole layers. The “Horizontal holes” wizard calculates it."); },
  get machine_square_corner_velocity() { return t("Klipper: the speed at which the printer goes through a 90° corner (square_corner_velocity from printer.cfg). Used for time estimation instead of jerk when the Klipper G-code flavor is selected."); },
  get machine_min_cruise_ratio() { return t("Klipper: minimum_cruise_ratio – what portion of a short move should run at constant speed (formerly max_accel_to_decel). Affects the estimated time."); },
  get machine_max_acceleration_retracting() { return t("Maximum acceleration of retraction moves – written as `M204 R` with the machine limits (Marlin, Prusa)."); },
  get machine_max_junction_deviation() { return t("Marlin with junction deviation: the maximum junction deviation (`M205 J`), written with the machine limits. It also caps [[default_junction_deviation]]. 0 = the printer uses classic jerk."); },
  get machine_min_extruding_rate() { return t("Minimum speed of extrusion moves (`M205 S`, Marlin). Written with the machine limits when it or [[machine_min_travel_rate]] is above 0."); },
  get machine_min_travel_rate() { return t("Minimum speed of travel moves (`M205 T`, Marlin). Written with the machine limits when it or [[machine_min_extruding_rate]] is above 0."); },
  get resonance_avoidance() { return t("Keeps outer walls out of the speed band where the printer resonates (ringing): an outer wall slower than [[max_resonance_avoidance_speed]] prints at [[min_resonance_avoidance_speed]] when its speed is in the lower half of the band, and at the upper speed when it is in the upper half (if the filament's maximum volumetric speed allows). Walls faster than the band, overhangs and bridges are unchanged. Like OrcaSlicer's *resonance avoidance*; the slowed walls are marked in the preview."); },
  get min_resonance_avoidance_speed() { return t("Lower speed of the resonance band ([[resonance_avoidance]])."); },
  get max_resonance_avoidance_speed() { return t("Upper speed of the resonance band ([[resonance_avoidance]])."); },
  get emit_machine_limits_to_gcode() { return t("Writes the printer limits at the start of the G-code, so the printer moves the way the time estimate assumes: Klipper – `SET_VELOCITY_LIMIT SQUARE_CORNER_VELOCITY=… MINIMUM_CRUISE_RATIO=…` (after the start G-code); Marlin and Prusa – `M201` (accelerations), `M203` (speeds) and `M205` (jerk) before the start G-code; RepRapFirmware – `M201`, `M203` and `M566`. Nothing for Bambu. Turn it off to keep the limits configured in the firmware."); },

  // G-code drukarki
  get start_gcode() { return t("Commands executed before the print. You can use variables in curly braces, e.g. `{nozzle_temperature_initial_layer[0]}`. When it contains a `START_PRINT`/`PRINT_START` macro, the program doesn't add its own heating. Object labels are inserted before it, so KAMP already has them during calibration."); },
  get end_gcode() { return t("Commands executed after the print finishes (e.g. `END_PRINT`, moving the toolhead away, turning off heating)."); },
  get before_layer_change_gcode() { return t("Commands before moving to the next layer. Variables: `{layer_num}`, `{layer_z}`, `{total_layer_count}`."); },
  get layer_change_gcode() { return t("Commands right after a layer change (after the Z move), e.g. taking a timelapse photo."); },
  get toolchange_gcode() { return t("Tool change commands (multi-extruder printers)."); },
  get pause_gcode() { return t("Pause command inserted at the planned places (e.g. `M601` or `PAUSE`)."); },

  // Filament
  get filament_type() { return t("Material type (PLA, PETG, ABS…). Stored in the G-code metadata and shown by Mainsail/Fluidd."); },
  get filament_vendor() { return t("Filament manufacturer."); },
  get filament_colour() { return t("Filament color – used in the preview and as the model color in the G-code thumbnails."); },
  get filament_diameter() { return t("Filament diameter (usually 1.75 mm). Directly affects the amount of material extruded."); },
  get filament_ramming_parameters() { return t("Ramming profile in PrusaSlicer's format: line width and line spacing in % of the tower line, then the volumetric speeds (mm³/s) for successive 0.25 s steps. The part after `|` (the editor's chart points) is ignored."); },
  get filament_unloading_speed() { return t("Speed of pulling the filament out after ramming (most of the way)."); },
  get filament_unloading_speed_start() { return t("Speed of the first 15 mm of unloading, right after ramming."); },
  get filament_loading_speed() { return t("Speed of loading the new filament from the parking position into the nozzle."); },
  get filament_loading_speed_start() { return t("Speed at the very beginning of loading."); },
  get filament_cooling_moves() { return t("Number of back-and-forth moves of the unloaded filament in the cooling tube. The tip cools and solidifies so it does not leave strings in the feeder."); },
  get filament_cooling_initial_speed() { return t("Speed of the first cooling move; the moves speed up towards the final speed."); },
  get filament_cooling_final_speed() { return t("Speed of the last cooling move."); },
  get filament_toolchange_delay() { return t("Pause after unloading the filament, e.g. for a flexible filament to settle."); },
  get filament_density() { return t("Material density – for converting length to grams. PLA ≈ 1.24, PETG ≈ 1.27, ABS ≈ 1.04 g/cm³."); },
  get filament_cost() { return t("Price per kilogram – for calculating the print cost."); },
  get filament_flow_ratio() { return t("Multiplier of the amount of extruded material. Decrease it when top surfaces are over-extruded; increase it when gaps between lines are visible. Usually 0.95–1.0."); },
  get filament_max_volumetric_speed() { return t("The most mm³ of material per second the hotend can melt. The program lowers speeds so as not to exceed it. Typical: PLA 12–20 (fast hotends up to 30+), PETG 8–15, TPU 3–5."); },
  get pressure_advance() { return t("Compensation of the pressure in the nozzle (Klipper: pressure advance, Marlin: linear advance). 0 = don't set (firmware value)."); },
  get adaptive_pressure_advance() { return t("Changes pressure advance during the print to match each line's volumetric flow and acceleration, using the measurements in [[adaptive_pressure_advance_model]] (as in OrcaSlicer). The value is recalculated when the line type changes (and, with [[adaptive_pressure_advance_overhangs]], when its speed or flow changes) and written with the firmware's pressure advance command. Without enough measurements the fixed [[pressure_advance]] is used. Layers whose pressure advance is set by a height range or a calibration keep that value."); },
  get adaptive_pressure_advance_model() { return t("Pressure advance measurements, one per row: `PA,flow,acceleration` – the best PA value, the volumetric flow (mm³/s) and the acceleration (mm/s²) it was measured at; rows separated by `;` or new lines, e.g. `0.04,3.96,3000; 0.033,3.96,10000; 0.029,7.91,3000; 0.026,7.91,10000`. Measure at least 3 flows at each acceleration (outer wall, inner wall and the fastest feature), at the slowest and fastest acceleration you print with. Between the measurements the value is interpolated smoothly (monotone cubic, as in OrcaSlicer); outside them the nearest measured value is used."); },
  get adaptive_pressure_advance_overhangs() { return t("Adaptive pressure advance is also recalculated where the speed or flow changes within one line type – mostly overhangs that slow down part of a wall. More pressure advance commands; can help on visible overhangs."); },
  get adaptive_pressure_advance_bridges() { return t("Fixed pressure advance for bridges and walls hanging in the air when [[adaptive_pressure_advance]] is on. A lower value reduces slight under-extrusion right after bridges. 0 = the same as walls (from the measurements)."); },
  get filament_soluble() { return t("Soluble material (e.g. PVA, BVOH) – for a support interface only or for whole supports. Supports in a soluble filament touch the model without a gap, and soluble filaments are never purged into infill or objects. See [[#multimaterial]]."); },
  get filament_abrasive() { return t("Abrasive filament (e.g. with carbon or glass fibre) that needs a hardened nozzle. Prusa printers check it before printing (`M862.1 … A1`)."); },
  get required_nozzle_HRC() { return t("Minimum nozzle hardness (HRC) for this filament; a softer nozzle ([[nozzle_hrc]], [[nozzle_type]]) gives a warning. 0 = from [[filament_abrasive]] (abrasive 40 HRC, otherwise no requirement). OrcaSlicer: *required nozzle HRC*."); },
  get nozzle_temperature() { return t("Nozzle temperature from the second layer on."); },
  get nozzle_temperature_initial_layer() { return t("Nozzle temperature on the first layer – often 5 °C higher for better adhesion."); },
  get bed_temperature() { return t("Bed temperature from the second layer on. On printers with [[support_multi_bed_types]] it is the temperature of the smooth high-temperature (PEI) plate; other plates have their own settings ([[curr_bed_type]])."); },
  get bed_temperature_initial_layer() { return t("Bed temperature on the first layer."); },
  get chamber_temperature() { return t("Target chamber temperature for this filament (printers with [[support_chamber_temp_control]] and [[activate_chamber_temp_control]] on). 0 = no control."); },
  get activate_chamber_temp_control() { return t("Set the chamber to [[chamber_temperature]] before printing this filament (only on printers with [[support_chamber_temp_control]]; with several filaments the highest temperature wins). OrcaSlicer: *activate temperature control*."); },
  get chamber_temp_wait() { return t("Wait until the chamber reaches the temperature before printing (`M191`, or `TEMPERATURE_WAIT` with the Klipper command). The target is still set before the start G-code; the wait comes right after it, once the start G-code (or the `START_PRINT` macro) has started heating the bed. Off by default: the plain command only sets the target. On a Creality K1 the `M191` macro heats the chamber with the bed (bed at 100 °C) until it reaches the temperature – this can take a long time."); },
  get cool_plate_temp() { return t("Bed temperature on the Cool Plate (smooth) from the second layer on (printers with [[support_multi_bed_types]] and this [[curr_bed_type]]). 0 = the filament does not support this plate. Default: [[bed_temperature]]."); },
  get cool_plate_temp_initial_layer() { return t("Bed temperature on the Cool Plate (smooth) on the first layer. Default: [[bed_temperature_initial_layer]]."); },
  get eng_plate_temp() { return t("Bed temperature on the Engineering Plate from the second layer on (printers with [[support_multi_bed_types]] and this [[curr_bed_type]]). 0 = the filament does not support this plate. Default: [[bed_temperature]]."); },
  get eng_plate_temp_initial_layer() { return t("Bed temperature on the Engineering Plate on the first layer. Default: [[bed_temperature_initial_layer]]."); },
  get textured_plate_temp() { return t("Bed temperature on the Textured PEI Plate from the second layer on (printers with [[support_multi_bed_types]] and this [[curr_bed_type]]). 0 = the filament does not support this plate. Default: [[bed_temperature]]."); },
  get textured_plate_temp_initial_layer() { return t("Bed temperature on the Textured PEI Plate on the first layer. Default: [[bed_temperature_initial_layer]]."); },
  get textured_cool_plate_temp() { return t("Bed temperature on the Textured Cool Plate from the second layer on (printers with [[support_multi_bed_types]] and this [[curr_bed_type]]). 0 = the filament does not support this plate. Default: [[bed_temperature]]."); },
  get textured_cool_plate_temp_initial_layer() { return t("Bed temperature on the Textured Cool Plate on the first layer. Default: [[bed_temperature_initial_layer]]."); },
  get supertack_plate_temp() { return t("Bed temperature on the Cool Plate SuperTack from the second layer on (printers with [[support_multi_bed_types]] and this [[curr_bed_type]]). 0 = the filament does not support this plate. Default: [[bed_temperature]]."); },
  get supertack_plate_temp_initial_layer() { return t("Bed temperature on the Cool Plate SuperTack on the first layer. Default: [[bed_temperature_initial_layer]]."); },
  get nozzle_temperature_range_low() { return t("Lowest recommended nozzle temperature of the filament. With [[nozzle_temperature_range_high]] set, a print temperature outside the range gives a warning. With several filaments in a print each filament's temperature must be within the recommended ranges of the others (OrcaSlicer's check; a range not set comes from the filament type, e.g. PLA 180–240 °C). Also the `nozzle_temperature_range_low` variable of printer G-code. 0 = not set (templates use the print temperature − 20 °C)."); },
  get nozzle_temperature_range_high() { return t("Highest recommended nozzle temperature of the filament (see [[nozzle_temperature_range_low]]). 0 = not set (templates use the print temperature + 20 °C)."); },
  get temperature_vitrification() { return t("Temperature at which the filament softens – the `temperature_vitrification` and `min_vitrification_temperature` variables of printer G-code (Bambu Lab start G-code opens the fans or the door for a hot bed). 0 = by [[filament_type]] (PLA 45, PETG 64, ABS 94, ASA 100, PC 140, TPU 30 °C)."); },
  get idle_temperature() { return t("Temperature of this filament's nozzle while another nozzle prints ([[ooze_prevention]] on printers with separate nozzles). 0 = the print temperature changed by [[standby_temperature_delta]]. OrcaSlicer/PrusaSlicer: *idle temperature*."); },
  get fan_min_speed() { return t("Part cooling fan speed on layers printing longer than [[fan_cooling_layer_time]] (with [[reduce_fan_stop_start_freq]]; otherwise the fan is off there)."); },
  get fan_max_speed() { return t("Fan speed on short layers (layer time below [[slow_down_layer_time]]); between it and [[fan_cooling_layer_time]] the speed goes down linearly to [[fan_min_speed]]."); },
  get overhang_fan_speed() { return t("Fan speed on bridges and overhangs."); },
  get disable_fan_first_layers() { return t("The fan is off for this many first layers – better bed adhesion."); },
  get additional_cooling_fan_speed() { return t("Speed of the auxiliary (side) part cooling fan while printing this filament, on printers with [[auxiliary_fan]]. Off for the first [[disable_fan_first_layers]] layers. OrcaSlicer: *auxiliary part cooling fan speed*."); },
  get additional_fan_overhang_speed() { return t("Raises the auxiliary (side) fan on the same lines as [[overhang_fan_speed]] – bridges, walls hanging in the air and short overhangs printed like a bridge – with the same lead ([[fan_speedup_time]]); in between it returns to [[additional_cooling_fan_speed]] (the higher of the two is used). Extra side airflow helps overhangs on printers whose main fan blows from one side. 0 = no boost."); },
  get activate_air_filtration() { return t("Use the exhaust (air filtration) fan with this filament (e.g. ABS, ASA – fumes), on printers with [[support_air_filtration]]. OrcaSlicer: *activate air filtration*."); },
  get activate_air_filtration_during_print() { return t("Run the exhaust fan at [[during_print_exhaust_fan_speed]] during the print (set after the start G-code)."); },
  get during_print_exhaust_fan_speed() { return t("Exhaust fan speed during the print."); },
  get activate_air_filtration_on_completion() { return t("Run the exhaust fan at [[complete_print_exhaust_fan_speed]] after the print (set after the end G-code), to clear the fumes from the chamber."); },
  get complete_print_exhaust_fan_speed() { return t("Exhaust fan speed after the print."); },
  get slow_down_layer_time() { return t("When a layer would print faster than this value, the program slows it down so the previous one has time to cool (small models, tips)."); },
  get slow_down_min_speed() { return t("Lower speed limit when slowing down short layers."); },
  get fan_cooling_layer_time() { return t("Layers printing faster than this get more cooling: the fan goes from [[fan_min_speed]] up to [[fan_max_speed]] as the layer time drops to the layer's minimum time [[slow_down_layer_time]] (linearly, as in OrcaSlicer/PrusaSlicer; with several filaments on a layer the longest minimum time of them, as for the slowdown). Default: [[slow_down_layer_time]] – the old behaviour (maximum below that time, otherwise minimum); presets imported from OrcaSlicer/PrusaSlicer get their value (60 s when not set there). OrcaSlicer: *layer time*; PrusaSlicer: *enable fan if layer print time is below*."); },
  get reduce_fan_stop_start_freq() { return t("On long layers (above [[fan_cooling_layer_time]]) the fan keeps running at [[fan_min_speed]] instead of stopping – fewer stops and starts. Off: the fan is off on long layers. OrcaSlicer: *keep fan always on*; PrusaSlicer: *fan always on*."); },
  get full_fan_speed_layer() { return t("The fan ramps up linearly from the first layer after [[disable_fan_first_layers]] and reaches full speed on this layer. 0 = no ramp. OrcaSlicer/PrusaSlicer: *full fan speed at layer*."); },
  get enable_overhang_bridge_fan() { return t("Use [[overhang_fan_speed]] on bridges and overhangs (from [[overhang_fan_threshold]]) and on internal bridges ([[internal_bridge_fan_speed]]). Off: the fan stays at the layer speed there."); },
  get overhang_fan_threshold() { return t("From which overhang the overhang fan starts: the part of the line width hanging in the air (**10%**, **25%**, **50%**, **75%**, **95%** – whole line in the air, bridges only); **0%** – every outer wall. Bridges always. OrcaSlicer: *overhangs cooling threshold*."); },
  get internal_bridge_fan_speed() { return t("Fan speed on internal bridges (solid infill over sparse infill). -1 = like overhangs ([[overhang_fan_speed]])."); },
  get support_material_interface_fan_speed() { return t("Fan speed while printing support interfaces – lower values bond the interface to the model more, higher make supports easier to remove. -1 = no change."); },
  get ironing_fan_speed() { return t("Fan speed while ironing. -1 = no change."); },
  get dont_slow_down_outer_wall() { return t("Short layers are slowed down without touching outer walls (same surface finish on every layer); the rest of the layer is slowed down more instead. OrcaSlicer: *don't slow down outer walls*."); },
  get first_x_layer_fan_speed() { return t("Value of the `first_x_layer_fan_speed` variable for the printer's own G-code (some vendor profiles). Does not change the fan by itself."); },
  get close_additional_fan_first_x_layers() { return t("Value of the `close_additional_fan_first_x_layers` variable for the printer's own G-code (Bambu Lab). The auxiliary fan itself follows [[disable_fan_first_layers]]."); },
  get additional_fan_full_speed_layer() { return t("Value of the `additional_fan_full_speed_layer` variable for the printer's own G-code (Bambu Lab)."); },
  get filament_start_gcode() { return t("Filament-specific commands after the start G-code (e.g. a different pressure advance)."); },
  get filament_end_gcode() { return t("Filament-specific commands before the end G-code."); },

  // Proces – jakość
  get layer_height() { return t("Thickness of one layer. Lower = smoother walls and a longer print. Typically 0.1–0.3 mm for a 0.4 nozzle."); },
  get initial_layer_height() { return t("Thickness of the first layer. A slightly thicker one forgives bed unevenness."); },
  get line_width() { return t("Default line width. Usually 100–120% of the nozzle diameter."); },
  get initial_layer_line_width() { return t("Line width of the first layer – a wider line sticks to the bed better."); },
  get outer_wall_line_width() { return t("Line width of the outer wall. A narrower one gives a more accurate surface."); },
  get inner_wall_line_width() { return t("Line width of the inner walls."); },
  get infill_line_width() { return t("Line width of sparse infill and bridges (internal solid infill: [[internal_solid_infill_line_width]])."); },
  get internal_solid_infill_line_width() { return t("Line width of internal solid infill (solid layers inside the object that are not top surfaces; bridges keep [[infill_line_width]]). On the first layer [[initial_layer_line_width]] is used."); },
  get top_surface_line_width() { return t("Line width of the top surface."); },
  get seam_position() { return t("Where each perimeter starts and ends (the seam): **aligned** – in one line, **nearest** – closest to the previous position, **rear** – at the back of the model, **random** – randomly (scatters the seam)."); },
  get resolution() { return t("Precision of contour simplification. A smaller value = more points and a bigger G-code file."); },
  get enable_arc_fitting() { return t("Replaces runs of short segments lying on a circle with single `G2`/`G3` arc moves (within [[resolution]], at least 0.0125 mm). Smaller G-code, smoother curves on printers that would otherwise stutter on many tiny moves. The extrusion follows the arc length, so the amount of material doesn't change; the preview and time estimate still use the original paths. The firmware must support arcs: Klipper needs a `[gcode_arcs]` section in printer.cfg, Marlin must be built with `ARC_SUPPORT`; Prusa, Bambu and RepRapFirmware support them."); },
  get hole_to_polyhole() { return t("Replaces almost circular vertical holes that span more than one layer with regular polygons (Nophead polyholes). The polygon's inscribed circle has the hole's diameter and its side count follows from the diameter and nozzle (`max(3, round(2·d·0.4/nozzle))`), so the printed hole isn't too small – the line can't cut the corners of a polygon the way it cuts the chords of a circle. Applied after [[xy_hole_compensation]]."); },
  get hole_to_polyhole_threshold() { return t("How far the hole's points may be from a perfect circle to be detected as round: in mm (e.g. `0.01`) or as a percentage of the radius (e.g. `5%`). Increase it for meshes with uneven triangles."); },
  get hole_to_polyhole_twisted() { return t("Rotates the polyhole by half a side on every other layer, so the corners of neighboring layers don't line up – the hole is rounder and a pin slides in more evenly."); },
  get elephant_foot_compensation() { return t("Shrinks the outline of the first layer by this amount to compensate for “elephant foot” (the bottom layer spreading under the nozzle's pressure)."); },
  get seam_slope_type() { return t("Scarf joint seam: instead of starting at full height, each wall loop starts on a ramp – the nozzle begins low ([[seam_slope_start_height]] above the previous layer) with reduced flow and climbs to the top of the layer over [[seam_slope_min_length]]. At the end the loop passes over the ramp again with decreasing flow, filling it up, so the start and the end overlap and the seam almost disappears. **external** – outer walls of the outer contours only, **all** – also around holes. Not used on the first layer. See [[#scarf]]."); },
  get seam_slope_start_height() { return t("Height of the start of the scarf ramp above the previous layer. 0 = the ramp starts right at the previous layer (the smoothest seam); half of the layer height shortens the low, thin part."); },
  get seam_slope_entire_loop() { return t("The scarf ramp runs around the whole loop instead of [[seam_slope_min_length]] – the layer gets gradually higher along the entire wall."); },
  get seam_slope_min_length() { return t("Length of the scarf ramp (and of the overlap at the end of the loop). Longer = a less visible seam; shorter loops use their whole length."); },
  get seam_slope_steps() { return t("Number of flow steps on the scarf ramp. The height rises smoothly; the flow changes in this many steps."); },
  get seam_slope_inner_walls() { return t("Use the scarf joint seam on the inner walls too."); },
  get fuzzy_skin() { return t("Fuzzy skin: the outer wall gets dense points shifted randomly sideways – a rough, matte, “textured” surface that hides layer lines. **external** – outer walls of the outer contours, **all** – also around holes, **allwalls** – all walls. Not used on the first layer. The randomness is repeatable – the same model gives the same G-code."); },
  get fuzzy_skin_thickness() { return t("How far each fuzzy skin point may move sideways (in both directions). Larger = a rougher surface."); },
  get fuzzy_skin_point_distance() { return t("Average distance between fuzzy skin points. Smaller = a finer texture and a bigger G-code file."); },
  get make_overhang_printable() { return t("Changes the model so that overhangs become printable without supports: under every overhang flatter than [[make_overhang_printable_angle]] material is added in the shape of a cone that narrows downwards. The model is no longer exactly the same shape – use it for parts where the look underneath doesn't matter."); },
  get make_overhang_printable_angle() { return t("Largest overhang angle left after [[make_overhang_printable]], measured from vertical. 90° doesn't change the model, 0° turns every overhang into a vertical wall; 45–55° prints well without supports."); },
  get make_overhang_printable_hole_size() { return t("For [[make_overhang_printable]]: holes smaller than this area stay open; larger holes in the layer above get filled by the cone. 0 = fill all holes."); },
  get ceiling_teardrop() { return t("Changes the model under small ceilings – the tops of shallow cavities in vertical walls (engraved letters, small slots): instead of a flat ceiling printed in the air, the cavity gets a 45° roof that each layer builds on the previous one, like a teardrop hole. Only notches open to the side of the model, shallower than [[ceiling_teardrop_max_depth]] and at most 15 mm long, are changed; enclosed holes and channels, larger overhangs, bridges, ledges sticking out and parts hanging in the air stay as they are. The cavity becomes slightly smaller at the top – use it where the exact shape of the ceiling doesn't matter."); },
  get ceiling_teardrop_max_depth() { return t("For [[ceiling_teardrop]]: the deepest cavity (measured from the wall surface inwards) whose ceiling is turned into a 45° roof. Deeper cavities keep a flat ceiling."); },

  get adaptive_layer_height() { return t("The thickness of each layer is matched to the model's shape: on vertical walls the layers are thicker (faster), and on gentle slopes, domes and roundings thinner (smooth, without visible steps). The range is set by the printer's [[min_layer_height]] and [[max_layer_height]], and how much the layers get thinner – by [[adaptive_layer_quality]]. Works for the whole plate; [[layer_height]] from the object's height ranges takes precedence. The effect is visible in the preview colored by layer height."); },
  get adaptive_layer_quality() { return t("For [[adaptive_layer_height]]: 0% – fastest (layers up to [[max_layer_height]], moderately thinner on slopes), 100% – smoothest (layers no thicker than [[layer_height]], thinnest on slopes). 50% is a reasonable compromise."); },

  // Ściany
  get wall_loops() { return t("Number of perimeters (walls) around each layer. More walls = a stronger print. Typically 2–4."); },
  get wall_sequence() { return t("Order of printing the perimeters: **inner_outer** – from the inside (better surface, supported overhangs), **outer_inner** – from the outside (more accurate dimensions), **inner_outer_inner** – first the perimeters from the third inwards, then the outer one, and finally the second: the outer one has support and isn't pushed outward by its neighbor (accurate dimensions and a good surface; from 3 walls)."); },
  get top_shell_layers() { return t("Number of solid layers under the top surface. Too few = infill showing through."); },
  get bottom_shell_layers() { return t("Number of solid layers at the bottom."); },
  get top_shell_thickness() { return t("Minimum thickness of the top shell in mm. When [[top_shell_layers]] layers are thinner than this (thin or adaptive layers), more solid layers are added under the top surface. 0 = only the number of layers counts. OrcaSlicer: *top shell thickness*."); },
  get bottom_shell_thickness() { return t("Minimum thickness of the bottom shell in mm. When [[bottom_shell_layers]] layers are thinner than this, more solid layers are added above the bottom surface. 0 = only the number of layers counts. OrcaSlicer: *bottom shell thickness*."); },
  get detect_thin_wall() { return t("Fragments narrower than an outer wall line (thin ribs, sharp tips, small lettering) are printed with a single center line of **variable width** matched to the thickness of the fragment (at least about 80% of the line width). When disabled, such fragments are skipped. See [[#thin]]."); },
  get wall_generator() { return t("How walls are laid out. **arachne** – variable-width walls: in thin and tapering parts the number and width of walls adapts to the thickness (fewer gaps, less gap fill, thin features printed with matching walls). **classic** – constant-width walls, leftovers filled with gap fill and thin-wall lines. Parts where all walls fit at their normal width are printed the same way in both modes. See [[#thin]]."); },
  get wall_transition_angle() { return t("For [[wall_generator]] arachne: corners sharper than this get a transition between an even and odd number of walls (a wall ending in the corner); at wider angles the walls simply run around the corner. Default 10°."); },
  get wall_transition_filter_deviation() { return t("For [[wall_generator]] arachne: how much the thickness may change (in % of the nozzle diameter) before the number of walls changes. A larger margin means fewer transitions along a slightly uneven part, at the cost of a little more width variation."); },
  get wall_transition_length() { return t("For [[wall_generator]] arachne: length (in % of the nozzle diameter) over which a wall appears or disappears when the part gets thicker or thinner."); },
  get wall_distribution_count() { return t("For [[wall_generator]] arachne: over how many walls (counted from the middle) the difference between the part thickness and the nominal walls is spread. 1 = only the innermost wall changes width; the outer walls keep the nominal width."); },
  get min_bead_width() { return t("For [[wall_generator]] arachne: the narrowest wall (in % of the nozzle diameter). Narrower parts are printed as one thinner line, and the thresholds for adding another wall follow this value."); },
  get initial_layer_min_bead_width() { return t("As [[min_bead_width]], for the first layer (narrow first-layer lines adhere worse)."); },
  get min_feature_size() { return t("For [[wall_generator]] arachne: parts thinner than this (in % of the nozzle diameter) are not printed at all; thicker ones are printed with a line at least [[min_bead_width]] wide. 0 uses half the line spacing, so slivers are still skipped."); },
  get gap_fill() { return t("Narrow gaps between walls where neither another perimeter nor infill fits (e.g. in sharp corners and in walls of an “in-between” thickness) are filled with a **variable-width** line running along the middle of the gap. Speed: [[gap_fill_speed]]. See [[#thin]]."); },
  get spiral_mode() { return t("Vase mode: after the bottom layers ([[bottom_shell_layers]]) only a single outer wall is printed, and the nozzle rises smoothly during each revolution – one continuous spiral without a seam, retractions or jumps between layers. No infill and no top surface. The model should have a single outline at every height (vase, flower pot, lampshade)."); },
  get brick_layers() { return t("On every other layer one perimeter fewer, but wider (e.g. 3 × 0.45 ↔ 2 × 0.65 mm), so the seams between perimeters alternate like bricks in a wall. The walls are stronger and harder to delaminate. See [[#brick]]."); },
  get only_one_wall_top() { return t("On top surfaces (not covered by the next layer) only the outer wall is printed, and the space of the inner walls goes to the top infill – a more even top without wall lines showing. Surfaces narrower than [[min_width_top_surface]] keep all walls."); },
  get min_width_top_surface() { return t("For [[only_one_wall_top]]: an exposed top surface narrower than this is not treated as a top surface (e.g. the narrow steps of a slope) and keeps all walls. Default: 3 × the inner wall line width."); },
  get extra_perimeters_on_overhangs() { return t("Where the infill area hangs over nothing, it is printed with extra wall lines instead of bridge lines: parallel to the edge of the supported part, from that edge outwards, each one resting on the previous one (simplified version, up to 20 mm from the support). Helps with steep overhangs that a bridge can't anchor on both sides."); },
  get overhang_reverse() { return t("Walls that stick out beyond the layer below by more than [[overhang_reverse_threshold]] are printed in the opposite direction on every even layer. The alternating direction stops the overhang from curling up in one direction and noticeably improves steep overhangs."); },
  get overhang_reverse_threshold() { return t("For [[overhang_reverse]]: how far (in % of the wall line width) a wall must stick out beyond the layer below to be reversed. 0 = reverse all walls on every even layer."); },
  get overhang_inner_walls_first() { return t("On layers where the outer wall of an island hangs over the air (e.g. the ceiling of an engraved letter), the inner walls are printed before the outer wall even when [[wall_sequence]] says outer first – the outer line can lean on the inner ones instead of hanging alone. Other layers and islands keep the order from [[wall_sequence]]."); },

  // Wypełnienie
  get sparse_infill_density() { return t("Density of the interior infill. 10–20% for decorative models, 30–50% for functional parts."); },
  get sparse_infill_pattern() { return t("Infill pattern:\n\n- **grid** – a grid, fast and strong;\n- **lines** / **rectilinear** – lines, the fastest, weakest across the lines;\n- **cubic** – three directions shifting with height: in space, cubes standing on a corner; similar strength in all directions, no lines crossing within a layer;\n- **gyroid** – a wavy minimal surface: isotropic, handles loads from any side well, good for TPU;\n- **honeycomb** – very stiff, slower;\n- **concentric** – loops parallel to the walls."); },
  get top_surface_pattern() { return t("Top surface pattern. **monotonic** gives an even, uniformly glossy surface; **concentric** – loops along the edges."); },
  get bottom_surface_pattern() { return t("Bottom surface pattern (first layer)."); },
  get infill_direction() { return t("Angle of the infill lines relative to the X axis."); },
  get infill_anchor() { return t("How long an open infill line end may run along the inner wall: in mm (e.g. `2`) or as a percentage of the infill line spacing, as in OrcaSlicer (the line width minus about 0.05 mm; e.g. `400%` ≈ 1.6 mm for 0.45 mm lines and 0.24 mm layers). An end that could not be joined to a neighbouring line (see [[infill_anchor_max]]) gets an anchor of at most this length along the wall – a better bond of the infill to the walls. `0` = no open anchors (only joined lines). Applies to grid, cubic, gyroid and honeycomb; never longer than [[infill_anchor_max]]."); },
  get infill_anchor_max() { return t("Neighbouring infill line ends are joined by a segment running along the inner wall if it is shorter than this (in mm, e.g. `20`, or as a percentage of the infill line spacing); longer gaps get anchors of [[infill_anchor]] on both sides instead. The default (20 mm, as in OrcaSlicer) gives a good bond with little extra material; `1000` or more = the old long connectors joining lines along the wall (more material and time, slightly stiffer infill edges); `0` = infill lines are not joined or anchored at all (least material, more travel moves, weaker bond to the walls). For the lines pattern only `0` matters (lines are otherwise joined in a zigzag)."); },
  get infill_wall_overlap() { return t("How much the infill overlaps the inner wall (in % of the line width) – a better bond."); },
  get ironing_type() { return t("Ironing: after the top surface is printed, the nozzle passes over it a second time with dense lines and very low flow and smooths it. **top** – all top surfaces, **topmost** – only the highest ones (with nothing above them), **all** – all solid surfaces. Makes the print longer."); },
  get ironing_flow() { return t("How much material to extrude when ironing, in % of the normal flow. 10–20%: too little leaves grooves, too much – blobs."); },
  get ironing_spacing() { return t("Spacing of the ironing lines. Smaller = a smoother surface and longer ironing. Typically 0.1 mm."); },
  get small_area_infill_flow_compensation() { return t("Lowers the flow of short solid and top infill paths (small areas, narrow strips), where the nozzle pressure doesn't have time to drop and the lines come out over-extruded. The multiplier comes from [[small_area_infill_flow_compensation_model]] and the path length."); },
  get small_area_infill_flow_compensation_model() { return t("Pairs `length,multiplier` (path length in mm, flow multiplier) separated by `;` or new lines, as in OrcaSlicer; values between the points are interpolated linearly, beyond the last one its multiplier is used. The default is Orca's model: from 0 at 0 mm to 1 at 10 mm."); },
  get ironing_speed() { return t("Ironing speed."); },
  get ensure_vertical_shell_thickness() { return t("On slopes and steps the perimeters of neighbouring layers no longer cover each other, and the wall measured across the slope gets thinner than [[wall_loops]] lines. With this option the interior next to such a wall – where the perimeters of the layers within [[top_shell_layers]] above or [[bottom_shell_layers]] below don't reach – is printed as **solid infill**. Strips narrower than about 2/3 of a line (nearly vertical walls) are skipped – the perimeters already cover them; narrow solid strips are printed with lines running along the wall. When disabled, only the interior directly under top surfaces and above bottom surfaces is solid (less material, weaker slopes)."); },
  get solid_infill_threshold_area() { return t("Sparse infill regions smaller than this area (in mm² of a single layer) are printed as solid infill instead – thin pillars, pins and ribs are stiffer that way, and sparse infill wouldn't hold in such a small area anyway. 0 = disabled. OrcaSlicer: *minimum sparse infill threshold*, PrusaSlicer: *solid infill threshold area*."); },
  get gradual_infill_steps() { return t("Gradual infill (as in Cura): the full [[sparse_infill_density]] is used only near the top surfaces, which need support; every [[gradual_infill_step_height]] further down the density is halved, this many times. E.g. 20% and 2 steps: 20% just under the top, 10% lower, 5% deepest. Saves material and time in tall models. 0 = disabled."); },
  get gradual_infill_step_height() { return t("Height of one density step of the gradual infill ([[gradual_infill_steps]])."); },
  get infill_combination() { return t("Sparse infill is printed only every few layers, with lines as tall as those layers together (up to [[infill_combination_max_layer_height]]) – fewer, thicker lines print faster with the same amount of material. Applies only where the sparse infill of all the combined layers overlaps; the rest is printed normally. With the default limit (the nozzle diameter) and 0.2 mm layers the infill is printed every second layer with 0.4 mm tall lines, with 0.1 mm layers every fourth. Combined lines are slightly wider than [[infill_line_width]] (e.g. 0.45 → 0.49 mm for two 0.2 mm layers), so they carry as much material as the separate layers."); },
  get infill_combination_max_layer_height() { return t("Maximum height of a combined infill line ([[infill_combination]]): as many layers are combined as fit in this height. By default the nozzle diameter (0 = the same); it is never more than the nozzle diameter. A lower value = stronger infill, a higher value = shorter printing."); },

  // Prędkości
  get outer_wall_speed() { return t("Outer wall speed. Slower = a nicer surface."); },
  get inner_wall_speed() { return t("Inner wall speed."); },
  get sparse_infill_speed() { return t("Sparse infill speed. Limited by [[filament_max_volumetric_speed]]."); },
  get solid_infill_speed() { return t("Solid infill speed."); },
  get top_surface_speed() { return t("Top surface speed."); },
  get bridge_speed() { return t("Bridge speed (lines in the air). Slower = less sagging."); },
  get internal_bridge_speed() { return t("Speed of internal bridges – the first solid layer printed over sparse infill (under top surfaces). The lines rest on infill, so they can be faster than bridges over air."); },
  get gap_fill_speed() { return t("Speed of filling narrow gaps."); },
  get reduce_infill_retraction() { return t("A travel move that doesn't leave the model outline (e.g. between infill lines or from a wall to the infill) is done **without retraction or z-hop** – any string stays inside the print. Retraction is done only for travel over empty space. A shorter print and less filament wear in the extruder. See [[#travel]]."); },
  get reduce_crossing_wall() { return t("When a straight travel move would cross an outer wall (e.g. in the letter U, around a hole), the nozzle goes around inside the model – along the shortest path past the concave corners – instead of moving over the surface and leaving a mark on it. Detours longer than about 3 × the straight line, or longer than [[max_travel_detour_distance]] / [[max_travel_detour_percent]] allow, are replaced by a regular travel with retraction. See [[#travel]]."); },
  get max_travel_detour_distance() { return t("With [[reduce_crossing_wall]]: a detour that is longer than the straight travel by more than this value is replaced by a straight travel with retraction (and z-hop). 0 = no limit (as in OrcaSlicer)."); },
  get max_travel_detour_percent() { return t("Like [[max_travel_detour_distance]], as a percentage of the straight travel: 50% = the detour may be at most 1.5 × the straight line. 0 = no limit. When both are set, the stricter one applies."); },
  get wipe_speed() { return t("Speed of the wipe move ([[wipe]]) as a percentage of [[travel_speed]]. It is lowered when needed so that the filament is not pulled back faster than the retraction speed."); },
  get role_based_wipe_speed() { return t("The wipe move ([[wipe]]) runs at the speed of the line printed just before it (e.g. the outer wall) instead of [[wipe_speed]] – as in OrcaSlicer."); },
  get travel_speed_z() { return t("Speed of Z moves (layer change, z-hop up and down). 0 = the printer's maximum Z speed ([[machine_max_speed_z]])."); },
  get support_speed() { return t("Support base speed."); },
  get support_interface_speed() { return t("Support interface speed (the layers touching the model)."); },
  get initial_layer_speed() { return t("Maximum speed of walls, brim and skirt on the first layer (other lines: [[initial_layer_infill_speed]])."); },
  get slow_down_layers() { return t("The speed rises gradually from the first layer speeds (walls from [[initial_layer_speed]], other lines from [[initial_layer_infill_speed]]) to the normal speeds over this many layers (linearly), for better adhesion of the first layers. Shown in the preview as *gradual speed-up*. 0 or 1 = off. OrcaSlicer: *number of slow layers*."); },
  get initial_layer_infill_speed() { return t("Maximum speed on the first layer for lines other than walls and brim – infill, gap fill, supports, prime tower (as in OrcaSlicer). Walls and brim use [[initial_layer_speed]]."); },
  get initial_layer_travel_speed() { return t("Speed of travel moves on the first layer."); },
  get skirt_speed() { return t("Speed of the skirt on all layers. 0 = the first layer speed ([[initial_layer_speed]])."); },
  get small_perimeter_speed() { return t("Speed of small wall loops – holes and thin details whose loop is no longer than a circle with the radius [[small_perimeter_threshold]]. Overhanging and bridging parts keep their own speeds. In the preview such walls are marked as slowed by small perimeters."); },
  get small_perimeter_threshold() { return t("Radius of the largest loop that counts as a small perimeter ([[small_perimeter_speed]]): a loop no longer than 2π × this value. 0 = off. PrusaSlicer uses a fixed 6.5 mm (set when importing its profiles)."); },
  get travel_speed() { return t("Speed of travel moves (without extrusion)."); },
  get bridge_flow() { return t("Flow multiplier on bridges. Slightly less than 1 gives thinner lines that sag less."); },
  get internal_bridge_flow() { return t("Flow multiplier on internal bridges (the first solid layer over sparse infill)."); },
  get bridge_anchor() { return t("How far bridge lines extend onto the supporting part on both sides of the gap [mm]. The anchor takes precedence over sparse infill underneath, so the lines rest firmly on the pillars or walls they span."); },
  get bridge_angle() { return t("Direction of bridge lines in degrees. 0 = automatic: the direction in which the most lines are anchored on both ends, and among those the shortest lines – across the gap."); },
  get bridge_density() { return t("Density of bridge lines over air. Below 100% the lines are spaced apart and cool better, but the surface is less closed."); },
  get internal_bridge_density() { return t("Density of internal bridges – the first solid layer over sparse infill. Lower density uses less material; the next solid layers close the surface."); },
  get enable_overhang_speed() { return t("Walls are divided by how much of the line hangs beyond the layer below, and each part gets its own speed: [[overhang_1_4_speed]] … [[overhang_4_4_speed]], and a wall completely in the air – [[bridge_speed]]. The preview colored by speed shows the slower sections."); },
  get overhang_1_4_speed() { return t("Wall speed where 10–25% of the line width hangs beyond the layer below. 0 = no change (normal wall speed). Requires [[enable_overhang_speed]]."); },
  get overhang_2_4_speed() { return t("Wall speed where 25–50% of the line width hangs beyond the layer below. 0 = no change. Requires [[enable_overhang_speed]]."); },
  get overhang_3_4_speed() { return t("Wall speed where 50–75% of the line width hangs beyond the layer below. 0 = no change. Requires [[enable_overhang_speed]]."); },
  get overhang_4_4_speed() { return t("Wall speed where 75–100% of the line width hangs beyond the layer below (a wall completely in the air uses [[bridge_speed]]). 0 = no change. Requires [[enable_overhang_speed]]."); },
  get short_overhang_bridge() { return t("Short stretches of wall that hang in the air – e.g. the ceiling of an engraved letter or a small slot, anchored on both sides or on one side – are printed like a bridge: with [[bridge_flow]], [[bridge_speed]] and the overhang fan ([[overhang_fan_speed]]) instead of as a normal overhanging wall. The line sags less and its ends don't curl up. Applies to stretches up to [[short_overhang_bridge_max_length]] long where most of the line is beyond the layer below. Single lines – thin walls and gap fill, e.g. narrow strokes inside an engraved letter – are treated the same, and a single line with one end hanging in the air is printed from its supported end outwards, never starting in the air."); },
  get short_overhang_bridge_max_length() { return t("For [[short_overhang_bridge]]: the longest hanging stretch of a wall still printed as a bridge. Longer overhangs use the normal overhang speeds."); },
  get slowdown_for_curled_perimeters() { return t("Overhanging wall lines – especially their ends – tend to curl up while cooling, and on the next layer the nozzle can catch them. The slicer estimates where the walls and single lines (thin walls, gap fill) of the previous layer hung in the air (stretches longer than two line widths) and on the next layer slows the walls over those spots to [[overhang_4_4_speed]] (or half of the normal speed when it is 0); travel moves that would cross such a spot retract and lift the nozzle according to the Z-hop settings ([[z_hop]]) – with Z-hop off they only retract. Similar to PrusaSlicer's and OrcaSlicer's *slow down for curled perimeters*."); },

  // Przyspieszenia
  get default_acceleration() { return t("Acceleration set during the print (`M204`, in Klipper `SET_VELOCITY_LIMIT ACCEL=`) for lines without their own value. 0 = don't set (firmware value)."); },
  get outer_wall_acceleration() { return t("Acceleration on the outer wall – a lower value reduces ringing (surface waves)."); },
  get inner_wall_acceleration() { return t("Acceleration on inner walls. 0 = [[default_acceleration]]."); },
  get top_surface_acceleration() { return t("Acceleration on the top surface – a lower value gives a smoother surface. 0 = [[default_acceleration]]."); },
  get bridge_acceleration() { return t("Acceleration on bridges (also internal ones) and on walls hanging completely in the air. 0 = [[default_acceleration]]."); },
  get sparse_infill_acceleration() { return t("Acceleration on sparse infill. 0 = [[default_acceleration]]."); },
  get internal_solid_infill_acceleration() { return t("Acceleration on internal solid infill. 0 = [[default_acceleration]]."); },
  get travel_acceleration() { return t("Acceleration of travel moves."); },
  get initial_layer_acceleration() { return t("Acceleration on the first layer."); },
  get initial_layer_travel_acceleration() { return t("Acceleration of travel moves on the first layer."); },
  get accel_to_decel_enable() { return t("Klipper: every acceleration change also sets `ACCEL_TO_DECEL` and `MINIMUM_CRUISE_RATIO` from [[accel_to_decel_factor]] (as OrcaSlicer does). The time estimate uses it instead of [[machine_min_cruise_ratio]]."); },
  get accel_to_decel_factor() { return t("Klipper `ACCEL_TO_DECEL` as a percentage of the current acceleration ([[accel_to_decel_enable]]); `MINIMUM_CRUISE_RATIO` = 1 − this value."); },
  get default_jerk() { return t("Jerk set during the print, per line type (Marlin, RepRapFirmware: `M205 X Y`; Klipper: `SQUARE_CORNER_VELOCITY` together with the acceleration in one `SET_VELOCITY_LIMIT`). Used for lines without their own value; the per-type values below are used only when this is above 0. With machine limits written to the G-code ([[emit_machine_limits_to_gcode]]) the jerk is capped by [[machine_max_jerk_x]] / [[machine_max_jerk_y]]. 0 = don't set (firmware value)."); },
  get outer_wall_jerk() { return t("Jerk of outer walls (requires [[default_jerk]]); also for short travels (shorter than [[retract_before_travel]]) to an outer wall."); },
  get inner_wall_jerk() { return t("Jerk of inner walls (requires [[default_jerk]])."); },
  get infill_jerk() { return t("Jerk of infill, solid infill, bridges and ironing (requires [[default_jerk]])."); },
  get top_surface_jerk() { return t("Jerk of top surfaces (requires [[default_jerk]])."); },
  get initial_layer_jerk() { return t("Jerk of all lines on the first layer (requires [[default_jerk]])."); },
  get travel_jerk() { return t("Jerk of travel moves (requires [[default_jerk]])."); },
  get default_junction_deviation() { return t("Marlin with junction deviation: `M205 J` set at the start of the first layer (capped by [[machine_max_junction_deviation]]; written only with machine limits). 0 = don't set."); },

  // Podpory
  get enable_support() { return t("Generates supports under overhangs. See [[#supports]]."); },
  get support_type() { return t("**normal** – vertical supports, **tree** – tree supports (less material, easier to remove). See [[#supports]]."); },
  get support_threshold_angle() { return t("Overhang angle from which support is needed, measured from the horizontal (like PrusaSlicer): surfaces sloping less than this get support. A higher value supports more; 0° = only painted enforcers."); },
  get support_on_build_plate_only() { return t("Supports only where they can stand on the bed – no supports resting on the model."); },
  get support_top_z_distance() { return t("Vertical gap between the top of the support and the model. Larger = easier to break off, worse surface underneath. Usually equal to the layer height."); },
  get support_interface_layers() { return t("Number of dense interface layers directly under the model."); },
  get support_bottom_z_distance() { return t("Gap between the model and a support standing on it."); },
  get support_object_xy_distance() { return t("Horizontal distance between the support and the model's walls."); },
  get support_base_pattern_spacing() { return t("Spacing between the support base lines. Larger = less material, weaker support."); },
  get support_interface_spacing() { return t("Spacing of the interface lines. Smaller = a smoother surface under the overhang."); },
  get support_line_width() { return t("Line width of supports."); },
  get tree_support_branch_angle() { return t("Maximum tilt of branches from vertical. A larger angle = branches reach farther but are less stable."); },
  get tree_support_branch_distance() { return t("Distance between branch tips under an overhang."); },
  get tree_support_tip_diameter() { return t("Diameter of the branch tip at the model – a smaller one leaves smaller marks."); },
  get tree_support_branch_diameter() { return t("Maximum diameter of a branch/trunk."); },
  get tree_support_branch_diameter_angle() { return t("How quickly branches get thicker downwards (cone angle)."); },

  // Przyczepność
  get skirt_loops() { return t("Number of skirt loops – an outline around the models that primes the nozzle before printing. 0 = no skirt."); },
  get skirt_distance() { return t("Distance of the skirt from the model."); },
  get brim_type() { return t("Brim – a flat rim around the model's first layer, improves adhesion and limits warping: **outer**, **inner**, **both**, **none**."); },
  get brim_width() { return t("Brim width."); },

  // Zaawansowane
  get print_sequence() { return t("**by_layer** – all objects layer by layer, **by_object** – object by object (not supported yet)."); },
  get label_objects() { return t("Writes object names and outlines into the G-code: in Klipper `EXCLUDE_OBJECT_DEFINE/START/END` (object cancelling, KAMP: adaptive bed mesh, Smart Park, adaptive purge), in other firmware `M486`. See [[#metadata]]."); },
  get post_process() { return t("Programs run on the finished G-code, one command per line (quotes as in a shell). The path of a temporary G-code file is appended as the last argument; the script edits it in place and Plyline saves or sends the result. Environment: `SLIC3R_PP_OUTPUT_NAME` (target file name), `SLIC3R_PP_HOST` (`File` or the printer type) and `SLIC3R_<KEY>` for every setting. If a script fails, nothing is saved. Scripts from system, imported or restored presets need a one-time confirmation."); },
  get print_flow_ratio() { return t("Flow multiplier of all lines of this process (except the prime tower), on top of the filament's [[filament_flow_ratio]] and the object's flow."); },
  get top_solid_infill_flow_ratio() { return t("Flow multiplier of top surfaces. Slightly less than 1 can give a smoother top."); },
  get bottom_solid_infill_flow_ratio() { return t("Flow multiplier of the bottom surface (solid infill of the first layer)."); },
  get set_other_flow_ratios() { return t("Enables the flow multipliers of the other line types below (first layer, walls, overhangs, infill, gap fill, supports) – as in OrcaSlicer."); },
  get first_layer_flow_ratio() { return t("Flow multiplier of all lines on the first layer except skirt and brim (requires [[set_other_flow_ratios]])."); },
  get outer_wall_flow_ratio() { return t("Flow multiplier of outer walls (requires [[set_other_flow_ratios]])."); },
  get inner_wall_flow_ratio() { return t("Flow multiplier of inner walls (requires [[set_other_flow_ratios]])."); },
  get overhang_flow_ratio() { return t("Flow multiplier of walls hanging in the air – overhangs printed like bridges (requires [[set_other_flow_ratios]]); applied on top of [[bridge_flow]]."); },
  get sparse_infill_flow_ratio() { return t("Flow multiplier of sparse infill (requires [[set_other_flow_ratios]])."); },
  get internal_solid_infill_flow_ratio() { return t("Flow multiplier of internal solid infill (requires [[set_other_flow_ratios]])."); },
  get gap_fill_flow_ratio() { return t("Flow multiplier of gap fill (requires [[set_other_flow_ratios]])."); },
  get support_flow_ratio() { return t("Flow multiplier of supports (requires [[set_other_flow_ratios]])."); },
  get support_interface_flow_ratio() { return t("Flow multiplier of support interfaces (requires [[set_other_flow_ratios]])."); },
};

const esc = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/** Tekst pomocy → HTML (tylko nasz statyczny tekst; odnośniki jako `<a data-help>`). */
export function renderHelp(text: string, label: (key: string) => string, topic: (id: string) => string): string {
  const inline = (s: string) =>
    esc(s)
      .replace(/`([^`]+)`/g, "<code>$1</code>")
      .replace(/\*\*([^*]+)\*\*/g, "<b>$1</b>")
      .replace(/\*([^*]+)\*/g, "<i>$1</i>")
      .replace(/\[\[#([\w-]+)\]\]/g, (_, id) => `<a href="#" data-topic="${id}">${esc(topic(id))}</a>`)
      .replace(/\[\[([\w]+)\]\]/g, (_, k) => `<a href="#" data-key="${k}">${esc(label(k))}</a>`);
  return text
    .split(/\n\s*\n/)
    .map((block) => {
      const img = block.trim().match(/^\[\[img:([\w-]+)\]\]$/);
      if (img) return figure(img[1]);
      const lines = block.split("\n");
      if (lines.every((l) => l.trim().startsWith("- "))) {
        return `<ul>${lines.map((l) => `<li>${inline(l.trim().slice(2))}</li>`).join("")}</ul>`;
      }
      return `<p>${inline(block)}</p>`;
    })
    .join("");
}
