// SPDX-License-Identifier: AGPL-3.0-or-later
// Bezpieczne pokazanie tekstu skryptów w oknie potwierdzenia: znaki niewidoczne i sterujące
// (np. odwracanie kierunku tekstu) jako widoczne kody, długie ciągi spacji skrócone, długie
// wiersze przycięte. Bez importów – testowane bezpośrednio w Node.

/** Najdłuższy pokazywany wiersz (znaki). */
export const MAX_LINE = 200;
/** Najwięcej wierszy, które da się zatwierdzić w oknie. */
export const MAX_LINES = 20;

/** Znaki, których backend nie pozwala zatwierdzić: sterujące (poza tabulatorem), formatujące
 *  Unicode (kierunek tekstu, zerowa szerokość, BOM…), separatory wierszy/akapitów, selektory
 *  wariantów i znaczniki. */
const HIDDEN =
  /[\p{Cc}\p{Cf}\u2028\u2029\u{34F}\u{115F}\u{1160}\u{17B4}\u{17B5}\u{180B}-\u{180F}\u{3164}\u{FE00}-\u{FE0F}\u{FFA0}\u{E0000}-\u{E0FFF}]/u;
/** Wszystko, co nie jest zwykłym widocznym znakiem ani zwykłą spacją. */
const NON_PRINTING = /[\p{C}\p{Z}\u{34F}\u{115F}\u{1160}\u{17B4}\u{17B5}\u{180B}-\u{180F}\u{3164}\u{FE00}-\u{FE0F}\u{FFA0}]/u;

function escapeChar(c: string): string {
  if (c === " ") return c;
  if (c === "\t") return "\\t";
  if (NON_PRINTING.test(c)) return `\\u{${c.codePointAt(0)!.toString(16).toUpperCase()}}`;
  return c;
}

/** Kody (U+XXXX) znaków, których nie da się zatwierdzić; pusta lista – tekst w porządku. */
export function hiddenChars(text: string): string[] {
  const found: string[] = [];
  for (const line of text.split(/\r?\n/)) {
    for (const c of line) {
      if (c !== "\t" && HIDDEN.test(c)) {
        const code = `U+${c.codePointAt(0)!.toString(16).toUpperCase().padStart(4, "0")}`;
        if (!found.includes(code)) found.push(code);
      }
    }
  }
  return found;
}

/** Jeden wiersz do pokazania: kody zamiast znaków niewidocznych, ciągi > 3 spacji jako `␣×N`,
 *  najwyżej `MAX_LINE` znaków (reszta jako „… (+N chars)”). */
export function displayLine(line: string): string {
  const chars = Array.from(line);
  let out = "";
  let shown = 0;
  let i = 0;
  while (i < chars.length && shown < MAX_LINE) {
    if (chars[i] === " ") {
      let j = i;
      while (j < chars.length && chars[j] === " ") j++;
      const n = j - i;
      out += n > 3 ? `␣×${n}` : " ".repeat(n);
      shown += n;
      i = j;
      continue;
    }
    out += escapeChar(chars[i]);
    shown++;
    i++;
  }
  if (i < chars.length) out += `… (+${chars.length - i} chars)`;
  return out;
}

export interface ScriptDisplay {
  /** Tekst do pokazania (wiersze po `displayLine`). */
  text: string;
  /** Liczba wierszy (poleceń). */
  lines: number;
  /** Za dużo wierszy, by zatwierdzić je w oknie. */
  tooLong: boolean;
  /** Znaki niewidoczne/sterujące (U+XXXX) – takich skryptów nie da się zatwierdzić. */
  hidden: string[];
}

/** Przygotowuje tekst skryptów (wiersze rozdzielone `\n`) do okna potwierdzenia. */
export function scriptForDisplay(script: string): ScriptDisplay {
  const lines = script.split("\n").map((l) => l.replace(/\r$/, ""));
  return {
    text: lines.slice(0, MAX_LINES).map(displayLine).join("\n"),
    lines: lines.length,
    tooLong: lines.length > MAX_LINES,
    hidden: hiddenChars(script),
  };
}
