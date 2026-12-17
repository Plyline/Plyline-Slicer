// SPDX-License-Identifier: AGPL-3.0-or-later
// Geometria podglądu ścieżek: bryły o szerokości i wysokości linii, zaokrąglone złącza,
// kolorowanie według wybranej wielkości i przejazdy jałowe.
import * as THREE from "three";
import type { PreviewLayer, PreviewPath, Role } from "./api";
import { ROLE_INFO } from "./api";
import { segSpeed, speedSpan } from "./slowdown";
import { t } from "./i18n.svelte";

export type ColorMode = "role" | "filament" | "speed" | "width" | "height" | "flow" | "layer_time" | "temperature";

export const COLOR_MODES: { id: ColorMode; label: string; unit: string }[] = [
  { id: "role", get label() { return t("Line type"); }, unit: "" },
  { id: "filament", get label() { return t("Filament"); }, unit: "" },
  { id: "speed", get label() { return t("Speed"); }, unit: "mm/s" },
  { id: "flow", get label() { return t("Volumetric flow"); }, unit: "mm³/s" },
  { id: "width", get label() { return t("Line width"); }, unit: "mm" },
  { id: "height", get label() { return t("Layer height"); }, unit: "mm" },
  { id: "layer_time", get label() { return t("Layer time"); }, unit: "s" },
  { id: "temperature", get label() { return t("Temperature"); }, unit: "°C" },
];

/** Gradient jak w OrcaSlicer: niebieski → zielony → żółty → czerwony. */
export const GRADIENT = ["#0b3b8c", "#1f78d1", "#2fc4cf", "#46cf6b", "#e3dc3c", "#f08a2c", "#e03a2f"];

export function gradientColor(t: number, out: THREE.Color): THREE.Color {
  const x = Math.min(1, Math.max(0, t)) * (GRADIENT.length - 1);
  const i = Math.min(GRADIENT.length - 2, Math.floor(x));
  const a = new THREE.Color(GRADIENT[i]);
  const b = new THREE.Color(GRADIENT[i + 1]);
  return out.copy(a).lerp(b, x - i);
}

function area(w: number, h: number): number {
  return (w - h) * h + (Math.PI * h * h) / 4;
}

/** Wartość ścieżki (albo jej odcinka `k` – prędkość i przepływ po wygładzaniu przepływu). */
function metric(mode: ColorMode, p: PreviewPath, l: PreviewLayer, k = -1): number {
  const speed = k >= 0 ? segSpeed(p, k) : p.speed;
  switch (mode) {
    case "speed":
      return speed;
    case "width":
      return p.width;
    case "height":
      return l.height;
    case "flow":
      return speed * area(p.width, l.height);
    case "layer_time":
      return l.time_s;
    case "temperature":
      return p.temp;
    default:
      return 0;
  }
}

export interface PathMeta {
  x: number;
  y: number;
  z: number;
  role: Role;
  speed: number;
  /** Prędkość z ustawień [mm/s] i przyczyna spowolnienia (`slowdown.ts`). */
  nominal: number;
  reason: number;
  width: number;
  temp: number;
}

export interface PreviewGeometry {
  mesh: THREE.BufferGeometry;
  travel: THREE.BufferGeometry;
  /** Indeks pierwszego wierzchołka warstwy k i końca warstwy k. */
  layerStart: number[];
  layerEnd: number[];
  /** Koniec (w wierzchołkach) każdej ścieżki w warstwie – dla suwaka ruchów. */
  pathEnds: number[][];
  travelStart: number[];
  travelEnd: number[];
  /** Widoczne ścieżki każdej warstwy: koniec ścieżki (pozycja dyszy po niej) i jej parametry. */
  paths: PathMeta[][];
  /** Zakres wartości dla legendy gradientu. */
  range: [number, number];
  /** Znaczniki szwów i retrakcji (punkty) z zakresami punktów każdej warstwy. */
  seams: Markers;
  retracts: Markers;
}

export interface Markers {
  points: THREE.BufferGeometry;
  start: number[];
  end: number[];
}

