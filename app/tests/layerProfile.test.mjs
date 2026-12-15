// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy obliczeń edytora zmiennej wysokości warstw (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  applyBrush,
  heightAt,
  heightColor,
  layersOf,
  resample,
  scaleProfile,
  smooth,
  toProfile,
} from "../src/lib/layerProfile.ts";

const near = (a, b, eps = 1e-6) => assert.ok(Math.abs(a - b) < eps, `${a} != ${b}`);

test("heightAt interpolates linearly and holds the ends", () => {
  const p = [0, 0.1, 10, 0.3];
  near(heightAt(p, -1), 0.1);
  near(heightAt(p, 5), 0.2);
  near(heightAt(p, 12), 0.3);
  assert.equal(heightAt([], 1), null);
});

test("resample + toProfile round-trip keeps the curve and drops collinear points", () => {
  const p = [0, 0.2, 4, 0.2, 6, 0.1, 10, 0.1];
  const s = resample(p, 10, 0.2);
  const back = toProfile(s);
  // Tylko narożniki (plus końce).
  assert.ok(back.length <= 10, `too many points: ${back.length}`);
  for (let z = 0; z <= 10; z += 0.37) near(heightAt(back, z), heightAt(p, z), 1e-3);
});

test("empty profile resamples to the base layer height", () => {
  const s = resample(undefined, 5, 0.24);
  assert.ok(s.h.every((h) => h === 0.24));
});

test("brush changes heights only within the radius and respects limits", () => {
  const s = resample(undefined, 20, 0.2);
  applyBrush(s, 10, 2, -0.5, 0.08, 0.3);
  const at = (z) => s.h[Math.round(z / s.step)];
  near(at(10), 0.08); // środek: przycięte do minimum
  near(at(5), 0.2); // poza promieniem bez zmian
  near(at(15), 0.2);
  assert.ok(at(11.5) > 0.08 && at(11.5) < 0.2, "edge is blended");
  applyBrush(s, 3, 1, 1, 0.08, 0.3);
  near(at(3), 0.3); // grubiej: do maksimum
});

test("smooth flattens a step; keepMin never makes layers thicker", () => {
  const p = [0, 0.1, 5, 0.1, 5.001, 0.3, 10, 0.3];
  const s = resample(p, 10, 0.2);
  const sm = smooth(s, 1, false, 0.05, 0.4);
  const at = (x, z) => x.h[Math.round(z / x.step)];
  assert.ok(at(sm, 4.8) > 0.1 && at(sm, 5.2) < 0.3, "step is blurred");
  near(at(sm, 1), 0.1, 1e-9);
  near(at(sm, 9), 0.3, 1e-9);
  const km = smooth(s, 1, true, 0.05, 0.4);
  for (let i = 0; i < s.h.length; i++) assert.ok(km.h[i] <= s.h[i] + 1e-12);
  assert.ok(at(km, 5.2) < 0.3, "the thick side next to the thin part gets thinner");
});

test("layersOf follows the profile, starts with the first layer and stays monotonic", () => {
  const p = [0, 0.1, 10, 0.3];
  const layers = layersOf(p, 10, 0.2, 0.2, 0.08, 0.28);
  near(layers[0][1], 0.2);
  for (let i = 1; i < layers.length; i++) {
    assert.ok(layers[i][0] > layers[i - 1][0]);
    assert.ok(layers[i][1] >= 0.08 - 1e-9 && layers[i][1] <= 0.28 + 1e-9);
  }
  assert.ok(layers[1][1] < 0.13, "thin at the bottom");
  near(layers.at(-1)[1], 0.28); // grubo na górze (przycięte do maksimum)
});

test("heightColor goes from blue (thin) to orange (thick)", () => {
  const thin = heightColor(0.08, 0.08, 0.3);
  const thick = heightColor(0.3, 0.08, 0.3);
  assert.ok(thin[2] > thin[0]);
  assert.ok(thick[0] > thick[2]);
});

test("scaleProfile scales z only", () => {
  assert.deepEqual(scaleProfile([0, 0.1, 10, 0.2], 2), [0, 0.1, 20, 0.2]);
});
