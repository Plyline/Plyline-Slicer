// SPDX-License-Identifier: AGPL-3.0-or-later
// Ustawienia drukarki dotyczące położenia modeli (Orca): najlepsze miejsce rozmieszczania
// (`best_object_pos`) i obrót wczytywanych modeli (`preferred_orientation`).

/** Ułamek stołu `best_object_pos` („0.5x0.5” – środek); błędny – środek. */
export function bestObjectPos(text: unknown): [number, number] {
  const m = String(text ?? "").trim().match(/^(-?[\d.]+)\s*[xX,]\s*(-?[\d.]+)$/);
  if (!m) return [0.5, 0.5];
  const clamp = (v: number) => (Number.isFinite(v) ? Math.min(1, Math.max(0, v)) : 0.5);
  return [clamp(Number(m[1])), clamp(Number(m[2]))];
}

/**
 * Środek rozmieszczonej grupy o rozmiarze `size` na stole `rect` [x0, y0, x1, y1]: punkt
 * `best_object_pos` (Orca `Arrange.cpp`: `binbb.minCorner() + size · align_center`), przesunięty tak,
 * żeby grupa mieściła się na stole.
 */
export function pileCenter(
  rect: [number, number, number, number],
  size: { w: number; d: number },
  align: [number, number],
): { x: number; y: number } {
  const [x0, y0, x1, y1] = rect;
  const fit = (lo: number, hi: number, len: number, at: number) => {
    if (len >= hi - lo) return (lo + hi) / 2;
    return Math.min(hi - len / 2, Math.max(lo + len / 2, at));
  };
  return {
    x: fit(x0, x1, size.w, x0 + (x1 - x0) * align[0]),
    y: fit(y0, y1, size.d, y0 + (y1 - y0) * align[1]),
  };
}

/** Obrót wokół Z [°] wczytywanego modelu: `preferred_orientation`, tylko dla plików innych niż projekty 3MF (Orca `Plater::load_files`). */
export function importRotation(path: string, preferred: unknown): number {
  if (/\.3mf$/i.test(path)) return 0;
  const deg = Number(preferred ?? 0);
  return Number.isFinite(deg) ? ((deg % 360) + 360) % 360 : 0;
}
