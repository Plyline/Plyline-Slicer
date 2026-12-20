// SPDX-License-Identifier: AGPL-3.0-or-later
// Sekcja „Producenci” menedżera presetów: wyszukiwanie, zaznaczanie, co zostanie zapisane
// i które wyłączane pakiety zostaną mimo to wczytane (używane presety).
// Bez importów wartości – testowane bezpośrednio w Node.
import type { VendorPackage } from "./api";

/** Producenci pasujący do zapytania (każde słowo w nazwie albo identyfikatorze). */
export function searchVendors(list: VendorPackage[], query: string): VendorPackage[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return list;
  return list.filter((v) => {
    const text = `${v.name} ${v.id}`.toLowerCase();
    return words.every((w) => text.includes(w));
  });
}

/** Zaznaczeni na start: włączeni producenci (zawsze włączony też). */
export function initialChecked(list: VendorPackage[]): string[] {
  return list.filter((v) => v.enabled || v.always).map((v) => v.id);
}

/** Wybór do zapisania: `null`, gdy zaznaczeni są wszyscy (także producenci dodani później),
 *  inaczej identyfikatory zaznaczonych (bez zawsze włączonych). */
export function selectionPayload(list: VendorPackage[], checked: Iterable<string>): string[] | null {
  const set = new Set(checked);
  const choosable = list.filter((v) => !v.always);
  if (choosable.every((v) => set.has(v.id))) return null;
  return choosable.filter((v) => set.has(v.id)).map((v) => v.id);
}

/** Czy zaznaczenie różni się od zapisanego wyboru (`all` – brak wyboru, wszyscy). */
export function selectionChanged(list: VendorPackage[], all: boolean, checked: Iterable<string>): boolean {
  const next = selectionPayload(list, checked);
  if (next === null) return !all;
  if (all) return true;
  const now = list.filter((v) => v.enabled && !v.always).map((v) => v.id);
  return now.length !== next.length || now.some((id) => !next.includes(id));
}

/** Odznaczeni producenci, których pakiety zostaną wczytane mimo to (z presetami, które ich
 *  potrzebują). */
export function keptAnyway(list: VendorPackage[], checked: Iterable<string>): { vendor: VendorPackage; presets: string[] }[] {
  const set = new Set(checked);
  return list
    .filter((v) => !v.always && !set.has(v.id))
    .map((v) => ({ vendor: v, presets: [...new Set([...v.used_by, ...v.needed_by])] }))
    .filter((k) => k.presets.length > 0);
}

/** Zaznacza (`on`) albo odznacza wszystkich z listy `shown` (np. wyniki wyszukiwania). */
export function toggleAll(checked: string[], shown: VendorPackage[], on: boolean): string[] {
  const ids = shown.filter((v) => !v.always).map((v) => v.id);
  if (on) return [...new Set([...checked, ...ids])];
  return checked.filter((id) => !ids.includes(id));
}

/** Liczba drukarek i rozmiar zaznaczonych pakietów. */
export function checkedTotals(list: VendorPackage[], checked: Iterable<string>): { vendors: number; printers: number; size: number } {
  const set = new Set(checked);
  const on = list.filter((v) => v.always || set.has(v.id));
  return { vendors: on.length, printers: on.reduce((s, v) => s + v.printers, 0), size: on.reduce((s, v) => s + v.size, 0) };
}

/** Rozmiar w kB / MB (jedno miejsce po przecinku dla MB). */
export function formatSize(bytes: number): string {
  if (bytes < 1000 * 1000) return `${Math.max(1, Math.round(bytes / 1000))} kB`;
  return `${(bytes / 1000 / 1000).toFixed(1)} MB`;
}
