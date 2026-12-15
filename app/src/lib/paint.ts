// SPDX-License-Identifier: AGPL-3.0-or-later
// Malowanie na modelu z podziałem trójkątów pod pędzlem (jak `TriangleSelector` PrusaSlicera):
// drzewo podziału trójkąta, zapis / odczyt tekstu szesnastkowego (format 3MF PrusaSlicera i Orca)
// i pociągnięcie pędzla kulą. Geometria podziału jest ta sama co w `crates/mesh/src/paint.rs`.

/**
 * Liść: stan (0 – brak, 1 – wymuszone, 2 – zablokowane; w kanale kolorów numer filamentu,
 * 0 = filament obiektu) albo podział trójkąta.
 */
export type PaintNode = number | PaintSplit;
export interface PaintSplit {
  /** Liczba dzielonych boków (1–3), dzieci: `sides + 1`. */
  sides: number;
  /** Bok dzielony (1) albo zachowany (2); dla 3 zawsze 0. */
  special: number;
  c: PaintNode[];
}

/** Trójkąt: 9 liczb (x,y,z trzech wierzchołków). */
export type Tri = ArrayLike<number>;

const MAX_DEPTH = 48;

function mid(t: Tri, i: number, j: number): [number, number, number] {
  return [(t[i * 3] + t[j * 3]) / 2, (t[i * 3 + 1] + t[j * 3 + 1]) / 2, (t[i * 3 + 2] + t[j * 3 + 2]) / 2];
}

function vert(t: Tri, i: number): [number, number, number] {
  return [t[i * 3], t[i * 3 + 1], t[i * 3 + 2]];
}

/** Trójkąty-dzieci podziału (kolejność jak w `TriangleSelector::perform_split`). */
export function splitChildren(t: Tri, sides: number, special: number): number[][] {
  const s = special % 3;
  const [ia, ib, ic] = [s, (s + 1) % 3, (s + 2) % 3];
  const a = vert(t, ia), b = vert(t, ib), c = vert(t, ic);
  if (sides === 1) {
    const m = mid(t, ic, ib);
    return [[...a, ...b, ...m], [...m, ...c, ...a]];
  }
  if (sides === 2) {
    const mab = mid(t, ib, ia), mac = mid(t, ia, ic);
    return [[...a, ...mab, ...mac], [...mab, ...b, ...mac], [...b, ...c, ...mac]];
  }
  const mab = mid(t, ib, ia), mbc = mid(t, ic, ib), mca = mid(t, ia, ic);
  return [
    [...a, ...mab, ...mca],
    [...mab, ...b, ...mbc],
    [...mbc, ...c, ...mca],
    [...mab, ...mbc, ...mca],
  ];
}

/** Największy zapisywalny stan (numer filamentu). */
export const MAX_STATE = 33;

/**
 * Odczyt tekstu `TriangleSelector` (pierwszy półbajt to ostatni znak); null – uszkodzony.
 * `extended` – zachowuje stany powyżej 2 (kolory: 0b1100, potem `stan − 3` albo 0b1111 i `stan − 18`),
 * inaczej stają się 0.
 */
export function parseTree(text: string, extended = false): PaintNode | null {
  const nib: number[] = [];
  for (let i = text.length - 1; i >= 0; i--) {
    const d = parseInt(text[i], 16);
    if (Number.isNaN(d)) return null;
    nib.push(d);
  }
  let pos = 0;
  const read = (depth: number): PaintNode | null => {
    if (depth > MAX_DEPTH || pos >= nib.length) return null;
    const code = nib[pos++];
    const sides = code & 3;
    if (!sides) {
      if ((code & 12) === 12) {
        // Numer filamentu (malowanie kolorów).
        if (pos >= nib.length) return null;
        let n = nib[pos++];
        if (n === 15) {
          if (pos >= nib.length) return null;
          n = nib[pos++] + 18;
        } else n += 3;
        return extended ? n : 0;
      }
      return code >> 2;
    }
    const special = sides === 3 ? 0 : code >> 2;
    if (special === 3) return null;
    const c: PaintNode[] = [];
    for (let k = 0; k <= sides; k++) {
      const ch = read(depth + 1);
      if (ch === null) return null;
      c.push(ch);
    }
    c.reverse();
    return { sides, special, c };
  };
  const t = read(0);
  return t === null ? null : simplify(t);
}

