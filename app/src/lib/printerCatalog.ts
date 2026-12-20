// SPDX-License-Identifier: AGPL-3.0-or-later
// Wybór drukarek z katalogu producentów (ponad tysiąc presetów): wyszukiwanie po producencie,
// modelu i dyszy, liczniki, ograniczenie liczby kart na ekranie oraz „Moje drukarki”.
// Bez importów wartości – testowane bezpośrednio w Node.
import type { CatalogModel, CatalogNozzle, CatalogVendor } from "./api";

/** Wartość pozycji „Dodaj drukarkę…” w liście drukarek okna głównego. */
export const ADD_PRINTER = "__add_printer__";

/** Rozmiar dyszy w zapytaniu: „0.4”, „.6”, „1.0” (bez samych liczb całkowitych jak „4”). */
const NOZZLE = /^\d?\.\d+$/;
const INTEGER = /^\d+$/;

/** Klucz producenta (listy, wybór): `v:<nazwa>`, a bez producenta – pusty napis. */
export function vendorKey(v: CatalogVendor): string {
  return v.name === null ? "" : `v:${v.name}`;
}

/** Słowa zapytania (małe litery); „0,6”/„0.6mm” → „0.6”, samo „mm” pomijane. */
export function queryWords(query: string): string[] {
  return query
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter((w) => w && w !== "mm")
    .map((w) => {
      const n = w.replace(",", ".").replace(/mm$/, "");
      return NOZZLE.test(n) || INTEGER.test(n) ? n : w;
    });
}

/** Słowo pasuje do dyszy: rozmiar („0.6”) – ta średnica; liczba całkowita – nigdy; inne
 *  słowo – nazwa presetu (np. „hf”). */
function nozzleMatches(n: CatalogNozzle, word: string): boolean {
  if (NOZZLE.test(word)) return n.nozzle === Number(word);
  if (INTEGER.test(word)) return false;
  return n.name.toLowerCase().includes(word);
}

/**
 * Producenci i modele pasujące do zapytania. Każde słowo musi pasować do producenta lub modelu
 * albo do dyszy (średnica „0.6” lub nazwa presetu) – wtedy zostają tylko pasujące dysze.
 * Np. „k1 max 0.6” → model K1 Max z samą dyszą 0.6. Puste zapytanie – katalog bez zmian.
 */
export function searchCatalog(vendors: CatalogVendor[], query: string): CatalogVendor[] {
  const words = queryWords(query);
  if (!words.length) return vendors;
  const out: CatalogVendor[] = [];
  for (const v of vendors) {
    const models: CatalogModel[] = [];
    for (const m of v.models) {
      const text = `${v.name ?? ""} ${m.model}`.toLowerCase();
      let nozzles = m.nozzles;
      for (const w of words) {
        if (text.includes(w)) continue;
        nozzles = nozzles.filter((n) => nozzleMatches(n, w));
        if (!nozzles.length) break;
      }
      if (nozzles.length) models.push(nozzles === m.nozzles ? m : { ...m, nozzles });
    }
    if (models.length) out.push({ name: v.name, models });
  }
  return out;
}

/** Liczba modeli. */
export function modelCount(vendors: CatalogVendor[]): number {
  return vendors.reduce((s, v) => s + v.models.length, 0);
}

/** Liczba wybranych drukarek (presetów) u producenta. */
export function chosenCount(vendor: CatalogVendor, chosen: ReadonlySet<string>): number {
  let n = 0;
  for (const m of vendor.models) for (const z of m.nozzles) if (chosen.has(z.printer)) n++;
  return n;
}

/** Tylko modele z wybraną dyszą (ze wszystkimi dyszami – można dobrać kolejne). */
export function chosenOnly(vendors: CatalogVendor[], chosen: ReadonlySet<string>): CatalogVendor[] {
  return vendors
    .map((v) => ({ name: v.name, models: v.models.filter((m) => m.nozzles.some((n) => chosen.has(n.printer))) }))
    .filter((v) => v.models.length > 0);
}

