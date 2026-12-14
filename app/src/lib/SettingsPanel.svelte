<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Edytor ustawień jednego typu presetu, generowany ze schematu.
     Przy każdej wartości widać, z której warstwy i którego presetu pochodzi. -->
<script lang="ts">
  import { label, t } from "./i18n.svelte";
  import type { Changes, Diagnostic, Entry, Layer, Level, PresetType, Resolved, SettingDef } from "./api";
  import { first } from "./api";
  import { CATEGORY, SETTING_HELP } from "./help";

  interface Props {
    owner: PresetType;
    schema: SettingDef[];
    entries: Record<string, Entry>;
    diagnostics: Diagnostic[];
    changes: Changes;
    presetNames: Record<string, string>;
    onchange: (key: string, value: unknown) => void;
    onreset: (key: string) => void;
    /** Pokaż tylko te kategorie (np. zakładka „Prędkość”). Wyszukiwanie przeszukuje wszystkie. */
    categories?: string[];
    /** Otwiera pomoc (F1) na opisie ustawienia. */
    onhelp?: (key: string) => void;
  }
  let { owner, schema, entries, diagnostics, changes, presetNames, onchange, onreset, categories, onhelp }: Props =
    $props();

  /** Pierwsze zdanie opisu – podpowiedź po najechaniu. */
  function tip(key: string): string {
    const h = SETTING_HELP[key];
    if (!h) return key;
    const plain = h.replace(/\[\[#?([\w-]+)\]\]/g, "$1").replace(/[*`]/g, "");
    const first = plain.match(/^.*?[.!?](\s|$)/)?.[0] ?? plain;
    return `${first.trim()}\n\n${key} · ${t("F1 – full description")}`;
  }

  const LEVELS: Level[] = ["simple", "advanced", "expert"];

  let level = $state<Level>("advanced");
  let query = $state("");

  const groups = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const maxLevel = LEVELS.indexOf(level);
    const out = new Map<string, SettingDef[]>();
    for (const def of schema) {
      if (def.owner !== owner) continue;
      if (!q && categories && !categories.includes(def.category)) continue;
      if (q) {
        if (!`${label(def.label)} ${label(def.label)} ${def.label.en} ${def.key}`.toLowerCase().includes(q)) continue;
      } else if (LEVELS.indexOf(def.level) > maxLevel) continue;
      const list = out.get(def.category) ?? [];
      list.push(def);
      out.set(def.category, list);
    }
    return [...out.entries()];
  });

  const issues = $derived.by(() => {
    const m = new Map<string, Diagnostic>();
    for (const d of diagnostics) if (d.key && !m.has(d.key)) m.set(d.key, d);
    return m;
  });

  function layerName(l: Layer): string {
    switch (l.kind) {
      case "default": return t("default");
      case "printer": return t("printer");
      case "filament": return t("filament");
      case "filament_override": return t("filament ⟶ override");
      case "process": return t("process");
      case "user": return t("unsaved");
    }
  }

  function sourceTitle(r: Resolved): string {
    const preset = r.source.preset ? `: ${presetNames[r.source.preset] ?? r.source.preset}` : "";
    const formula = r.formula ? `\n${t("formula")}: =${r.formula}` : "";
    return `${layerName(r.source.layer)}${preset}${formula}`;
  }

  function display(v: unknown): string {
    if (typeof v === "number") return String(Math.round(v * 1e6) / 1e6);
    return String(v ?? "");
  }

  function commitNumber(def: SettingDef, raw: string) {
    const s = raw.trim();
    if (s.startsWith("=")) return onchange(def.key, s);
    const n = Number(s.replace(",", "."));
    if (s === "" || Number.isNaN(n)) return;
    onchange(def.key, def.type === "int" ? Math.round(n) : n);
  }
</script>

<div class="toolbar">
  <input class="search" type="search" placeholder={t("Search settings…")} bind:value={query} />
  <select bind:value={level} title={t("Detail level")} disabled={query.trim() !== ""}>
    <option value="simple">{t("Simple")}</option>
    <option value="advanced">{t("Advanced")}</option>
    <option value="expert">{t("Expert")}</option>
  </select>
</div>

<div class="groups">
  {#each groups as [category, defs] (category)}
    <section>
      <h3>{CATEGORY[category] ?? category}</h3>
      {#each defs as def (def.key)}
        {@const r = first(entries[def.key])}
        {@const changed = def.key in changes}
        {@const issue = issues.get(def.key)}
        {#if r}
          <div class="row" class:changed class:multiline={def.type === "gcode"} data-key={def.key}>
            <label for={`s-${def.key}`} title={tip(def.key)}>
              {label(def.label)}
              {#if onhelp}
                <button class="help" tabindex="-1" title={t("Setting description (F1)")} onclick={(e) => { e.preventDefault(); onhelp(def.key); }}>?</button>
              {/if}
            </label>
            <div class="control">
              {#if def.type === "bool"}
                <input
                  id={`s-${def.key}`}
                  type="checkbox"
                  checked={Boolean(r.value)}
                  onchange={(e) => onchange(def.key, e.currentTarget.checked)}
                />
              {:else if def.type === "enum"}
                <select id={`s-${def.key}`} value={r.value} onchange={(e) => onchange(def.key, e.currentTarget.value)}>
                  {#each def.values ?? [] as v (v)}
                    <option value={v}>{v}</option>
                  {/each}
                </select>
              {:else if def.type === "gcode"}
                <textarea
                  id={`s-${def.key}`}
                  rows="4"
                  spellcheck="false"
                  value={String(r.value)}
                  onchange={(e) => onchange(def.key, e.currentTarget.value)}
                ></textarea>
              {:else if def.type === "string"}
                {#if def.key.endsWith("_colour")}
                  <input
                    class="swatch"
                    type="color"
                    aria-label={t("Pick colour")}
                    value={/^#[0-9a-fA-F]{6}/.test(String(r.value)) ? String(r.value).slice(0, 7) : "#ffffff"}
                    onchange={(e) => onchange(def.key, e.currentTarget.value.toUpperCase())}
                  />
                {/if}
                <input
                  id={`s-${def.key}`}
                  type="text"
                  value={String(r.value)}
                  onchange={(e) => onchange(def.key, e.currentTarget.value)}
                />
              {:else}
                <input
                  id={`s-${def.key}`}
                  class="num"
                  type="text"
                  inputmode="decimal"
                  value={changed && typeof changes[def.key] === "string" ? String(changes[def.key]) : display(r.value)}
                  onchange={(e) => commitNumber(def, e.currentTarget.value)}
                />
                {#if def.unit}<span class="unit">{def.unit}</span>{/if}
              {/if}
            </div>
            <div class="meta">
              {#if r.formula}<span class="formula" title={`=${r.formula}`}>ƒ</span>{/if}
              <span class={`src src-${r.source.layer.kind}`} title={sourceTitle(r)}>{layerName(r.source.layer)}</span>
              {#if changed}
                <button class="reset" title={t("Restore value from preset")} onclick={() => onreset(def.key)}>↺</button>
              {/if}
            </div>
            {#if issue}
              <div class={`issue ${issue.severity}`}>{issue.message}</div>
            {/if}
          </div>
        {/if}
      {/each}
    </section>
  {:else}
    <p class="empty">{query.trim() ? t("No settings matching “{query}”.", { query: query.trim() }) : t("No settings.")}</p>
  {/each}
</div>

<style>
  .help {
    display: inline-grid;
    place-items: center;
    width: 15px;
    height: 15px;
    margin-left: 4px;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: 50%;
    background: none;
    color: var(--muted);
    font-size: 10px;
    line-height: 1;
    cursor: pointer;
    vertical-align: 1px;
    opacity: 0;
    transition: opacity 0.12s;
  }
  .row:hover .help,
  .row:focus-within .help {
    opacity: 1;
  }
  .help:hover {
    color: var(--accent);
    border-color: var(--accent);
  }
  .toolbar {
    display: flex;
    gap: 8px;
    padding: 10px 12px;
    border-bottom: 1px solid var(--line);
  }
  .search {
    flex: 1;
  }
  .groups {
    overflow-y: auto;
    padding: 4px 12px 24px;
  }
  h3 {
    margin: 18px 0 6px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 118px 84px;
    align-items: center;
    gap: 8px;
    padding: 3px 6px;
    margin: 0 -6px;
    border-radius: 6px;
  }
  .row.multiline {
    grid-template-columns: 1fr 96px;
  }
  .row.multiline label {
    grid-column: 1;
  }
  .row.multiline .control {
    grid-column: 1 / -1;
    grid-row: 2;
  }
  .row.multiline .meta {
    grid-column: 2;
    grid-row: 1;
  }
  .row:hover {
    background: var(--hover);
  }
  .row.changed label {
    color: var(--accent);
  }
  label {
    font-size: 13px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .control {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  .control input[type="text"],
  .control select,
  .control textarea {
    width: 100%;
    min-width: 0;
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  textarea {
    font-family: var(--mono);
    font-size: 12px;
    resize: vertical;
  }
  .unit {
    font-size: 11px;
    color: var(--muted);
    min-width: 34px;
  }
  .meta {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 4px;
  }
  .src {
    font-size: 10.5px;
    padding: 2px 6px;
    border-radius: 999px;
    white-space: nowrap;
    cursor: help;
    background: var(--chip);
    color: var(--muted);
  }
  .src-printer { background: var(--src-printer-bg); color: var(--src-printer); }
  .src-filament,
  .src-filament_override { background: var(--src-filament-bg); color: var(--src-filament); }
  .src-process { background: var(--src-process-bg); color: var(--src-process); }
  .src-user { background: var(--accent-bg); color: var(--accent); }
  .formula {
    font-style: italic;
    font-family: Georgia, serif;
    color: var(--muted);
    cursor: help;
  }
  .reset {
    border: none;
    background: none;
    color: var(--accent);
    padding: 0 2px;
    font-size: 14px;
    cursor: pointer;
  }
  .issue {
    grid-column: 1 / -1;
    font-size: 11.5px;
    padding: 2px 0 4px;
  }
  .issue.error { color: var(--danger); }
  .issue.warning { color: var(--warn); }
  .empty {
    color: var(--muted);
    padding: 24px 0;
    text-align: center;
  }
  .swatch {
    width: 28px;
    height: 24px;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: 4px;
    background: none;
    flex: none;
    cursor: pointer;
  }
</style>
