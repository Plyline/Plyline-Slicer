// SPDX-License-Identifier: AGPL-3.0-or-later
// Przyczyny spowolnień w podglądzie: co ograniczyło prędkość ścieżek warstwy (chłodzenie,
// pierwsza warstwa, stopniowe przyspieszanie, limit przepływu, nawisy, małe obwody, omijanie rezonansu) i o ile. Bez importów – testowane bezpośrednio w Node.

/** Powód spowolnienia ścieżki (jak `gcode::SlowReason`). */
export const REASON = { none: 0, firstLayer: 1, layerTime: 2, flow: 3, overhang: 4, smallPerimeter: 5, resonance: 6, slowDownLayers: 7 } as const;
export type Reason = (typeof REASON)[keyof typeof REASON];

/** Kolor przyczyny (pasek przy suwaku, karta warstwy, legenda). */
export const REASON_COLOR: Record<number, string> = {
  [REASON.firstLayer]: "#59c2ff",
  [REASON.layerTime]: "#f5a524",
  [REASON.flow]: "#b18cff",
  [REASON.overhang]: "#46cf6b",
  [REASON.smallPerimeter]: "#ff6fb1",
  [REASON.resonance]: "#e5e05a",
  [REASON.slowDownLayers]: "#7fd8d0",
};

/** Kolejność przyczyn w legendzie. */
export const REASONS: Reason[] = [
  REASON.layerTime,
  REASON.firstLayer,
  REASON.slowDownLayers,
  REASON.flow,
  REASON.overhang,
  REASON.smallPerimeter,
  REASON.resonance,
];

/** Ustawienia odpowiedzialne za przyczynę (klucze ze schematu). */
export const REASON_KEYS: Record<number, string[]> = {
  [REASON.layerTime]: ["slow_down_layer_time", "slow_down_min_speed"],
  [REASON.firstLayer]: ["initial_layer_speed", "initial_layer_infill_speed"],
  [REASON.flow]: ["filament_max_volumetric_speed"],
  // Mosty mają własną prędkość z ustawień – to nie spowolnienie, więc bez `bridge_speed`.
  [REASON.overhang]: ["overhang_1_4_speed", "overhang_2_4_speed", "overhang_3_4_speed", "overhang_4_4_speed"],
  [REASON.smallPerimeter]: ["small_perimeter_speed", "small_perimeter_threshold"],
  [REASON.resonance]: ["min_resonance_avoidance_speed", "max_resonance_avoidance_speed"],
  [REASON.slowDownLayers]: ["slow_down_layers", "initial_layer_speed", "initial_layer_infill_speed"],
};

/** Ustawienie do edycji w dymku przyczyny (dla ustawień filamentu – wartość filamentu ścieżek warstwy). */
export interface SettingInfo {
  key: string;
  label: string;
  unit: string;
  value: number;
  /** Skąd pochodzi wartość, np. „filament: Generic PLA”. */
  source: string;
  min?: number;
  max?: number;
  /**
   * Numer filamentu (od 1), gdy wartość należy do innego filamentu niż pierwszy: tylko do odczytu,
   * bo edytor ustawień zmienia ustawienia filamentu tylko dla pierwszego.
   */
  readonlyFilament?: number;
}

interface PathLike {
  role: string;
  speed: number;
  nominal?: number;
  reason?: number;
  width: number;
  extruder?: number;
  points: number[];
}

interface LayerLike {
  height: number;
  /** Faktyczny czas warstwy [s]. */
  time_s?: number;
  /** Czas warstwy bez spowolnienia chłodzeniem [s]. */
  time_unslowed_s?: number;
  paths: PathLike[];
}

export interface RoleSpeed {
  role: string;
  /** Prędkość z ustawień [mm/s]. */
  nominal: number;
  /** Najmniejsza faktyczna prędkość ścieżek tego typu [mm/s]. */
  actual: number;
  /** Przyczyna przy najwolniejszej ścieżce. */
  reason: number;
  /** Szerokość najwolniejszej ścieżki [mm] – do przeliczenia przepływu. */
  width: number;
}

export interface LayerReason {
  /** Przyczyna, przez którą warstwa traci najwięcej czasu (0 = bez spowolnienia). */
  reason: number;
  /**
   * Tempo całej warstwy względem warstwy bez tej przyczyny (czas bez niej / czas faktyczny, 0–1):
   * 0,27 = warstwa trwa przez nią 3,7 raza dłużej.
   */
  ratio: number;
  /** Ekstruder (od 0) ścieżek, które ta przyczyna spowolniła najbardziej. */
  extruder: number;
  /** Typy linii warstwy w kolejności druku. */
  roles: RoleSpeed[];
}

function length(pts: number[]): number {
  let s = 0;
  for (let i = 0; i + 3 < pts.length; i += 2) s += Math.hypot(pts[i + 2] - pts[i], pts[i + 3] - pts[i + 1]);
  return s;
}

