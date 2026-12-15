// SPDX-License-Identifier: AGPL-3.0-or-later
// Kalibracja osi X/Y drukarki (rotation_distance Klippera / kroki na mm Marlina) z pomiaru belek
// kreatora wymiarów. Czyste obliczenia bez zależności – testy: app/tests/axisCalib.test.mjs.
// Tylko do wyświetlenia: nic nie jest wysyłane do drukarki.

export type Firmware = "klipper" | "marlin";

/** Próg błędu osi (%), powyżej którego warto rozważyć korektę osi zamiast skurczu. */
export const AXIS_THRESHOLD_PCT = 0.5;
/** Maks. różnica błędów X i Y (%), przy której błąd uznajemy za równy w obu osiach. */
export const UNIFORM_TOLERANCE_PCT = 0.3;

/**
 * Nowa wartość osi z ilorazu zmierzone/zadane (`ratio`).
 * Klipper: rotation_distance_nowe = stare × zmierzone / zadane.
 * Marlin: kroki_nowe = stare × zadane / zmierzone.
 */
export function correctedAxisValue(firmware: Firmware, current: number, ratio: number): number {
  if (!(current > 0) || !(ratio > 0)) return NaN;
  return firmware === "klipper" ? current * ratio : current / ratio;
}

/** Błąd wymiaru w procentach: (zmierzone / zadane − 1) · 100. */
export function axisErrorPct(ratio: number): number {
  return (ratio - 1) * 100;
}

/**
 * Ocena błędów osi:
 * - "small": oba błędy poniżej progu – nie ruszaj osi, wystarczy skurcz;
 * - "uniform": X i Y odchylone podobnie (ten sam znak, różnica ≤ tolerancji) – to raczej skurcz
 *   filamentu niż kroki;
 * - "axes": błąd duży i różny w osiach – prawdopodobnie mechanika / kroki.
 */
export type AxisAdvice = "small" | "uniform" | "axes";

export function axisAdvice(errXPct: number, errYPct: number): AxisAdvice {
  if (Math.abs(errXPct) <= AXIS_THRESHOLD_PCT && Math.abs(errYPct) <= AXIS_THRESHOLD_PCT) return "small";
  if (Math.sign(errXPct) === Math.sign(errYPct) && Math.abs(errXPct - errYPct) <= UNIFORM_TOLERANCE_PCT) return "uniform";
  return "axes";
}

/** Zaokrąglenie wartości do konfiguracji: rotation_distance do 0,001, kroki do 0,01. */
export function roundAxisValue(firmware: Firmware, v: number): number {
  const f = firmware === "klipper" ? 1000 : 100;
  return Math.round(v * f) / f;
}

/** Linie konfiguracji do skopiowania (null – oś pominięta lub brak danych). */
export function axisConfigText(firmware: Firmware, x: number | null, y: number | null): string {
  const ok = (v: number | null): v is number => v != null && Number.isFinite(v) && v > 0;
  const fmt = (v: number) => String(roundAxisValue(firmware, v));
  if (firmware === "klipper") {
    const parts: string[] = [];
    if (ok(x)) parts.push(`[stepper_x]\nrotation_distance: ${fmt(x)}`);
    if (ok(y)) parts.push(`[stepper_y]\nrotation_distance: ${fmt(y)}`);
    return parts.join("\n\n");
  }
  const args = [ok(x) ? `X${fmt(x)}` : "", ok(y) ? `Y${fmt(y)}` : ""].filter(Boolean);
  return args.length ? `M92 ${args.join(" ")}\nM500` : "";
}
