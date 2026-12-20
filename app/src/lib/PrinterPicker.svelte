<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Wybór drukarek z katalogu producentów (kreator i okno „Moje drukarki”): lista producentów
     z licznikami, modele wybranego producenta albo wyniki wyszukiwania (producent + model + dysza),
     przyciski dysz wybierające presety drukarek, obrazki modeli wczytywane, gdy karta jest widoczna.
     Na ekranie najwyżej PAGE modeli naraz („Pokaż więcej”) – katalog ma ponad tysiąc drukarek.
     Modele z katalogu wydania (pakiet niezainstalowany, `download`) mają znacznik „pobierz”
     i obrazek zastępczy. -->
<script lang="ts" module>
  import { api } from "./api";

  /** Obrazki modeli: id `printer_model` → adres blob, dla wersji biblioteki systemowej
   *  `coverRev` (nowa wersja zwalnia stare adresy). Wspólne dla okien. */
  const covers = new Map<string, Promise<string | null>>();
  let coverRev = -1;
  function coverUrl(rev: number, model: string): Promise<string | null> {
    if (rev !== coverRev) {
      for (const p of covers.values()) p.then((url) => url && URL.revokeObjectURL(url));
      covers.clear();
      coverRev = rev;
    }
    let p = covers.get(model);
    if (!p) {
      p = api
        .printerCover(model)
        .then((buf) => URL.createObjectURL(new Blob([buf])))
        .catch(() => {
          // Błąd nie zostaje w pamięci – następne pokazanie karty spróbuje znowu.
          if (coverRev === rev) covers.delete(model);
          return null;
        });
      covers.set(model, p);
    }
    return p;
  }
</script>

<script lang="ts">
  import Icon from "./Icon.svelte";
  import type { CatalogVendor, PrinterCatalog } from "./api";
  import {
    chosenCount,
    chosenOnly,
    initialVendor,
    limitModels,
    modelCount,
    nozzleLabel,
    queryWords,
    searchCatalog,
    toggleId,
    vendorKey,
  } from "./printerCatalog";
  import { t, tn } from "./i18n.svelte";

  interface Props {
    /** Katalog drukarek systemowych (`null` – wczytywanie). */
    catalog: PrinterCatalog | null;
    /** Wybrane presety drukarek. */
    chosen: string[];
    /** Bieżąca drukarka – jej producent jest pokazany na start, gdy nic nie wybrano. */
    current: string;
    /** Błąd wczytywania katalogu. */
    error?: string;
    /** Ponowne wczytanie katalogu po błędzie. */
    onretry?: () => void;
  }
  let { catalog: cat, chosen = $bindable(), current, error = "", onretry }: Props = $props();
  const catalog = $derived(cat?.vendors ?? null);

  const PAGE = 48;
  /** Widok „Wybrane” w liście producentów (klucze producentów to `v:…` albo „”). */
  const MINE = "mine";

  let query = $state("");
  /** Klucz producenta (albo MINE); przy wyszukiwaniu `null` – wszystkie wyniki. */
  let sel = $state<string | null>(null);
  /** Ostatnio przeglądany producent (bez wyszukiwania). */
  let browse = $state<string | null>(null);
  let limit = $state(PAGE);

  $effect(() => {
    if (catalog && browse === null) {
      browse = initialVendor(catalog, chosen, current);
      if (!query) sel = browse;
    }
  });

  const chosenSet = $derived(new Set(chosen));
  const searching = $derived(queryWords(query).length > 0);
  const results = $derived(catalog ? searchCatalog(catalog, query) : []);
  /** Producenci na liście po lewej. */
  const listed = $derived(searching ? results : (catalog ?? []));
  const mineCount = $derived(catalog ? catalog.reduce((s, v) => s + chosenCount(v, chosenSet), 0) : 0);
  const shown = $derived.by(() => {
    if (!catalog) return [];
    if (sel === MINE) return chosenOnly(listed, chosenSet);
    if (searching && sel === null) return results;
    return listed.filter((v) => vendorKey(v) === sel);
  });
  const page = $derived(limitModels(shown, limit));
  const vendorName = (v: CatalogVendor) => v.name ?? t("Other");

  // Widok „Wybrane” bez wybranych drukarek – powrót do producenta albo wyników.
  $effect(() => {
    if (sel === MINE && mineCount === 0) sel = searching ? null : browse;
  });

  function onsearch() {
    limit = PAGE;
    if (sel !== MINE) sel = searching ? null : browse;
  }
  function choose(v: string | null) {
    sel = v;
    limit = PAGE;
    if (v !== null && v !== MINE && !searching) browse = v;
  }
  function searchKey(e: KeyboardEvent) {
    // Escape czyści wyszukiwanie zamiast zamykać okno.
    if (e.key === "Escape" && query.trim()) {
      e.preventDefault();
      e.stopPropagation();
      query = "";
      onsearch();
    }
  }
  /** Strzałki w liście producentów przenoszą wybór. */
  function listKey(e: KeyboardEvent) {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const list = (e.currentTarget as HTMLElement).parentElement;
    const items = [...(list?.querySelectorAll<HTMLButtonElement>(":scope > button") ?? [])];
    const i = items.indexOf(document.activeElement as HTMLButtonElement);
    const next = items[Math.max(0, Math.min(items.length - 1, i + (e.key === "ArrowDown" ? 1 : -1)))];
    next?.focus();
    next?.click();
  }

  /** Obrazek modelu wczytywany dopiero, gdy karta pojawi się na ekranie. */
  function cover(node: HTMLImageElement, [rev, model]: [number, string]) {
    let done = false;
    const io = new IntersectionObserver((entries) => {
      if (done || !entries.some((e) => e.isIntersecting)) return;
      done = true;
      io.disconnect();
      coverUrl(rev, model).then((url) => {
        if (url) {
          node.src = url;
          node.classList.add("ok");
        }
      });
    });
    io.observe(node);
    return { destroy: () => io.disconnect() };
  }
