// SPDX-License-Identifier: AGPL-3.0-or-later
// Przyczyny spowolnień w podglądzie: co ograniczyło prędkość ścieżek warstwy (chłodzenie,
// pierwsza warstwa, limit przepływu, nawisy) i o ile. Bez importów – testowane bezpośrednio w Node.

/** Powód spowolnienia ścieżki (jak `gcode::SlowReason`). */
export const REASON = { none: 0, firstLayer: 1, layerTime: 2, flow: 3, overhang: 4 } as const;
export type Reason = (typeof REASON)[keyof typeof REASON];

/** Kolor przyczyny (pasek przy suwaku, karta warstwy, legenda). */
export const REASON_COLOR: Record<number, string> = {
  [REASON.firstLayer]: "#59c2ff",
  [REASON.layerTime]: "#f5a524",
  [REASON.flow]: "#b18cff",
  [REASON.overhang]: "#46cf6b",
};

/** Kolejność przyczyn w legendzie. */
export const REASONS: Reason[] = [REASON.layerTime, REASON.firstLayer, REASON.flow, REASON.overhang];

/** Ustawienia odpowiedzialne za przyczynę (klucze ze schematu). */
export const REASON_KEYS: Record<number, string[]> = {
  [REASON.layerTime]: ["slow_down_layer_time", "slow_down_min_speed"],
  [REASON.firstLayer]: ["initial_layer_speed"],
  [REASON.flow]: ["filament_max_volumetric_speed"],
  [REASON.overhang]: ["overhang_1_4_speed", "overhang_2_4_speed", "overhang_3_4_speed", "overhang_4_4_speed", "bridge_speed"],
};

/** Ustawienie do edycji w dymku przyczyny (wartość pierwszego filamentu dla ustawień filamentu). */
export interface SettingInfo {
  key: string;
  label: string;
  unit: string;
  value: number;
  /** Skąd pochodzi wartość, np. „filament: Generic PLA”. */
  source: string;
  min?: number;
  max?: number;
}

interface PathLike {
  role: string;
  speed: number;
  nominal?: number;
  reason?: number;
  width: number;
  points: number[];
}

interface LayerLike {
  height: number;
  slow_factor?: number;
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
  /** Prędkość względem ustawień ścieżek z tą przyczyną (czas z ustawień / czas faktyczny, 0–1). */
  ratio: number;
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
  const timeNominal = new Map<number, number>();
  const timeActual = new Map<number, number>();
  const roles = new Map<string, RoleSpeed>();
  for (const p of layer.paths) {
    const nominal = p.nominal ?? 0;
    if (p.speed <= 0 || p.points.length < 4) continue;
    const r = roles.get(p.role);
    if (!r) roles.set(p.role, { role: p.role, nominal, actual: p.speed, reason: p.reason ?? 0, width: p.width });
    else {
      r.nominal = Math.max(r.nominal, nominal);
      if (p.speed < r.actual) Object.assign(r, { actual: p.speed, reason: p.reason ?? 0, width: p.width });
    }
    const why = p.reason ?? 0;
    if (!why || nominal <= p.speed) continue;
    const len = length(p.points);
    const tn = len / nominal, ta = len / p.speed;
    lost.set(why, (lost.get(why) ?? 0) + ta - tn);
    timeNominal.set(why, (timeNominal.get(why) ?? 0) + tn);
    timeActual.set(why, (timeActual.get(why) ?? 0) + ta);
  }
  let reason = 0, best = 1e-9;
  for (const [why, t] of lost) if (t > best) [reason, best] = [why, t];
  let ratio = reason ? (timeNominal.get(reason) ?? 0) / (timeActual.get(reason) || 1) : 1;
  // Chłodzenie mnoży wszystkie prędkości warstwy – pokazujemy jego mnożnik.
  if (reason === REASON.layerTime && layer.slow_factor !== undefined && layer.slow_factor < 1) ratio = layer.slow_factor;
  return { reason, ratio: Math.min(1, Math.max(0, ratio)), roles: [...roles.values()] };
}

/** Przekrój linii [mm²] (prostokąt z zaokrąglonymi bokami, jak w silniku). */
export function lineArea(width: number, height: number): number {
  return (width - height) * height + (Math.PI * height * height) / 4;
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
