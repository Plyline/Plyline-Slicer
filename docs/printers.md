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
| **Bambu Lab (LAN)** | ✓ | ✓ | ✓ | ✓ | – | – | – | ✓ | AMS + external spool | – |
| **Creality OS** (stock K1/K2/Ender-3 V3/Hi) | ✓ | ✓ | ✓ | ✓ | – | – | – | ✓ (MJPEG) | CFS + external spool | – |
| **Marlin over USB** | ✓ | streamed | ✓ | ✓ with responses | – | – | – | – | – | ✓ (M112) |

Motion and temperature controls are available for all connections except PrusaLink.

Connection details:

- **Klipper (Moonraker)** – port 7125. Live status (layer, fan, speed/flow factors, position,
  sensors) comes over Moonraker's WebSocket (`/websocket`, JSON-RPC): the program subscribes to the
  Klipper objects with `printer.objects.subscribe` and merges the `notify_status_update` changes, so
  it does not poll. The API key is sent in the `X-Api-Key` header of the WebSocket handshake and in
  `server.connection.identify`. After a Klipper restart the subscription is renewed; a dropped
  connection is re-established with a growing pause (1 s up to 60 s). While the WebSocket is not
  available (old Moonraker, a proxy without WebSockets, `https://` address, Klipper not ready) the
  status is read with the REST query `/printer/objects/query` as before. Everything else uses the
  REST API: upload to `gcodes`, print control, `gcode/script`, file list with thumbnails, macros,
  job history, webcams from the Moonraker configuration, Spoolman spool through the Moonraker proxy.
- **OctoPrint** – REST API with an API key.
- **PrusaLink** – API v1 with HTTP Digest login (user + password) or an API key, storage selection,
  print after upload. No G-code console or file list – control the printer from its screen.
- **Bambu Lab (LAN)** – needs the printer's **serial number** and **access code** from its screen;
  newer firmware requires LAN mode with developer mode enabled. Status comes over a persistent MQTT
  connection (TLS), with layers, chamber temperature and HMS messages. G-code is packed into a
  `.gcode.3mf` and uploaded over FTPS, then started without AMS (external spool) or – for
  multi-filament prints – with AMS mapping filament *n* → slot *n*. The printer preset must therefore
  have a start G-code intended for Bambu printers. The built-in camera is exposed through a local HTTP
  server on 127.0.0.1 and connected only while you watch it – see [Bambu Lab cameras](#bambu-lab-cameras).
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
port 8080, Bambu Lab built-in camera) or from the printer dialog. The view runs in an **adaptive
mode**: it downloads successive snapshots (`?action=snapshot`) and shows each only after it is
complete, so there is no stutter and no grey bands from half-received MJPEG frames. The counter in
the corner shows the real frame rate; double-click or ⛶ enlarges the view. When a camera provides no
snapshots, the regular MJPEG stream is used.

### Bambu Lab cameras

- **P1 and A1** send JPEG frames over TLS on port 6000 (login `bblp` + access code).
- **X1 and H2D** stream video over RTSPS: `rtsps://bblp:<access code>@<printer>:322/streaming/live/1`.
  Turn on **LAN Only Liveview** on the printer screen (Settings → Network), otherwise the stream is
  off. The program has its own small RTSP client (`OPTIONS`, `DESCRIBE`, `SETUP` with RTP inside the
  TLS connection, `PLAY`, Digest or Basic login), decodes the H.264 video with OpenH264 (built from
  source into the program) and turns it into JPEG frames for the camera view – up to 10 frames per
  second, enough to watch a print but not a smooth video. Streams sent as RTP/JPEG (MJPEG) are
  handled too; other codecs (e.g. H.265) give the message "the camera stream uses …, which this
  program cannot decode".

Which camera a Bambu printer has is decided by the RTSP address the printer reports over MQTT
(`ipcam.rtsp_url`), the model name or the serial number (X1C `00M…`, X1E `03W…`, H2D `094…`); when
unsure, the program checks which port answers. Decoding a 1080p stream takes some CPU time while the
camera view is open; nothing runs when nobody watches.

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
