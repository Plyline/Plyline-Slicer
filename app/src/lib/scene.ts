// SPDX-License-Identifier: AGPL-3.0-or-later
// Obiekty na płycie: transformacje, obrysy i automatyczne rozmieszczanie.
import * as THREE from "three";
import type { Changes, PaintSets, RangeSettings } from "./api";
import type { PaintNode, PaintSplit } from "./paint";
import { encodeTree, hasPaint, parseTree } from "./paint";
import { pileCenter } from "./objectPlacement";

export interface PlateObject {
  id: number;
  plyline_one?: boolean;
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
  /** Malowanie szwu, podpór i kolorów (narzędzie „Maluj”). */
  paint?: ObjectPaint;
  /** Ręczny profil wysokości warstw `[z0, h0, z1, h1, …]` (z od dołu obiektu na stole). */
  layer_profile?: number[];
  /** Płyta obiektu (od 0, brak = 0); `x`, `y` są względem stołu tej płyty. */
  plate?: number;
}

/** Stan trójkąta: brak / wymuszone / zablokowane (jak w PrusaSlicerze). */
export const PAINT_NONE = 0;
export const PAINT_ON = 1;
export const PAINT_OFF = 2;

/**
 * Jeden rodzaj malowania (szew albo podpory): stan całych trójkątów i drzewa podziału
 * trójkątów malowanych częściowo (dla nich `whole[i]` = 0).
 */
export interface PaintChannel {
  whole: Uint8Array;
  split: Map<number, PaintSplit>;
}

/**
 * Malowanie obiektu. Obiekt jest niezmienny po zatwierdzeniu pociągnięcia – każda zmiana
 * tworzy nowy (z nowym `rev`), więc kopie obiektu i historia cofania mogą go dzielić.
 */
export interface ObjectPaint {
  seam: PaintChannel;
  support: PaintChannel;
  /** Kolory: stan = numer filamentu (1 = pierwszy), 0 = filament obiektu. */
  color?: PaintChannel;
  /** Numer wersji (do wykrywania zmian bez porównywania tablic). */
  rev: number;
}

let paintRev = 0;

export function newPaint(seam: PaintChannel, support: PaintChannel, color?: PaintChannel): ObjectPaint {
  return { seam, support, color, rev: ++paintRev };
}

export function emptyChannel(triangles: number): PaintChannel {
  return { whole: new Uint8Array(triangles), split: new Map() };
}

/** Kopia kanału do zmiany (drzewa są niezmienne, więc wystarczy płytka kopia mapy). */
export function copyChannel(c: PaintChannel | undefined, triangles: number): PaintChannel {
  const whole = new Uint8Array(triangles);
  if (c) whole.set(c.whole.subarray(0, triangles));
  return { whole, split: new Map(c?.split ?? []) };
}

/** Ustawia drzewo trójkąta `i` (liść = stan całego trójkąta). */
export function setNode(c: PaintChannel, i: number, n: PaintNode) {
  if (typeof n === "number") {
    c.whole[i] = n;
    c.split.delete(i);
  } else {
    c.whole[i] = PAINT_NONE;
    c.split.set(i, n);
  }
}

export function getNode(c: PaintChannel, i: number): PaintNode {
  return c.split.get(i) ?? c.whole[i] ?? PAINT_NONE;
}

