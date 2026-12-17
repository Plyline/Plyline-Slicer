// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy macierzy płukania i jej wyliczania z kolorów (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  autoMatrix,
  clampMultiplier,
  flushVolume,
  formatMatrix,
  parseMatrix,
  parseNumber,
  removeFromMatrix,
  resizeMatrix,
  toMm,
  toMm3,
} from "../src/lib/flush.ts";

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

test("removing a filament drops its row and column", () => {
  // 3 × 3: wiersz = z, kolumna = na.
  const m = [0, 1, 2, 10, 0, 12, 20, 21, 0];
  assert.deepEqual(removeFromMatrix(m, 3, 1), [0, 2, 20, 0]);
  assert.deepEqual(removeFromMatrix(m, 3, 2), [0, 1, 10, 0]);
});

test("number input: decimal comma, empty = no value", () => {
  assert.equal(parseNumber("12,5"), 12.5);
  assert.equal(parseNumber(" 7 "), 7);
  assert.equal(parseNumber("1.5"), 1.5);
  assert.equal(parseNumber(""), null);
  assert.equal(parseNumber("abc"), null);
  assert.equal(parseNumber("1,2,3"), null);
});

test("multiplier is clamped and never null", () => {
  assert.equal(clampMultiplier(null), 1);
  assert.equal(clampMultiplier(Number.NaN), 1);
  assert.equal(clampMultiplier(9), 5);
  assert.equal(clampMultiplier(-1), 0);
  assert.equal(clampMultiplier(1.2), 1.2);
});

test("transparent colours count as white, nozzle volume is added like Orca's minimum", () => {
  assert.equal(flushVolume("#000000", "#12345600"), flushVolume("#000000", "#FFFFFF"));
  assert.equal(flushVolume("#000000", "#123456FF"), flushVolume("#000000", "#123456"));
  const m = autoMatrix(["#000000", "#FFFFFF", "#FFFFFF"], [false, false, true], 100);
  assert.equal(m[1], 660);
  // Stałe dla filamentu podporowego (rozpuszczalnego) bez minimum, jak w Orce.
  assert.equal(m[2], 230);
  assert.ok(m[7] >= 700);
});
