// SPDX-License-Identifier: AGPL-3.0-or-later
// Obiekty na płycie: transformacje, obrysy i automatyczne rozmieszczanie.
import * as THREE from "three";
import type { Changes, PaintSets, RangeSettings } from "./api";

export interface PlateObject {
  id: number;
  name: string;
  /** Trójkąty (x,y,z) w układzie obiektu: środek XY w 0, dół na z = 0. */
  positions: Float32Array;
  triangles: number;
  volume_cm3: number;
  /** Środek obiektu na stole [mm]. */
  x: number;
  y: number;
  /** Obrót wokół osi X, Y, Z [°] (kolejność XYZ). */
  rot: [number, number, number];
  /** Skala w osiach obiektu (1 = 100%). */
  scale: [number, number, number];
  /** Modyfikatory: własne ustawienia obiektu i zakresy wysokości. */
  changes?: Changes;
  ranges?: RangeSettings[];
  /** Malowanie szwu i podpór (narzędzie „Maluj”). */
  paint?: ObjectPaint;
}

/** Stan trójkąta: brak / wymuszone / zablokowane (jak w PrusaSlicerze). */
export const PAINT_NONE = 0;
export const PAINT_ON = 1;
export const PAINT_OFF = 2;

/**
 * Malowanie obiektu: stan każdego trójkąta siatki. Obiekt jest niezmienny po zatwierdzeniu
 * pociągnięcia – każda zmiana tworzy nowy (z nowym `rev`), więc kopie obiektu mogą go dzielić.
 */
export interface ObjectPaint {
  seam: Uint8Array;
  support: Uint8Array;
  /** Numer wersji (do wykrywania zmian bez porównywania tablic). */
  rev: number;
}

let paintRev = 0;

export function newPaint(seam: Uint8Array, support: Uint8Array): ObjectPaint {
  return { seam, support, rev: ++paintRev };
}

/** Malowanie z listy numerów trójkątów (z backendu). */
export function paintFromSets(s: PaintSets | undefined, triangles: number): ObjectPaint | undefined {
  if (!s) return undefined;
  const seam = new Uint8Array(triangles);
  const support = new Uint8Array(triangles);
  const put = (a: Uint8Array, ids: number[] | undefined, v: number) => ids?.forEach((i) => i < triangles && (a[i] = v));
  put(seam, s.seam, PAINT_ON);
  put(seam, s.seam_block, PAINT_OFF);
  put(support, s.enforce, PAINT_ON);
  put(support, s.block, PAINT_OFF);
  const p = newPaint(seam, support);
  return paintCount(p) ? p : undefined;
}

/** Malowanie jako listy numerów trójkątów (do backendu); puste = undefined. */
export function paintToSets(p: ObjectPaint | undefined): PaintSets | undefined {
  if (!p || !paintCount(p)) return undefined;
  const ids = (a: Uint8Array, v: number) => {
    const out: number[] = [];
    for (let i = 0; i < a.length; i++) if (a[i] === v) out.push(i);
    return out;
  };
  return {
    seam: ids(p.seam, PAINT_ON),
    seam_block: ids(p.seam, PAINT_OFF),
    enforce: ids(p.support, PAINT_ON),
    block: ids(p.support, PAINT_OFF),
  };
}

/** Liczba pomalowanych trójkątów (szew + podpory). */
export function paintCount(p: ObjectPaint | undefined): number {
  if (!p) return 0;
  let n = 0;
  for (let i = 0; i < p.seam.length; i++) if (p.seam[i] || p.support[i]) n++;
  return n;
}

export interface Placement {
  matrix: THREE.Matrix4;
  /** Obrys po transformacji (współrzędne drukarki). */
  min: THREE.Vector3;
  max: THREE.Vector3;
}

const cache = new WeakMap<Float32Array, { key: string; value: Placement }>();

