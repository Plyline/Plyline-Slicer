<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Pomoc (F1): tematy, opisy wszystkich ustawień z wyszukiwarką i odnośnikami. -->
<script lang="ts">
  import { label as tLabel, t } from "./i18n.svelte";
  import { tick } from "svelte";
  import type { SettingDef } from "./api";
  import { CATEGORY, renderHelp, SETTING_HELP, TOPICS } from "./help";
  import { figure, SETTING_IMAGE } from "./help-images";

  interface Props {
    schema: SettingDef[];
    /** Co pokazać po otwarciu: klucz ustawienia albo `#temat`. */
    target: string;
    onclose: () => void;
  }
  let { schema, target, onclose }: Props = $props();

  type View = { kind: "topic"; id: string } | { kind: "category"; id: string; key?: string };
  const OWNERS = $derived<[string, string][]>([
    ["printer", t("Printer")],
    ["filament", t("Filament")],
    ["process", t("Process")],
  ]);

  let view = $state<View>({ kind: "topic", id: "start" });
  let query = $state("");
  let content = $state<HTMLDivElement>();
  let searchEl = $state<HTMLInputElement>();

  const byKey = $derived(new Map(schema.map((d) => [d.key, d])));
  const categories = $derived.by(() => {
    const m = new Map<string, string[]>();
    for (const d of schema) {
      const list = m.get(d.category) ?? [];
      list.push(d.key);
      m.set(d.category, list);
    }
    return m;
  });
  const label = (k: string) => (byKey.get(k) ? tLabel(byKey.get(k)!.label) : k);
  const topicTitle = (id: string) => TOPICS.find((tp) => tp.id === id)?.title ?? id;
  const html = (text: string) => renderHelp(text, label, topicTitle);

  const results = $derived.by(() => {
    const q = query.trim().toLowerCase();
    if (!q) return null;
    const topics = TOPICS.filter((tp) => `${tp.title} ${tp.body}`.toLowerCase().includes(q));
    const settings = schema.filter((d) =>
      `${tLabel(d.label)} ${tLabel(d.label)} ${d.label.en} ${d.key} ${SETTING_HELP[d.key] ?? ""}`.toLowerCase().includes(q),
    );
    return { topics, settings };
  });

  async function go(to: string) {
    query = "";
    if (to.startsWith("#")) {
      view = { kind: "topic", id: to.slice(1) };
      await tick();
      content?.scrollTo({ top: 0 });
      return;
    }
    const def = byKey.get(to);
    if (!def) return;
    view = { kind: "category", id: def.category, key: to };
    await tick();
    const el = content?.querySelector(`[data-setting="${to}"]`);
    el?.scrollIntoView({ block: "center" });
  }

  $effect(() => {
    if (target) go(target);
    else searchEl?.focus();
  });

  function onContentClick(e: MouseEvent) {
    const a = (e.target as HTMLElement).closest("a");
    if (!a) return;
    e.preventDefault();
    if (a.dataset.key) go(a.dataset.key);
    else if (a.dataset.topic) go(`#${a.dataset.topic}`);
  }

  /** Ilustracja tylko przy pierwszym ustawieniu kategorii, które ją ma (bez powtórzeń). */
  function showImage(cat: string, key: string, focus?: string): boolean {
    const img = SETTING_IMAGE[key];
    if (!img) return false;
    // Wskazane ustawienie (F1 / odnośnik) dostaje rysunek u siebie, bez powtórzenia wyżej.
    if (focus && SETTING_IMAGE[focus] === img) return key === focus;
    return (categories.get(cat) ?? []).find((k) => SETTING_IMAGE[k] === img) === key;
  }

  function meta(d: SettingDef): string {
    const parts: string[] = [];
    if (d.type === "enum") parts.push(t("values: {list}", { list: d.values?.join(", ") ?? "" }));
    else if (d.type === "bool") parts.push(t("yes / no"));
    else if (d.type === "int" || d.type === "float") {
      const range = d.min != null || d.max != null ? ` (${d.min ?? "…"} – ${d.max ?? "…"})` : "";
      parts.push(`${d.type === "int" ? t("integer") : t("number")}${d.unit ? ` [${d.unit}]` : ""}${range}`);
    }
    const def = typeof d.default === "string" && d.default.length > 40 ? "…" : String(d.default);
    if (def !== "") parts.push(t("default: {value}", { value: def }));
    return parts.join(" · ");
  }
</script>

<!-- Faza przechwytywania: Esc zamyka tylko pomoc, nie okno presetów pod nią. -->
<svelte:window
  onkeydowncapture={(e) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      onclose();
    }
  }}
