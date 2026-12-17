// SPDX-License-Identifier: AGPL-3.0-or-later
// Drukarki IDEX/IQEX: tryby kopii i lustra jak w OrcaSlicerze (`IMEXHelpers.cpp`, `IMEXZones.cpp`).
// Ten sam układ stref co `crates/gcode/src/imex.rs` (G-code i ostrzeżenia) – tu do widoku:
// strefa głównej głowicy (jedyne miejsce na modele), strefy drugiej głowicy, pas kolizji karetek
// i kopie / odbicia wydruku w podglądzie. Bez zależności (testy: node --test).

/** Prostokąt [x0, y0, x1, y1] w mm. */
export type Rect = [number, number, number, number];

export type Role = "P" | "C" | "M" | "S";

/** Zastrzeżona nazwa trybu jednej karetki. */
export const PRIMARY = "primary";

/** Ustawienia IDEX/IQEX drukarki. */
export interface Imex {
  gantryCount: number;
  toolsPerGantry: number;
  flipX: boolean;
  flipY: boolean;
  clearanceX: number;
  clearanceY: number;
  margin: number;
  names: string[];
  tools: string[];
}

/** Kopia wydruku drugiej głowicy: x' = sx·x + dx, y' = sy·y + dy. */
export interface Ghost {
  head: number;
  role: Role;
  sx: number;
  sy: number;
  dx: number;
  dy: number;
}

export interface ZoneLayout {
  primaryZone: Rect;
  copyZones: Rect[];
  mirrorZones: Rect[];
  collisionZones: Rect[];
  marginBands: Rect[];
  ghosts: Ghost[];
}

/** Wiersze listy (jeden tryb na wiersz). */
export function splitLines(s: string): string[] {
  const v = s.split("\n").map((l) => l.trim());
  while (v.length && !v[v.length - 1]) v.pop();
  return v;
}

/** Narzędzia trybu z tekstu „0:P,1:C,2:M”; numer bez roli to kopia. */
export function parseActiveTools(s: string): [number, Role][] {
  const out: [number, Role][] = [];
  for (const raw of s.split(",")) {
    const tok = raw.replace(/\s+/g, "");
    if (!tok) continue;
    const [idx, r] = tok.includes(":") ? tok.split(":", 2) : [tok, ""];
    if (!/^\d+$/.test(idx)) continue;
    const i = Number(idx);
    if (i >= 64) continue;
    out.push([i, r === "P" || r === "M" || r === "S" ? r : "C"]);
  }
  return out;
}

/** Główne narzędzie trybu: pierwsze z `:P`, inaczej pierwsze bez roli. */
export function primaryTool(s: string): number | null {
  let bare: number | null = null;
  for (const raw of s.split(",")) {
    const tok = raw.replace(/\s+/g, "");
    if (!tok) continue;
    if (tok.includes(":")) {
      const [i, r] = tok.split(":", 2);
      if (/^\d+$/.test(i) && r === "P") return Number(i);
    } else if (/^\d+$/.test(tok) && bare === null) bare = Number(tok);
  }
  return bare;
}

/** Ustawienia IDEX/IQEX z wartości konfiguracji; null, gdy drukarka nie jest IDEX/IQEX. */
export function imexFromConfig(value: (key: string) => unknown): Imex | null {
  if (value("is_imex") !== true) return null;
  const num = (k: string, d: number) => {
    const v = Number(value(k));
    return Number.isFinite(v) && value(k) !== undefined && value(k) !== null && value(k) !== "" ? v : d;
  };
  const text = (k: string) => String(value(k) ?? "");
  const layout = text("imex_tool_layout");
  return {
    gantryCount: Math.min(2, Math.max(1, Math.round(num("imex_gantry_count", 1)))),
    toolsPerGantry: Math.min(4, Math.max(1, Math.round(num("imex_tools_per_gantry", 2)))),
    flipX: layout.endsWith("right"),
    flipY: layout.startsWith("rear"),
    clearanceX: Math.max(0, num("imex_nozzle_clearance_x", 30)),
    clearanceY: Math.max(0, num("imex_nozzle_clearance_y", 30)),
    margin: Math.max(0, num("imex_carriage_margin", 0)),
    names: splitLines(text("imex_mode_names")),
    tools: splitLines(text("imex_mode_active_tools")),
  };
}

