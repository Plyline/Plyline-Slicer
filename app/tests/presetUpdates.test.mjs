// SPDX-License-Identifier: AGPL-3.0-or-later
// Testy pomocniczych funkcji zgody na aktualizacje presetów (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { diffSummary, isInsecureSource, sortKeys, updateRef } from "../src/lib/presetUpdates.ts";

const key = (k, category = null) => ({ key: k, old: "a", new: "b", category });
const preset = (id, keys) => ({ id, name: id, kind: "filament", user: false, keys, error: null });

test("update reference carries exactly id, version and checksum", () => {
  const u = { id: "prusa", name: "Prusa", version: "1.0.1", current: "1.0.0", changelog: "x", size: 5, sha256: "ab", signed: true };
  assert.deepEqual(updateRef(u), { id: "prusa", version: "1.0.1", sha256: "ab" });
});

test("flagged keys come first", () => {
  const sorted = sortKeys([key("layer_height"), key("nozzle_temperature", "temperature"), key("start_gcode", "gcode"), key("post_process", "script"), key("machine_max_speed_x", "machine_limits"), key("infill")]);
  assert.deepEqual(sorted.map((k) => k.key), ["post_process", "start_gcode", "machine_max_speed_x", "nozzle_temperature", "infill", "layer_height"]);
});

test("summary counts sections, flagged keys and firmware commands", () => {
  const d = {
    added: [preset("a", [key("start_gcode", "gcode")])],
    removed: [preset("r", [])],
    changed: [preset("c", [key("nozzle_temperature", "temperature"), key("layer_height"), key("post_process", "script")])],
    affected: [preset("u", [key("nozzle_temperature", "temperature")])],
    firmware: [
      { preset: "a", key: "start_gcode", code: "M500", line: "M500" },
      { preset: "c", key: "start_gcode", code: "M500", line: "M500 ; again" },
      { preset: "c", key: "start_gcode", code: "M502", line: "M502" },
    ],
    truncated: false,
  };
  assert.deepEqual(diffSummary(d), { added: 1, removed: 1, changed: 1, affected: 1, flagged: 4, scripts: 1, firmware: ["M500", "M502"] });
});

test("http sources are flagged as insecure", () => {
  assert.equal(isInsecureSource("http://192.168.1.5/i.json"), true);
  assert.equal(isInsecureSource(" HTTP://x"), true);
  assert.equal(isInsecureSource("https://x"), false);
  assert.equal(isInsecureSource("file:///C:/m/i.json"), false);
  assert.equal(isInsecureSource(null), false);
});