/** Zapis drzewa jako tekst `TriangleSelector`. */
export function encodeTree(t: PaintNode): string {
  const nib: number[] = [];
  const write = (n: PaintNode) => {
    if (typeof n === "number") {
      if (n <= 2) nib.push(n << 2);
      else {
        const v = Math.min(n, MAX_STATE);
        nib.push(12);
        if (v <= 17) nib.push(v - 3);
        else nib.push(15, v - 18);
      }
      return;
    }
    nib.push(n.sides | (n.sides === 3 ? 0 : n.special << 2));
    for (let k = n.c.length - 1; k >= 0; k--) write(n.c[k]);
  };
  write(t);
  let s = "";
  for (let i = nib.length - 1; i >= 0; i--) s += nib[i].toString(16).toUpperCase();
  return s;
}

/** Podział o jednakowych liściach staje się liściem. */
export function simplify(n: PaintNode): PaintNode {
  if (typeof n === "number") return n;
  const c = n.c.map(simplify);
  const f = c[0];
  if (typeof f === "number" && c.every((x) => x === f)) return f;
  return { sides: n.sides, special: n.special, c };
}

export function hasPaint(n: PaintNode): boolean {
  return typeof n === "number" ? n !== 0 : n.c.some(hasPaint);
}

/** Liście drzewa: trójkąt (podział `t`) i stan. */
export function forEachLeaf(n: PaintNode, t: Tri, f: (t: Tri, state: number) => void) {
  if (typeof n === "number") {
    f(t, n);
    return;
  }
  const kids = splitChildren(t, n.sides, n.special);
  for (let k = 0; k < n.c.length; k++) forEachLeaf(n.c[k], kids[k], f);
}

function d2(t: Tri, i: number, p: ArrayLike<number>): number {
  const x = t[i * 3] - p[0], y = t[i * 3 + 1] - p[1], z = t[i * 3 + 2] - p[2];
  return x * x + y * y + z * z;
}

function edge2(t: Tri, i: number, j: number): number {
  const x = t[i * 3] - t[j * 3], y = t[i * 3 + 1] - t[j * 3 + 1], z = t[i * 3 + 2] - t[j * 3 + 2];
  return x * x + y * y + z * z;
}

/** Kwadrat odległości punktu `p` od trójkąta (Ericson, „Real-Time Collision Detection” 5.1.5). */
export function triDist2(t: Tri, p: ArrayLike<number>): number {
  const sub = (i: number) => [t[i * 3] - t[0], t[i * 3 + 1] - t[1], t[i * 3 + 2] - t[2]];
  const ab = sub(1), ac = sub(2);
  const ap = [p[0] - t[0], p[1] - t[1], p[2] - t[2]];
  const dot = (u: number[], v: number[]) => u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
  const at = (v: number, w: number) => {
    const x = t[0] + ab[0] * v + ac[0] * w - p[0];
    const y = t[1] + ab[1] * v + ac[1] * w - p[1];
    const z = t[2] + ab[2] * v + ac[2] * w - p[2];
    return x * x + y * y + z * z;
  };
  const d1 = dot(ab, ap), d2_ = dot(ac, ap);
  if (d1 <= 0 && d2_ <= 0) return at(0, 0);
  const bp = [p[0] - t[3], p[1] - t[4], p[2] - t[5]];
  const d3 = dot(ab, bp), d4 = dot(ac, bp);
  if (d3 >= 0 && d4 <= d3) return at(1, 0);
  const vc = d1 * d4 - d3 * d2_;
  if (vc <= 0 && d1 >= 0 && d3 <= 0) return at(d1 / (d1 - d3), 0);
  const cp = [p[0] - t[6], p[1] - t[7], p[2] - t[8]];
  const d5 = dot(ab, cp), d6 = dot(ac, cp);
  if (d6 >= 0 && d5 <= d6) return at(0, 1);
  const vb = d5 * d2_ - d1 * d6;
  if (vb <= 0 && d2_ >= 0 && d6 <= 0) return at(0, d2_ / (d2_ - d6));
  const va = d3 * d6 - d5 * d4;
  if (va <= 0 && d4 - d3 >= 0 && d5 - d6 >= 0) {
    const w = (d4 - d3) / (d4 - d3 + (d5 - d6));
    return at(1 - w, w);
  }
  const den = 1 / (va + vb + vc);
  return at(vb * den, vc * den);
}

/**
 * Pociągnięcie pędzlem-kulą (środek `c`, promień² `r2`) po trójkącie `t` (współrzędne stołu):
 * części trójkąta w kuli dostają stan `state`. Trójkąt przecięty brzegiem kuli jest dzielony
 * (boki dłuższe niż `limit`, jak w PrusaSlicerze), aż kawałki będą dość małe – wtedy o stanie
 * decyduje środek kawałka. Zwraca nowe drzewo (wejście się nie zmienia; ten sam obiekt = bez zmian).
 */
