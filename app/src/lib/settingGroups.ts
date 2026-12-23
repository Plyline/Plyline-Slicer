// SPDX-License-Identifier: AGPL-3.0-or-later
// Podział dużych kategorii ustawień na mniejsze, zwijane sekcje panelu (np. „Jakość” →
// Warstwy, Szerokość linii, Szew…). Kategorie schematu się nie zmieniają (zakładki, import,
// pomoc); to tylko układ panelu. Nazwy sekcji: `SUBGROUP` w help.ts.

/** Reguła: sekcja `id` dla kluczy pasujących do `match`. */
type Rule = { id: string; match: (key: string) => boolean };

const keys = (...k: string[]) => (key: string) => k.includes(key);
const prefix = (...p: string[]) => (key: string) => p.some((x) => key.startsWith(x));

/** Sekcje kategorii w kolejności wyświetlania; pierwsza pasująca reguła wygrywa. */
const RULES: Record<string, Rule[]> = {
  "process.quality": [
    {
      id: "layers",
      match: keys("layer_height", "initial_layer_height", "horizontal_hole_layers", "adaptive_layer_height", "adaptive_layer_quality", "precise_z_height"),
    },
    { id: "line_width", match: (k) => k === "line_width" || k.endsWith("_line_width") },
    {
      id: "seam",
      match: keys("seam_position", "seam_gap", "staggered_inner_seams", "wipe_before_external_loop", "wipe_on_loops"),
    },
    { id: "scarf", match: prefix("seam_slope_", "scarf_") },
    {
      id: "accuracy",
      match: (k) =>
        prefix("hole_to_polyhole", "elephant_foot", "elefant_foot")(k) ||
        keys("xy_contour_compensation", "xy_hole_compensation", "horizontal_hole_compensation")(k),
    },
    { id: "bridges", match: (k) => k.startsWith("bridge_") || k === "internal_bridge_density" },
    { id: "overhangs", match: (k) => prefix("make_overhang_printable", "ceiling_teardrop")(k) || k === "detect_overhang_wall" },
    { id: "fuzzy", match: prefix("fuzzy_skin") },
    { id: "precision", match: keys("resolution", "enable_arc_fitting", "slice_closing_radius", "slicing_mode") },
  ],
};

/** Identyfikator sekcji panelu: `kategoria` albo `kategoria/sekcja`; nieznane klucze kategorii
 *  z podziałem trafiają do `kategoria/other`. */
export function sectionOf(category: string, key: string): string {
  const rules = RULES[category];
  if (!rules) return category;
  const rule = rules.find((r) => r.match(key));
  return `${category}/${rule ? rule.id : "other"}`;
}

/** Kolejność sekcji w obrębie kategorii (do sortowania grup panelu). */
export function sectionRank(section: string): number {
  const [category, id] = section.split("/");
  const rules = RULES[category];
  if (!rules || !id) return 0;
  const i = rules.findIndex((r) => r.id === id);
  return i < 0 ? rules.length : i;
}

/** Kategoria sekcji (`process.quality/seam` → `process.quality`). */
export const categoryOf = (section: string) => section.split("/")[0];

/** Zapamiętane rozwinięte sekcje (domyślnie wszystkie zwinięte). */
const OPEN_KEY = "plyline.settings.open";

export function loadOpen(): Set<string> {
  try {
    const v = JSON.parse(globalThis.localStorage?.getItem(OPEN_KEY) ?? "[]");
    return new Set(Array.isArray(v) ? v.filter((x) => typeof x === "string") : []);
  } catch {
    return new Set();
  }
}

export function saveOpen(open: Set<string>): void {
  try {
    globalThis.localStorage?.setItem(OPEN_KEY, JSON.stringify([...open]));
  } catch {
    /* brak localStorage */
  }
}
