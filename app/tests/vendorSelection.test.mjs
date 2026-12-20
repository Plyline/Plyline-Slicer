// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy sekcji „Producenci” menedżera presetów (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  checkedTotals,
  formatSize,
  initialChecked,
  keptAnyway,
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