export function paintSphere(n: PaintNode, t: Tri, c: ArrayLike<number>, r2: number, state: number, limit: number, depth = 0): PaintNode {
  if (d2(t, 0, c) <= r2 && d2(t, 1, c) <= r2 && d2(t, 2, c) <= r2) return state;
  if (triDist2(t, c) > r2) return n;
  if (n === state) return n;
  let sides = 0, special = 0;
  if (typeof n === "number") {
    // Boki naprzeciw wierzchołków 0, 1, 2.
    const l2 = limit * limit;
    const long = [edge2(t, 2, 1) > l2, edge2(t, 0, 2) > l2, edge2(t, 1, 0) > l2];
    const count = long.filter(Boolean).length;
    if (!count || depth >= MAX_DEPTH) {
      const m = [(t[0] + t[3] + t[6]) / 3, (t[1] + t[4] + t[7]) / 3, (t[2] + t[5] + t[8]) / 3];
      return d2(m, 0, c) <= r2 ? state : n;
    }
    sides = count;
    special = count === 2 ? long.indexOf(false) : count === 1 ? long.indexOf(true) : 0;
  } else {
    sides = n.sides;
    special = n.special;
  }
  const kids = splitChildren(t, sides, special);
  const old = typeof n === "number" ? null : n.c;
  let changed = false;
  const c2 = kids.map((k, i) => {
    const before = old ? old[i] : n;
    const after = paintSphere(before, k, c, r2, state, limit, depth + 1);
    if (after !== before) changed = true;
    return after;
  });
  if (!changed) return n;
  return simplify({ sides, special, c: c2 });
}

/** Sąsiedzi trójkątów (po wspólnych krawędziach; -1 = brak) dla trójkątów `positions` (9 liczb na trójkąt). */
export function triangleNeighbors(positions: ArrayLike<number>): Int32Array {
  const n = Math.floor(positions.length / 9);
  const out = new Int32Array(n * 3).fill(-1);
  const key = (i: number, v: number) => {
    const o = i * 9 + v * 3;
    return `${positions[o]},${positions[o + 1]},${positions[o + 2]}`;
  };
  const edges = new Map<string, number>();
  for (let i = 0; i < n; i++) {
    for (let e = 0; e < 3; e++) {
      const a = key(i, e), b = key(i, (e + 1) % 3);
      const k = a < b ? `${a}|${b}` : `${b}|${a}`;
      const j = edges.get(k);
      if (j === undefined) edges.set(k, i * 3 + e);
      else {
        out[i * 3 + e] = Math.floor(j / 3);
        out[j] = i;
      }
    }
  }
  return out;
}

function normalOf(p: ArrayLike<number>, i: number): [number, number, number] {
  const o = i * 9;
  const ax = p[o + 3] - p[o], ay = p[o + 4] - p[o + 1], az = p[o + 5] - p[o + 2];
  const bx = p[o + 6] - p[o], by = p[o + 7] - p[o + 1], bz = p[o + 8] - p[o + 2];
  const x = ay * bz - az * by, y = az * bx - ax * bz, z = ax * by - ay * bx;
  const l = Math.hypot(x, y, z) || 1;
  return [x / l, y / l, z / l];
}

/**
 * Inteligentne wypełnienie (jak „Smart fill” PrusaSlicera): trójkąty połączone z `start`
 * krawędziami, przez które normalna zmienia się najwyżej o `maxAngle` stopni.
 */
export function smartFill(positions: ArrayLike<number>, neighbors: Int32Array, start: number, maxAngle: number): number[] {
  const n = Math.floor(positions.length / 9);
  if (start < 0 || start >= n) return [];
  const cos = Math.cos((Math.min(180, Math.max(0, maxAngle)) * Math.PI) / 180) - 1e-9;
  const seen = new Uint8Array(n);
  const out: number[] = [];
  const stack = [start];
  seen[start] = 1;
  while (stack.length) {
    const i = stack.pop()!;
    out.push(i);
    const ni = normalOf(positions, i);
    for (let e = 0; e < 3; e++) {
      const j = neighbors[i * 3 + e];
      if (j < 0 || seen[j]) continue;
      const nj = normalOf(positions, j);
      if (ni[0] * nj[0] + ni[1] * nj[1] + ni[2] * nj[2] >= cos) {
        seen[j] = 1;
        stack.push(j);
      }
    }
  }
  return out;
}
