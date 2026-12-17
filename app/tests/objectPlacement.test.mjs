// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy położenia modeli z ustawień drukarki: `best_object_pos`, `preferred_orientation` (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { bestObjectPos, importRotation, pileCenter } from "../src/lib/objectPlacement.ts";

test("best object position parses Orca points", () => {
  assert.deepEqual(bestObjectPos("0.5x0.5"), [0.5, 0.5]);
  assert.deepEqual(bestObjectPos("0.7x0.5"), [0.7, 0.5]);
  assert.deepEqual(bestObjectPos("0.5x0.05"), [0.5, 0.05]);
  assert.deepEqual(bestObjectPos("2x-1"), [1, 0]);
  assert.deepEqual(bestObjectPos(""), [0.5, 0.5]);
  assert.deepEqual(bestObjectPos(undefined), [0.5, 0.5]);
});

test("pile center follows the alignment but stays on the bed", () => {
  const bed = [0, 0, 200, 100];
  assert.deepEqual(pileCenter(bed, { w: 20, d: 20 }, [0.5, 0.5]), { x: 100, y: 50 });
  assert.deepEqual(pileCenter(bed, { w: 20, d: 20 }, [0.7, 0.5]), { x: 140, y: 50 });
  // Przy krawędzi – grupa cała na stole.
  assert.deepEqual(pileCenter(bed, { w: 20, d: 20 }, [0.5, 0.05]), { x: 100, y: 10 });
  assert.deepEqual(pileCenter(bed, { w: 300, d: 20 }, [1, 1]), { x: 100, y: 90 });
});

test("preferred orientation only for model files", () => {
  assert.equal(importRotation("C:/m/part.stl", 90), 90);
  assert.equal(importRotation("C:/m/part.STL", -90), 270);
  assert.equal(importRotation("C:/m/project.3mf", 90), 0);
  assert.equal(importRotation("a.obj", undefined), 0);
});