/** Narzędzia trybu `name`; tryb nieznany albo bez narzędzi – null (G-code użyje trybu głównego). */
export function modeTools(imex: Imex, name: string): string | null {
  const i = imex.names.indexOf(name.trim() || PRIMARY);
  const tools = i >= 0 ? (imex.tools[i] ?? "") : "";
  return tools.trim() ? tools : null;
}

/** Narzędzie `idx` → (kolumna, rząd); 0 = min X / min Y. */
function cell(imex: Imex, idx: number): [number, number] {
  const cols = imex.toolsPerGantry, rows = imex.gantryCount;
  const c = idx % cols, r = Math.floor(idx / cols);
  return [imex.flipX ? cols - 1 - c : c, imex.flipY ? Math.max(0, rows - 1 - r) : r];
}

/** Strefy stołu `bed` w trybie o narzędziach `tools`; null, gdy tryb nie dzieli stołu. */
export function zoneLayout(imex: Imex, tools: string, bed: Rect): ZoneLayout | null {
  const cols = imex.toolsPerGantry, rows = imex.gantryCount;
  if (cols * rows <= 1) return null;
  const primary = primaryTool(tools);
  if (primary === null || primary >= cols * rows) return null;
  const parsed = parseActiveTools(tools);
  const roles = new Map<number, Role>([[primary, "P"]]);
  for (const [i, r] of parsed) {
    if (i >= cols * rows || i === primary) continue;
    if (r === "C" || r === "M") roles.set(i, r);
  }
  const [priCol, priRow] = cell(imex, primary);
  // Suwnice z narzędziem S na suwnicy głównego: druga suwnica jako całość (pas pełnej szerokości).
  const priGantry = Math.floor(primary / cols);
  const span = parsed.some(([i, r]) => Math.floor(i / cols) === priGantry && r === "S");
  const groups = new Map<number, { rep: number; aggregate: boolean }>();
  const byGantry = new Map<number, [number, Role][]>();
  for (const t of parsed) {
    const g = Math.floor(t[0] / cols);
    byGantry.set(g, [...(byGantry.get(g) ?? []), t]);
  }
  for (const [g, list] of byGantry) {
    const paired = g * cols + (primary % cols);
    const rep = list.find(([i]) => i === paired) ?? [...list].sort((a, b) => a[0] - b[0])[0];
    const same = list.every(([, r]) => r === rep[1]);
    groups.set(g, { rep: rep[0], aggregate: span && g !== priGantry && list.length >= 2 && same });
  }
  const sorted = [...roles.entries()].sort((a, b) => a[0] - b[0]);
  const copyCells = new Set<string>(), mirrorCells = new Set<string>();
  for (const [i, r] of sorted) {
    if (r === "P") continue;
    const g = groups.get(Math.floor(i / cols));
    let c: [number, number];
    if (g?.aggregate) {
      if (i !== g.rep) continue;
      c = [priCol, cell(imex, i)[1]];
    } else c = cell(imex, i);
    (r === "C" ? copyCells : mirrorCells).add(c.join(","));
  }
  const [xMin, yMin, xMax, yMax] = bed;
  const uniq = (v: number[]) => [...new Set(v)].sort((a, b) => a - b);
  const activeCols = uniq(sorted.map(([i]) => cell(imex, i)[0]));
  const activeRows = uniq(sorted.map(([i]) => cell(imex, i)[1]));
  const ck = (c: number) => Math.max(0, activeCols.indexOf(c));
  const rk = (r: number) => Math.max(0, activeRows.indexOf(r));
  const zoneW = (xMax - xMin) / Math.max(1, activeCols.length);
  const zoneH = (yMax - yMin) / Math.max(1, activeRows.length);
  const pck = ck(priCol), prk = rk(priRow);
  const centers = new Map<number, [number, number]>();
  for (const [i] of sorted) {
    const [c, r] = cell(imex, i);
    centers.set(i, [xMin + (ck(c) + 0.5) * zoneW, yMin + (rk(r) + 0.5) * zoneH]);
  }
  const parse = (s: string) => s.split(",").map(Number) as [number, number];
  const all = [...copyCells, ...mirrorCells].map(parse);
  const rowSep = all.some(([, r]) => r !== priRow);
  const colSep = all.some(([c]) => c !== priCol);
  const boxes = (cells: Set<string>): Rect[] => {
    const list = [...cells].map(parse);
    if (rowSep && !colSep)
      return uniq(list.map(([, r]) => r)).map((r) => [xMin, yMin + rk(r) * zoneH, xMax, yMin + (rk(r) + 1) * zoneH]);
    if (colSep && !rowSep)
      return uniq(list.map(([c]) => c)).map((c) => [xMin + ck(c) * zoneW, yMin, xMin + (ck(c) + 1) * zoneW, yMax]);
    return list.map(([c, r]) => [xMin + ck(c) * zoneW, yMin + rk(r) * zoneH, xMin + (ck(c) + 1) * zoneW, yMin + (rk(r) + 1) * zoneH]);
  };
  const pz: Rect = [
    colSep ? xMin + pck * zoneW : xMin,
    rowSep ? yMin + prk * zoneH : yMin,
    colSep ? xMin + (pck + 1) * zoneW : xMax,
    rowSep ? yMin + (prk + 1) * zoneH : yMax,
  ];
  let right = false, left = false, top = false, bottom = false;
  for (const [c, r] of [...mirrorCells].map(parse)) {
    const zc = ck(c), zr = rk(r);
    if (zr === prk && zc === pck + 1) right = true;
    if (zr === prk && zc + 1 === pck) left = true;
    if (zr === prk + 1 && c === priCol) top = true;
    if (zr + 1 === prk && c === priCol) bottom = true;
  }
  const cw = imex.clearanceX, chh = imex.clearanceY, m = imex.margin;
  const collisionZones: Rect[] = [], marginBands: Rect[] = [];
  if (cw > 0) {
    if (right) {
      const b = xMin + (pck + 1) * zoneW;
      collisionZones.push([b - cw, pz[1], b, pz[3]]);
      if (m > 0) marginBands.push([b - cw - m, pz[1], b - cw, pz[3]]);
    }
    if (left) {
      const b = xMin + pck * zoneW;
      collisionZones.push([b, pz[1], b + cw, pz[3]]);
      if (m > 0) marginBands.push([b + cw, pz[1], b + cw + m, pz[3]]);
    }
  }
  if (chh > 0) {
    if (top) {
      const b = yMin + (prk + 1) * zoneH;
      collisionZones.push([pz[0], b - chh, pz[2], b]);
      if (m > 0) marginBands.push([pz[0], b - chh - m, pz[2], b - chh]);
    }
    if (bottom) {
      const b = yMin + prk * zoneH;
      collisionZones.push([pz[0], b, pz[2], b + chh]);
      if (m > 0) marginBands.push([pz[0], b + chh, pz[2], b + chh + m]);
    }
  }
  const pc = centers.get(primary)!;
  const ghosts: Ghost[] = [];
  for (const [i, r] of sorted) {
    if (i === primary || (r !== "C" && r !== "M")) continue;
    const g = groups.get(Math.floor(i / cols));
    if (g?.aggregate && g.rep !== i) continue;
    const c = centers.get(i)!;
    const off = [g?.aggregate ? 0 : c[0] - pc[0], c[1] - pc[1]];
    if (r === "M" && Math.hypot(off[0], off[1]) > 1e-9) {
      ghosts.push(
        Math.floor(i / cols) === priGantry
          ? { head: i, role: r, sx: -1, sy: 1, dx: 2 * pc[0] + off[0], dy: off[1] }
          : { head: i, role: r, sx: 1, sy: -1, dx: off[0], dy: 2 * pc[1] + off[1] },
      );
    } else ghosts.push({ head: i, role: r, sx: 1, sy: 1, dx: off[0], dy: off[1] });
  }
  return { primaryZone: pz, copyZones: boxes(copyCells), mirrorZones: boxes(mirrorCells), collisionZones, marginBands, ghosts };
}

/** Czy obrys [x0, y0, x1, y1] nachodzi na strefę drugiej głowicy albo pas kolizji. */
export function violatesZones(layout: ZoneLayout, b: Rect): boolean {
  const eps = 1e-3;
  return [...layout.copyZones, ...layout.mirrorZones, ...layout.collisionZones].some(
    (z) => b[0] < z[2] - eps && b[2] > z[0] + eps && b[1] < z[3] - eps && b[3] > z[1] + eps,
  );
}
