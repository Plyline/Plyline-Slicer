// SPDX-License-Identifier: AGPL-3.0-or-later
// Podział kategorii „Jakość” na sekcje panelu ustawień (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { categoryOf, sectionOf, sectionRank } from "../src/lib/settingGroups.ts";

const schema = JSON.parse(readFileSync(new URL("../../crates/config/schema/settings.json", import.meta.url), "utf8"));
const defs = Array.isArray(schema) ? schema : schema.settings;

test("every quality setting lands in a named section, none in 'other'", () => {
  const quality = defs.filter((d) => d.category === "process.quality");
  assert.ok(quality.length > 20);
  const other = quality.filter((d) => sectionOf(d.category, d.key).endsWith("/other")).map((d) => d.key);
  assert.deepEqual(other, []);
});

test("sections of quality", () => {
  assert.equal(sectionOf("process.quality", "layer_height"), "process.quality/layers");
  assert.equal(sectionOf("process.quality", "horizontal_hole_layers"), "process.quality/layers");
  assert.equal(sectionOf("process.quality", "outer_wall_line_width"), "process.quality/line_width");
  assert.equal(sectionOf("process.quality", "seam_position"), "process.quality/seam");
  assert.equal(sectionOf("process.quality", "seam_slope_type"), "process.quality/scarf");
  assert.equal(sectionOf("process.quality", "fuzzy_skin_noise_type"), "process.quality/fuzzy");
  assert.equal(sectionOf("process.quality", "unknown_new_key"), "process.quality/other");
  assert.ok(sectionRank("process.quality/layers") < sectionRank("process.quality/fuzzy"));
  assert.equal(categoryOf("process.quality/seam"), "process.quality");
});

test("categories without a split stay whole", () => {
  assert.equal(sectionOf("process.speed", "outer_wall_speed"), "process.speed");
  assert.equal(sectionRank("process.speed"), 0);
});
