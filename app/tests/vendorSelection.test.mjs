// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy sekcji „Producenci” menedżera presetów (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  availableUpdates,
  checkedTotals,
  downloadable,
  downloadRefs,
  downloadTotals,
  formatSize,
  initialChecked,
  keptAnyway,
  missingRows,
  searchVendors,
  selectionChanged,
  selectionPayload,
  toggleAll,
} from "../src/lib/vendorSelection.ts";

const pkg = (id, name, extra = {}) => ({
  id,
  name,
  version: "1.0.0",
  enabled: true,
  loaded: true,
  always: false,
  from_cache: false,
  bundled: true,
  needed_by: [],
  used_by: [],
  printers: 10,
  models: 3,
  size: 2_000_000,
  ...extra,
});

const list = [
  pkg("generic", "Generic", { always: true, printers: 0, size: 20_000 }),
  pkg("bambu", "Bambu Lab"),
  pkg("creality", "Creality", { enabled: false, loaded: false }),
  pkg("prusa", "Prusa Research", { used_by: ["Prusa MK4 0.4 nozzle"] }),
  pkg("qidi", "QIDI", { enabled: false, loaded: true, needed_by: ["My QIDI PLA"] }),
];

test("search by name or id", () => {
  assert.deepEqual(searchVendors(list, "  ").length, 5);
  assert.deepEqual(searchVendors(list, "prusa res").map((v) => v.id), ["prusa"]);
  assert.deepEqual(searchVendors(list, "BAMBU").map((v) => v.id), ["bambu"]);
  assert.deepEqual(searchVendors(list, "zzz"), []);
});

test("payload: all checked means no selection", () => {
  assert.deepEqual(initialChecked(list), ["generic", "bambu", "prusa"]);
  assert.equal(selectionPayload(list, ["bambu", "creality", "prusa", "qidi"]), null);
  assert.deepEqual(selectionPayload(list, ["generic", "prusa"]), ["prusa"]);
  assert.deepEqual(selectionPayload(list, []), []);
});

test("changed against the stored selection", () => {
  assert.equal(selectionChanged(list, false, initialChecked(list)), false);
  assert.equal(selectionChanged(list, false, ["prusa"]), true);
  assert.equal(selectionChanged(list, false, ["bambu", "creality", "prusa", "qidi"]), true);
  const everything = list.map((v) => ({ ...v, enabled: true }));
  assert.equal(selectionChanged(everything, true, everything.map((v) => v.id)), false);
  assert.equal(selectionChanged(everything, true, ["prusa"]), true);
});

test("unchecked vendors still in use are reported", () => {
  const kept = keptAnyway(list, ["bambu"]);
  assert.deepEqual(
    kept.map((k) => [k.vendor.id, k.presets]),
    [
      ["prusa", ["Prusa MK4 0.4 nozzle"]],
      ["qidi", ["My QIDI PLA"]],
    ],
  );
  assert.deepEqual(keptAnyway(list, ["prusa", "qidi"]), []);
});

test("select all / none in the shown list, totals and sizes", () => {
  const shown = searchVendors(list, "r");
  assert.deepEqual(toggleAll(["bambu"], shown, true).sort(), ["bambu", "creality", "prusa"]);
  assert.deepEqual(toggleAll(["bambu", "prusa", "generic"], list, false), ["generic"]);
  assert.deepEqual(checkedTotals(list, ["prusa"]), { vendors: 2, printers: 10, size: 2_020_000 });
  assert.equal(formatSize(20_000), "20 kB");
  assert.equal(formatSize(300), "1 kB");
  assert.equal(formatSize(8_400_000), "8.4 MB");
});

const online = (id, name, extra = {}) => ({
  id,
  name,
  version: "1.1.0",
  size: 300_000,
  sha256: id.padEnd(64, "0"),
  installed: null,
  update: false,
  compatible: true,
  printers: 4,
  models: 1,
  signed: true,
  ...extra,
});

const release = [
  online("generic", "Generic", { installed: "1.0.0" }),
  online("bambu", "Bambu Lab", { installed: "1.0.0", update: true }),
  online("prusa", "Prusa Research", { installed: "1.1.0" }),
  online("elegoo", "Elegoo", { printers: 12 }),
  online("voron", "Voron", { printers: null, size: 50_000 }),
  online("future", "Future Co", { compatible: false }),
];

test("not-installed packages are offered for download, incompatible ones are not", () => {
  assert.deepEqual(downloadable(release, list).map((p) => p.id), ["elegoo", "voron"]);
  // Wpis „niezainstalowany” z wydania, ale pakiet jest lokalnie (np. lista sprzed wczytania) – pomijany.
  assert.deepEqual(downloadable([online("creality", "Creality")], list), []);
  assert.deepEqual([...availableUpdates(release, list)], [["bambu", "1.1.0"]]);
});

test("download consent carries exactly the listed version and checksum", () => {
  const refs = downloadRefs(release, ["elegoo", "prusa-not-listed", "voron"]);
  assert.deepEqual(refs, [
    { id: "elegoo", version: "1.1.0", sha256: "elegoo".padEnd(64, "0") },
    { id: "voron", version: "1.1.0", sha256: "voron".padEnd(64, "0") },
  ]);
  assert.deepEqual(downloadTotals(release, ["elegoo", "voron"]), { count: 2, size: 350_000, printers: 12 });
  assert.deepEqual(downloadTotals(release, []), { count: 0, size: 0, printers: 0 });
});

test("search covers packages from the release too", () => {
  assert.deepEqual(searchVendors(downloadable(release, list), "vor").map((p) => p.id), ["voron"]);
});

test("missing packages: offline shows every candidate, online only real packages", () => {
  const missing = [
    { id: "elegoo", chosen: true, needed_by: [] },
    { id: "acme", chosen: false, needed_by: ["My PLA"] },
    { id: "bambu", chosen: false, needed_by: ["X"] },
  ];
  assert.deepEqual(missingRows(missing, null).map((r) => [r.id, r.name, r.pkg]), [
    ["elegoo", "elegoo", null],
    ["acme", "acme", null],
    ["bambu", "bambu", null],
  ]);
  const rows = missingRows(missing, release);
  // acme nie istnieje w wydaniu; bambu jest zainstalowany według wydania – nie do pobrania.
  assert.deepEqual(rows.map((r) => [r.id, r.name, r.chosen]), [["elegoo", "Elegoo", true]]);
  assert.equal(rows[0].pkg?.sha256, "elegoo".padEnd(64, "0"));
});