/** Macierz obiektu: skala → obrót → przesunięcie, z dołem zawsze na z = 0. */
export function placement(o: PlateObject): Placement {
  const key = `${o.x},${o.y},${o.rot.join(",")},${o.scale.join(",")}`;
  const hit = cache.get(o.positions);
  if (hit && hit.key === key) return hit.value;

  const q = new THREE.Quaternion().setFromEuler(
    new THREE.Euler(...(o.rot.map((d) => THREE.MathUtils.degToRad(d)) as [number, number, number]), "XYZ"),
  );
  const rs = new THREE.Matrix4().compose(new THREE.Vector3(), q, new THREE.Vector3(...o.scale));
  const e = rs.elements;
  const p = o.positions;
  const min = new THREE.Vector3(Infinity, Infinity, Infinity);
  const max = new THREE.Vector3(-Infinity, -Infinity, -Infinity);
  for (let i = 0; i < p.length; i += 3) {
    const x = p[i], y = p[i + 1], z = p[i + 2];
    const wx = e[0] * x + e[4] * y + e[8] * z;
    const wy = e[1] * x + e[5] * y + e[9] * z;
    const wz = e[2] * x + e[6] * y + e[10] * z;
    if (wx < min.x) min.x = wx;
    if (wy < min.y) min.y = wy;
    if (wz < min.z) min.z = wz;
    if (wx > max.x) max.x = wx;
    if (wy > max.y) max.y = wy;
    if (wz > max.z) max.z = wz;
  }
  // Środek obrysu XY trafia w (x, y), dół na stół.
  const t = new THREE.Vector3(o.x - (min.x + max.x) / 2, o.y - (min.y + max.y) / 2, -min.z);
  const matrix = new THREE.Matrix4().makeTranslation(t.x, t.y, t.z).multiply(rs);
  const value = { matrix, min: min.clone().add(t), max: max.clone().add(t) };
  cache.set(o.positions, { key, value });
  return value;
}

export interface Bed {
  shape: string;
  x: number;
  y: number;
  h: number;
  centered: boolean;
}

/** Zakres stołu w XY. */
export function bedRect(bed: Bed): [number, number, number, number] {
  if (bed.shape === "circle") return [-bed.x / 2, -bed.x / 2, bed.x / 2, bed.x / 2];
  return bed.centered ? [-bed.x / 2, -bed.y / 2, bed.x / 2, bed.y / 2] : [0, 0, bed.x, bed.y];
}

export function fitsBed(pl: Placement, bed: Bed): boolean {
  const eps = 1e-3;
  if (pl.max.z > bed.h + eps) return false;
  if (bed.shape === "circle") {
    const r = bed.x / 2;
    const corners = [
      [pl.min.x, pl.min.y],
      [pl.max.x, pl.min.y],
      [pl.min.x, pl.max.y],
      [pl.max.x, pl.max.y],
    ];
    return corners.every(([x, y]) => Math.hypot(x, y) <= r + eps);
  }
  const [x0, y0, x1, y1] = bedRect(bed);
  return pl.min.x >= x0 - eps && pl.min.y >= y0 - eps && pl.max.x <= x1 + eps && pl.max.y <= y1 + eps;
}

/**
 * Rozmieszcza obiekty rzędami (od największego), z odstępem `gap`, i centruje
 * cały układ na stole. Zwraca nowe środki obiektów w kolejności wejścia.
 */
export function arrange(objects: PlateObject[], bed: Bed, gap = 6): { x: number; y: number }[] {
  const [x0, y0, x1, y1] = bedRect(bed);
  const width = x1 - x0;
  const items = objects.map((o, i) => {
    const pl = placement(o);
    return { i, w: pl.max.x - pl.min.x, d: pl.max.y - pl.min.y };
  });
  const order = [...items].sort((a, b) => b.w * b.d - a.w * a.d);
  const rows: { items: typeof items; w: number; d: number }[] = [];
  for (const it of order) {
    const row = rows.find((r) => r.w + gap + it.w <= width);
    if (row) {
      row.items.push(it);
      row.w += gap + it.w;
      row.d = Math.max(row.d, it.d);
    } else {
      rows.push({ items: [it], w: it.w, d: it.d });
    }
  }
  const total = rows.reduce((s, r) => s + r.d, 0) + gap * Math.max(0, rows.length - 1);
  const out: { x: number; y: number }[] = objects.map((o) => ({ x: o.x, y: o.y }));
  let y = (y0 + y1) / 2 + total / 2;
  for (const r of rows) {
    let x = (x0 + x1) / 2 - r.w / 2;
    for (const it of r.items) {
      out[it.i] = { x: x + it.w / 2, y: y - r.d / 2 };
      x += it.w + gap;
    }
    y -= r.d + gap;
  }
  return out;
}

/** Wolne miejsce dla nowego obiektu: obok istniejących (prosto – w prawo od najdalszego). */
export function freeSpot(objects: PlateObject[], o: PlateObject, bed: Bed): { x: number; y: number } {
  const [x0, y0, x1, y1] = bedRect(bed);
  const cx = (x0 + x1) / 2, cy = (y0 + y1) / 2;
  if (objects.length === 0) return { x: cx, y: cy };
  const pl = placement({ ...o, x: 0, y: 0 });
  const w = pl.max.x - pl.min.x;
  let right = -Infinity;
  for (const other of objects) right = Math.max(right, placement(other).max.x);
  return { x: right + 6 + w / 2, y: cy };
}
