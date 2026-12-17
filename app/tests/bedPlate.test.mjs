// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy wyboru płyty stołu i temperatury stołu płyty (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { BED_PLATES, bedPlate, plateBedTemp } from "../src/lib/bedPlate.ts";

test("plate list matches the curr_bed_type values", () => {
  assert.deepEqual(
    BED_PLATES.map((p) => p.id),
    ["cool_plate", "engineering_plate", "high_temp_plate", "textured_plate", "textured_cool_plate", "supertack_plate"],
  );
  assert.equal(bedPlate("nope").id, "textured_plate");
  assert.equal(bedPlate("high_temp_plate").temp, "bed_temperature");
});

test("bed temperature of the selected plate", () => {
  const values = { bed_temperature: 60, cool_plate_temp: 35, cool_plate_temp_initial_layer: 35, eng_plate_temp: 0, supertack_plate_temp: 0, supertack_plate_temp_initial_layer: 45 };
  const value = (k) => values[k];
  assert.deepEqual(plateBedTemp(value, false, "cool_plate"), { temp: 60, supported: true });
  assert.deepEqual(plateBedTemp(value, true, "cool_plate"), { temp: 35, supported: true });
  assert.deepEqual(plateBedTemp(value, true, "engineering_plate"), { temp: 60, supported: false });
  // Tylko jedna z temperatur 0 – druga dla obu.
  assert.deepEqual(plateBedTemp(value, true, "supertack_plate"), { temp: 45, supported: true });
  // Brak wartości płyty – jak `bed_temperature` (formuła domyślna).
  assert.deepEqual(plateBedTemp(value, true, "textured_plate"), { temp: 60, supported: true });
});
