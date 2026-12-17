<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Edytor ustawień jednego typu presetu, generowany ze schematu.
     Przy każdej wartości widać, z której warstwy i którego presetu pochodzi. -->
<script lang="ts">
  import { label, t } from "./i18n.svelte";
  import type { Changes, Diagnostic, Entry, Layer, Level, PresetType, Resolved, SettingDef } from "./api";
  import { first } from "./api";
  import { CATEGORY, SETTING_HELP, SUBGROUP } from "./help";
  import { categoryOf, loadOpen, saveOpen, sectionOf, sectionRank } from "./settingGroups";
  import Icon from "./Icon.svelte";
  import { tick, untrack } from "svelte";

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
    /** Pokaż i zaznacz to ustawienie (np. „W ustawieniach” z podglądu); `n` ponawia przy tym samym kluczu. */
    focus?: { key: string; n: number } | null;
  }
  let { owner, schema, entries, diagnostics, changes, presetNames, onchange, onreset, categories, onhelp, focus = null }: Props =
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

  /** Ustawienia widoczne tylko przy innych wartościach (np. polecenia Klippera tylko w odmianie
   *  `klipper`); bez wartości zależnej (inny typ presetu) – widoczne. */
  const SHOWN_IF: Record<string, [string, unknown][]> = {
    auxiliary_fan_command: [["auxiliary_fan", true], ["gcode_flavor", "klipper"]],
    auxiliary_fan_name: [["auxiliary_fan", true], ["gcode_flavor", "klipper"], ["auxiliary_fan_command", "set_fan_speed"]],
    chamber_temp_command: [["support_chamber_temp_control", true], ["gcode_flavor", "klipper"]],
    chamber_fan_name: [["support_chamber_temp_control", true], ["gcode_flavor", "klipper"], ["chamber_temp_command", "set_temperature_fan_target"]],
    exhaust_fan_command: [["support_air_filtration", true], ["gcode_flavor", "klipper"]],
    exhaust_fan_name: [["support_air_filtration", true], ["gcode_flavor", "klipper"], ["exhaust_fan_command", "set_fan_speed"]],
    activate_air_filtration_during_print: [["activate_air_filtration", true]],
    activate_air_filtration_on_completion: [["activate_air_filtration", true]],
    during_print_exhaust_fan_speed: [["activate_air_filtration", true], ["activate_air_filtration_during_print", true]],
    complete_print_exhaust_fan_speed: [["activate_air_filtration", true], ["activate_air_filtration_on_completion", true]],
    // `chamber_temperature` zostaje zawsze widoczna – G-code startowy może jej używać
    // (`{chamber_temperature[0]}`) także bez sterowania komorą przez program.
    chamber_temp_wait: [["activate_chamber_temp_control", true]],
  };
  function shown(key: string): boolean {
    return (SHOWN_IF[key] ?? []).every(([dep, want]) => {
      const r = first(entries[dep]);
      return !r || r.value === want;
    });
  }

  let level = $state<Level>("advanced");
  let query = $state("");
  /** Rozwinięte sekcje (domyślnie wszystkie zwinięte, zapamiętane między uruchomieniami);
   *  przy wyszukiwaniu wszystkie są rozwinięte. */
  let opened = $state<Set<string>>(loadOpen());
  function toggle(section: string) {
    const next = new Set(opened);
    if (!next.delete(section)) next.add(section);
    opened = next;
    saveOpen(next);
  }
  /** Nazwa sekcji: podsekcja (z kategorią, gdy panel pokazuje kilka kategorii) albo kategoria. */
  function sectionName(section: string): string {
    const sub = SUBGROUP[section];
    const cat = CATEGORY[categoryOf(section)] ?? categoryOf(section);
    if (!sub) return cat;
    return categories && categories.length === 1 ? sub : `${cat} › ${sub}`;
  }
  let groupsEl = $state<HTMLElement | null>(null);

  // Ustawienie wskazane z zewnątrz: odsłonięte (poziom, grupa), przewinięte, z fokusem i błyskiem.
  $effect(() => {
    const f = focus;
    if (!f) return;
    untrack(() => {
      const def = schema.find((d) => d.key === f.key && d.owner === owner);
      if (!def) return;
      query = "";
      if (LEVELS.indexOf(def.level) > LEVELS.indexOf(level)) level = def.level;
      const sec = sectionOf(def.category, def.key);
      if (!opened.has(sec)) opened = new Set([...opened, sec]);
      tick().then(() => {
        const row = groupsEl?.querySelector<HTMLElement>(`[data-key="${CSS.escape(def.key)}"]`);
        if (!row) return;
        row.scrollIntoView({ block: "center", behavior: "smooth" });
        row.querySelector<HTMLElement>("input, select, textarea")?.focus({ preventScroll: true });
        row.classList.remove("flash");
        void row.offsetWidth;
        row.classList.add("flash");
      });
    });
  });
  const searching = $derived(query.trim() !== "");

  const groups = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const maxLevel = LEVELS.indexOf(level);
    const out = new Map<string, SettingDef[]>();
    for (const def of schema) {
      if (def.owner !== owner) continue;
      if (!q && categories && !categories.includes(def.category)) continue;
      if (q) {
        if (!`${label(def.label)} ${label(def.label)} ${def.label.en} ${def.key}`.toLowerCase().includes(q)) continue;
      } else if (LEVELS.indexOf(def.level) > maxLevel || !shown(def.key)) continue;
      const sec = sectionOf(def.category, def.key);
      const list = out.get(sec) ?? [];
      list.push(def);
      out.set(sec, list);
    }
    // Podsekcje w kolejności z `settingGroups`, kategorie w kolejności ze schematu.
    const order = [...out.keys()];
    return [...out.entries()].sort(
      ([a], [b]) =>
        order.findIndex((s) => categoryOf(s) === categoryOf(a)) - order.findIndex((s) => categoryOf(s) === categoryOf(b)) ||
        sectionRank(a) - sectionRank(b),
    );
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
  <div class="search">
    <Icon name="search" size={14} />
    <input type="search" placeholder={t("Search settings…")} bind:value={query} />
  </div>
  <select bind:value={level} title={t("Detail level")} disabled={query.trim() !== ""}>
    <option value="simple">{t("Simple")}</option>
    <option value="advanced">{t("Advanced")}</option>
    <option value="expert">{t("Expert")}</option>
  </select>