/** Punkty x,y,z warstwa po warstwie → geometria punktów z zakresem każdej warstwy. */
function markers(perLayer: number[][]): Markers {
  const start: number[] = [];
  const end: number[] = [];
  const all: number[] = [];
  for (const l of perLayer) {
    start.push(all.length / 3);
    for (const v of l) all.push(v);
    end.push(all.length / 3);
  }
  const points = new THREE.BufferGeometry();
  points.setAttribute("position", new THREE.Float32BufferAttribute(all, 3));
  return { points, start, end };
}

/**
 * Szwy: początek każdej pętli obwodu zewnętrznego. Pętla podzielona na odcinki (np. nawisy) to
 * kolejne ścieżki obwodu zewnętrznego, z których każda zaczyna się w końcu poprzedniej – wtedy
 * znacznik jest tylko na początku pierwszej.
 */
function seamPoints(l: PreviewLayer): number[] {
  const out: number[] = [];
  let prevEnd: [number, number] | null = null;
  let prevOuter = false;
  for (const p of l.paths) {
    const pts = p.points;
    if (pts.length < 4) {
      prevOuter = false;
      continue;
    }
    const outer = p.role === "outer_wall";
    const continues = prevOuter && prevEnd !== null && Math.hypot(pts[0] - prevEnd[0], pts[1] - prevEnd[1]) < 0.02;
    if (outer && !continues) out.push(pts[0], pts[1], l.z + 0.03);
    prevOuter = outer;
    prevEnd = [pts[pts.length - 2], pts[pts.length - 1]];
  }
  return out;
}

/** Normalne (składowa pozioma, pionowa) i przyciemnienie na krawędzi i spodzie przekroju linii. */
const EDGE_N = [0.94, 0.34];
const BOTTOM_N = [0.5, -0.87];
const EDGE_SHADE = 0.78;
const BOTTOM_SHADE = 0.5;

/** Ścieżka widoczna: jej typ linii włączony, a ścieżka płukania (`purge`, wypełnienie / podpory /
 *  obiekt ofiarny z zachowanym typem linii) – także gdy włączone jest „Płukanie w obiekty”. */
export function shownPath(p: { role: Role; purge?: boolean }, roles: Record<Role, boolean>): boolean {
  return roles[p.role] && (!p.purge || roles.purge !== false);
}

