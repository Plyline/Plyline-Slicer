# Print farm: dashboard, queue and history

[← README](../README.md)

For more than one printer, the **Device** tab has a **Dashboard** (the first item of the printer
list), a **job queue** and a **print history**. Printers are connected as described in
[Printers](printers.md).

## Dashboard

The dashboard shows a tile for every printer: state, progress, current layer, time left and nozzle
/ bed temperatures. Clicking a name opens the printer's details and controls.

A **background monitor** polls the status of all printers every 3 seconds, also while you work in
another tab. Marlin printers on USB are polled only after their connection has been opened, because
opening the serial port resets the board (the tile shows *USB – open*).

## Clear-bed confirmation

When a print finishes or is cancelled, the printer's tile waits for **✓ Bed clear**. Until you
confirm that the previous print has been removed, the queue will **never** start another job on that
printer.

## Job queue

To queue a job, slice the plate, choose **Send to printer…** → **To queue** and pick a target:

- a **specific printer**, or
- **any printer with the preset** used for slicing (assign the printer preset in each printer's
  settings) – the first one that becomes ready takes the job;
- optionally several **copies** (one job per copy).

The G-code is copied into the queue folder, so you can keep working on other plates. Jobs can be
reordered (*Up* / *Down*), removed, and failed jobs retried (*Retry*).

With **Send automatically** enabled on the dashboard, the program uploads and starts the first
waiting job that fits a **ready** printer – one that is idle, finished or cancelled **and** whose bed
has been confirmed clear. Without it the queue only waits.

## History

History records the prints of all printers – including prints started from the printer's own screen
– **while the program is running**: file, printer, start, duration, the time estimated by the slicer
(for jobs sent from Plyline), filament usage and the result (*completed*, *cancelled*, *error*,
*interrupted*). The dashboard shows statistics; the history can be cleared. Up to 1000 entries are
kept.

## Notifications

System notifications are shown when a print finishes, fails, pauses (e.g. filament change), when a
queued job starts and when an upload fails. They can be switched off on the dashboard
(*Notifications*).

## Files

The farm keeps its data in the app data directory (`%APPDATA%\dev.plyline.app` on Windows,
`~/.local/share/dev.plyline.app` on Linux):

| File | Contents |
|---|---|
| `queue/` | G-code files of queued jobs |
| `farm.json` | the queue, *Send automatically* and *Notifications* switches |
| `history.json` | print history |
| `printers.json` | the printer list (credentials are in the system credential store) |