/>

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-label={t("Help")}>
    <header>
      <h2>{t("Help")}</h2>
      <input bind:this={searchEl} type="search" placeholder={t("Search help and settings…")} bind:value={query} />
      <button class="close" onclick={onclose} aria-label={t("Close")}>✕</button>
    </header>
    <div class="body">
      <nav>
        <h4>{t("Topics")}</h4>
        {#each TOPICS as tp (tp.id)}
          <button class:active={!results && view.kind === "topic" && view.id === tp.id} onclick={() => go(`#${tp.id}`)}>
            {tp.title}
          </button>
        {/each}
        {#each OWNERS as [owner, title] (owner)}
          <h4>{title}</h4>
          {#each [...categories.keys()].filter((c) => c.startsWith(owner + ".")) as c (c)}
            <button
              class:active={!results && view.kind === "category" && view.id === c}
              onclick={() => {
                query = "";
                view = { kind: "category", id: c };
                content?.scrollTo({ top: 0 });
              }}
            >
              {CATEGORY[c] ?? c}
            </button>
          {/each}
        {/each}
      </nav>

      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
      <div class="content" bind:this={content} onclick={onContentClick}>
        {#if results}
          <h3>{t("Results for “{query}”", { query: query.trim() })}</h3>
          {#each results.topics as tp (tp.id)}
            <button class="result" onclick={() => go(`#${tp.id}`)}><b>{tp.title}</b><span>{t("topic")}</span></button>
          {/each}
          {#each results.settings as d (d.key)}
            <button class="result" onclick={() => go(d.key)}>
              <b>{tLabel(d.label)}</b>
              <span>{OWNERS.find((o) => o[0] === d.owner)?.[1]} › {CATEGORY[d.category] ?? d.category}</span>
            </button>
          {:else}
            {#if !results.topics.length}<p class="muted">{t("Nothing found.")}</p>{/if}
          {/each}
        {:else if view.kind === "topic"}
          {@const tp = TOPICS.find((x) => x.id === view.id) ?? TOPICS[0]}
          <h3>{tp.title}</h3>
          <div class="text">{@html html(tp.body)}</div>
        {:else}
          {@const cat = view.id}
          {@const focus = view.key}
          <h3>
            {OWNERS.find((o) => cat.startsWith(o[0]))?.[1]} › {CATEGORY[cat] ?? cat}
          </h3>
          {#each categories.get(cat) ?? [] as k (k)}
            {@const d = byKey.get(k)}
            {#if d}
              <section class="setting" class:focus={k === focus} data-setting={k}>
                <div class="head">
                  <b>{tLabel(d.label)}</b>
                  <code>{d.key}</code>
                </div>
                <div class="meta">{meta(d)}</div>
                <div class="text">
                  {#if SETTING_HELP[k]}{@html html(SETTING_HELP[k])}{:else}<p class="muted">{t("No description.")}</p>{/if}
                </div>
                {#if showImage(cat, k, focus)}{@html figure(SETTING_IMAGE[k])}{/if}
              </section>
            {/if}
          {/each}
        {/if}
      </div>
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.55);
    display: grid;
    place-items: center;
    z-index: 60;
  }
  .dialog {
    width: min(1060px, 94vw);
    height: min(760px, 90vh);
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 10px;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    box-shadow: 0 20px 60px rgba(0, 0, 0, 0.5);
  }
  header {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 12px 16px;
    border-bottom: 1px solid var(--line);
  }
  h2 {
    margin: 0;
    font-size: 16px;
  }
  header input {
    flex: 1;
    max-width: 420px;
  }
  .close {
    margin-left: auto;
    background: none;
    border: none;
    color: var(--muted);
    font-size: 16px;
    cursor: pointer;
  }
  .body {
    flex: 1;
    display: grid;
    grid-template-columns: 230px minmax(0, 1fr);
    min-height: 0;
  }
  nav {
    border-right: 1px solid var(--line);
    overflow-y: auto;
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  nav h4 {
    margin: 12px 8px 4px;
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--muted);
  }
  nav button {
    text-align: left;
    background: none;
    border: none;
    padding: 5px 10px;
    border-radius: 5px;
    cursor: pointer;
    font-size: 13px;
  }
  nav button:hover {
    background: var(--hover);
  }
  nav button.active {
    background: var(--accent-bg);
    color: var(--accent);
  }
  .content {
    overflow-y: auto;
    padding: 18px 26px 40px;
    line-height: 1.55;
  }
  h3 {
    margin: 0 0 14px;
    font-size: 17px;
  }
  .text :global(p) {
    margin: 0 0 10px;
  }
  .text :global(ul) {
    margin: 0 0 10px;
    padding-left: 20px;
  }
  .text :global(li) {
    margin-bottom: 4px;
  }
  .text :global(code),
  code {
    font-family: var(--mono);
    font-size: 12px;
    background: var(--bg);
    padding: 1px 5px;
    border-radius: 4px;
  }
  .text :global(a) {
    color: var(--accent);
    text-decoration: none;
    border-bottom: 1px dotted var(--accent);
  }
  .content :global(.help-fig) {
    margin: 8px 0 14px;
    padding: 12px 14px 8px;
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 8px;
    max-width: 560px;
  }
  .content :global(.help-fig svg) {
    display: block;
    width: 100%;
    height: auto;
  }
  .content :global(figcaption) {
    margin-top: 6px;
    font-size: 12px;
    color: var(--muted);
    text-align: center;
  }
  .setting {
    padding: 12px 14px;
    border: 1px solid transparent;
    border-radius: 8px;
    margin: 0 -14px 4px;
  }
  .setting.focus {
    background: var(--accent-bg);
    border-color: #5a4426;
  }
  .head {
    display: flex;
    align-items: baseline;
    gap: 10px;
    flex-wrap: wrap;
  }
  .head code {
    color: var(--muted);
  }
  .meta {
    font-size: 12px;
    color: var(--muted);
    margin: 2px 0 6px;
  }
  .muted {
    color: var(--muted);
  }
  .result {
    display: flex;
    justify-content: space-between;
    width: 100%;
    gap: 12px;
    padding: 8px 10px;
    margin-bottom: 4px;
    text-align: left;
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 6px;
    cursor: pointer;
  }
  .result:hover {
    border-color: var(--accent);
  }
  .result span {
    color: var(--muted);
    font-size: 12px;
  }
</style>
