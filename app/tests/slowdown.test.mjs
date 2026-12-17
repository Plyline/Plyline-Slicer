// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy przyczyn spowolnień w podglądzie (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { REASON, REASONS, REASON_COLOR, REASON_KEYS, layerReason, lineArea, segSpeed, speedSpan, stripAlpha, stripGradient } from "../src/lib/slowdown.ts";

const line = (len) => [0, 0, len, 0];

test("cooling dominates and reports the layer time without slowdown vs actual", () => {
  const r = layerReason({
    height: 0.2,
    time_s: 20,
    time_unslowed_s: 5.4,
    paths: [
      { role: "outer_wall", speed: 55, nominal: 200, reason: REASON.layerTime, width: 0.42, points: line(40) },
      { role: "sparse_infill", speed: 69, nominal: 250, reason: REASON.layerTime, width: 0.45, points: line(100) },
      { role: "outer_wall", speed: 20, nominal: 200, reason: REASON.overhang, width: 0.42, points: line(2) },
    ],
  });
  assert.equal(r.reason, REASON.layerTime);
  assert.ok(Math.abs(r.ratio - 0.27) < 1e-9);
  assert.deepEqual(r.roles.map((x) => x.role), ["outer_wall", "sparse_infill"]);
  // Najwolniejsza ściana to nawis.
  assert.equal(r.roles[0].actual, 20);
  assert.equal(r.roles[0].reason, REASON.overhang);
  assert.equal(r.roles[0].nominal, 200);
});

test("ratio is layer-level: time lost on limited paths against the whole layer time", () => {
  const r = layerReason({
    height: 0.2,
    time_s: 4,
    paths: [
      // 100 mm: 0,8 s zamiast 0,4 s – traci 0,4 s z 4 s warstwy.
      { role: "sparse_infill", speed: 125, nominal: 250, reason: REASON.flow, width: 0.45, extruder: 1, points: line(100) },
      { role: "inner_wall", speed: 300, nominal: 300, reason: REASON.none, width: 0.45, extruder: 0, points: line(100) },
    ],
  });
  assert.equal(r.reason, REASON.flow);
  assert.ok(Math.abs(r.ratio - 0.9) < 1e-9, String(r.ratio));
  // Filament ścieżek spowolnionych przez limit przepływu.
  assert.equal(r.extruder, 1);
});

test("without a layer time the ratio uses the sum of path times", () => {
  const r = layerReason({
    height: 0.2,
    paths: [
      { role: "sparse_infill", speed: 125, nominal: 250, reason: REASON.flow, width: 0.45, points: line(100) },
      { role: "inner_wall", speed: 100, nominal: 100, reason: REASON.none, width: 0.45, points: line(100) },
    ],
  });
  // 0,8 s + 1 s, z czego 0,4 s straty.
  assert.ok(Math.abs(r.ratio - 1.4 / 1.8) < 1e-9, String(r.ratio));
  assert.equal(r.extruder, 0);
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
  assert.equal(r.extruder, 0);
  assert.equal(r.roles.length, 1);
});

test("strip merges equal layers and leaves unslowed layers empty", () => {
  assert.equal(stripAlpha(1), 0);
  assert.equal(stripAlpha(0.9), 0.35);
  assert.equal(stripAlpha(0.1), 1);
  const g = stripGradient([
    { reason: REASON.firstLayer, ratio: 0.2, extruder: 0, roles: [] },
    { reason: 0, ratio: 1, extruder: 0, roles: [] },
    { reason: REASON.layerTime, ratio: 0.3, extruder: 0, roles: [] },
    { reason: REASON.layerTime, ratio: 0.3, extruder: 0, roles: [] },
  ]);
  assert.equal(
    g,
    "linear-gradient(to top, rgba(89, 194, 255, 1) 0% 25%, transparent 25% 50%, rgba(245, 165, 36, 0.75) 50% 100%)",
  );
  assert.equal(stripGradient([]), "transparent");
  assert.ok(Math.abs(lineArea(0.45, 0.2) - (0.25 * 0.2 + (Math.PI * 0.04) / 4)) < 1e-12);
});

test("bridges are not a slowdown: the overhang reason lists only overhang speeds", () => {
  assert.ok(!REASON_KEYS[REASON.overhang].includes("bridge_speed"));
  assert.ok(REASON_KEYS[REASON.overhang].every((k) => k.startsWith("overhang_")));
});

test("small perimeters and resonance avoidance match the engine's reason codes and settings", () => {
  // Kody jak `gcode::SlowReason` (SmallPerimeter = 5, Resonance = 6).
  assert.equal(REASON.smallPerimeter, 5);
  assert.equal(REASON.resonance, 6);
  assert.deepEqual(REASON_KEYS[REASON.smallPerimeter], ["small_perimeter_speed", "small_perimeter_threshold"]);
  assert.ok(REASON_KEYS[REASON.resonance].includes("min_resonance_avoidance_speed"));
  assert.ok(REASON_KEYS[REASON.firstLayer].includes("initial_layer_infill_speed"));
  const r = layerReason({
    height: 0.2,
    time_s: 10,
    time_unslowed_s: 10,
    paths: [
      { role: "outer_wall", speed: 20, nominal: 200, reason: REASON.smallPerimeter, width: 0.42, points: line(20) },
      { role: "inner_wall", speed: 200, nominal: 200, reason: REASON.none, width: 0.45, points: line(20) },
    ],
  });
  assert.equal(r.reason, REASON.smallPerimeter);
});

test("gradual speed-up of the first layers is its own reason (gcode::SlowReason::SlowDownLayers = 7)", () => {
  assert.equal(REASON.slowDownLayers, 7);
  assert.ok(REASONS.includes(REASON.slowDownLayers));
  assert.ok(REASON_COLOR[REASON.slowDownLayers]);
  assert.ok(REASON_KEYS[REASON.slowDownLayers].includes("slow_down_layers"));
});

test("smoothed paths report per-segment speeds and their span", () => {
  const plain = { speed: 120 };
  assert.equal(segSpeed(plain, 3), 120);
  assert.deepEqual(speedSpan(plain), [120, 120]);
  // Wygładzanie przepływu: rampa na początku ścieżki, dalej prędkość ścieżki.
  const ramp = { speed: 120, seg_speeds: [40, 80, 120] };
  assert.equal(segSpeed(ramp, 0), 40);
  assert.equal(segSpeed(ramp, 1), 80);
  assert.equal(segSpeed(ramp, 5), 120);
  assert.deepEqual(speedSpan(ramp), [40, 120]);
});
