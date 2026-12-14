// SPDX-License-Identifier: AGPL-3.0-or-later
// Synchronizacja plików języków z kodem interfejsu.
//  node scripts/lang-sync.mjs          – uzupełnia lang/en.json i lang/example.json, raportuje braki
//  node scripts/lang-sync.mjs --check  – tylko sprawdza (kod wyjścia 1 przy brakach)
// Klucze: pierwszy argument wywołań t("…") w app/src oraz tr!("…") w Ruście (tekst angielski).
// example.json zawiera dodatkowo etykiety ustawień ze schematu (dla innych języków niż en/pl).
import { readFileSync, writeFileSync, readdirSync, statSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const src = join(root, "app", "src");
const langDir = join(root, "lang");
const check = process.argv.includes("--check");

function walk(dir, out = []) {
  for (const n of readdirSync(dir)) {
    const p = join(dir, n);
    if (statSync(p).isDirectory()) walk(p, out);
    else if (/\.(svelte|ts)$/.test(n)) out.push(p);
  }
  return out;
}

const unescape = (s) => JSON.parse(`"${s.replace(/\\'/g, "'").replace(/\\`/g, "`")}"`);
const keys = new Set();
const re = /(?<![\w.$])tn?\((?:[^,()"']*,\s*)?\s*(?:"((?:[^"\\\n]|\\.)*)"|'((?:[^'\\\n]|\\.)*)')/g;
for (const f of walk(src)) {
  const text = readFileSync(f, "utf8");
  for (const m of text.matchAll(re)) keys.add(unescape(m[1] ?? m[2]));
}
// Komunikaty backendu: tr!("…") / trn!(n, "…") w Ruście (bez modułów testów).
function walkRs(dir, out = []) {
  for (const n of readdirSync(dir)) {
    const p = join(dir, n);
    if (n === "target" || n === "node_modules") continue;
    if (statSync(p).isDirectory()) walkRs(p, out);
    else if (n.endsWith(".rs")) out.push(p);
  }
  return out;
}
// Pierwszy argument trn! (liczba) może zawierać wywołania, np. `lib.len()`.
const reRs = /(?<![\w.$])trn?!\(\s*(?:(?:[^,()"]|\([^()"]*\))*,\s*)?"((?:[^"\\]|\\[\s\S])*)"/g;
const unescapeRs = (s) => JSON.parse(`"${s.replace(/\\\r?\n\s*/g, "").replace(/\r?\n/g, "\\n").replace(/\\'/g, "'")}"`);
for (const dir of [join(root, "crates"), join(root, "app", "src-tauri", "src")]) {
  for (const f of walkRs(dir)) {
    if (f.includes(join("crates", "i18n"))) continue;
    let text = readFileSync(f, "utf8");
    const test = text.indexOf("#[cfg(test)]");
    if (test >= 0) text = text.slice(0, test);
    for (const m of text.matchAll(reRs)) keys.add(unescapeRs(m[1]));
  }
}
keys.delete("en");
keys.delete("name");
const ui = [...keys].sort((a, b) => a.localeCompare(b, "en"));

const schema = JSON.parse(readFileSync(join(root, "crates", "config", "schema", "settings.json"), "utf8"));
const defs = Array.isArray(schema) ? schema : (schema.settings ?? []);
const labels = [...new Set(defs.map((d) => d.label?.en).filter(Boolean))].filter((l) => !keys.has(l)).sort();

const read = (n) => JSON.parse(readFileSync(join(langDir, n), "utf8").replace(/^\uFEFF/, ""));
const dump = (o) => JSON.stringify(o, null, 2) + "\n";

const en = { en: "en", name: "English" };
for (const k of ui) en[k] = read("en.json")[k] || k;
const example = { en: "en", name: "English" };
for (const k of [...ui, ...labels]) example[k] = k;

const pl = read("pl.json");
const missing = ui.filter((k) => typeof pl[k] !== "string" || pl[k] === "");
const unused = Object.keys(pl).filter((k) => k !== "en" && k !== "name" && !keys.has(k));

let bad = false;
for (const [name, content] of [["en.json", en], ["example.json", example]]) {
  const now = readFileSync(join(langDir, name), "utf8");
  if (now !== dump(content)) {
    if (check) {
      console.error(`lang/${name} nieaktualny – uruchom npm run lang`);
      bad = true;
    } else writeFileSync(join(langDir, name), dump(content));
  }
}
if (!check && unused.length) {
  for (const k of unused) delete pl[k];
  writeFileSync(join(langDir, "pl.json"), dump(pl));
}
console.log(`kluczy interfejsu: ${ui.length}, etykiet ustawień: ${labels.length}`);
if (missing.length) {
  console.error(`brak tłumaczenia w pl.json (${missing.length}):\n  ` + missing.join("\n  "));
  bad = true;
}
if (unused.length) console.log(`${check ? "nieużywane" : "usunięto nieużywane"} w pl.json: ${unused.length}`);
if (check && bad) process.exit(1);