</div>

<div class="groups" bind:this={groupsEl}>
  {#each groups as [category, defs], gi (category)}
    {@const isOpen = searching || opened.has(category)}
    {@const modified = defs.some((d) => d.key in changes)}
    <section style:--gi={Math.min(gi, 8)}>
      <h3>
        <button class="group-head" aria-expanded={isOpen} disabled={searching} onclick={() => toggle(category)}>
          <span class="chev" class:open={isOpen}><Icon name="chevron" size={13} stroke={2} /></span>
          <span class="group-name">{sectionName(category)}</span>
          {#if modified}<span class="mod-dot"></span>{/if}
          <span class="count">{defs.length}</span>
        </button>
      </h3>
      <div class="collapse" class:open={isOpen} inert={!isOpen}>
        <div class="group-body">
          {#each defs as def (def.key)}
            {@const r = first(entries[def.key])}
            {@const changed = def.key in changes}
            {@const issue = issues.get(def.key)}
            {#if r}
              <div class="row" class:changed class:bool={def.type === "bool"} data-key={def.key}>
                <label for={`s-${def.key}`} title={tip(def.key)}>
                  {label(def.label)}
                  {#if onhelp}
                    <button class="help" tabindex="-1" title={t("Setting description (F1)")} aria-label={t("Setting description (F1)")} onclick={(e) => { e.preventDefault(); onhelp(def.key); }}><Icon name="help" size={13} /></button>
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
                    <button class="reset" title={t("Restore value from preset")} aria-label={t("Restore value from preset")} onclick={() => onreset(def.key)}><Icon name="refresh" size={13} stroke={2} /></button>
                  {/if}
                </div>
                {#if issue}
                  <div class={`issue ${issue.severity}`}><Icon name="warning" size={12} />{issue.message}</div>
                {/if}
              </div>
            {/if}
          {/each}
        </div>
      </div>
    </section>
  {:else}
    <p class="empty"><Icon name="search" size={18} />{query.trim() ? t("No settings matching “{query}”.", { query: query.trim() }) : t("No settings.")}</p>
  {/each}
</div>

<style>
  .toolbar {
    display: flex;
    gap: 8px;
    padding: 10px 12px;
    border-bottom: 1px solid var(--line);
  }
  .search {
    position: relative;
    flex: 1;
    display: flex;
    align-items: center;
    color: var(--muted);
  }
  .search :global(svg) {
    position: absolute;
    left: 10px;
    pointer-events: none;
    transition: color 0.15s ease;
  }
  .search:focus-within :global(svg) {
    color: var(--accent);
  }
  .search input {
    width: 100%;
    padding-left: 31px;
  }
  .toolbar select {
    cursor: pointer;
  }
  .groups {
    overflow-y: auto;
    padding: 4px 12px 24px;
  }
  section {
    animation: rise 0.35s var(--ease-out) both;
    animation-delay: calc(var(--gi, 0) * 30ms);
  }
  section + section {
    border-top: 1px solid var(--line);
  }
  h3 {
    margin: 0;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .group-head {
    display: flex;
    align-items: center;
    gap: 6px;
    width: calc(100% + 12px);
    margin: 6px -6px;
    padding: 7px 6px;
    border: none;
    border-radius: 8px;
    background: none;
    color: inherit;
    font: inherit;
    letter-spacing: inherit;
    text-transform: inherit;
    text-align: left;
    cursor: pointer;
    transition:
      background-color 0.15s ease,
      color 0.15s ease;
  }
  .group-head:hover:not(:disabled) {
    background: var(--hover);
    color: var(--text);
  }
  .group-head:disabled {
    opacity: 1;
    cursor: default;
  }
  .group-head:active:not(:disabled) {
    transform: none;
  }
  .chev {
    display: grid;
    place-items: center;
    transform: rotate(-90deg);
    transition: transform 0.3s var(--ease-spring);
  }
  .chev.open {
    transform: none;
  }
  .group-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mod-dot {
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
    box-shadow: 0 0 0 3px rgba(245, 165, 36, 0.16);
    animation: pop 0.3s var(--ease-spring) both;
  }
  .count {
    margin-left: auto;
    padding: 1px 7px;
    border-radius: 999px;
    background: var(--chip);
    font-family: var(--mono);
    font-size: 10.5px;
    font-weight: 500;
    letter-spacing: 0;
  }
  .collapse {
    display: grid;
    grid-template-rows: 0fr;
    opacity: 0;
    transition:
      grid-template-rows 0.3s var(--ease-out),
      opacity 0.2s ease;
  }
  .collapse.open {
    grid-template-rows: 1fr;
    opacity: 1;
  }
  .group-body {
    min-height: 0;
    overflow: hidden;
    padding: 0 6px;
    margin: 0 -6px;
  }
  .collapse.open .group-body {
    padding-bottom: 10px;
  }
  /* Opis na całą szerokość, pod nim pole (pole wyboru – w jednym wierszu z opisem). */
  .row {
    position: relative;
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: 5px 8px;
    padding: 6px 6px 7px 8px;
    margin: 1px -6px;
    border-radius: 8px;
    transition: background-color 0.15s ease;
  }
  .row::before {
    content: "";
    position: absolute;
    left: 1px;
    top: 8px;
    bottom: 8px;
    width: 2px;
    border-radius: 2px;
    background: var(--accent);
    transform: scaleY(0);
    opacity: 0;
    transition:
      transform 0.3s var(--ease-spring),
      opacity 0.2s ease;
  }
  .row.changed::before {
    transform: none;
    opacity: 1;
  }
  /* Ustawienie wskazane z podglądu – krótki błysk akcentu. */
  .row:global(.flash) {
    animation: flash 1.6s ease-out;
  }
  @keyframes flash {
    0%,
    30% {
      background-color: rgba(245, 165, 36, 0.18);
      box-shadow: inset 0 0 0 1px rgba(245, 165, 36, 0.55);
    }
  }
  .row > label {
    grid-column: 1;
    grid-row: 1;
  }
  .row > .control {
    grid-column: 1 / -1;
    grid-row: 2;
  }
  .row > .meta {
    grid-column: 2;
    grid-row: 1;
  }
  .row.bool {
    grid-template-columns: auto minmax(0, 1fr) auto;
  }
  .row.bool > .control {
    grid-column: 1;
    grid-row: 1;
  }
  .row.bool > label {
    grid-column: 2;
  }
  .row.bool > .meta {
    grid-column: 3;
  }
  .row:hover {
    background: var(--hover);
  }
  .row.changed {
    background: linear-gradient(90deg, rgba(245, 165, 36, 0.07), transparent 70%);
  }
  .row.changed:hover {
    background: linear-gradient(90deg, rgba(245, 165, 36, 0.1), var(--hover) 70%);
  }
  .row.changed label {
    color: var(--accent);
  }
  label {
    font-size: 13px;
    line-height: 1.3;
    overflow-wrap: anywhere;
    transition: color 0.15s ease;
  }
  .help {
    display: inline-grid;
    place-items: center;
    width: 18px;
    height: 18px;
    margin-left: 3px;
    padding: 0;
    border: none;
    border-radius: 5px;
    background: none;
    color: var(--muted);
    cursor: pointer;
    vertical-align: -4px;
    opacity: 0;
    transition:
      opacity 0.15s ease,
      color 0.15s ease,
      background-color 0.15s ease;
  }
  .row:hover .help,
  .row:focus-within .help {
    opacity: 1;
  }
  .help:hover {
    color: var(--accent);
    background: var(--accent-bg);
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
    font-family: var(--mono);
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
  }
  textarea {
    font-family: var(--mono);
    font-size: 12px;
    resize: vertical;
  }
  .unit {
    font-family: var(--mono);
    font-size: 10.5px;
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
    font-weight: 500;
    padding: 2px 7px;
    border-radius: 999px;
    white-space: nowrap;
    cursor: help;
    background: var(--chip);
    color: var(--muted);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.04);
    transition: filter 0.15s ease;
  }
  .src:hover {
    filter: brightness(1.2);
  }
  .src-printer { background: var(--src-printer-bg); color: var(--src-printer); }
  .src-filament,
  .src-filament_override { background: var(--src-filament-bg); color: var(--src-filament); }
  .src-process { background: var(--src-process-bg); color: var(--src-process); }
  .src-user { background: var(--accent-bg); color: var(--accent); }
  .formula {
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    border-radius: 5px;
    background: var(--chip);
    font-style: italic;
    font-family: Georgia, serif;
    font-size: 12px;
    color: var(--muted);
    cursor: help;
  }
  .reset {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: none;
    border-radius: 6px;
    background: none;
    color: var(--accent);
    cursor: pointer;
    animation: pop 0.3s var(--ease-spring) both;
    transition:
      background-color 0.15s ease,
      color 0.15s ease;
  }
  .reset:hover {
    background: var(--accent-bg);
    color: var(--accent-hi);
  }
  .reset:hover :global(svg) {
    transform: rotate(-180deg);
  }
  .reset :global(svg) {
    transition: transform 0.45s var(--ease-spring);
  }
  .issue {
    grid-column: 1 / -1;
    display: flex;
    align-items: flex-start;
    gap: 5px;
    font-size: 11.5px;
    padding: 2px 0 4px;
  }
  .issue :global(svg) {
    flex: none;
    margin-top: 1px;
  }
  .issue.error { color: var(--danger); }
  .issue.warning { color: var(--warn); }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    color: var(--muted);
    padding: 28px 0;
    text-align: center;
    animation: fade 0.3s ease both;
  }
  .swatch {
    width: 28px;
    height: 24px;
    padding: 0;
    border: 1px solid var(--card-line);
    border-radius: 6px;
    background: none;
    flex: none;
    cursor: pointer;
  }
</style>
