# Translations

[← README](../README.md)

The interface ships in **English** and **Polish**. By default the language is chosen
**automatically**: the first of the system's preferred languages that is available (exact code
first, e.g. `de-AT`, then the base language, `de`), otherwise English. The language list in the
header offers *Automatic (…)* and every available language; the choice is remembered. Messages from
the engine, the printers and the farm (slicing warnings, errors, calibration instructions…) follow
the interface language as well.

## How translations work

Every text is keyed by its **English original**. In code, interface texts are written as
`t("English text")` (Svelte/TypeScript) and backend messages as `tr!("English text")` (Rust,
`crates/i18n`); a language file maps each English text to its translation:

```json
{
  "en": "de",
  "name": "Deutsch",
  "Slice plate": "Platte slicen",
  "Saved {path}": "Gespeichert: {path}",
  "{n} layer|{n} layers": "{n} Schicht|{n} Schichten"
}
```

- The header entries are required: `"en"` holds the **language code** (BCP 47, e.g. `de`, `pt-BR`)
  and `"name"` the language name as shown in the list.
- `{name}` placeholders are filled in by the program – keep them unchanged.
- Plural forms are separated by `|` in the order of the language's CLDR plural categories
  (`zero`, `one`, `two`, `few`, `many`, `other` – only those the language has). English uses
  `one|other`, Polish `one|few|many|other`. A missing form falls back to the last one.
- A missing or empty translation falls back to the English text.
- Help topics and setting descriptions are translated the same way; keep `**bold**`, `` `code` ``,
  `[[setting_key]]` and `[[#topic]]` links as they are.
- Setting labels come from the schema (`crates/config/schema/settings.json`, which has `en` and `pl`
  labels); for other languages they are translated through the language file like any other text.

## Adding a language

1. Copy [`lang/example.json`](../lang/example.json). It contains every interface text, backend
   message and setting label, with the English text as the value.
2. Set `"en"` to the language code and `"name"` to the language name.
3. Translate the values (leave the keys untouched). Untranslated entries can stay in English.
4. Put the file into the `lang` folder of the app data directory –
   `%APPDATA%\dev.plyline.app\lang` on Windows, `~/.local/share/dev.plyline.app/lang` on Linux – or
   into a `lang` folder next to the program. The app writes an up-to-date `example.json` into the
   data folder at every start (it is not loaded as a language).
5. Restart the app; the language appears in the list.

A file whose code matches a built-in language (`en`, `pl`) is merged into the built-in dictionary,
which is a convenient way to fix individual translations. Files without the `"en"`/`"name"` header
are reported as errors.

`plyline-cli --lang <code>` loads `lang/<code>.json` from the current directory or from a `lang`
folder next to the CLI.

> Backend messages (Rust) know the plural rules of English and Polish; other languages use
> `one|other` there. The interface uses the full CLDR rules of the browser engine for every language.

## Contributing a translation to the repository

Built-in languages live in [`lang/`](../lang). After changing texts in the code, run in `app/`:

```sh
npm run lang         # collects t()/tn() and tr!/trn! keys, updates lang/en.json and lang/example.json, lists missing pl.json entries
npm run lang:check   # check only (exit code 1 if something is missing) – suitable for CI
```

To ship a new language as built-in, add the file to `lang/` and import it next to `en.json` and
`pl.json` in `app/src/lib/i18n.svelte.ts`.
