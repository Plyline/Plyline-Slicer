# Printers

[← README](../README.md)

The **Device** tab connects Plyline Slicer to printers on the local network or on a USB cable: send
G-code with one click, watch the print on camera and control the printer from the program.

## Supported connections

| Connection | Status | Upload & start | Pause / resume / cancel | Console | Files | Macros | History | Camera | Filament slots | Emergency stop |
|---|---|---|---|---|---|---|---|---|---|---|
| **Klipper (Moonraker)** | ✓ | ✓ | ✓ | ✓ with responses | ✓ with thumbnails | ✓ | ✓ | ✓ | Spoolman (active spool) | ✓ |
| **OctoPrint** | ✓ | ✓ | ✓ | ✓ (no responses) | ✓ | – | – | ✓ | – | – |
| **PrusaLink** | ✓ | ✓ | ✓ | – | – | – | – | – | – | – |
| **Bambu Lab (LAN)** | ✓ | ✓ | ✓ | ✓ | – | – | – | P1/A1 | AMS + external spool | – |
| **Creality OS** (stock K1/K2/Ender-3 V3/Hi) | ✓ | ✓ | ✓ | ✓ | – | – | – | ✓ (MJPEG) | CFS + external spool | – |
| **Marlin over USB** | ✓ | streamed | ✓ | ✓ with responses | – | – | – | – | – | ✓ (M112) |

Motion and temperature controls are available for all connections except PrusaLink.

Connection details:

- **Klipper (Moonraker)** – REST API on port 7125: status (layer, fan, speed/flow factors, position,
  sensors), upload to `gcodes`, print control, `gcode/script`, file list with thumbnails, macros,
  job history, webcams from the Moonraker configuration, Spoolman spool through the Moonraker proxy.
- **OctoPrint** – REST API with an API key.
- **PrusaLink** – API v1 with HTTP Digest login (user + password) or an API key, storage selection,
  print after upload. No G-code console or file list – control the printer from its screen.
- **Bambu Lab (LAN)** – needs the printer's **serial number** and **access code** from its screen;
  newer firmware requires LAN mode with developer mode enabled. Status comes over a persistent MQTT
  connection (TLS), with layers, chamber temperature and HMS messages. G-code is packed into a
  `.gcode.3mf` and uploaded over FTPS, then started without AMS (external spool) or – for
  multi-filament prints – with AMS mapping filament *n* → slot *n*. The printer preset must therefore
  have a start G-code intended for Bambu printers. The P1/A1 camera (JPEG frames over TLS) is exposed
  through a local HTTP server on 127.0.0.1 only while you watch it; X1 and H2D cameras stream RTSPS,
  for which the program shows the address to open in e.g. VLC.
- **Creality OS (stock firmware, no root)** – a persistent WebSocket connection (port 9999) like
  Creality Print uses on the local network, upload over HTTP, camera MJPEG on port 8080. No password.
  A rooted printer running Moonraker should be added as Klipper instead.
- **Marlin over USB** – G-code is streamed line by line with line numbers and checksums; `Resend`,
  `busy` and board resets are handled, temperatures are reported with `M155`/`M105`. Pause stops
  sending, cancel stops sending and turns off heating, STOP sends `M112`. The program must stay open
  until the print finishes; do not change this printer's settings during the print.

## Adding a printer

**Device** → **+ Add** (or *Add printer…* in the send dialog):

1. **Find printers on the network** searches with mDNS, scans the local /24 subnet (Moonraker on
   port 7125, OctoPrint/PrusaLink `/api/version`, the Creality port 9999), listens for Bambu Lab SSDP
   announcements (with serial number) and lists USB serial ports (without opening them). Or enter the
   address manually.
2. Choose the **connection type**, a **name**, and the credentials: API key, user/password (PrusaLink,
   OctoPrint login), or serial number + access code (Bambu Lab).
3. Optional: a **camera** stream URL (only when the printer does not report one, e.g.
   `http://192.168.1.50:8080/?action=stream`) and the **printer preset** used for this machine.
4. **Test connection**, then **Save**.

API keys, passwords and access codes are stored in the **system credential store** (Windows
Credential Manager; on Linux the kernel keyring), not in the settings file. The printer list itself is
kept in `printers.json` in the app data directory.

## Sending G-code

After slicing, **Send to printer…** opens the send dialog:

- choose the printer, the **file name** and **Start printing after sending**;
- **Send now** uploads the file and shows a progress bar (*sent of total, about N s left*), then
  "the printer is saving the file…" while the printer stores it;
- **To queue** adds the job to the [print farm queue](farm.md) instead.

If the printer has an assigned preset different from the one used for slicing, the dialog warns
you before sending – a guard against sending a file to the wrong machine.

## Device tab

The left list shows all printers with their state; the first item is the
[dashboard](farm.md). For the selected printer:

- **Live status** – state, progress, current/total layer, elapsed and remaining time, estimated
  finish time, temperatures, fans, speed and flow factors.
- **Pause / Resume / Cancel print**, **Firmware restart** (Klipper) and **STOP** – an immediate
  emergency stop (`M112`) without confirmation; the firmware must be restarted afterwards.
- **Controls** – temperature targets with presets, sensors, axis jog and homing, extrude/retract,
  fan, speed and flow multipliers. Motion commands are blocked while printing.
- **Camera** – see below.
- **Filaments in the printer** – AMS slots and external spool (Bambu), CFS and external spool
  (Creality), active Spoolman spool (Klipper): material, colour, name and remaining amount. **Use**
  picks the matching filament preset; **Use all** maps all slots to filaments 1…n (see
  [Multi-material printing](multi-material.md)).
- Tabs **Console** (send G-code or macros, see responses), **Files on printer** (thumbnails, print,
  delete), **History** and **Macros**, depending on what the connection supports.

## Cameras

The camera address is taken from the printer (Moonraker webcam list, OctoPrint settings, Creality
port 8080, Bambu P1/A1 built-in camera) or from the printer dialog. The view runs in an **adaptive
mode**: it downloads successive snapshots (`?action=snapshot`) and shows each only after it is
complete, so there is no stutter and no grey bands from half-received MJPEG frames. The counter in
the corner shows the real frame rate; double-click or ⛶ enlarges the view. When a camera provides no
snapshots, the regular MJPEG stream is used.

## Machine limits from Klipper

For accurate [time estimates](gcode.md#print-time-estimation) the printer preset needs the real
motion limits. For Klipper printers the Device tab has **Fetch limits**: it reads (GET only) the
toolhead state and `printer.cfg` through Moonraker and shows a comparison with the current settings:

| Klipper | Setting |
|---|---|
| `max_velocity` | `machine_max_speed_x`, `machine_max_speed_y` |
| `max_accel` | `machine_max_acceleration_x/_y/_extruding/_travel` |
| `max_z_velocity`, `max_z_accel` | `machine_max_speed_z`, `machine_max_acceleration_z` |
| `max_extrude_only_velocity`, `max_extrude_only_accel` | `machine_max_speed_e`, `machine_max_acceleration_e` |
| `square_corner_velocity` | `machine_square_corner_velocity` |
| `minimum_cruise_ratio` (or the older `max_accel_to_decel`, converted) | `machine_min_cruise_ratio` |

It also sets the G-code flavor to `klipper`. When the live value differs from `printer.cfg` (changed
by `SET_VELOCITY_LIMIT` or a macro) the live value is used and a note is shown. Select the values to
take over and click **Apply**; they become unsaved printer changes – save the printer preset to keep
them.
