// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy obliczeń kalibracji osi (node --test; Node ≥ 22.18 obsługuje import plików .ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  axisAdvice,
  axisConfigText,
  axisErrorPct,
  correctedAxisValue,
  roundAxisValue,
} from "../src/lib/axisCalib.ts";

const near = (a, b, eps = 1e-9) => assert.ok(Math.abs(a - b) < eps, `${a} != ${b}`);

test("Klipper: rotation_distance scales with measured / nominal", () => {
  // Belka 60 mm wyszła 60,6 mm → oś jedzie za daleko → rotation_distance rośnie o 1%.
  near(correctedAxisValue("klipper", 40, 60.6 / 60), 40.4);
  near(correctedAxisValue("klipper", 40, 59.4 / 60), 39.6);
});

test("Marlin: steps/mm scale with nominal / measured", () => {
  near(correctedAxisValue("marlin", 80, 60 / 60.6), 80.8);
  near(correctedAxisValue("marlin", 80, 60.6 / 60), 80 / 1.01);
});

test("Klipper and Marlin corrections are consistent", () => {
  // rotation_distance = full_steps · microsteps / steps_per_mm (200 · 16 / 80 = 40).
  const ratio = 60.42 / 60;
  const rd = correctedAxisValue("klipper", 40, ratio);
  const steps = correctedAxisValue("marlin", 80, ratio);
  near(rd, 3200 / steps);
});

test("invalid input gives NaN", () => {
  assert.ok(Number.isNaN(correctedAxisValue("klipper", 0, 1)));
  assert.ok(Number.isNaN(correctedAxisValue("marlin", 80, 0)));
  assert.ok(Number.isNaN(correctedAxisValue("marlin", NaN, 1)));
});

test("error percent", () => {
  near(axisErrorPct(1.01), 1);
  near(axisErrorPct(0.995), -0.5);
});

test("advice: small, uniform, axes", () => {
  assert.equal(axisAdvice(-0.3, -0.4), "small");
  assert.equal(axisAdvice(0.5, -0.5), "small");
  assert.equal(axisAdvice(-0.8, -0.7), "uniform");
  assert.equal(axisAdvice(-0.8, -0.6), "uniform");
  assert.equal(axisAdvice(1.0, 0.1), "axes");
  assert.equal(axisAdvice(0.8, -0.8), "axes");
  assert.equal(axisAdvice(-1.2, -0.6), "axes");
});

test("rounding", () => {
  assert.equal(roundAxisValue("klipper", 39.87654), 39.877);
  assert.equal(roundAxisValue("marlin", 80.2449), 80.24);
});

test("config text", () => {
  assert.equal(
    axisConfigText("klipper", 39.88, 40.1234),
    "[stepper_x]\nrotation_distance: 39.88\n\n[stepper_y]\nrotation_distance: 40.123",
  );
  assert.equal(axisConfigText("klipper", null, 40), "[stepper_y]\nrotation_distance: 40");
  assert.equal(axisConfigText("marlin", 80.2449, 80.111), "M92 X80.24 Y80.11\nM500");
  assert.equal(axisConfigText("marlin", 80.5, null), "M92 X80.5\nM500");
  assert.equal(axisConfigText("marlin", null, NaN), "");
});
