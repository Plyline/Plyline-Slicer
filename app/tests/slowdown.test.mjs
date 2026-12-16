// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy przyczyn spowolnień w podglądzie (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { REASON, layerReason, lineArea, stripAlpha, stripGradient } from "../src/lib/slowdown.ts";

const line = (len) => [0, 0, len, 0];

test("cooling dominates and reports the layer factor", () => {
  const r = layerReason({
    height: 0.2,
    slow_factor: 0.27,
    paths: [
      { role: "outer_wall", speed: 55, nominal: 200, reason: REASON.layerTime, width: 0.42, points: line(40) },
      { role: "sparse_infill", speed: 69, nominal: 250, reason: REASON.layerTime, width: 0.45, points: line(100) },
      { role: "outer_wall", speed: 20, nominal: 200, reason: REASON.overhang, width: 0.42, points: line(2) },
    ],
  });
  assert.equal(r.reason, REASON.layerTime);
  assert.equal(r.ratio, 0.27);
  assert.deepEqual(r.roles.map((x) => x.role), ["outer_wall", "sparse_infill"]);
  // Najwolniejsza ściana to nawis.
  assert.equal(r.roles[0].actual, 20);
  assert.equal(r.roles[0].reason, REASON.overhang);
  assert.equal(r.roles[0].nominal, 200);
});

test("flow limit ratio comes from time lost on limited paths", () => {
  const r = layerReason({
    height: 0.2,
    slow_factor: 1,
    paths: [
      { role: "sparse_infill", speed: 125, nominal: 250, reason: REASON.flow, width: 0.45, points: line(100) },
      { role: "inner_wall", speed: 300, nominal: 300, reason: REASON.none, width: 0.45, points: line(100) },
    ],
  });
  assert.equal(r.reason, REASON.flow);
  assert.ok(Math.abs(r.ratio - 0.5) < 1e-9);
});

test("no slowdown without reasons; degenerate paths are skipped", () => {
  const r = layerReason({
    height: 0.2,
    paths: [
      { role: "outer_wall", speed: 200, nominal: 200, reason: 0, width: 0.42, points: line(10) },
      { role: "inner_wall", speed: 0, nominal: 0, reason: 0, width: 0.42, points: [0, 0] },
    ],
  });
  assert.equal(r.reason, REASON.none);
  assert.equal(r.ratio, 1);
  assert.equal(r.roles.length, 1);
});

test("strip merges equal layers and leaves unslowed layers empty", () => {
  assert.equal(stripAlpha(1), 0);
  assert.equal(stripAlpha(0.9), 0.35);
  assert.equal(stripAlpha(0.1), 1);
  const g = stripGradient([
    { reason: REASON.firstLayer, ratio: 0.2, roles: [] },
    { reason: 0, ratio: 1, roles: [] },
    { reason: REASON.layerTime, ratio: 0.3, roles: [] },
    { reason: REASON.layerTime, ratio: 0.3, roles: [] },
  ]);
  assert.equal(
    g,
    "linear-gradient(to top, rgba(89, 194, 255, 1) 0% 25%, transparent 25% 50%, rgba(245, 165, 36, 0.75) 50% 100%)",
  );
  assert.equal(stripGradient([]), "transparent");
  assert.ok(Math.abs(lineArea(0.45, 0.2) - (0.25 * 0.2 + (Math.PI * 0.04) / 4)) < 1e-12);
});
