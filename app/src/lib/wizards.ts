// SPDX-License-Identifier: AGPL-3.0-or-later
// Kreatory kalibracji: pola pomiarów i obliczenie nowych ustawień.
// Wymiary nominalne muszą zgadzać się z modelami z `crates/slicer/src/calib.rs`.

import type { CalibKind, RangeSettings } from "./api";
import { t } from "./i18n.svelte";

export interface Field {
  id: string;
  label: string;
  section?: string;
  nominal?: number;
  hint?: string;
  /** Pole opcjonalne (np. kolejne otwory). */
  optional?: boolean;
}

export interface Change {
  key: string;
  label: string;
  unit: string;
  from: number;
  to: number;
}

export interface WizardResult {
  changes: Change[];
  details: string[];
  warnings: string[];
  error?: string;
  /** Kreator wymiarów: skala osi X i Y (zmierzone / zadane, bez błędu konturu) – do kalibracji osi. */
  axisScale?: { x: number; y: number };
}

const LONG = 60;
const SHORT = 12;
const HEIGHT = 20;
const ONE_BASE_HEIGHT = 4;

/** Zakresy 3MF są od stołu, także w starszym modelu z pierwszą kreską 16 mm nad podstawą. */
export function plylineOneBands(ranges: RangeSettings[]) {
  return ranges.flatMap(({ from_z, to_z, changes }) => {
    const value = changes.pressure_advance;
    if (typeof value !== "number") return [];
    return [{ from: from_z - ONE_BASE_HEIGHT, to: to_z - ONE_BASE_HEIGHT, value }];
  });
}

export function paAtHeight(bands: ReturnType<typeof plylineOneBands>, raw: string) {
  if (!/^\d+(?:[.,]\d{1,2})?$/.test(raw.trim())) return undefined;
  const h = Number(raw.replace(",", "."));
  return bands.find((b) => b.from <= h && h < b.to)?.value;
}

const HOLES = [6, 10, 15];
const H_HOLES = [6, 10, 14];
const ONE_X = 100;
const ONE_BAR_X = 46;
const verticalFields = () => HOLES.map((d) => ({
  id: `h${d}`, label: t("Hole Ø{d} – diameter", { d }), nominal: d, optional: true,
}));

/** Pola pomiarów kreatora (funkcja – etykiety w bieżącym języku). */
export function wizardFields(kind: CalibKind): Field[] {
  switch (kind) {
    case "plyline_one":
      return [
        { id: "xl", label: t("Base X at mid-height"), nominal: ONE_X, section: t("Dimensions and elephant foot") },
        { id: "yl", label: t("Base Y at mid-height"), nominal: LONG },
        { id: "yw", label: t("Rear bar X"), nominal: ONE_BAR_X },
        { id: "xw", label: t("Rear bar Y"), nominal: SHORT },
        { id: "z", label: t("From the bed to the top of the rear bar"), nominal: HEIGHT },
        { id: "bottom", label: t("Base X at the first layer"), nominal: ONE_X },
        ...verticalFields().map((f, i) => ({
          ...f, section: i === 0 ? t("Vertical holes · average of X and Y") : undefined,
        })),
        ...wizardFields("horizontal_holes").map((f, i) => ({
          ...f, section: i === 0 ? t("Horizontal holes") : undefined,
        })),
      ].map((f) => ({ ...f, optional: true }));
    case "dimensions":
      return [
        { id: "xl", label: t("“X size” bar – length (X)"), nominal: LONG },
        { id: "xw", label: t("“X size” bar – width (Y)"), nominal: SHORT },
        { id: "yl", label: t("“Y size” bar – length (Y)"), nominal: LONG },
        { id: "yw", label: t("“Y size” bar – width (X)"), nominal: SHORT },
        {
          id: "z",
          label: t("Bar height (Z)"),
          nominal: HEIGHT,
          hint: t("Average of both bars; measure above the first layer."),
        },
        ...verticalFields(),
      ];
    case "horizontal_holes":
      return H_HOLES.flatMap((d) => [
        { id: `w${d}`, label: t("Hole Ø{d} – width (horizontal)", { d }), nominal: d },
        { id: `v${d}`, label: t("Hole Ø{d} – height (vertical)", { d }), nominal: d },
      ]);
    case "elephant_foot":
      return [
        { id: "bottom", label: t("Width at the very bottom"), nominal: 20 },
        { id: "mid", label: t("Width at mid-height"), nominal: 20 },
      ];
    case "wall_flow":
      return [{ id: "t", label: t("Wall thickness (average of 4 sides)") }];
    default:
      return [];
  }
}

