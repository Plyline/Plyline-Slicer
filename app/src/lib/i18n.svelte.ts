// SPDX-License-Identifier: AGPL-3.0-or-later
// Tłumaczenia interfejsu. Kluczem jest tekst angielski, np. „New” → „Nowy” po polsku.
// Pliki języków: `lang/<kod>.json` w repozytorium (wbudowane en i pl) oraz dodatkowe pliki
// w folderze `lang` danych aplikacji albo obok programu (wczytywane przy starcie).
// Nagłówek pliku: "en": "<kod języka>", "name": "<nazwa języka>"; wzór – `lang/example.json`.

import en from "../../../lang/en.json";
import pl from "../../../lang/pl.json";

export type Dict = Record<string, string>;

export interface Language {
  code: string;
  name: string;
  dict: Dict;
  /** Plik dodatkowego języka (dla wbudowanych brak). */
  path?: string;
}

const STORAGE = "slicer.lang";

function fromDict(d: Dict, path?: string): Language | null {
  const code = typeof d.en === "string" ? d.en.trim() : "";
  const name = typeof d.name === "string" ? d.name.trim() : "";
  if (!code || !name) return null;
  return { code, name, dict: d, path };
}

const builtin = [fromDict(en as Dict), fromDict(pl as Dict)].filter((l): l is Language => !!l);

function initial(): string {
  try {
    const saved = localStorage.getItem(STORAGE);
    if (saved) return saved;
  } catch {
    /* brak localStorage */
  }
  const nav = typeof navigator !== "undefined" ? navigator.language.toLowerCase() : "en";
  return nav.startsWith("pl") ? "pl" : "en";
}

export const i18n = $state({ code: initial(), languages: builtin as Language[] });

const current = () => i18n.languages.find((l) => l.code === i18n.code) ?? builtin[0];

/** Tłumaczenie tekstu angielskiego; `{nazwa}` w tekście zastępowane wartościami `params`. */
export function t(key: string, params?: Record<string, string | number>): string {
  const lang = current();
  let s = lang.dict[key];
  if (typeof s !== "string" || s === "") s = key;
  if (params) s = s.replace(/\{(\w+)\}/g, (m, k) => (k in params ? String(params[k]) : m));
  return s;
}

export function setLanguage(code: string) {
  i18n.code = code;
  try {
    localStorage.setItem(STORAGE, code);
  } catch {
    /* brak localStorage */
  }
  if (typeof document !== "undefined") document.documentElement.lang = code;
}

/** Dodatkowe języki z plików (kod już wbudowany – plik zastępuje słownik wbudowany). */
export function addLanguages(dicts: { path: string; content: Dict }[]): string[] {
  const errors: string[] = [];
  const list = [...builtin];
  for (const { path, content } of dicts) {
    const l = fromDict(content, path);
    if (!l) {
      errors.push(t("Language file {path} has no \"en\" (language code) or \"name\" header", { path }));
      continue;
    }
    const i = list.findIndex((x) => x.code === l.code);
    // Plik użytkownika uzupełnia wbudowany słownik (np. poprawki tłumaczeń).
    if (i >= 0) list[i] = { ...list[i], dict: { ...list[i].dict, ...l.dict }, path };
    else list.push(l);
  }
  i18n.languages = list;
  return errors;
}

/** Kod języka do etykiet ze schematu ustawień (en/pl); inne języki tłumaczą etykietę angielską. */
export function label(l: { en: string; pl: string }): string {
  if (i18n.code === "pl") return l.pl;
  if (i18n.code === "en") return l.en;
  return t(l.en);
}

const ORDER: Intl.LDMLPluralRule[] = ["zero", "one", "two", "few", "many", "other"];

/**
 * Tekst z liczbą i formami liczby mnogiej rozdzielonymi „|”, w kolejności kategorii CLDR języka
 * (zero, one, two, few, many, other – tylko te, które język ma). Angielski: "{n} copy|{n} copies",
 * polski: "{n} kopia|{n} kopie|{n} kopii|{n} kopii" (one|few|many|other). Brak formy → ostatnia.
 */
export function tn(n: number, key: string, params?: Record<string, string | number>): string {
  const forms = t(key, { n, ...params }).split("|");
  let cats: Intl.LDMLPluralRule[] = ["one", "other"];
  let cat: Intl.LDMLPluralRule = n === 1 ? "one" : "other";
  try {
    const rules = new Intl.PluralRules(i18n.code);
    cats = ORDER.filter((c) => rules.resolvedOptions().pluralCategories.includes(c));
    cat = rules.select(n);
  } catch {
    /* nieznany kod języka */
  }
  const i = cats.indexOf(cat);
  return forms[Math.min(i < 0 ? forms.length - 1 : i, forms.length - 1)];
}