/** Malowanie z backendu (numery trójkątów i drzewa podziału). */
export function paintFromSets(s: PaintSets | undefined, triangles: number): ObjectPaint | undefined {
  if (!s) return undefined;
  const seam = emptyChannel(triangles);
  const support = emptyChannel(triangles);
  const put = (a: Uint8Array, ids: number[] | undefined, v: number) => ids?.forEach((i) => i < triangles && (a[i] = v));
  put(seam.whole, s.seam, PAINT_ON);
  put(seam.whole, s.seam_block, PAINT_OFF);
  put(support.whole, s.enforce, PAINT_ON);
  put(support.whole, s.block, PAINT_OFF);
  for (const [c, list] of [
    [seam, s.seam_split],
    [support, s.support_split],
  ] as const) {
    for (const [i, text] of list ?? []) {
      const n = i < triangles ? parseTree(text) : null;
      if (n !== null) setNode(c, i, n);
    }
  }
  let color: PaintChannel | undefined;
  for (const [i, text] of s.color ?? []) {
    const n = i < triangles ? parseTree(text, true) : null;
    if (n === null) continue;
    color ??= emptyChannel(triangles);
    setNode(color, i, n);
  }
  const p = newPaint(seam, support, color);
  const c = paintCount(p);
  return c.seam + c.support + c.color ? p : undefined;
}

/** Malowanie dla backendu; puste = undefined. */
export function paintToSets(p: ObjectPaint | undefined): PaintSets | undefined {
  if (!p) return undefined;
  const n = paintCount(p);
  if (!n.seam && !n.support && !n.color) return undefined;
  const ids = (a: Uint8Array, v: number) => {
    const out: number[] = [];
    for (let i = 0; i < a.length; i++) if (a[i] === v) out.push(i);
    return out;
  };
  const trees = (c: PaintChannel): [number, string][] =>
    [...c.split].filter(([, t]) => hasPaint(t)).sort((a, b) => a[0] - b[0]).map(([i, t]) => [i, encodeTree(t)]);
  return {
    seam: ids(p.seam.whole, PAINT_ON),
    seam_block: ids(p.seam.whole, PAINT_OFF),
    enforce: ids(p.support.whole, PAINT_ON),
    block: ids(p.support.whole, PAINT_OFF),
    seam_split: trees(p.seam),
    support_split: trees(p.support),
    color: p.color ? colorTrees(p.color) : [],
  };
}

/** Kolory jako (numer trójkąta, tekst drzewa) – całe trójkąty i podzielone, rosnąco. */
function colorTrees(c: PaintChannel): [number, string][] {
  const out: [number, string][] = [];
  for (let i = 0; i < c.whole.length; i++) if (c.whole[i]) out.push([i, encodeTree(c.whole[i])]);
  for (const [i, t] of c.split) if (hasPaint(t)) out.push([i, encodeTree(t)]);
  return out.sort((a, b) => a[0] - b[0]);
}

/** Najwyższy pomalowany numer filamentu (0 = brak malowania kolorów). */
export function maxColorState(p: ObjectPaint | undefined): number {
  if (!p?.color) return 0;
  let m = 0;
  for (let i = 0; i < p.color.whole.length; i++) if (p.color.whole[i] > m) m = p.color.whole[i];
  const walk = (n: PaintNode) => {
    if (typeof n === "number") m = Math.max(m, n);
    else n.c.forEach(walk);
  };
  for (const t of p.color.split.values()) walk(t);
  return m;
}

/** Liczba trójkątów z malowaniem (w całości albo częściowo) w każdym kanale. */
export function paintCount(p: ObjectPaint | undefined): { seam: number; support: number; color: number } {
  if (!p) return { seam: 0, support: 0, color: 0 };
  const count = (c: PaintChannel) => {
    let n = 0;
    for (let i = 0; i < c.whole.length; i++) if (c.whole[i]) n++;
    for (const t of c.split.values()) if (hasPaint(t)) n++;
    return n;
  };
  return { seam: count(p.seam), support: count(p.support), color: p.color ? count(p.color) : 0 };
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
export function arrange(
  objects: PlateObject[],
  bed: Bed,
  gap = 6,
  align: [number, number] = [0.5, 0.5],
): { x: number; y: number }[] {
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
  // Środek grupy: `best_object_pos` drukarki (Orca), domyślnie środek stołu.
  const widest = rows.reduce((m, r) => Math.max(m, r.w), 0);
  const c = pileCenter([x0, y0, x1, y1], { w: widest, d: total }, align);
  let y = c.y + total / 2;
  for (const r of rows) {
    let x = c.x - r.w / 2;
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
