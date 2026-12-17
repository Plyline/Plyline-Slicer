// SPDX-License-Identifier: AGPL-3.0-or-later
// Strefy IDEX/IQEX w widoku – te same wartości co testy `crates/gcode/src/imex.rs` (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { imexFromConfig, modeTools, parseActiveTools, primaryTool, violatesZones, zoneLayout } from "../src/lib/imex.ts";

const cfg = (extra = {}) => {
  const v = {
    is_imex: true,
    imex_nozzle_clearance_x: 40,
    imex_mode_names: "primary\ncopy\nmirror",
    imex_mode_active_tools: "0:P\n0:P,1:C\n0:P,1:M",
    ...extra,
  };
  return imexFromConfig((k) => v[k]);
};
const apply = (g, [x, y]) => [g.sx * x + g.dx, g.sy * y + g.dy];
const BED = [0, 0, 400, 300];

test("parsing like Orca", () => {
  assert.deepEqual(parseActiveTools("0:P, 1:C,2:M,3:S"), [[0, "P"], [1, "C"], [2, "M"], [3, "S"]]);
  assert.deepEqual(parseActiveTools("1,2:X,abc,"), [[1, "C"], [2, "C"]]);
  assert.equal(primaryTool("1:C,3:P"), 3);
  assert.equal(primaryTool("2,0:C"), 2);
  assert.equal(primaryTool("1:C"), null);
  assert.equal(imexFromConfig(() => undefined), null);
  const i = cfg();
  assert.equal(modeTools(i, "copy"), "0:P,1:C");
  assert.equal(modeTools(i, "nope"), null);
});

test("copy halves the bed, mirror adds the collision strip", () => {
  const i = cfg();
  const c = zoneLayout(i, "0:P,1:C", BED);
  assert.deepEqual(c.primaryZone, [0, 0, 200, 300]);
  assert.deepEqual(c.copyZones, [[200, 0, 400, 300]]);
  assert.deepEqual(c.collisionZones, []);
  assert.deepEqual(apply(c.ghosts[0], [50, 10]), [250, 10]);
  assert.ok(violatesZones(c, [150, 0, 210, 50]));
  assert.ok(!violatesZones(c, [10, 0, 199, 50]));
  const m = zoneLayout(i, "0:P,1:M", BED);
  assert.deepEqual(m.collisionZones, [[160, 0, 200, 300]]);
  assert.deepEqual(apply(m.ghosts[0], [50, 10]), [350, 10]);
  assert.ok(violatesZones(m, [100, 0, 170, 50]));
  // T1 po prawej.
  const r = zoneLayout(cfg({ imex_tool_layout: "front-right" }), "0:P,1:M", BED);
  assert.deepEqual(r.primaryZone, [200, 0, 400, 300]);
  assert.deepEqual(r.collisionZones, [[200, 0, 240, 300]]);
  // Tryb główny nie dzieli stołu.
  assert.ok(zoneLayout(i, "0:P", BED).copyZones.length === 0);
});

test("dual gantry and IQEX quadrants", () => {
  const dg = cfg({ imex_tools_per_gantry: 1, imex_gantry_count: 2, imex_tool_layout: "rear-left" });
  const l = zoneLayout(dg, "0:P,1:M", [0, 0, 400, 340]);
  assert.deepEqual(l.primaryZone, [0, 170, 400, 340]);
  assert.deepEqual(l.collisionZones, [[0, 170, 400, 200]]);
  assert.deepEqual(apply(l.ghosts[0], [10, 300]), [10, 40]);
  const iq = cfg({ imex_gantry_count: 2, imex_tool_layout: "rear-left" });
  const q = zoneLayout(iq, "0:P,1:C,2:C,3:C", [0, 0, 400, 340]);
  assert.deepEqual(q.primaryZone, [0, 170, 200, 340]);
  assert.equal(q.copyZones.length, 3);
  assert.equal(q.ghosts.length, 3);
  const mc = zoneLayout(iq, "0:P,1:S,2:M,3:M", [0, 0, 400, 340]);
  assert.deepEqual(mc.primaryZone, [0, 170, 400, 340]);
  assert.deepEqual(mc.mirrorZones, [[0, 0, 400, 170]]);
  assert.equal(mc.ghosts.length, 1);
});
