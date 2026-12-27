# Optional statistics and crash reports in Plyline Slicer

Usage statistics and diagnostics both start **off**. You can enable either one independently. You can decline, close the prompt or use the slicer offline. The slicer works the same either way. You can change your choice in **About Plyline → Statistics and diagnostics**. The command-line tool does not participate.

## What happens if you opt in

Plyline uses the information to prioritize printer profiles, identify slicing problems and understand feature usage. Processing is based on your consent. The desktop app creates a separate random installation key for each option you enable. The server stores its digest to link activity from the same installation. This is pseudonymous data.

## Usage statistics

The app sends small batches over HTTPS to `api.plyline.dev/v1/events`. Each event has a random retry ID, the UTC day, application version and operating system family. The event describes one of these actions.

- First launch with consent on a new profile directory, later enrollment on an existing installation or subsequent app launch.
- Successful slicing of a plate, including the system printer model ID or a generic category, first material category, first nozzle diameter, configured layer height, elapsed processing time, estimated grams and the Brick Layers, Arachne and Plyline One flags.
- Failure during slicing, validation or G-code generation. No error text or stack trace is included.
- Successful export or transfer, including transfers through the farm queue. These events do not prove a physical print completed.

The analytics payload excludes geometry, G-code, file paths and names, custom profile names, credentials, printer addresses and serial numbers. It excludes a hardware fingerprint. Cloudflare processes network metadata such as the source IP to deliver and rate-limit requests. The analytics database does not store IP addresses. The authorized administrator sees aggregate usage counts.

## Crash and error reports

With this separate option enabled, the app sends a random session ID, retry IDs, UTC day, system family and app version to `api.plyline.dev/v1/diagnostics`. A session starts when reporting is enabled or the app starts with permission. One running copy per installation records diagnostics. Session counts allow the dashboard to show the percentage of sessions without a recorded interruption.

- A report can include an error category, up to 30 recent operation names from a fixed list, seconds since monitoring began, the last catalog printer model, nozzle and layer heights, and approximate triangle count in thousands. Rust panics may include a built-in source module and line number.
- Reports cover Rust panics including recovered ones, interface errors, unhandled promises, loss of a WebGL context, delayed interface timers, import, slicing, G-code and export errors. A delay can also occur after sleep.
- The app saves the last stage locally. It clears the marker on normal exit. If a marker remains, the next monitored launch can report an interruption with the original session day and the time of its last saved stage. A forced exit or power loss can produce the same signal.
- The app sends no error messages, stack traces, memory dumps, screenshots, document names or contents. The private dashboard includes individual reports without installation or session IDs. The administrator can open a GitHub draft containing a category, version, system and operation names. Publishing requires a separate action.

## Storage and withdrawal

Each channel keeps the choice, key and up to 500 pending events in its own file in the app data directory. Treat `analytics.json` and `diagnostics.json` as private. Pending events expire after 30 UTC days and are discarded when the app next runs. Cloudflare Workers receives requests and stores events in Cloudflare D1 in the EU. Daily cleanup removes events outside the 90-day window. Network processing and backups are separate from the live database.

Uncheck the relevant option and choose **Save choices** to stop collection, clear the local queue and request deletion of that channel’s events. **Turn off both and delete data** withdraws both permissions. The app keeps the key until the deletion is acknowledged. If offline, reopen the app online before uninstalling or clearing its data. A request already in progress may finish before deletion. Removing local data first can prevent matching the old installation. Withdrawal does not affect the lawfulness of processing before withdrawal.

## Contact

The project contact for data protection is Damian Owczarek, dowczarek@proton.me. Contact the project about access, correction, erasure, restriction or portability. Do not send your installation key, full settings, project files or printer credentials by email. You may also contact your local data protection authority. No decisions about individuals are made from usage statistics.

This notice covers optional desktop usage statistics and diagnostics. Update checks, profile downloads and user-requested transfers to printers are separate functions.
