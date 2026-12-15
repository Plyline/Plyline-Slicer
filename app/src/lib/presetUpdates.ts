// SPDX-License-Identifier: AGPL-3.0-or-later
// Pomocnicze funkcje zgody na aktualizacje presetów producentów: wskazanie pakietu (id, wersja,
// SHA-256), podsumowanie różnic i kolejność kluczy (najpierw te, które wymagają uwagi).
// Bez importów wartości – testowane bezpośrednio w Node.
import type { PresetDiffEntry, PresetKeyChange, PresetKeyCategory, PresetPackageDiff, PresetUpdate, PresetUpdateRef } from "./api";

/** Wskazanie pakietu przekazywane do instalacji (wiąże zgodę z konkretnym archiwum). */
export function updateRef(u: PresetUpdate): PresetUpdateRef {
  return { id: u.id, version: u.version, sha256: u.sha256 };
}

const ORDER: Record<PresetKeyCategory, number> = { script: 0, gcode: 1, machine_limits: 2, temperature: 3 };

/** Klucze: najpierw skrypty, G-code, limity maszyny, temperatury, potem reszta alfabetycznie. */
export function sortKeys(keys: PresetKeyChange[]): PresetKeyChange[] {
  const rank = (k: PresetKeyChange) => (k.category ? ORDER[k.category] : 9);
  return [...keys].sort((a, b) => rank(a) - rank(b) || a.key.localeCompare(b.key));
}

export interface DiffSummary {
  added: number;
  removed: number;
  changed: number;
  affected: number;
  /** Zmienione klucze z kategorią (G-code, skrypt, temperatura, limity). */
  flagged: number;
  /** Zmiany skryptów przetwarzania końcowego. */
  scripts: number;
  /** Polecenia firmware (bez powtórzeń), np. `M500`. */
  firmware: string[];
}

export function diffSummary(d: PresetPackageDiff): DiffSummary {
  const all: PresetDiffEntry[] = [...d.added, ...d.changed, ...d.affected];
  const keys = all.flatMap((p) => p.keys);
  return {
    added: d.added.length,
    removed: d.removed.length,
    changed: d.changed.length,
    affected: d.affected.length,
    flagged: keys.filter((k) => k.category).length,
    scripts: keys.filter((k) => k.category === "script").length,
    firmware: [...new Set(d.firmware.map((f) => f.code))].sort(),
  };
}

/** Źródło przez niezaszyfrowane `http://` (ostrzeżenie w ustawieniach). */
export function isInsecureSource(url: string | null | undefined): boolean {
  return /^\s*http:\/\//i.test(url ?? "");
}
