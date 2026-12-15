// SPDX-License-Identifier: AGPL-3.0-or-later
// Ręczna zmienna wysokość warstw: profil `[z0, h0, z1, h1, …]` (z od dołu obiektu, jak
// `layer_height_profile` PrusaSlicera), próbkowanie do edycji, pędzel, wygładzanie i kolory.
// Czyste obliczenia (bez Svelte i Three.js) – testowane w tests/layerProfile.test.mjs.

/** Wysokość warstwy na wysokości `z` (interpolacja liniowa, poza końcami – stała). */
export function heightAt(profile: readonly number[], z: number): number | null {
  const n = Math.floor(profile.length / 2);
  if (n === 0) return null;
  if (z <= profile[0]) return profile[1];
  if (z >= profile[2 * n - 2]) return profile[2 * n - 1];
  // Pierwszy punkt o z większym niż zadane (wyszukiwanie binarne).
  let a = 1;
  let b = n - 1;
  while (a < b) {
    const m = (a + b) >> 1;
    if (profile[2 * m] > z) b = m;
    else a = m + 1;
  }
  const z0 = profile[2 * a - 2];
  const z1 = profile[2 * a];
  const h0 = profile[2 * a - 1];
  const h1 = profile[2 * a + 1];
  const t = z1 - z0 > 1e-12 ? (z - z0) / (z1 - z0) : 1;
  return h0 + (h1 - h0) * t;
}

/** Wszystkie próbki jako profil (bez upraszczania – szybkie, do podglądu w trakcie edycji). */
export function flatten(s: Samples): number[] {
  const out = new Array<number>(s.h.length * 2);
  for (let i = 0; i < s.h.length; i++) {
    out[2 * i] = i * s.step;
    out[2 * i + 1] = s.h[i];
  }
  return out;
}

/** Profil spróbkowany co `step` mm od 0 do `top` (włącznie) – do edycji pędzlem. */
export interface Samples {
  step: number;
  h: Float64Array;
}

/** Krok próbkowania dla obiektu o wysokości `top`: co najmniej 0,02 mm, najwyżej ~2000 próbek. */
export function sampleStep(top: number): number {
  return Math.max(0.02, top / 2000);
}

/** Próbki profilu; pusty profil = stała `base` (wysokość warstwy z ustawień). */
export function resample(profile: readonly number[] | undefined, top: number, base: number): Samples {
  const step = sampleStep(top);
  const n = Math.max(2, Math.ceil(top / step) + 1);
  const h = new Float64Array(n);
  for (let i = 0; i < n; i++) h[i] = (profile && heightAt(profile, i * step)) ?? base;
  return { step, h };
}

/** Próbki → profil bez punktów leżących (z tolerancją `tol` mm) na prostej między sąsiadami. */
export function toProfile(s: Samples, tol = 5e-4): number[] {
  const out: number[] = [];
  const n = s.h.length;
  let lastZ = 0;
  let lastH = s.h[0];
  out.push(0, round(lastH));
  // Punkt i jest potrzebny, jeśli prosta od ostatniego zachowanego do i+1 mija któryś punkt pomiędzy.
  let start = 0;
  for (let i = 1; i < n; i++) {
    if (i === n - 1) {
      out.push(round(i * s.step), round(s.h[i]));
      break;
    }
    const z1 = (i + 1) * s.step;
    const h1 = s.h[i + 1];
    let ok = true;
    for (let k = start + 1; k <= i; k++) {
      const t = (k * s.step - lastZ) / (z1 - lastZ);
      if (Math.abs(lastH + (h1 - lastH) * t - s.h[k]) > tol) {
        ok = false;
        break;
      }
    }
    if (!ok) {
      lastZ = i * s.step;
      lastH = s.h[i];
      start = i;
      out.push(round(lastZ), round(lastH));
    }
  }
  return out;
}

function round(v: number): number {
  return Math.round(v * 1e5) / 1e5;
}

