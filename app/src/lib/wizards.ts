// SPDX-License-Identifier: AGPL-3.0-or-later
// Kreatory kalibracji: pola pomiarów i obliczenie nowych ustawień.
// Wymiary nominalne muszą zgadzać się z modelami z `crates/slicer/src/calib.rs`.

import type { CalibKind } from "./api";

export interface Field {
  id: string;
  label: string;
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
}

const LONG = 60;
const SHORT = 12;
const HEIGHT = 20;
const HOLES = [6, 10, 15];
const H_HOLES = [6, 10, 14];

export const WIZARD_FIELDS: Partial<Record<CalibKind, Field[]>> = {
  dimensions: [
    { id: "xl", label: "Pręt „Wymiar X” – długość (X)", nominal: LONG },
    { id: "xw", label: "Pręt „Wymiar X” – szerokość (Y)", nominal: SHORT },
    { id: "yl", label: "Pręt „Wymiar Y” – długość (Y)", nominal: LONG },
    { id: "yw", label: "Pręt „Wymiar Y” – szerokość (X)", nominal: SHORT },
    { id: "z", label: "Wysokość prętów (Z)", nominal: HEIGHT, hint: "Średnia z obu prętów; mierz powyżej pierwszej warstwy." },
    ...HOLES.map((d) => ({ id: `h${d}`, label: `Otwór Ø${d} – średnica`, nominal: d, optional: true })),
  ],
  horizontal_holes: H_HOLES.flatMap((d) => [
    { id: `w${d}`, label: `Otwór Ø${d} – szerokość (poziomo)`, nominal: d },
    { id: `v${d}`, label: `Otwór Ø${d} – wysokość (pionowo)`, nominal: d },
  ]),
  elephant_foot: [
    { id: "bottom", label: "Szerokość przy samym dole", nominal: 20 },
    { id: "mid", label: "Szerokość w połowie wysokości", nominal: 20 },
  ],
  wall_flow: [{ id: "t", label: "Grubość ściany (średnia z 4 boków)" }],
};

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
  const fields = WIZARD_FIELDS[kind] ?? [];
  const val = (id: string) => {
    const v = input[id];
    return typeof v === "number" && Number.isFinite(v) && v > 0 ? v : null;
  };
  const missing = fields.filter((f) => !f.optional && val(f.id) == null);
  if (missing.length) return { changes: [], details: [], warnings: [], error: "Uzupełnij pomiary, żeby zobaczyć wynik." };
  const cur = (key: string, fallback: number) => {
    const v = current(key);
    return typeof v === "number" && Number.isFinite(v) ? v : fallback;
  };
  const out: WizardResult = { changes: [], details: [], warnings: [] };
  const change = (key: string, label: string, unit: string, from: number, to: number) =>
    out.changes.push({ key, label, unit, from, to });

  switch (kind) {
    case "dimensions": {
      // Dla osi: zmierzone = s·zadane + 2c (s – skala, c – przyrost na stronę). Dwie długości → s i c.
      const axis = (l: number, w: number) => {
        const s = (l - w) / (LONG - SHORT);
        return { s, c: (w - s * SHORT) / 2 };
      };
      const x = axis(val("xl")!, val("yw")!);
      const y = axis(val("yl")!, val("xw")!);
      const s = (x.s + y.s) / 2;
      const c = (x.c + y.c) / 2;
      const sz = val("z")! / HEIGHT;
      out.details.push(`Skala X ${pct(x.s)}, Y ${pct(y.s)}, Z ${pct(sz)}; kontur ${mm(c)} na stronę (X ${mm(x.c)}, Y ${mm(y.c)}).`);
      if (Math.abs(x.s - y.s) > 0.003)
        out.warnings.push(
          "Skala X i Y różni się o więcej niż 0,3% – to raczej mechanika (pasek, kroki/mm) niż skurcz filamentu. Skurcz XY ustawiono ze średniej.",
        );
      const shrink = cur("filament_shrink", 100);
      change("filament_shrink", "Skurcz (XY)", "%", shrink, r2(shrink * s));
      const shrinkZ = cur("filament_shrinkage_compensation_z", 100);
      change("filament_shrinkage_compensation_z", "Skurcz (Z)", "%", shrinkZ, r2(shrinkZ * sz));
      const contour = cur("xy_contour_compensation", 0);
      change("xy_contour_compensation", "Kompensacja konturów XY", "mm", contour, r3(contour - c));
      const holes = HOLES.filter((d) => val(`h${d}`) != null);
      if (holes.length) {
        // Otwór za mały o e na stronę (po uwzględnieniu skali) → powiększamy go o e.
        const errs = holes.map((d) => (s * d - val(`h${d}`)!) / 2);
        const e = errs.reduce((a, b) => a + b, 0) / errs.length;
        out.details.push(`Otwory mniejsze o ${holes.map((d, i) => `Ø${d}: ${mm(errs[i] * 2)}`).join(", ")} (średnica).`);
        const hole = cur("xy_hole_compensation", 0);
        change("xy_hole_compensation", "Kompensacja otworów XY", "mm", hole, r3(hole + e));
      }
      break;
    }
    case "horizontal_holes": {
      const sag = H_HOLES.map((d) => val(`w${d}`)! - val(`v${d}`)!);
      const avg = sag.reduce((a, b) => a + b, 0) / sag.length;
      out.details.push(`Wysokość mniejsza od szerokości o ${H_HOLES.map((d, i) => `Ø${d}: ${mm(sag[i])}`).join(", ")}.`);
      if (Math.max(...sag) - Math.min(...sag) > 0.3)
        out.warnings.push("Opadanie mocno różni się między otworami – sprawdź chłodzenie mostów i prędkość mostów.");
      const now = cur("horizontal_hole_compensation", 0);
      change("horizontal_hole_compensation", "Kompensacja opadania otworów poziomych", "mm", now, Math.max(0, r3(now + avg)));
      const lh = cur("layer_height", 0.2);
      out.details.push(`Strop podnoszony w krokach warstwy (${String(lh).replace(".", ",")} mm) – wynik zaokrągla się do pełnych warstw.`);
      break;
    }
    case "elephant_foot": {
      const d = (val("bottom")! - val("mid")!) / 2;
      out.details.push(`Pierwsza warstwa szersza o ${mm(d)} na stronę.`);
      const now = cur("elephant_foot_compensation", 0);
      change("elephant_foot_compensation", "Kompensacja stopy słonia", "mm", now, Math.max(0, r3(now + d)));
      break;
    }
    case "wall_flow": {
      // Grubość dwóch stykających się linii: w_zewn + w_wewn − h·(1 − π/4).
      const lh = cur("layer_height", 0.2);
      const nozzle = cur("nozzle_diameter", 0.4);
      const wo = cur("outer_wall_line_width", nozzle * 1.05);
      const wi = cur("inner_wall_line_width", nozzle * 1.125);
      const expected = wo + wi - lh * (1 - Math.PI / 4);
      const t = val("t")!;
      const ratio = expected / t;
      out.details.push(`Oczekiwana grubość ${expected.toFixed(3).replace(".", ",")} mm, zmierzona ${t.toFixed(2).replace(".", ",")} mm (${pct(t / expected)}).`);
      if (Math.abs(ratio - 1) > 0.15)
        out.warnings.push("Różnica ponad 15% – sprawdź pomiar (czy to na pewno ściana z dwóch obwodów) i średnicę filamentu.");
      const now = cur("filament_flow_ratio", 1);
      change("filament_flow_ratio", "Współczynnik przepływu", "", now, r4(now * ratio));
      break;
    }
  }
  return out;
}
