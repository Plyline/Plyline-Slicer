// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy układu płyt i przypisania obiektów do płyt (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  dropOnPlate,
  packPlates,
  plateAfterRemove,
  plateAt,
  plateCenter,
  plateColumns,
  plateFileName,
  plateOrigin,
} from "../src/lib/plates.ts";

const near = (a, b, eps = 1e-9) => assert.ok(Math.abs(a - b) < eps, `${a} != ${b}`);
const BED = [0, 0, 250, 200];

test("plate columns follow Orca's compute_colum_count", () => {
  assert.deepEqual([1, 2, 3, 4, 5, 9, 10, 36].map(plateColumns), [1, 2, 2, 2, 3, 3, 4, 6]);
});

test("plates form a grid to the right and towards -Y with a 1/5 gap", () => {
  assert.deepEqual(plateOrigin(0, 1, BED), { x: 0, y: 0 });
  near(plateOrigin(1, 2, BED).x, 300);
  assert.equal(plateOrigin(1, 2, BED).y, 0);
  // Trzy płyty: dwie kolumny, trzecia w drugim rzędzie.
  const third = plateOrigin(2, 3, BED);
  assert.equal(third.x, 0);
  near(third.y, -240);
  // Centred bed: origin stays a pure offset.
  const c = plateCenter(1, 2, [-100, -100, 100, 100]);
  near(c.x, 240);
  near(c.y, 0);
});

test("plateAt finds the plate under a point and -1 in the gap", () => {
  assert.equal(plateAt(10, 10, 3, BED), 0);
  assert.equal(plateAt(310, 50, 3, BED), 1);
  assert.equal(plateAt(125, -100, 3, BED), 2);
  assert.equal(plateAt(270, 50, 3, BED), -1, "gap between plates");
  assert.equal(plateAt(310, 50, 1, BED), -1, "no second plate");
});

test("dropping an object on another plate reassigns it with plate-relative coordinates", () => {
  assert.deepEqual(dropOnPlate(350, 60, 0, 2, BED), { plate: 1, x: 50, y: 60 });
  // Dropped in the gap: stays on its plate, coordinates relative to it (outside its bed).
  const gap = dropOnPlate(270, 60, 1, 2, BED);
  assert.equal(gap.plate, 1);
  near(gap.x, -30);
  assert.deepEqual(dropOnPlate(20, 30, 1, 2, BED), { plate: 0, x: 20, y: 30 });
});

test("removing a plate shifts later plates and drops objects of the removed one", () => {
  assert.equal(plateAfterRemove(0, 1), 0);
  assert.equal(plateAfterRemove(1, 1), null);
  assert.equal(plateAfterRemove(3, 1), 2);
});

test("packPlates keeps objects on one plate when they fit", () => {
  const spots = packPlates(
    [
      { w: 50, d: 50 },
      { w: 40, d: 30 },
    ],
    BED,
    6,
    [0],
    1,
  );
  assert.ok(spots.every((s) => s.plate === 0));
  // Rząd wyśrodkowany: 50 + 6 + 40 = 96 mm szerokości.
  near(spots[0].x, 125 - 48 + 25);
  near(spots[1].x, 125 - 48 + 50 + 6 + 20);
});

test("packPlates spreads objects over new plates when they do not fit", () => {
  const items = Array.from({ length: 5 }, () => ({ w: 120, d: 90 }));
  const spots = packPlates(items, BED, 6, [0], 1);
  // 2 × 2 na płycie (120 + 6 + 120 ≤ 250, 90 + 6 + 90 ≤ 200), piąty na nowej płycie 1.
  assert.equal(spots.filter((s) => s.plate === 0).length, 4);
  assert.equal(spots.filter((s) => s.plate === 1).length, 1);
  for (const s of spots) {
    assert.ok(s.x - 60 >= 0 && s.x + 60 <= 250 && s.y - 45 >= 0 && s.y + 45 <= 200, JSON.stringify(s));
  }
  // Skipped (locked) plates: only the listed ones are used, new ones numbered from `next`.
  const locked = packPlates(items, BED, 6, [2], 4);
  assert.deepEqual([...new Set(locked.map((s) => s.plate))].sort(), [2, 4]);
});

test("an object larger than the bed gets a plate of its own", () => {
  const spots = packPlates([{ w: 300, d: 50 }, { w: 20, d: 20 }], BED, 6, [0, 1], 2);
  assert.notEqual(spots[0].plate, spots[1].plate);
});

test("plate G-code file names", () => {
  assert.equal(plateFileName("C:\\x\\part.gcode", 0), "C:\\x\\part_plate_1.gcode");
  assert.equal(plateFileName("part", 2), "part_plate_3.gcode");
  assert.equal(plateFileName("part.GCODE", 1), "part_plate_2.GCODE");
});
