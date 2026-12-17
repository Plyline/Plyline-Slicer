// SPDX-License-Identifier: AGPL-3.0-or-later
// Macierz objętości płukania przy zmianie filamentu (`flush_volumes_matrix`, wierszami: wiersz =
// filament poprzedni, kolumna = następny) i jej automatyczne wyliczenie z kolorów filamentów
// jak w OrcaSlicerze (`FlushVolCalculator::calc_flush_vol_rgb`, `Sidebar::auto_calc_flushing_volumes`).

/** Macierz z tekstu ustawienia: wartości i bok; `null`, gdy tekst nie jest macierzą kwadratową. */
export function parseMatrix(text: string): { values: number[]; side: number } | null {
  const words = String(text ?? "").split(/[\s,;]+/).filter((w) => w.length > 0);
  if (words.length === 0) return null;
  const values = words.map(Number);
  if (values.some((v) => !Number.isFinite(v))) return null;
  const side = Math.round(Math.sqrt(values.length));
  return side * side === values.length ? { values, side } : null;
}

/** Tekst ustawienia z macierzy (wartości zaokrąglone do 0,1 mm³). */
export function formatMatrix(values: number[]): string {
  return values.map((v) => String(Math.round(v * 10) / 10)).join(", ");
}

/** Macierz `n × n` z istniejącej (o boku `side`): zachowane wartości, nowe pola `fill`, przekątna 0. */
export function resizeMatrix(values: number[], side: number, n: number, fill: number): number[] {
  const out: number[] = [];
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < n; j++) {
      out.push(i === j ? 0 : i < side && j < side ? values[i * side + j] : fill);
    }
  }
  return out;
}

/** Macierz bez wiersza i kolumny filamentu `idx` (od 0) – po usunięciu filamentu. */
export function removeFromMatrix(values: number[], side: number, idx: number): number[] {
  const out: number[] = [];
  for (let i = 0; i < side; i++) {
    for (let j = 0; j < side; j++) {
      if (i !== idx && j !== idx) out.push(values[i * side + j]);
    }
  }
  return out;
}

/** Liczba z pola tekstowego: przecinek dziesiętny (gdy nie ma kropki – wszystkie przecinki),
 *  `null` dla pustego albo niepoprawnego tekstu. */
export function parseNumber(raw: string): number | null {
  let s = String(raw ?? "").trim();
  if (s === "") return null;
  if (!s.includes(".")) s = s.replace(/,/g, ".");
  const v = Number(s);
  return Number.isFinite(v) ? v : null;
}

/** Mnożnik macierzy w zakresie ustawienia [0, 5] (niepoprawny – 1). */
export function clampMultiplier(v: unknown): number {
  const x = typeof v === "number" ? v : parseNumber(String(v ?? ""));
  return x === null || !Number.isFinite(x) ? 1 : Math.min(5, Math.max(0, x));
}

/** Pole przekroju filamentu [mm²]. */
export function filamentArea(diameter: number): number {
  const d = diameter > 0 ? diameter : 1.75;
  return (Math.PI * d * d) / 4;
}

/** Objętość [mm³] → długość filamentu [mm]. */
export const toMm = (volume: number, diameter: number) => volume / filamentArea(diameter);
/** Długość filamentu [mm] → objętość [mm³]. */
export const toMm3 = (length: number, diameter: number) => length * filamentArea(diameter);

/** Kolor `#RRGGBB` albo `#RRGGBBAA`; przezroczysty (alfa 0) jak biały – Orca
 *  `FlushVolCalculator::calc_flush_vol`. */
function rgb(hex: string): [number, number, number] {
  const m = /^#?([0-9a-fA-F]{6})([0-9a-fA-F]{2})?$/.exec(String(hex ?? "").trim());
  if (m?.[2] !== undefined && parseInt(m[2], 16) === 0) return [255, 255, 255];
  const v = m ? parseInt(m[1], 16) : 0xf2efe9;
  return [(v >> 16) & 255, (v >> 8) & 255, v & 255];
}

/** Orca `RGB2HSV` (h w stopniach, s i v 0..1). */
function hsv(r: number, g: number, b: number): [number, number, number] {
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const d = max - min;
  let h = 0;
  if (Math.abs(d) < 0.001) h = 0;
  else if (max === r) h = 60 * (((g - b) / d) % 6);
  else if (max === g) h = 60 * ((b - r) / d + 2);
  else h = 60 * ((r - g) / d + 4);
  return [h, Math.abs(max) < 0.001 ? 0 : d / max, max];
}

const rad = (deg: number) => (deg / 180) * Math.PI;
const luminance = (r: number, g: number, b: number) => r * 0.3 + g * 0.59 + b * 0.11;

/**
 * Objętość płukania [mm³] przy zmianie z koloru `from` na `to` – wzór Orca
 * (`FlushVolCalculator::calc_flush_vol_rgb`: odległość barwy i nasycenia w HSV oraz różnica
 * jasności, złożone jak boki trójkąta pod kątem 120°, co najmniej 60 mm³) plus `min`.
 */
export function flushVolume(from: string, to: string, min = 0): number {
  const [sr, sg, sb] = rgb(from).map((c) => c / 255);
  const [dr, dg, db] = rgb(to).map((c) => c / 255);
  const [h1, s1, v1] = hsv(sr, sg, sb);
  const [h2, s2, v2] = hsv(dr, dg, db);
  const dx = Math.cos(rad(h1)) * s1 * v1 - Math.cos(rad(h2)) * s2 * v2;
  const dy = Math.sin(rad(h1)) * s1 * v1 - Math.sin(rad(h2)) * s2 * v2;
  let hs = Math.min(1.2, Math.hypot(dx, dy));
  const fromL = luminance(sr, sg, sb);
  const toL = luminance(dr, dg, db);
  let lumi: number;
  if (toL >= fromL) {
    lumi = Math.pow(toL - fromL, 0.7) * 560;
  } else {
    lumi = (fromL - toL) * 80;
    hs = Math.min(0.67 * v2 + 0.33 * v1, hs);
  }
  const hsFlush = 230 * hs;
  const v = Math.sqrt(hsFlush * hsFlush + lumi * lumi - 2 * hsFlush * lumi * Math.cos(rad(120)));
  // Orca liczy na float i obcina do int; +1e-6 chroni przed 559,999… zamiast 560.
  return Math.min(Math.trunc(Math.max(v, 60) + 1e-6) + min, 20000);
}

/** Orca: płukanie przed filamentem podporowym i po nim (`g_flush_volume_to_support`,
 *  `g_min_flush_volume_from_support`). U nas – filament rozpuszczalny. */
export const FLUSH_TO_SUPPORT = 230;
export const MIN_FLUSH_FROM_SUPPORT = 700;

/** Cała macierz z kolorów (i filamentów rozpuszczalnych) jak „Auto” w Orce
 *  (`Sidebar::auto_calc_flushing_volumes`): do objętości z kolorów dodawane jest minimum
 *  (Orca: `nozzle_volume` drukarki, `get_min_flush_volumes`), nie do stałych dla podpór. */
export function autoMatrix(colours: string[], soluble: boolean[] = [], min = 0): number[] {
  const n = colours.length;
  const out: number[] = [];
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < n; j++) {
      if (i === j) out.push(0);
      else if (soluble[j]) out.push(FLUSH_TO_SUPPORT);
      else {
        const v = flushVolume(colours[i], colours[j], min);
        out.push(soluble[i] ? Math.max(v, MIN_FLUSH_FROM_SUPPORT) : v);
      }
    }
  }
  return out;
}
