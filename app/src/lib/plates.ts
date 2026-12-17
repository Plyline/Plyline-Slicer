// SPDX-License-Identifier: AGPL-3.0-or-later
// Płyty projektu (jak w OrcaSlicer / Bambu Studio): układ płyt w widoku, przypisanie obiektu
// do płyty po upuszczeniu i rozkładanie obiektów na kilka płyt. Bez zależności (testy: node --test).
import type { LayerAction } from "./layerActions";

/** Zakres stołu w XY: [x0, y0, x1, y1] (współrzędne drukarki jednej płyty). */
export type Rect = [number, number, number, number];

/** Płyta projektu (kolejność = numer płyty). */
export interface PlateInfo {
  name: string;
  /** Zablokowana: „Rozmieść wszystko” jej nie zmienia. */
  locked: boolean;
  /** Akcje z suwaka warstw podglądu (pauza, zmiana koloru…), `layerActions.ts`. */
  actions?: LayerAction[];
}

/** Odstęp między płytami (`LOGICAL_PART_PLATE_GAP` w Orca): 1/5 wymiaru stołu. */
export const PLATE_GAP = 0.2;
/** Najwięcej płyt (`MAX_PLATE_COUNT` w Orca). */
export const MAX_PLATES = 36;

/** Liczba kolumn siatki płyt (`compute_colum_count` w Orca): ⌈√n⌉. */
export function plateColumns(count: number): number {
  let c = Math.round(Math.sqrt(count));
  if (c * c < count) c++;
  return Math.max(1, c);
}

/**
 * Przesunięcie płyty `index` z `count` płyt względem pierwszej (jak w Orca: kolumny w prawo,
 * rzędy w stronę −Y, odstęp 1/5 wymiaru stołu).
 */
export function plateOrigin(index: number, count: number, rect: Rect): { x: number; y: number } {
  const cols = plateColumns(Math.max(count, index + 1));
  const row = Math.floor(index / cols), col = index % cols;
  const w = rect[2] - rect[0], d = rect[3] - rect[1];
  return { x: col * w * (1 + PLATE_GAP), y: row ? -row * d * (1 + PLATE_GAP) : 0 };
}

/** Środek stołu płyty `index` we współrzędnych widoku. */
export function plateCenter(index: number, count: number, rect: Rect): { x: number; y: number } {
  const o = plateOrigin(index, count, rect);
  return { x: o.x + (rect[0] + rect[2]) / 2, y: o.y + (rect[1] + rect[3]) / 2 };
}

/** Płyta, na której stole leży punkt widoku (x, y); -1 = poza wszystkimi płytami. */
export function plateAt(x: number, y: number, count: number, rect: Rect): number {
  for (let i = 0; i < count; i++) {
    const o = plateOrigin(i, count, rect);
    if (x >= rect[0] + o.x && x <= rect[2] + o.x && y >= rect[1] + o.y && y <= rect[3] + o.y) return i;
  }
  return -1;
}

/**
 * Obiekt przesunięty w widoku do punktu (wx, wy) (środek obrysu): płyta pod tym punktem
 * i położenie względem jej stołu. Poza płytami obiekt zostaje na swojej płycie `current`.
 */
export function dropOnPlate(wx: number, wy: number, current: number, count: number, rect: Rect): { plate: number; x: number; y: number } {
  const hit = plateAt(wx, wy, count, rect);
  const plate = hit >= 0 ? hit : current;
  const o = plateOrigin(plate, count, rect);
  return { plate, x: wx - o.x, y: wy - o.y };
}

/** Numer płyty po usunięciu płyty `removed`: dalsze przesuwają się o jeden, z usuniętej – null. */
export function plateAfterRemove(plate: number, removed: number): number | null {
  if (plate === removed) return null;
  return plate > removed ? plate - 1 : plate;
}

/** Obrys obiektu w XY [mm]. */
export interface Box {
  w: number;
  d: number;
}

/** Miejsce obiektu po rozłożeniu na płyty: płyta i środek obrysu względem jej stołu. */
export interface Spot {
  plate: number;
  x: number;
  y: number;
}

/**
 * Rozkłada obiekty na płyty rzędami (od największego, z odstępem `gap`), jak „Rozmieść”
 * na jednej płycie: najpierw na płyty `plates` (w tej kolejności), a gdy się nie mieszczą –
 * na nowe płyty o numerach od `next`. Obiekt większy od stołu dostaje własną płytę.
 * Układ każdej płyty jest wyśrodkowany na stole.
 */
