// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy układu płyt i przypisania obiektów do płyt (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  MAX_PLATES,
  dropOnPlate,
  isBlankProject,
  mergeImportedPlates,
  packArea,
  packPlates,
  plateAfterRemove,
  plateAt,
  plateCenter,
  plateColumns,
  plateFileName,
  plateOfImported,
  plateOrigin,
  stripGcodeExt,
  templatePlateName,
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

test("file names from filename_format lose only the G-code extension", () => {
  assert.equal(stripGcodeExt("cube_PLA_1h2m.gcode"), "cube_PLA_1h2m");
  assert.equal(stripGcodeExt("cube.GCODE.3mf"), "cube");
  assert.equal(stripGcodeExt("cube.bgcode"), "cube");
  assert.equal(stripGcodeExt("cube_0.2mm"), "cube_0.2mm");
  assert.equal(stripGcodeExt(""), "");
});

test("template names get a plate suffix only when needed", () => {
  const fmt = "{input_filename_base}_{print_time}.gcode";
  assert.equal(templatePlateName("cube_1h.gcode", fmt, 0, 1), "cube_1h");
  assert.equal(templatePlateName("cube_1h.gcode", fmt, 1, 3), "cube_1h_plate_2");
  assert.equal(templatePlateName("cube_p2.gcode", "{input_filename_base}_p{plate_number}", 1, 3), "cube_p2");
  assert.equal(templatePlateName(null, fmt, 0, 2), "");
});

test("plate file names keep the package extension", () => {
  assert.equal(plateFileName("C:\\x\\part.gcode.3mf", 0), "C:\\x\\part_plate_1.gcode.3mf");
  assert.equal(plateFileName("part.3mf", 1), "part_plate_2.3mf");
  assert.equal(plateFileName("part.bgcode", 2), "part_plate_3.bgcode");
  assert.equal(plateFileName("part", 0, "gcode.3mf"), "part_plate_1.gcode.3mf");
  assert.equal(plateFileName("part", 0, "bgcode"), "part_plate_1.bgcode");
});

test("packing on a circular bed stays inside the circle", () => {
  const rect = [-100, -100, 100, 100];
  assert.deepEqual(packArea(BED, false), BED);
  const area = packArea(rect, true);
  near(area[2] - area[0], 200 / Math.SQRT2);
  const items = Array.from({ length: 12 }, () => ({ w: 40, d: 40 }));
  const spots = packPlates(items, area, 6, [0], 1);
  for (const s of spots) {
    for (const [dx, dy] of [[-20, -20], [20, -20], [-20, 20], [20, 20]]) {
      assert.ok(Math.hypot(s.x + dx, s.y + dy) <= 100 + 1e-9, `corner outside: ${JSON.stringify(s)}`);
    }
  }
  // Without the inscribed square the corners of a full row land outside the circle.
  const loose = packPlates(items, rect, 6, [0], 1);
  assert.ok(loose.some((s) => Math.hypot(Math.abs(s.x) + 20, Math.abs(s.y) + 20) > 100));
});

test("imported plates replace only a blank project", () => {
  const blank = [{ name: "", locked: false }];
  assert.ok(isBlankProject(blank, 0));
  assert.ok(!isBlankProject(blank, 1), "objects on the plate");
  assert.ok(!isBlankProject([{ name: "Parts", locked: false }], 0), "named plate");
  assert.ok(!isBlankProject([{ name: "", locked: true }], 0), "locked plate");
  assert.ok(!isBlankProject([...blank, ...blank], 0), "several plates");
  const incoming = [{ name: "A", locked: false }, { name: "B", locked: true }];
  assert.deepEqual(mergeImportedPlates(blank, true, incoming), { plates: incoming, base: 0, dropped: 0 });
  const kept = mergeImportedPlates([{ name: "Mine", locked: true }], false, incoming);
  assert.equal(kept.base, 1);
  assert.deepEqual(kept.plates.map((p) => p.name), ["Mine", "A", "B"]);
});

test("plates over the limit put their objects on the last plate", () => {
  const many = (n) => Array.from({ length: n }, (_, i) => ({ name: `P${i}`, locked: false }));
  const m = mergeImportedPlates(many(30), false, many(10));
  assert.equal(m.plates.length, MAX_PLATES);
  assert.equal(m.dropped, 4);
  assert.deepEqual(plateOfImported(m.base, 2, m.plates.length), { plate: 32, overflow: false });
  assert.deepEqual(plateOfImported(m.base, 5, m.plates.length), { plate: 35, overflow: false });
  assert.deepEqual(plateOfImported(m.base, 7, m.plates.length), { plate: 35, overflow: true });
});
