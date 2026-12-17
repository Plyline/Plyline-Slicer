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
| **Duet (RepRapFirmware 3)** | ✓ | ✓ | ✓ | ✓ with responses | ✓ | – | – | ✓ (from DWC settings) | – | ✓ (M112) |
| **Repetier-Server** | ✓ | ✓ | ✓ | ✓ (no responses) | ✓ | – | – | ✓ | – | – |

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
  connection (TLS), with layers, chamber temperature and HMS messages. The sliced plate is sent as a
  [`.gcode.3mf` package](gcode.md#bambu-lab-gcode3mf) (plate G-code, MD5, thumbnails and the
  filament list in `slice_info.config`, as Bambu Studio exports it) over FTPS and started with the
  MQTT `project_file` command (see [Starting a Bambu print](#starting-a-bambu-print)). The printer
  preset must have a start G-code intended for Bambu printers. The built-in camera is exposed through a local HTTP
  server on 127.0.0.1 and connected only while you watch it – see [Bambu Lab cameras](#bambu-lab-cameras).
- **Creality OS (stock firmware, no root)** – a persistent WebSocket connection (port 9999) like
  Creality Print uses on the local network, upload over HTTP, camera MJPEG on port 8080. No password.
  A rooted printer running Moonraker should be added as Klipper instead.
- **Marlin over USB** – G-code is streamed line by line with line numbers and checksums; `Resend`,
  `busy` and board resets are handled, temperatures are reported with `M155`/`M105`. Pause stops
  sending, cancel stops sending and turns off heating, STOP sends `M112`. The program must stay open
  until the print finishes; do not change this printer's settings during the print.
- **Duet (RepRapFirmware 3)** – the HTTP API of Duet Web Control, in both modes, detected
  automatically: **standalone** (Duet 2/3 with WiFi/Ethernet; `rr_connect`, `rr_model`, `rr_upload`,
  `rr_gcode`, `rr_reply`) and **SBC** (Duet 3 with a Raspberry Pi running DuetSoftwareFramework;
  `/machine/status`, `/machine/file`, `/machine/code`). The password is optional – only when one is
  set with `M551`. Sessions use the `X-Session-Key` header (RRF 3.5+) and are re-established when they
  time out. Status comes from the object model (state, heaters, job progress, layers, time left from
  the slicer/file estimate, position, speed and flow factors). Uploads go to `0:/gcodes` with a CRC32
  check and are started with `M32`; pause/resume/cancel use `M25`/`M24`/`M0`, STOP sends `M112` and
  *Firmware restart* `M999`. The camera URL is read from the Duet Web Control settings
  (`0:/sys/dwc-settings.json`), or set it in the printer dialog.
- **Repetier-Server** – REST API (`/printer/api/<printer>`) with the API key in the `x-api-key`
  header (Global Settings → Connectivity). The address usually includes port 3344. One server can
  run several printers: enter the **printer slug** (as in the printer's URL in the Repetier-Server
  interface) or leave it empty to use the first printer. Printing after upload adds the file to the
  job queue (it starts as soon as the printer is free); without it the file is stored as a model.
  Pause sends `@pause`, resume `continueJob`, cancel `stopJob`; the **Files** tab lists the stored
  models. Cameras come from the printer configuration.

## Adding a printer

**Device** → **+ Add** (or *Add printer…* in the send dialog):

1. **Find printers on the network** searches with mDNS, scans the local /24 subnet (Moonraker on
   port 7125, OctoPrint/PrusaLink `/api/version`, the Creality port 9999, Duet and Repetier-Server –
   see below; the checks of one address run at the same time, redirects are not followed, and
   Repetier-Server printers whose slug is not `[A-Za-z0-9_-]+` are skipped), listens for Bambu Lab SSDP announcements (with serial number) and lists USB serial
   ports (without opening them). Picking a result fills in the connection type, the address and –
   for Bambu Lab and Repetier-Server – the serial number / printer slug. Or enter the address
   manually.
2. Choose the **connection type**, a **name**, and the credentials: API key, user/password (PrusaLink,
   OctoPrint login), serial number + access code (Bambu Lab), an optional password (Duet), or API
   key + printer slug (Repetier-Server).
3. Optional: a **camera** stream URL (only when the printer does not report one, e.g.
   `http://192.168.1.50:8080/?action=stream`) and the **printer preset** used for this machine.
4. **Test connection**, then **Save**.

Printers you set up in OrcaSlicer or PrusaSlicer with a network connection are also offered after
[importing their presets](presets.md#importing-from-orcaslicer-and-prusaslicer): **Add to My
printers** creates the connection with the imported printer preset. API keys and passwords are not
imported – enter them here.

### How Duet and Repetier-Server are found

- **Duet (RepRapFirmware 3)** – on port 80 the search asks for `/rr_model?key=boards` (standalone
  board) and, if that does not answer, `/machine/status` (Duet with an SBC / DuetSoftwareFramework).
  A board reporting `RepRapFirmware` is listed under its network name (`network.name`) or board
  name. A board protected with a password answers `401` with the page *“Your Duet rejected the HTTP
  request”* – it is listed as *Duet* and the password is entered when adding it. In mDNS,
  RepRapFirmware announces an `_http._tcp` service with the TXT record
  `product=RepRapFirmware…`; such services are listed directly, other `_http._tcp` services named
  *duet…* are checked with the requests above. A standalone board without a password opens a short
  HTTP session (as Duet Web Control does), which expires after a few seconds.
- **Repetier-Server** – the search asks for `/printer/info` on port 3344, which works without an
  API key. Every printer configured on the server becomes a separate entry *“printer (server
  name)”*; picking it fills in its slug. The API key is entered when adding the printer. Repetier-Server
  does not document an mDNS service type, so `_http._tcp` services on port 3344 or with *repetier* in
  their name are checked the same way.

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
- **Pause / Resume / Cancel print**, **Firmware restart** (Klipper, Duet) and **STOP** – an immediate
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
port 8080, Bambu Lab built-in camera, Duet Web Control settings, Repetier-Server printer configuration) or from the printer dialog. The view runs in an **adaptive
mode**: it downloads successive snapshots (`?action=snapshot`) and shows each only after it is
complete, so there is no stutter and no grey bands from half-received MJPEG frames. The counter in
the corner shows the real frame rate; double-click or ⛶ enlarges the view. When a camera provides no
snapshots, the regular MJPEG stream is used.

### Starting a Bambu print

After the upload the program publishes on `device/<serial>/request` (fields as in Bambu Studio and
[OpenBambuAPI](https://github.com/Doridian/OpenBambuAPI/blob/main/mqtt.md#printproject_file)):

```json
{"print": {"command": "project_file", "param": "Metadata/plate_1.gcode",
  "url": "file:///sdcard/cube.gcode.3mf", "file": "cube.gcode.3mf", "md5": "<MD5 of the uploaded file>",
  "subtask_name": "cube", "project_id": "0", "profile_id": "0", "task_id": "0", "subtask_id": "0",
  "bed_type": "auto", "timelapse": false, "bed_leveling": true, "flow_cali": false,
  "vibration_cali": false, "layer_inspect": false,
  "use_ams": true, "ams_mapping": [2, -1, 4],
  "ams_mapping2": [{"ams_id": 0, "slot_id": 2}, {"ams_id": 255, "slot_id": 255}, {"ams_id": 1, "slot_id": 0}]}}
```

`ams_mapping` is indexed by the filament number of the print (0 = filament 1) like in Bambu Studio;
the value is the global AMS slot (`AMS unit × 4 + slot`), `-1` for filaments the plate does not use.
The filaments come from the package's `slice_info.config` and are matched against the AMS report of
the printer:

1. same filament type and the closest colour (an exact colour wins, every slot is used once),
2. filaments without a match (or without a type – plain G-code, e.g. from the print queue): filament
   *n* → slot *n* if that slot holds a spool and is still free, otherwise the first free slot with a
   spool. Empty or missing slots are never used: when the print needs more filaments than there are
   loaded AMS slots (or the printer has no AMS), sending stops with an explanation before the file is
   uploaded. A package without `slice_info.config` counts its filaments from the `T<n>` commands of
   its G-code.

File names with control characters (`\r`, `\n`, `\0` …) are rejected for every printer type, so a
name cannot inject FTP commands or HTTP headers.

A print with a single filament uses AMS only if an AMS slot holds the same type and matches the
colour better than the external spool; otherwise it prints from the external spool
(`use_ams: false`).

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
