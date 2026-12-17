// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy akcji z suwaka warstw (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  actionAt,
  describeAction,
  layerColors,
  layerOfZ,
  layerRuns,
  mergeActions,
  putAction,
  resolveActions,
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

test("several actions on one layer: the first by height wins, like the backend", () => {
  const a = [
    { z: 0.6, kind: "custom", gcode: "G4" },
    { z: 0.45, kind: "pause" },
    { z: 0.5, kind: "tool_change", extruder: 1 },
    { z: 0, kind: "template" },
    { z: 3, kind: "template" },
  ];
  const r = resolveActions(a, layers);
  assert.deepEqual(r.kept.map((k) => [k.li, k.a.kind]), [[2, "pause"]]);
  assert.deepEqual(r.shadowed.map((x) => x.kind), ["tool_change", "custom"]);
  assert.equal(r.stale.length, 1);
  assert.equal(actionAt(a, layers, 2)?.kind, "pause");
  // Zmiana koloru przysłonięta inną akcją nie zmienia koloru w podglądzie.
  assert.equal(layerColors(layers, [{ z: 0.6, kind: "pause" }, { z: 0.6, kind: "color_change", extruder: 0, color: "#FF0000" }], ["#FFFFFF"]), null);
});

test("filament beyond the list changes the last one (backend clamps the same way)", () => {
  const c = layerColors(layers, [{ z: 0.4, kind: "color_change", extruder: 5, color: "#FF0000" }], ["#FFFFFF", "#0000FF"]);
  assert.deepEqual(c[1], ["#FFFFFF", "#FF0000"]);
});

test("imported actions are merged into a plate that already has some", () => {
  const mine = [{ z: 0.6, kind: "pause" }];
  assert.deepEqual(mergeActions(undefined, [{ z: 0.4, kind: "template" }]).map((x) => x.z), [0.4]);
  const m = mergeActions(mine, [{ z: 0.6, kind: "template" }, { z: 0.2, kind: "template" }]);
  assert.deepEqual(m.map((x) => [x.z, x.kind]), [[0.2, "template"], [0.6, "pause"], [0.6, "template"]]);
  // Własna akcja wygrywa na zajętej warstwie.
  assert.equal(actionAt(m, layers, 2)?.kind, "pause");
});

test("printing object by object: actions apply in every object at their height (as the backend)", () => {
  // A: 0.2–1.0 mm, potem B: 0.2–0.6 mm (Z od nowa).
  const seq = [
    ...[0.2, 0.4, 0.6, 0.8, 1.0].map((z) => ({ z, object: "A" })),
    ...[0.2, 0.4, 0.6].map((z) => ({ z, object: "B" })),
  ];
  assert.deepEqual(layerRuns(seq), [[0, 5], [5, 8]]);
  // Te same nazwy obiektów – podział po spadku Z.
  assert.deepEqual(layerRuns(seq.map(({ z }) => ({ z, object: "X" }))), [[0, 5], [5, 8]]);
  assert.deepEqual(layerRuns(layers), [[0, 5]]);
  const a = [
    { z: 0.4, kind: "pause" },
    { z: 0.8, kind: "template" },
    { z: 0.4, kind: "custom", gcode: "G4" },
    { z: 3, kind: "template" },
  ];
  const r = resolveActions(a, seq);
  assert.deepEqual(r.kept.map((k) => [k.li, k.a.kind]), [[1, "pause"], [3, "template"], [6, "pause"]]);
  assert.deepEqual(r.shadowed.map((x) => x.kind), ["custom"]);
  assert.deepEqual(r.stale, [{ z: 3, kind: "template" }]);
  assert.equal(actionAt(a, seq, 6)?.kind, "pause");
  // Nowa akcja na warstwie B zastępuje akcję tej wysokości; usunięcie z warstwy B.
  const put = putAction(a, seq, { z: 0.4, kind: "template" }, 6);
  assert.deepEqual(put.filter((x) => x.z === 0.4).map((x) => x.kind), ["template"]);
  assert.deepEqual(removeActionAt(a, seq, 6).map((x) => x.kind), ["template", "template"]);
  // Kolory w kolejności druku: zmiana w A obowiązuje dalej także w B, aż do jego zmiany.
  const c = layerColors(seq, [{ z: 0.6, kind: "color_change", extruder: 0, color: "#FF0000" }], ["#FFFFFF"]);
  assert.deepEqual(c.map((x) => x[0]), ["#FFFFFF", "#FFFFFF", "#FF0000", "#FF0000", "#FF0000", "#FF0000", "#FF0000", "#FF0000"]);
});
