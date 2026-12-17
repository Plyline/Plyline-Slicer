// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy macierzy płukania i jej wyliczania z kolorów (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { autoMatrix, flushVolume, formatMatrix, parseMatrix, resizeMatrix, toMm, toMm3 } from "../src/lib/flush.ts";

test("matrix text round trip and resize", () => {
  assert.deepEqual(parseMatrix("0, 280, 160.5, 0"), { values: [0, 280, 160.5, 0], side: 2 });
  assert.equal(parseMatrix("0 1 2"), null);
  assert.equal(parseMatrix(""), null);
  assert.equal(formatMatrix([0, 280.04, 160.5, 0]), "0, 280, 160.5, 0");
  assert.deepEqual(resizeMatrix([0, 1, 2, 0], 2, 3, 9), [0, 1, 9, 2, 0, 9, 9, 9, 0]);
  assert.deepEqual(resizeMatrix([0, 1, 9, 2, 0, 9, 9, 9, 0], 3, 2, 5), [0, 1, 2, 0]);
});

test("mm³ and mm of filament", () => {
  assert.ok(Math.abs(toMm(240.53, 1.75) - 100) < 0.01);
  assert.ok(Math.abs(toMm3(100, 1.75) - 240.53) < 0.01);
  assert.ok(Math.abs(toMm(70.69, 3) - 10) < 0.01);
});

test("colour based purge volumes follow Orca's formula", () => {
  // Ten sam kolor: minimum 60 mm³.
  assert.equal(flushVolume("#FF0000", "#FF0000"), 60);
  // Czarny → biały wymaga dużo więcej niż biały → czarny.
  const darkToLight = flushVolume("#000000", "#FFFFFF");
  const lightToDark = flushVolume("#FFFFFF", "#000000");
  assert.equal(darkToLight, 560);
  assert.equal(lightToDark, 80);
  assert.ok(darkToLight > lightToDark);
  // Dodatkowe minimum dodawane do wyniku.
  assert.equal(flushVolume("#FFFFFF", "#000000", 20), 100);
});

test("auto matrix: zero diagonal, soluble filaments like Orca support filaments", () => {
  const m = autoMatrix(["#000000", "#FFFFFF", "#FFFFFF"], [false, false, true]);
  assert.equal(m.length, 9);
  assert.deepEqual([m[0], m[4], m[8]], [0, 0, 0]);
  assert.equal(m[1], 560);
  assert.equal(m[2], 230);
  assert.ok(m[7] >= 700 && m[6] >= 700);
});
