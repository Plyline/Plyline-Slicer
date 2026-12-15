// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy obliczeń edytora zmiennej wysokości warstw (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  applyBrush,
  heightAt,
  heightColor,
  layerLimits,
  layersOf,
  MIN_LAYER,
  profileAfterTransform,
  resample,
  sameSamples,
  scaleProfile,
  smooth,
  toProfile,
  undoShortcut,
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

test("profileAfterTransform: scale rescales, X/Y rotation drops, Z rotation keeps", () => {
  const p = [0, 0.2, 10, 0.1];
  const r0 = [0, 0, 0];
  const s1 = [1, 1, 1];
  // Obrót wokół Z – ten sam profil (ta sama tablica), mimo zmiany wysokości z obliczeń.
  assert.equal(profileAfterTransform(p, r0, [0, 0, 45], s1, s1, 10, 10), p);
  assert.equal(profileAfterTransform(p, r0, [0, 0, 45], s1, s1, 10, 12), p);
  // Obrót wokół X lub Y – profil znika.
  assert.equal(profileAfterTransform(p, r0, [90, 0, 0], s1, s1, 10, 20), undefined);
  assert.equal(profileAfterTransform(p, r0, [0, 30, 0], s1, s1, 10, 10), undefined);
  assert.equal(profileAfterTransform(p, r0, [90, 0, 0], s1, [2, 2, 2], 10, 20), undefined);
  // Skala – wysokości punktów rosną z wysokością obiektu, grubości bez zmian.
  assert.deepEqual(profileAfterTransform(p, r0, r0, s1, [1, 1, 2], 10, 20), [0, 0.2, 20, 0.1]);
  // Skala tylko w XY (wysokość bez zmian) – bez zmian.
  assert.equal(profileAfterTransform(p, r0, r0, s1, [2, 2, 1], 10, 10), p);
  assert.equal(profileAfterTransform(undefined, r0, [90, 0, 0], s1, s1, 10, 20), undefined);
});

test("layerLimits matches the slicer (layer_profile::limits)", () => {
  assert.deepEqual(layerLimits(0.07, 0.3, 0.2), { min: 0.07, max: 0.3 });
  // Brak minimum – 0,05; brak maksimum – wysokość warstwy.
  assert.deepEqual(layerLimits(0, 0, 0.2), { min: 0.05, max: 0.2 });
  // Minimum nie poniżej najcieńszej warstwy silnika; maksimum nie poniżej minimum.
  assert.equal(layerLimits(0.01, 0.3, 0.2).min, MIN_LAYER);
  assert.deepEqual(layerLimits(0.2, 0.1, 0.2), { min: 0.2, max: 0.2 });
});

test("sameSamples detects an unchanged chart", () => {
  const a = resample(undefined, 10, 0.2);
  const b = resample(undefined, 10, 0.2);
  assert.ok(sameSamples(a, b));
  applyBrush(b, 5, 1, 0.05, 0.05, 0.3);
  assert.ok(!sameSamples(a, b));
  // Pędzel przy granicy nic nie zmienia – też „bez zmian”.
  const c = resample(undefined, 10, 0.3);
  const d = resample(undefined, 10, 0.3);
  applyBrush(d, 5, 1, 0.05, 0.05, 0.3);
  assert.ok(sameSamples(c, d));
});

test("undoShortcut ignores typing, modals and dragging", () => {
  const free = { typing: false, modal: false, dragging: false };
  const key = (k, shift = false, ctrl = true) => ({ key: k, ctrlKey: ctrl, shiftKey: shift });
  assert.equal(undoShortcut(key("z"), free), "undo");
  assert.equal(undoShortcut(key("Z", true), free), "redo");
  assert.equal(undoShortcut(key("y"), free), "redo");
  assert.equal(undoShortcut(key("z", false, false), free), null);
  assert.equal(undoShortcut(key("s"), free), null);
  assert.equal(undoShortcut(key("z"), { ...free, typing: true }), null);
  assert.equal(undoShortcut(key("z"), { ...free, modal: true }), null);
  assert.equal(undoShortcut(key("y"), { ...free, dragging: true }), null);
});