</script>

<div class="picker">
  <div class="search">
    <Icon name="search" size={15} />
    <input
      type="search"
      placeholder={t("Search vendor, model or nozzle (e.g. K1 Max 0.6)")}
      aria-label={t("Search printers")}
      bind:value={query}
      oninput={onsearch}
      onkeydown={searchKey}
    />
  </div>

  <div class="body">
    <nav class="vendors" aria-label={t("Vendors")}>
      {#if mineCount}
        <button onkeydown={listKey} class="vendor-item mine" class:on={sel === MINE} aria-current={sel === MINE} onclick={() => choose(MINE)}>
          <Icon name="check" size={13} stroke={2.4} /><span class="vname">{t("Selected")}</span><span class="count">{mineCount}</span>
        </button>
      {/if}
      {#if searching}
        <button onkeydown={listKey} class="vendor-item" class:on={sel === null} aria-current={sel === null} onclick={() => choose(null)}>
          <span class="vname">{t("All results")}</span><span class="count">{modelCount(results)}</span>
        </button>
      {/if}
      {#each listed as v (vendorKey(v))}
        {@const picked = chosenCount(v, chosenSet)}
        {@const key = vendorKey(v)}
        <button onkeydown={listKey} class="vendor-item" class:on={sel === key} aria-current={sel === key} onclick={() => choose(key)}>
          <span class="vmark">{vendorName(v).slice(0, 1)}</span>
          <span class="vname" title={vendorName(v)}>{vendorName(v)}</span>
          {#if picked}<span class="badge" title={tn(picked, "{n} printer selected|{n} printers selected")}>{picked}</span>{/if}
          <span class="count" title={tn(v.models.length, "{n} model|{n} models")}>{v.models.length}</span>
        </button>
      {/each}
    </nav>

    <div class="models">
      {#if error}
        <div class="sub empty">
          <p>{error}</p>
          {#if onretry}<button class="small" onclick={onretry}>{t("Try again")}</button>{/if}
        </div>
      {:else if !catalog}
        <div class="sub empty">{t("Loading printers…")}</div>
      {:else}
        {#each page.vendors as v (vendorKey(v))}
          <section class="group">
            <h3><span class="vmark">{vendorName(v).slice(0, 1)}</span>{vendorName(v)}<span class="count">{v.models.length}</span></h3>
            <div class="grid">
              {#each v.models as m (m.id)}
                {@const on = m.nozzles.some((n) => chosenSet.has(n.printer))}
                <div class="card" class:on>
                  <span class="pic">
                    <Icon name="printer" size={22} stroke={1.5} />
                    {#if m.cover && cat}<img use:cover={[cat.rev, m.id]} alt="" />{/if}
                  </span>
                  <span class="txt">
                    <b title={m.model}>{m.model}</b>
                    {#if m.download}
                      <span class="dl" title={t("Presets not installed yet – downloaded when you finish")}><Icon name="import" size={11} />{t("download")}</span>
                    {/if}
                    <span class="nozzles" role="group" aria-label={t("Nozzle")}>
                      {#each m.nozzles as n (n.printer)}
                        <button
                          class="nz"
                          class:on={chosenSet.has(n.printer)}
                          aria-pressed={chosenSet.has(n.printer)}
                          title={n.name}
                          onclick={() => (chosen = toggleId(chosen, n.printer))}
                        >{nozzleLabel(m, n)}</button>
                      {/each}
                    </span>
                  </span>
                </div>
              {/each}
            </div>
          </section>
        {:else}
          <div class="sub empty">{sel === MINE ? t("No printer selected yet.") : t("No printer matches the search.")}</div>
        {/each}
        {#if page.hidden}
          <button class="small more" onclick={() => (limit += PAGE * 2)}>{tn(page.hidden, "Show {n} more model|Show {n} more models")}</button>
        {/if}
      {/if}
    </div>
  </div>
</div>

<style>
  .picker {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .search {
    position: relative;
    display: flex;
    align-items: center;
    color: var(--muted);
  }
  .search :global(svg) {
    position: absolute;
    left: 10px;
    pointer-events: none;
  }
  .search input {
    width: 100%;
    height: 34px;
    padding-left: 32px;
  }
  .body {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: 200px minmax(0, 1fr);
    gap: 12px;
  }
  .vendors,
  .models {
    min-height: 0;
    overflow: auto;
  }
  .vendors {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-right: 4px;
    border-right: 1px solid var(--line);
  }
  .vendor-item {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 8px;
    border: none;
    border-radius: 8px;
    background: none;
    text-align: left;
    color: var(--text);
    cursor: pointer;
    transition: background-color 0.14s ease;
  }
  .vendor-item:hover {
    background: rgba(255, 255, 255, 0.04);
  }
  .vendor-item.on {
    background: var(--accent-bg);
  }
  .vendor-item.mine {
    color: var(--accent);
  }
  .vname {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .vmark {
    flex: none;
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border-radius: 6px;
    background: var(--chip);
    color: var(--text);
    font-family: var(--display);
    font-size: 11px;
    letter-spacing: 0;
  }
  .count {
    padding: 0 6px;
    border-radius: 99px;
    background: rgba(255, 255, 255, 0.06);
    color: var(--muted);
    font-size: 11px;
    letter-spacing: 0;
  }
  .badge {
    padding: 0 6px;
    border-radius: 99px;
    background: var(--accent);
    color: var(--accent-ink);
    font-size: 11px;
    font-weight: 600;
  }
  .models {
    padding: 0 4px;
  }
  .group {
    margin-bottom: 14px;
    animation: rise 0.3s var(--ease-out) both;
  }
  .group h3 {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 4px 0 8px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(230px, 1fr));
    gap: 8px;
  }
  .card {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 12px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 12px;
    transition:
      background-color 0.16s ease,
      border-color 0.16s ease,
      box-shadow 0.2s ease;
  }
  .card.on {
    background: var(--accent-bg);
    border-color: rgba(245, 165, 36, 0.55);
    box-shadow: 0 8px 24px -14px rgba(245, 165, 36, 0.6);
  }
  .pic {
    position: relative;
    flex: none;
    display: grid;
    place-items: center;
    width: 48px;
    height: 48px;
    border-radius: 10px;
    background: var(--chip);
    color: var(--muted);
    overflow: hidden;
  }
  .card.on .pic {
    color: var(--accent);
  }
  .dl {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    width: fit-content;
    color: var(--muted);
    font-size: 11px;
  }
  .pic img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
    opacity: 0;
    transition: opacity 0.2s ease;
  }
  .pic img:global(.ok) {
    opacity: 1;
    background: var(--chip);
  }
  .txt {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .txt b {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .nozzles {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .nz {
    padding: 2px 8px;
    border-radius: 99px;
    border: 1px solid var(--card-line);
    background: var(--panel);
    font-size: 11.5px;
    cursor: pointer;
    transition:
      background-color 0.14s ease,
      border-color 0.14s ease,
      color 0.14s ease;
  }
  .nz:hover {
    border-color: #3a414e;
  }
  .nz.on {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-ink);
    font-weight: 600;
  }
  .sub {
    color: var(--muted);
    font-size: 12px;
  }
  .empty {
    padding: 30px;
    text-align: center;
  }
  .more {
    display: block;
    margin: 0 auto 10px;
  }
</style>