/** Przyczyna spowolnienia warstwy i prędkości jej typów linii. */
export function layerReason(layer: LayerLike): LayerReason {
  const lost = new Map<number, number>();
  /** Najwięcej straconego czasu jednej ścieżki danej przyczyny i jej ekstruder. */
  const worst = new Map<number, { t: number; extruder: number }>();
  const roles = new Map<string, RoleSpeed>();
  let pathTime = 0;
  for (const p of layer.paths) {
    const nominal = p.nominal ?? 0;
    if (p.speed <= 0 || p.points.length < 4) continue;
    const r = roles.get(p.role);
    if (!r) roles.set(p.role, { role: p.role, nominal, actual: p.speed, reason: p.reason ?? 0, width: p.width });
    else {
      r.nominal = Math.max(r.nominal, nominal);
      if (p.speed < r.actual) Object.assign(r, { actual: p.speed, reason: p.reason ?? 0, width: p.width });
    }
    const len = length(p.points);
    const ta = len / p.speed;
    pathTime += ta;
    const why = p.reason ?? 0;
    if (!why || nominal <= p.speed) continue;
    const dt = ta - len / nominal;
    lost.set(why, (lost.get(why) ?? 0) + dt);
    if (dt > (worst.get(why)?.t ?? -1)) worst.set(why, { t: dt, extruder: p.extruder ?? 0 });
  }
  let reason = 0, best = 1e-9;
  for (const [why, t] of lost) if (t > best) [reason, best] = [why, t];
  if (!reason) return { reason, ratio: 1, extruder: 0, roles: [...roles.values()] };
  // Czas całej warstwy (z przejazdami); bez niego – suma czasów ścieżek.
  const total = layer.time_s && layer.time_s > 0 ? layer.time_s : pathTime;
  let ratio = total > 0 ? (total - best) / total : 1;
  // Chłodzenie: dokładny czas warstwy bez spowolnienia z silnika (z dociskiem do minimalnej prędkości).
  if (reason === REASON.layerTime && layer.time_unslowed_s && layer.time_s && layer.time_s > 0) {
    ratio = layer.time_unslowed_s / layer.time_s;
  }
  return {
    reason,
    ratio: Math.min(1, Math.max(0, ratio)),
    extruder: worst.get(reason)?.extruder ?? 0,
    roles: [...roles.values()],
  };
}

/** Przekrój linii [mm²] (prostokąt z zaokrąglonymi bokami, jak w silniku). */
export function lineArea(width: number, height: number): number {
  return (width - height) * height + (Math.PI * height * height) / 4;
}

/** Prędkość odcinka `k` ścieżki [mm/s]: po wygładzaniu przepływu (`seg_speeds`, Orca
 *  `max_volumetric_extrusion_rate_slope`) albo prędkość całej ścieżki. */
export function segSpeed(p: { speed: number; seg_speeds?: number[] }, k: number): number {
  return p.seg_speeds?.[k] ?? p.speed;
}

/** Najmniejsza i największa prędkość odcinków ścieżki [mm/s]. */
export function speedSpan(p: { speed: number; seg_speeds?: number[] }): [number, number] {
  let lo = p.speed, hi = p.speed;
  for (const v of p.seg_speeds ?? []) {
    if (v < lo) lo = v;
    if (v > hi) hi = v;
  }
  return [lo, hi];
}

function rgba(hex: string, a: number): string {
  const n = parseInt(hex.slice(1), 16);
  return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${a})`;
}

/** Przezroczystość paska: im wolniej względem ustawień, tym mocniejszy kolor (4 stopnie). */
export function stripAlpha(ratio: number): number {
  const slow = 1 - Math.min(1, Math.max(0, ratio));
  return slow < 0.02 ? 0 : [0.35, 0.55, 0.75, 1][Math.min(3, Math.floor(slow * 4))];
}

/**
 * Gradient CSS paska przyczyn przy suwaku warstw (od dołu – warstwa 0): kolor przyczyny
 * każdej warstwy, sąsiednie warstwy o tym samym kolorze scalone w jeden odcinek.
 */
export function stripGradient(reasons: LayerReason[]): string {
  const n = reasons.length;
  if (n === 0) return "transparent";
  const runs: { color: string; from: number; to: number }[] = [];
  reasons.forEach((r, i) => {
    const a = r.reason ? stripAlpha(r.ratio) : 0;
    const color = a > 0 ? rgba(REASON_COLOR[r.reason], a) : "transparent";
    const last = runs[runs.length - 1];
    if (last && last.color === color) last.to = i + 1;
    else runs.push({ color, from: i, to: i + 1 });
  });
  if (runs.length === 1) return runs[0].color;
  const pct = (k: number) => `${+((k / n) * 100).toFixed(3)}%`;
  return `linear-gradient(to top, ${runs.map((r) => `${r.color} ${pct(r.from)} ${pct(r.to)}`).join(", ")})`;
}
