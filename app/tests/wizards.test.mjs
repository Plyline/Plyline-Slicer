// SPDX-License-Identifier: AGPL-3.0-or-later
import { test } from "node:test";
import assert from "node:assert/strict";
import { registerHooks } from "node:module";

// Kalkulator bez stanu języka Svelte i wywołań Tauri.
const hooks = registerHooks({
  resolve(specifier, context, next) {
    if (specifier === "./i18n.svelte") return { shortCircuit: true, url: "data:text/javascript,export const t=k=>k" };
    return next(specifier, context);
  },
});
const { computeWizard, paAtHeight, plylineOneBands, wizardFields } = await import("../src/lib/wizards.ts");
hooks.deregister();
const one = (input, config = {}) => computeWizard("plyline_one", input, (k) => config[k]);
const values = (result) => Object.fromEntries(result.changes.map((c) => [c.key, c.to]));

test("Plyline One measures PA from the top of the base and follows the saved bands", () => {
  const bands = (z) => plylineOneBands(Array.from({ length: 11 }, (_, i) => ({
    from_z: z + 2 * i, to_z: z + 2 * i + 2, changes: { pressure_advance: i / 100 },
  })));
  const current = bands(24);
  for (const [height, pa] of [["20", 0], ["29,35", 0.04], ["29.99", 0.04], ["30.00", 0.05], ["41,99", 0.10]]) {
    assert.equal(paAtHeight(current, height), pa);
  }
  for (const bad of ["19.99", "42", "29.555", "", "2e1", "abc"]) assert.equal(paAtHeight(current, bad), undefined);
  assert.equal(paAtHeight(bands(20), "16,01"), 0);
  assert.equal(paAtHeight(bands(20), "29,35"), 0.06);
});

test("Plyline One combines all seven corrections and accounts for existing compensation", () => {
  // Skala 99%, nadmiar konturu 0,10 mm na stronę, otwory za małe o 0,20 mm.
  const result = one({
    xl: 99.2, yl: 59.6, yw: 45.74, xw: 12.08, z: 19.9, bottom: 99.4,
    h6: 5.74, h10: 9.7, h15: 14.65, w6: 6, v6: 5.8, w10: 10, v10: 9.8, w14: 14, v14: 13.8,
    pa: 0.04,
  }, { xy_hole_compensation: 0.02, elephant_foot_compensation: 0.15 });
  assert.deepEqual(values(result), {
    pressure_advance: 0.04, filament_shrink: 99, filament_shrinkage_compensation_z: 99.5,
    xy_contour_compensation: -0.1, xy_hole_compensation: 0.12, horizontal_hole_compensation: 0.2,
    elephant_foot_compensation: 0.25,
  });
});

test("Plyline One accepts single groups and zero PA, never invents missing measurements", () => {
  assert.deepEqual(values(one({ pa: 0 }, { pressure_advance: 0.04 })), { pressure_advance: 0 });
  assert.deepEqual(values(one({ z: 20.1 })), { filament_shrinkage_compensation_z: 100.5 });
  assert.deepEqual(values(one({ xl: 100, bottom: 100.2 })), { elephant_foot_compensation: 0.1 });
  assert.ok(one({ w6: 6, v6: 5.8 }).error);
  assert.ok(one({ xl: 60, pa: 0.04 }).error);
  assert.ok(one({ h6: NaN }).error);
  assert.ok(one({}).error);
});

test("Plyline One accounts for local layer heights when explaining sag compensation", () => {
  const holes = { w6: 6, v6: 5.8, w10: 10, v10: 9.8, w14: 14, v14: 13.8 };
  const result = one(holes, { horizontal_hole_layers: true });
  assert.equal(values(result).horizontal_hole_compensation, 0.2);
  assert.ok(result.details.some((d) => d.includes("local layer heights")));
});

test("the separate dimensions wizard still uses two 60 × 12 bars", () => {
  const fields = wizardFields("dimensions");
  const nominal = Object.fromEntries(fields.map((f) => [f.id, f.nominal]));
  assert.equal(nominal.xl, 60);
  assert.equal(nominal.yw, 12);
  const result = computeWizard("dimensions", nominal, () => undefined);
  assert.equal(result.changes.length, 4);
  assert.ok(result.changes.every((c) => c.from === c.to));
});
