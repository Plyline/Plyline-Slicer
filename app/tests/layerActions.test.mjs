// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy akcji z suwaka warstw (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  actionAt,
  describeAction,
  layerColors,
  layerOfZ,
  putAction,
  removeActionAt,
  sortActions,
  staleActions,
} from "../src/lib/layerActions.ts";

const layers = [0.2, 0.4, 0.6, 0.8, 1.0].map((z) => ({ z }));

test("action applies to the first layer whose top is at or above its height", () => {
  assert.equal(layerOfZ(layers, 0.4), 1);
  assert.equal(layerOfZ(layers, 0.40004), 1);
  assert.equal(layerOfZ(layers, 0.45), 2);
  assert.equal(layerOfZ(layers, 0), 0);
  assert.equal(layerOfZ(layers, 1.2), -1);
});

test("one action per layer: put replaces, remove deletes, list stays sorted", () => {
  let a = putAction([], layers, { z: 0.8, kind: "pause" });
  a = putAction(a, layers, { z: 0.4, kind: "custom", gcode: "G4 S1" });
  assert.deepEqual(a.map((x) => x.z), [0.4, 0.8]);
  a = putAction(a, layers, { z: 0.8, kind: "color_change", extruder: 0, color: "#FF0000" });
  assert.equal(a.length, 2);
  assert.equal(actionAt(a, layers, 3)?.kind, "color_change");
  assert.equal(actionAt(a, layers, 2), undefined);
  a = removeActionAt(a, layers, 1);
  assert.deepEqual(a.map((x) => x.kind), ["color_change"]);
  assert.deepEqual(sortActions([{ z: 2, kind: "template" }, { z: 1, kind: "template" }]).map((x) => x.z), [1, 2]);
});

test("actions above the last layer are reported as stale", () => {
  const a = [{ z: 0.6, kind: "pause" }, { z: 5, kind: "pause" }];
  assert.deepEqual(staleActions(a, layers), [{ z: 5, kind: "pause" }]);
});

test("preview colours change from the colour change layer upwards", () => {
  const base = ["#FFFFFF", "#0000FF"];
  assert.equal(layerColors(layers, [{ z: 0.4, kind: "pause" }], base), null);
  const c = layerColors(
    layers,
    [
      { z: 0.6, kind: "color_change", extruder: 0, color: "#FF0000" },
      { z: 0.9, kind: "color_change", extruder: 1, color: "#00FF00" },
      // Nieprawidłowy kolor i akcja nad ostatnią warstwą – bez zmian.
      { z: 0.4, kind: "color_change", extruder: 0, color: "red" },
      { z: 9, kind: "color_change", extruder: 0, color: "#123456" },
    ],
    base,
  );
  assert.deepEqual(c.map((l) => l[0]), ["#FFFFFF", "#FFFFFF", "#FF0000", "#FF0000", "#FF0000"]);
  assert.deepEqual(c.map((l) => l[1]), ["#0000FF", "#0000FF", "#0000FF", "#0000FF", "#00FF00"]);
  // Kolory poniżej zmiany zostają nietknięte (kopie list).
  assert.equal(base[0], "#FFFFFF");
});

test("descriptions use the translation function", () => {
  const t = (s, v = {}) => s.replace(/\{(\w+)\}/g, (_, k) => String(v[k]));
  assert.equal(describeAction({ z: 1, kind: "tool_change", extruder: 1 }, t), "Switch to filament 2");
  assert.equal(describeAction({ z: 1, kind: "pause", message: "Magnets" }, t), "Pause: Magnets");
  assert.equal(describeAction({ z: 1, kind: "custom", gcode: "M117 a\nG4" }, t), "Custom G-code: M117 a");
});