/**
 * Pędzel: zmienia wysokość próbek w promieniu `radius` mm wokół `z` o `delta` mm
 * (ważone łagodnie do zera na brzegu), w granicach `min`…`max`. Zmienia `s` w miejscu.
 */
export function applyBrush(s: Samples, z: number, radius: number, delta: number, min: number, max: number) {
  const r = Math.max(radius, s.step);
  const i0 = Math.max(0, Math.floor((z - r) / s.step));
  const i1 = Math.min(s.h.length - 1, Math.ceil((z + r) / s.step));
  for (let i = i0; i <= i1; i++) {
    const d = Math.abs(i * s.step - z);
    if (d >= r) continue;
    const w = 0.5 * (1 + Math.cos((Math.PI * d) / r));
    s.h[i] = Math.min(max, Math.max(min, s.h[i] + delta * w));
  }
}

/**
 * Wygładzanie filtrem Gaussa o promieniu `radius` mm (σ = radius / 2). `keepMin` – warstwy
 * nie grubieją (cienkie miejsca z detalami zostają cienkie, łagodnieją tylko przejścia).
 */
export function smooth(s: Samples, radius: number, keepMin: boolean, min: number, max: number): Samples {
  const n = s.h.length;
  const half = Math.max(1, Math.round(radius / s.step));
  const sigma = Math.max(half / 2, 0.5);
  const kernel = new Float64Array(half + 1);
  for (let k = 0; k <= half; k++) kernel[k] = Math.exp(-(k * k) / (2 * sigma * sigma));
  const out = new Float64Array(n);
  for (let i = 0; i < n; i++) {
    let sum = 0;
    let wsum = 0;
    for (let k = -half; k <= half; k++) {
      const j = i + k;
      if (j < 0 || j >= n) continue;
      const w = kernel[Math.abs(k)];
      sum += s.h[j] * w;
      wsum += w;
    }
    let v = sum / wsum;
    if (keepMin) v = Math.min(v, s.h[i]);
    out[i] = Math.min(max, Math.max(min, v));
  }
  return { step: s.step, h: out };
}

/** Warstwy (dół, grubość) obiektu o wysokości `top` wg profilu, jak w silniku cięcia. */
export function layersOf(
  profile: readonly number[] | undefined,
  top: number,
  first: number,
  base: number,
  min: number,
  max: number,
): [number, number][] {
  const out: [number, number][] = [];
  if (top <= 0 || first <= 0) return out;
  const clamp = (h: number) => Math.min(max, Math.max(min, h));
  let z = Math.min(first, top);
  out.push([0, z]);
  for (let guard = 0; guard < 100000; guard++) {
    let h = profile?.length ? clamp(heightAt(profile, z) ?? base) : base;
    if (profile?.length) h = clamp(heightAt(profile, z + h / 2) ?? h);
    if (h <= 0.01 || z + h / 2 >= top - 1e-9) break;
    out.push([z, h]);
    z += h;
  }
  return out;
}

/** Kolor wysokości warstwy: cienkie – niebieskie, średnie – zielone, grube – pomarańczowe [r, g, b] 0..1. */
export function heightColor(h: number, min: number, max: number): [number, number, number] {
  const t = max > min ? Math.min(1, Math.max(0, (h - min) / (max - min))) : 0.5;
  const stops: [number, number, number][] = [
    [0.24, 0.48, 1.0],
    [0.3, 0.82, 0.55],
    [1.0, 0.62, 0.18],
  ];
  const x = t * 2;
  const i = Math.min(1, Math.floor(x));
  const f = x - i;
  const a = stops[i];
  const b = stops[i + 1];
  return [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f];
}

/** Profil po zmianie wysokości obiektu (skala w Z): wysokości punktów rosną proporcjonalnie. */
export function scaleProfile(profile: readonly number[], factor: number): number[] {
  return profile.map((v, i) => (i % 2 === 0 ? round(v * factor) : v));
}