export function buildPreview(
  layers: PreviewLayer[],
  mode: ColorMode,
  roles: Record<Role, boolean>,
  filamentColors: string[] = [],
  /** Kolory filamentów każdej warstwy po zmianach koloru z suwaka warstw (`layerColors`). */
  colorsByLayer: string[][] | null = null,
): PreviewGeometry {
  // Zakres wartości (tylko widoczne typy linii).
  let lo = Infinity, hi = -Infinity;
  if (mode !== "role" && mode !== "filament") {
    for (const l of layers)
      for (const p of l.paths) {
        if (!shownPath(p, roles) || p.points.length < 4) continue;
        if (p.seg_speeds && (mode === "speed" || mode === "flow")) {
          const [a, b] = speedSpan(p);
          const k = mode === "flow" ? area(p.width, l.height) : 1;
          if (a * k < lo) lo = a * k;
          if (b * k > hi) hi = b * k;
          continue;
        }
        const v = metric(mode, p, l);
        if (v < lo) lo = v;
        if (v > hi) hi = v;
      }
  }
  if (!Number.isFinite(lo)) [lo, hi] = [0, 1];
  const span = hi - lo > 1e-9 ? hi - lo : 1;

  const CAP = 8;
  // Przekrój linii: środek góry → krawędź w połowie wysokości → spód (z każdej strony).
  const SEG = 24;
  let verts = 0;
  let travels = 0;
  for (const l of layers) {
    let prev = false;
    for (const p of l.paths) {
      if (!shownPath(p, roles)) continue;
      const n = p.points.length / 2;
      verts += Math.max(0, n - 1) * SEG + n * CAP * 3;
      if (prev) travels += 1 + (p.via?.length ?? 0) / 2;
      prev = true;
    }
  }
  const pos = new Float32Array(verts * 3);
  const nor = new Float32Array(verts * 3);
  const col = new Float32Array(verts * 3);
  const tpos = new Float32Array(travels * 6);
  let v = 0;
  let tv = 0;
  const c = new THREE.Color();
  const capDirs = Array.from({ length: CAP + 1 }, (_, k) => [Math.cos((2 * Math.PI * k) / CAP), Math.sin((2 * Math.PI * k) / CAP)]);
  const put = (x: number, y: number, z: number, nx: number, ny: number, nz: number, shade: number) => {
    const o = v * 3;
    pos[o] = x;
    pos[o + 1] = y;
    pos[o + 2] = z;
    nor[o] = nx;
    nor[o + 1] = ny;
    nor[o + 2] = nz;
    col[o] = c.r * shade;
    col[o + 1] = c.g * shade;
    col[o + 2] = c.b * shade;
    v++;
  };

  const layerStart: number[] = [];
  const layerEnd: number[] = [];
  const pathEnds: number[][] = [];
  const travelStart: number[] = [];
  const travelEnd: number[] = [];
  const metas: PathMeta[][] = [];

  for (const [li, l] of layers.entries()) {
    const colors = colorsByLayer?.[li] ?? filamentColors;
    layerStart.push(v);
    travelStart.push(tv);
    const ends: number[] = [];
    const meta: PathMeta[] = [];
    const zt = l.z;
    const zb = l.z - l.height * 0.95;
    const zm = l.z - l.height * 0.45;
    let last: [number, number] | null = null;
    for (const p of l.paths) {
      if (!shownPath(p, roles)) continue;
      const pts = p.points;
      if (mode === "role") c.set(ROLE_INFO[p.purge ? "purge" : p.role].color);
      else if (mode === "filament") c.set(colors[p.extruder] ?? colors[0] ?? "#f2efe9");
      else gradientColor((metric(mode, p, l) - lo) / span, c);
      if (last && pts.length >= 2) {
        // Przejazd (z objazdem przez punkty pośrednie) jako ciąg odcinków.
        const route = [...last, ...(p.via ?? []), pts[0], pts[1]];
        for (let i = 0; i + 3 < route.length; i += 2) {
          tpos.set([route[i], route[i + 1], zt + 0.02, route[i + 2], route[i + 3], zt + 0.02], tv * 3);
          tv += 2;
        }
      }
      const hw = p.width / 2;
      // Wygładzanie przepływu: każdy odcinek w kolorze swojej prędkości.
      const perSeg = p.seg_speeds !== undefined && (mode === "speed" || mode === "flow");
      for (let i = 0; i + 3 < pts.length; i += 2) {
        if (perSeg) gradientColor((metric(mode, p, l, i / 2) - lo) / span, c);
        const x0 = pts[i], y0 = pts[i + 1], x1 = pts[i + 2], y1 = pts[i + 3];
        const len = Math.hypot(x1 - x0, y1 - y0);
        if (len < 1e-6) {
          v += SEG;
          continue;
        }
        const dx = (x1 - x0) / len, dy = (y1 - y0) / len;
        const nx = -dy * hw, ny = dx * hw;
        const L0x = x0 + nx, L0y = y0 + ny, R0x = x0 - nx, R0y = y0 - ny;
        const L1x = x1 + nx, L1y = y1 + ny, R1x = x1 - nx, R1y = y1 - ny;
        // Zaokrąglony przekrój: jasny środek, ciemniejsze krawędzie i spód – sąsiednie linie
        // i kolejne warstwy są rozróżnialne (jak w podglądzie Orca/PrusaSlicer).
        for (const side of [1, -1]) {
          const px = -dy * side, py = dx * side;
          const ex0 = x0 + px * hw, ey0 = y0 + py * hw, ex1 = x1 + px * hw, ey1 = y1 + py * hw;
          const bx0 = x0 + px * hw * 0.8, by0 = y0 + py * hw * 0.8, bx1 = x1 + px * hw * 0.8, by1 = y1 + py * hw * 0.8;
          const enx = px * EDGE_N[0], eny = py * EDGE_N[0];
          const bnx = px * BOTTOM_N[0], bny = py * BOTTOM_N[0];
          // Górna połowa: oś linii → krawędź.
          put(x0, y0, zt, 0, 0, 1, 1);
          put(ex0, ey0, zm, enx, eny, EDGE_N[1], EDGE_SHADE);
          put(ex1, ey1, zm, enx, eny, EDGE_N[1], EDGE_SHADE);
          put(x0, y0, zt, 0, 0, 1, 1);
          put(ex1, ey1, zm, enx, eny, EDGE_N[1], EDGE_SHADE);
          put(x1, y1, zt, 0, 0, 1, 1);
          // Dolna połowa: krawędź → spód.
          put(ex0, ey0, zm, enx, eny, EDGE_N[1], EDGE_SHADE);
          put(bx0, by0, zb, bnx, bny, BOTTOM_N[1], BOTTOM_SHADE);
          put(bx1, by1, zb, bnx, bny, BOTTOM_N[1], BOTTOM_SHADE);
          put(ex0, ey0, zm, enx, eny, EDGE_N[1], EDGE_SHADE);
          put(bx1, by1, zb, bnx, bny, BOTTOM_N[1], BOTTOM_SHADE);
          put(ex1, ey1, zm, enx, eny, EDGE_N[1], EDGE_SHADE);
        }
      }
      // Zaokrąglone złącza.
      for (let i = 0; i + 1 < pts.length; i += 2) {
        if (perSeg) gradientColor((metric(mode, p, l, Math.max(0, i / 2 - 1)) - lo) / span, c);
        const x = pts[i], y = pts[i + 1];
        // Kopułka: ten sam profil co linia, bez płaskich krążków na złączach.
        for (let k = 0; k < CAP; k++) {
          const [ax, ay] = capDirs[k];
          const [bx, by] = capDirs[k + 1];
          put(x, y, zt, 0, 0, 1, 1);
          put(x + ax * hw, y + ay * hw, zm, ax * EDGE_N[0], ay * EDGE_N[0], EDGE_N[1], EDGE_SHADE);
          put(x + bx * hw, y + by * hw, zm, bx * EDGE_N[0], by * EDGE_N[0], EDGE_N[1], EDGE_SHADE);
        }
      }
      if (pts.length >= 2) last = [pts[pts.length - 2], pts[pts.length - 1]];
      ends.push(v);
      meta.push({ x: last?.[0] ?? 0, y: last?.[1] ?? 0, z: zt, role: p.role, speed: p.speed, nominal: p.nominal ?? p.speed, reason: p.reason ?? 0, width: p.width, temp: p.temp });
    }
    layerEnd.push(v);
    travelEnd.push(tv);
    pathEnds.push(ends);
    metas.push(meta);
  }

  const mesh = new THREE.BufferGeometry();
  mesh.setAttribute("position", new THREE.BufferAttribute(pos, 3));
  mesh.setAttribute("normal", new THREE.BufferAttribute(nor, 3));
  mesh.setAttribute("color", new THREE.BufferAttribute(col, 3));
  const travel = new THREE.BufferGeometry();
  travel.setAttribute("position", new THREE.BufferAttribute(tpos, 3));
  const seams = markers(layers.map(seamPoints));
  const retracts = markers(
    layers.map((l) => {
      const r = l.retracts ?? [];
      const out: number[] = [];
      for (let i = 0; i + 1 < r.length; i += 2) out.push(r[i], r[i + 1], l.z + 0.05);
      return out;
    }),
  );
  return { mesh, travel, layerStart, layerEnd, pathEnds, travelStart, travelEnd, paths: metas, range: [lo, hi], seams, retracts };
}

/** Pozycja dyszy po ostatniej widocznej ścieżce (warstwa `hi`, `move` ścieżek; -1 = cała warstwa). */
export function nozzleAt(g: PreviewGeometry, hi: number, move: number): PathMeta | null {
  const layer = g.paths[Math.max(0, Math.min(hi, g.paths.length - 1))];
  if (!layer || layer.length === 0) return null;
  if (move === 0) return null;
  const k = move < 0 || move > layer.length ? layer.length - 1 : move - 1;
  return layer[k];
}