export function packPlates(items: Box[], rect: Rect, gap: number, plates: number[], next: number): Spot[] {
  const width = rect[2] - rect[0], depth = rect[3] - rect[1];
  type Row = { idx: number[]; w: number; d: number };
  type Sheet = { plate: number; rows: Row[]; full?: boolean };
  const sheets: Sheet[] = plates.map((plate) => ({ plate, rows: [] }));
  const used = (s: Sheet) => s.rows.reduce((t, r) => t + r.d, 0) + gap * Math.max(0, s.rows.length - 1);
  const order = items.map((b, i) => ({ ...b, i })).sort((a, b) => b.w * b.d - a.w * a.d);
  let fresh = next;
  for (const it of order) {
    let placed = false;
    const big = it.w > width || it.d > depth;
    for (const s of sheets) {
      if (s.full) continue;
      // Do istniejącego rzędu, jeśli zmieści się wszerz i rząd nie wyjdzie poza stół w głąb.
      const row = s.rows.find((r) => r.w + gap + it.w <= width && used(s) - r.d + Math.max(r.d, it.d) <= depth);
      if (row) {
        row.idx.push(it.i);
        row.w += gap + it.w;
        row.d = Math.max(row.d, it.d);
        placed = true;
        break;
      }
      const extra = s.rows.length ? gap + it.d : it.d;
      if (it.w <= width && used(s) + extra <= depth) {
        s.rows.push({ idx: [it.i], w: it.w, d: it.d });
        placed = true;
        break;
      }
      // Pusta płyta przyjmuje też obiekt większy od stołu (i tak się nie zmieści nigdzie).
      if (!s.rows.length && big) {
        s.rows.push({ idx: [it.i], w: it.w, d: it.d });
        s.full = true;
        placed = true;
        break;
      }
    }
    if (!placed) sheets.push({ plate: fresh++, rows: [{ idx: [it.i], w: it.w, d: it.d }], full: big });
  }
  const out: Spot[] = items.map(() => ({ plate: plates[0] ?? next, x: 0, y: 0 }));
  for (const s of sheets) {
    let y = (rect[1] + rect[3]) / 2 + used(s) / 2;
    for (const r of s.rows) {
      let x = (rect[0] + rect[2]) / 2 - r.w / 2;
      for (const i of r.idx) {
        out[i] = { plate: s.plate, x: x + items[i].w / 2, y: y - r.d / 2 };
        x += items[i].w + gap;
      }
      y -= r.d + gap;
    }
  }
  return out;
}

/**
 * Nazwa pliku płyty: `nazwa_plate_N.<rozszerzenie>` (N od 1). Rozszerzenie z `path`
 * (`.gcode`, `.gcode.3mf`, `.3mf`, `.bgcode`) zostaje; bez rozszerzenia – `.ext`.
 */
/**
 * Nazwa pliku z szablonu `filename_format` bez rozszerzenia G-code (`.gcode`, `.bgcode`,
 * `.gcode.3mf`) – format zapisu dobiera okno eksportu; inne rozszerzenie zostaje w nazwie.
 */
export function stripGcodeExt(name: string): string {
  return name.replace(/\.(gcode\.3mf|bgcode|gcode)$/i, "");
}

/**
 * Nazwa (bez rozszerzenia) z szablonu `filename_format` dla płyty `plate`: przy kilku płytach
 * dopisuje `_plate_N`, gdy szablon nie używa numeru ani nazwy płyty (inaczej płyty dostałyby tę
 * samą nazwę). Pusta, gdy nazwy z szablonu nie ma.
 */
export function templatePlateName(fileName: string | null | undefined, format: string, plate: number, plates: number): string {
  const base = stripGcodeExt(fileName ?? "");
  if (!base) return "";
  return plates > 1 && !/plate_(number|name)/.test(format) ? `${base}_plate_${plate + 1}` : base;
}

export function plateFileName(path: string, plate: number, ext = "gcode"): string {
  const m = /^(.*?)(\.gcode\.3mf|\.3mf|\.bgcode|\.gcode)?$/i.exec(path)!;
  return `${m[1]}_plate_${plate + 1}${m[2] ?? `.${ext}`}`;
}

/**
 * Obszar do rozkładania obiektów: prostokątny stół albo kwadrat wpisany w okrągły stół
 * (obiekty ułożone rzędami w prostokącie obrysu wychodziłyby w narożnikach poza okrąg).
 */
export function packArea(rect: Rect, circle: boolean): Rect {
  if (!circle) return rect;
  const cx = (rect[0] + rect[2]) / 2, cy = (rect[1] + rect[3]) / 2;
  const h = Math.min(rect[2] - rect[0], rect[3] - rect[1]) / 2 / Math.SQRT2;
  return [cx - h, cy - h, cx + h, cy + h];
}

/** Czy projekt ma tylko jedną pustą płytę bez nazwy i blokady (płyty z importu mogą ją zastąpić). */
export function isBlankProject(plates: PlateInfo[], objectCount: number): boolean {
  return plates.length === 1 && !plates[0].name && !plates[0].locked && objectCount === 0;
}

/**
 * Płyty projektu po imporcie płyt z pliku Orca / Bambu Studio: pusty projekt (`isBlankProject`)
 * przejmuje płyty z pliku, inaczej są dopisywane na końcu – najwyżej do `MAX_PLATES`.
 * `base` – numer pierwszej płyty z pliku w projekcie, `dropped` – ile płyt się nie zmieściło
 * (ich obiekty trafiają na ostatnią płytę, `plateOfImported`).
 */
export function mergeImportedPlates(
  current: PlateInfo[],
  blank: boolean,
  incoming: PlateInfo[],
): { plates: PlateInfo[]; base: number; dropped: number } {
  const base = blank ? 0 : current.length;
  const all = blank ? incoming : [...current, ...incoming];
  const plates = all.slice(0, MAX_PLATES);
  return { plates, base, dropped: all.length - plates.length };
}

/** Płyta projektu dla obiektu z płyty `filePlate` importowanego pliku (nadmiar – ostatnia płyta). */
export function plateOfImported(base: number, filePlate: number, count: number): { plate: number; overflow: boolean } {
  const want = base + Math.max(0, filePlate);
  return want < count ? { plate: want, overflow: false } : { plate: count - 1, overflow: true };
}
