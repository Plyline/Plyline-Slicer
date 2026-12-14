<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Pomoc (F1): tematy, opisy wszystkich ustawień z wyszukiwarką i odnośnikami. -->
<script lang="ts">
  import { label as tLabel, t } from "./i18n.svelte";
  import { tick } from "svelte";
  import Icon from "./Icon.svelte";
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
      <h2><span class="h-icon"><Icon name="help" size={16} /></span>{t("Help")}</h2>
      <div class="search">
        <Icon name="search" size={15} />
        <input bind:this={searchEl} type="search" placeholder={t("Search help and settings…")} bind:value={query} />
      </div>
      <button class="close" onclick={onclose} aria-label={t("Close")} title={t("Close")}><Icon name="close" size={16} /></button>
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
            <button class="result" onclick={() => go(`#${tp.id}`)}>
              <span class="r-icon"><Icon name="info" size={15} /></span><b>{tp.title}</b><span>{t("topic")}</span>
            </button>
          {/each}
          {#each results.settings as d (d.key)}
            <button class="result" onclick={() => go(d.key)}>
              <span class="r-icon"><Icon name="settings" size={15} /></span>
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
    background: rgba(6, 7, 10, 0.62);
    display: grid;
    place-items: center;
    z-index: 60;
  }
  .dialog {
    width: min(1060px, 94vw);
    height: min(760px, 90vh);
    background: var(--panel);
    border: 1px solid #262b34;
    border-radius: 16px;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    box-shadow: 0 30px 80px -20px rgba(0, 0, 0, 0.7);
  }
  header {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 12px 14px 12px 20px;
    border-bottom: 1px solid var(--line);
  }
  h2 {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 0;
    font-family: var(--display);
    font-size: 17px;
    font-weight: 600;
    letter-spacing: -0.01em;
  }
  .h-icon {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: 8px;
    background: var(--accent-bg);
    color: var(--accent);
  }
  .search {
    position: relative;
    flex: 1;
    max-width: 440px;
    display: flex;
    align-items: center;
    color: var(--muted);
  }
  .search :global(svg) {
    position: absolute;
    left: 11px;
    pointer-events: none;
  }
  .search input {
    width: 100%;
    height: 34px;
    padding-left: 34px;
    border-radius: 10px;
  }
  .close {
    margin-left: auto;
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    padding: 0;
    background: none;
    border: none;
    border-radius: 8px;
    color: var(--muted);
    cursor: pointer;
    transition:
      background-color 0.15s ease,
      color 0.15s ease;
  }
  .close:hover {
    background: #22262f;
    color: var(--text);
  }
  .body {
    flex: 1;
    display: grid;
    grid-template-columns: 240px minmax(0, 1fr);
    min-height: 0;
  }
  nav {
    border-right: 1px solid var(--line);
    overflow-y: auto;
    padding: 6px 10px 16px;
    display: flex;
    flex-direction: column;
    gap: 1px;
    background: rgba(0, 0, 0, 0.12);
  }
  nav h4 {
    margin: 14px 10px 6px;
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--muted);
  }
  nav button {
    position: relative;
    text-align: left;
    background: none;
    border: none;
    padding: 6px 10px 6px 14px;
    border-radius: 8px;
    color: #c3c8d0;
    cursor: pointer;
    font-size: 13px;
    transition:
      background-color 0.15s ease,
      color 0.15s ease;
  }
  nav button::before {
    content: "";
    position: absolute;
    left: 4px;
    top: 50%;
    width: 3px;
    height: 0;
    border-radius: 3px;
    background: var(--accent);
    transform: translateY(-50%);
    transition: height 0.25s var(--ease-spring);
  }
  nav button:hover {
    background: var(--hover);
    color: var(--text);
  }
  nav button.active {
    background: var(--accent-bg);
    color: var(--accent-hi);
    font-weight: 500;
  }
  nav button.active::before {
    height: 16px;
  }
  .content {
    overflow-y: auto;
    padding: 22px 32px 48px;
    line-height: 1.55;
    font-size: 13.5px;
    color: #d5d9df;
  }
  .content > * {
    max-width: 760px;
  }
  h3 {
    margin: 0 0 16px;
    font-family: var(--display);
    font-size: 20px;
    font-weight: 600;
    letter-spacing: -0.01em;
    color: var(--text);
    line-height: 1.3;
  }
  .text {
    max-width: 72ch;
  }
  .text :global(p) {
    margin: 0 0 12px;
  }
  .text :global(ul) {
    margin: 0 0 12px;
    padding-left: 20px;
  }
  .text :global(li) {
    margin-bottom: 5px;
  }
  .text :global(li::marker) {
    color: var(--accent);
  }
  .text :global(b),
  .text :global(strong) {
    color: var(--text);
    font-weight: 600;
  }
  .text :global(code),
  code {
    font-family: var(--mono);
    font-size: 12px;
    background: var(--chip);
    border: 1px solid var(--card-line);
    padding: 0 5px;
    border-radius: 5px;
  }
  .text :global(a) {
    color: var(--accent);
    text-decoration: none;
    border-bottom: 1px dotted rgba(245, 165, 36, 0.6);
    transition:
      color 0.15s ease,
      border-color 0.15s ease;
  }
  .text :global(a:hover) {
    color: var(--accent-hi);
    border-bottom-style: solid;
  }
  .content :global(.help-fig) {
    margin: 10px 0 16px;
    padding: 14px 16px 10px;
    background: var(--bg);
    border: 1px solid var(--card-line);
    border-radius: 12px;
    max-width: 560px;
  }
  .content :global(.help-fig svg) {
    display: block;
    width: 100%;
    height: auto;
  }
  .content :global(figcaption) {
    margin-top: 8px;
    font-size: 12px;
    color: var(--muted);
    text-align: center;
  }
  .setting {
    padding: 14px 16px;
    border: 1px solid transparent;
    border-radius: 12px;
    margin: 0 -16px 6px;
    transition:
      background-color 0.2s ease,
      border-color 0.2s ease;
  }
  .setting + .setting {
    border-top-color: var(--line);
  }
  .setting.focus {
    background: var(--accent-bg);
    border-color: #5a4426;
    animation: rise 0.4s var(--ease-out) both;
  }
  .setting.focus + .setting {
    border-top-color: transparent;
  }
  .head {
    display: flex;
    align-items: baseline;
    gap: 10px;
    flex-wrap: wrap;
  }
  .head b {
    font-size: 14px;
    font-weight: 600;
    color: var(--text);
  }
  .head code {
    color: var(--muted);
    font-size: 11.5px;
  }
  .meta {
    font-size: 12px;
    color: var(--muted);
    margin: 3px 0 8px;
  }
  .muted {
    color: var(--muted);
  }
  .result {
    display: flex;
    align-items: center;
    width: 100%;
    gap: 10px;
    padding: 9px 12px;
    margin-bottom: 6px;
    text-align: left;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 10px;
    cursor: pointer;
    animation: rise 0.3s var(--ease-out) both;
    transition:
      border-color 0.15s ease,
      background-color 0.15s ease;
  }
  .result:hover {
    border-color: rgba(245, 165, 36, 0.5);
    background: var(--hover);
  }
  .result b {
    flex: 1;
    min-width: 0;
    font-weight: 500;
  }
  .r-icon {
    display: grid;
    color: var(--muted);
  }
  .result:hover .r-icon {
    color: var(--accent);
  }
  .result span:last-child {
    color: var(--muted);
    font-size: 12px;
  }
</style>