/** Najwyżej `limit` modeli do pokazania (reszta po „Pokaż więcej”) i liczba ukrytych. */
export function limitModels(vendors: CatalogVendor[], limit: number): { vendors: CatalogVendor[]; hidden: number } {
  const out: CatalogVendor[] = [];
  let left = Math.max(0, limit);
  let hidden = 0;
  for (const v of vendors) {
    if (left <= 0) {
      hidden += v.models.length;
      continue;
    }
    const models = v.models.slice(0, left);
    hidden += v.models.length - models.length;
    left -= models.length;
    out.push(models.length === v.models.length ? v : { name: v.name, models });
  }
  return { vendors: out, hidden };
}

/** Klucz producenta drukarki (presetu) albo `null`. */
export function vendorOf(vendors: CatalogVendor[], printer: string): string | null {
  for (const v of vendors) for (const m of v.models) if (m.nozzles.some((n) => n.printer === printer)) return vendorKey(v);
  return null;
}

/** Producent (klucz) pokazany na start: pierwszej wybranej drukarki, potem bieżącej, potem pierwszy. */
export function initialVendor(vendors: CatalogVendor[], chosen: string[], current: string): string | null {
  for (const id of [...chosen, current]) {
    const v = id ? vendorOf(vendors, id) : null;
    if (v !== null) return v;
  }
  return vendors[0] ? vendorKey(vendors[0]) : null;
}

/** Napis na przycisku dyszy: średnica, a gdy model ma kilka presetów tej samej średnicy –
 *  nazwa presetu bez nazwy modelu (np. „HF 0.4 nozzle”). */
export function nozzleLabel(model: CatalogModel, n: CatalogNozzle): string {
  const twin = model.nozzles.some((o) => o !== n && o.nozzle === n.nozzle);
  if (!twin) return `${n.nozzle} mm`;
  const rest = n.name.startsWith(model.model) ? n.name.slice(model.model.length).trim() : n.name;
  return rest || n.name;
}

/** Dodaje albo usuwa identyfikator. */
export function toggleId(list: string[], id: string): string[] {
  return list.includes(id) ? list.filter((x) => x !== id) : [...list, id];
}

interface PresetLike {
  id: string;
  kind: string;
  origin: string;
}

/** Tylko identyfikatory istniejących presetów drukarek (kolejność zachowana). */
export function existingPrinters(ids: string[], presets: PresetLike[]): string[] {
  const printers = new Set(presets.filter((p) => p.kind === "printer").map((p) => p.id));
  return ids.filter((id) => printers.has(id));
}

/**
 * „Moje drukarki” w oknie głównym i menedżerze presetów: drukarki wybrane w kreatorze
 * (istniejące), drukarki użytkownika (własne i zaimportowane) i bieżąca, gdy jej nie ma
 * na liście – nigdy cała biblioteka producentów.
 */
export function myPrinterIds(setup: string[], presets: PresetLike[], current: string): string[] {
  const printers = new Map(presets.filter((p) => p.kind === "printer").map((p) => [p.id, p]));
  const out = new Set(setup.filter((id) => printers.has(id)));
  for (const p of printers.values()) if (p.origin === "user") out.add(p.id);
  if (current && printers.has(current)) out.add(current);
  return [...out];
}

/** Pakiety producentów do pobrania dla wybranych drukarek (modele z katalogu wydania). */
export function downloadsFor(vendors: CatalogVendor[], chosen: Iterable<string>): string[] {
  const set = new Set(chosen);
  const out = new Set<string>();
  for (const v of vendors)
    for (const m of v.models) if (m.download && m.nozzles.some((n) => set.has(n.printer))) out.add(m.download);
  return [...out].sort();
}

/** Presety drukarek z pakietów `packages` (do pobrania) – np. do odznaczenia, gdy pobranie się
 *  nie udało. */
export function printersOfPackages(vendors: CatalogVendor[], packages: Iterable<string>): string[] {
  const set = new Set(packages);
  return vendors.flatMap((v) => v.models.filter((m) => m.download && set.has(m.download)).flatMap((m) => m.nozzles.map((n) => n.printer)));
}