const r4 = (v: number) => Math.round(v * 1e4) / 1e4;
const r2 = (v: number) => Math.round(v * 100) / 100;
const r3 = (v: number) => Math.round(v * 1000) / 1000;
const mm = (v: number) => `${v >= 0 ? "+" : ""}${v.toFixed(3).replace(".", ",")} mm`;
const pct = (v: number) => `${((v - 1) * 100 >= 0 ? "+" : "")}${((v - 1) * 100).toFixed(2).replace(".", ",")}%`;

export function computeWizard(
  kind: CalibKind,
  input: Record<string, number | null | undefined>,
  current: (key: string) => unknown,
): WizardResult {
  const fields = wizardFields(kind);
  const val = (id: string) => {
    const v = input[id];
    return typeof v === "number" && Number.isFinite(v) && v > 0 ? v : null;
  };
  const missing = fields.filter((f) => !f.optional && val(f.id) == null);
  if (missing.length) return { changes: [], details: [], warnings: [], error: t("Enter the measurements to see the result.") };
  const cur = (key: string, fallback: number) => {
    const v = current(key);
    return typeof v === "number" && Number.isFinite(v) ? v : fallback;
  };
  const out: WizardResult = { changes: [], details: [], warnings: [] };
  const change = (key: string, label: string, unit: string, from: number, to: number) =>
    out.changes.push({ key, label, unit, from, to });

  const one = kind === "plyline_one";
  const height = val("z");
  const sz = height === null ? null : height / HEIGHT;
  const addZ = () => {
    const shrinkZ = cur("filament_shrinkage_compensation_z", 100);
    if (sz !== null) change("filament_shrinkage_compensation_z", t("Shrinkage (Z)"), "%", shrinkZ, r2(shrinkZ * sz));
  };
  if (one) {
    const invalid = fields.find((f) => input[f.id] != null &&
      (val(f.id) == null || Math.abs(val(f.id)! - f.nominal!) > 0.1 * f.nominal!));
    if (invalid) {
      out.error = t("Check the measurement for {field}. It differs from nominal by more than 10%.", { field: invalid.label });
      return out;
    }
    if (input.pa != null && Number.isFinite(input.pa)) {
      change("pressure_advance", "Pressure advance", "", cur("pressure_advance", 0), input.pa);
      if (current("adaptive_pressure_advance"))
        out.warnings.push(t("Disable adaptive PA in the filament preset to use a fixed value."));
      if (input.pa === 0) out.warnings.push(t("A preset PA of zero leaves PA to the firmware on normal prints."));
    }
    const include = (result: WizardResult) => {
      out.changes.push(...result.changes);
      out.details.push(...result.details);
      out.warnings.push(...result.warnings);
    };
    if (val("bottom") && val("xl")) include(computeWizard("elephant_foot", { bottom: val("bottom"), mid: val("xl") }, current));
    else if (val("bottom")) out.warnings.push(t("Enter base X at mid-height to calculate elephant foot."));
    const horizontal = wizardFields("horizontal_holes");
    if (horizontal.every((f) => val(f.id))) {
      include(computeWizard("horizontal_holes", input, (k) => k === "layer_height" ? 0.2 : current(k)));
    } else if (horizontal.some((f) => val(f.id))) {
      out.warnings.push(t("Enter all three width and height pairs for horizontal holes."));
    }
    const xy = ["xl", "yl", "xw", "yw"];
    if (!xy.every(val)) {
      if (xy.some(val) || HOLES.some((d) => val(`h${d}`)))
        out.warnings.push(t("Enter both base and rear bar dimensions for XY and vertical holes."));
      addZ();
      if (!out.changes.length) out.error = out.warnings[0] ?? t("Select a PA band or enter measurements.");
      return out;
    }
  }

  switch (kind) {
    case "plyline_one":
    case "dimensions": {
      // Dla osi: zmierzone = s·zadane + 2c (s – skala, c – przyrost na stronę). Dwie długości → s i c.
      const axis = (l: number, w: number, long = LONG, short = SHORT) => {
        const s = (l - w) / (long - short);
        return { s, c: (w - s * short) / 2 };
      };
      const x = axis(val("xl")!, val("yw")!, one ? ONE_X : LONG, one ? ONE_BAR_X : SHORT);
      const y = axis(val("yl")!, val("xw")!);
      const s = (x.s + y.s) / 2;
      const c = (x.c + y.c) / 2;
      out.axisScale = { x: x.s, y: y.s };
      out.details.push(
        t("Scale X {sx}, Y {sy}, Z {sz}; contour {c} per side (X {cx}, Y {cy}).", {
          sx: pct(x.s),
          sy: pct(y.s),
          sz: sz === null ? "–" : pct(sz),
          c: mm(c),
          cx: mm(x.c),
          cy: mm(y.c),
        }),
      );
      if (Math.abs(x.s - y.s) > 0.003)
        out.warnings.push(
          t("X and Y scale differ by more than 0.3% – this is more likely mechanics (belt, steps/mm) than filament shrinkage. XY shrinkage was set from the average."),
        );
      const shrink = cur("filament_shrink", 100);
      change("filament_shrink", t("Shrinkage (XY)"), "%", shrink, r2(shrink * s));
      addZ();
      const contour = cur("xy_contour_compensation", 0);
      change("xy_contour_compensation", t("XY contour compensation"), "mm", contour, r3(contour - c));
      const holes = HOLES.filter((d) => val(`h${d}`) != null);
      if (holes.length) {
        // Otwór za mały o e na stronę (po uwzględnieniu skali) → powiększamy go o e.
        const errs = holes.map((d) => (s * d - val(`h${d}`)!) / 2);
        const e = errs.reduce((a, b) => a + b, 0) / errs.length;
        out.details.push(
          t("Holes smaller by {list} (diameter).", { list: holes.map((d, i) => `Ø${d}: ${mm(errs[i] * 2)}`).join(", ") }),
        );
        const hole = cur("xy_hole_compensation", 0);
        change("xy_hole_compensation", t("XY hole compensation"), "mm", hole, r3(hole + e));
      }
      break;
    }
    case "horizontal_holes": {
      const sag = H_HOLES.map((d) => val(`w${d}`)! - val(`v${d}`)!);
      const avg = sag.reduce((a, b) => a + b, 0) / sag.length;
      out.details.push(
        t("Height smaller than width by {list}.", { list: H_HOLES.map((d, i) => `Ø${d}: ${mm(sag[i])}`).join(", ") }),
      );
      if (Math.max(...sag) - Math.min(...sag) > 0.3)
        out.warnings.push(t("Sagging differs a lot between holes – check bridge cooling and bridge speed."));
      const now = cur("horizontal_hole_compensation", 0);
      change("horizontal_hole_compensation", t("Horizontal hole sag compensation"), "mm", now, Math.max(0, r3(now + avg)));
      const lh = cur("layer_height", 0.2);
      out.details.push(
        current("horizontal_hole_layers") || current("adaptive_layer_height")
          ? t("Ceiling compensation is rounded to whole layers using the local layer heights at the top of each hole.")
          : t("The ceiling is raised in layer steps ({lh} mm) – the result is rounded to whole layers.", {
              lh: String(lh).replace(".", ","),
            }),
      );
      break;
    }
    case "elephant_foot": {
      const d = (val("bottom")! - val("mid")!) / 2;
      out.details.push(t("First layer wider by {d} per side.", { d: mm(d) }));
      const now = cur("elephant_foot_compensation", 0);
      change("elephant_foot_compensation", t("Elephant foot compensation"), "mm", now, Math.max(0, r3(now + d)));
      break;
    }
    case "wall_flow": {
      // Grubość dwóch stykających się linii: w_zewn + w_wewn − h·(1 − π/4).
      const lh = cur("layer_height", 0.2);
      const nozzle = cur("nozzle_diameter", 0.4);
      const wo = cur("outer_wall_line_width", nozzle * 1.05);
      const wi = cur("inner_wall_line_width", nozzle * 1.125);
      const expected = wo + wi - lh * (1 - Math.PI / 4);
      const th = val("t")!;
      const ratio = expected / th;
      out.details.push(
        t("Expected thickness {e} mm, measured {m} mm ({p}).", {
          e: expected.toFixed(3).replace(".", ","),
          m: th.toFixed(2).replace(".", ","),
          p: pct(th / expected),
        }),
      );
      if (Math.abs(ratio - 1) > 0.15)
        out.warnings.push(
          t("Difference over 15% – check the measurement (is it really a two-perimeter wall) and the filament diameter."),
        );
      const now = cur("filament_flow_ratio", 1);
      change("filament_flow_ratio", t("Flow ratio"), "", now, r4(now * ratio));
      break;
    }
  }
  return out;
}
