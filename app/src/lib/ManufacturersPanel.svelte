<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Producenci: które pakiety presetów producentów wczytywać (lista z nazwą, liczbą drukarek
     i rozmiarem, wyszukiwanie, zaznacz wszystkie). Zastosowanie wczytuje bibliotekę od nowa;
     pakiety używanych presetów zostają wczytane. Część menedżera presetów. -->
<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "./Icon.svelte";
  import { api } from "./api";
  import type { VendorPackages } from "./api";
  import { t, tn } from "./i18n.svelte";
  import {
    checkedTotals,
    formatSize,
    initialChecked,
    keptAnyway,
    searchVendors,
    selectionChanged,
    selectionPayload,
    toggleAll,
  } from "./vendorSelection";

  interface Props {
    /** Bieżący wybór presetów w oknie głównym (producenci tych presetów zostają włączeni). */
    inUse: string[];
    /** Po zmianie biblioteki. */
    onchanged: () => Promise<void>;
  }
  let { inUse, onchanged }: Props = $props();

  let data = $state<VendorPackages | null>(null);
  let checked = $state<string[]>([]);
  let query = $state("");
  let busy = $state(false);
  let error = $state("");
  let message = $state("");

  function show(d: VendorPackages) {
    data = d;
    checked = initialChecked(d.vendors);
  }
  onMount(async () => {
    try {
      show(await api.vendorPackages(inUse));
    } catch (e) {
      error = String(e);
    }
  });

  const list = $derived(data?.vendors ?? []);
  const shown = $derived(searchVendors(list, query));
  const allShown = $derived(shown.filter((v) => !v.always).every((v) => checked.includes(v.id)));
  const changed = $derived(!!data && selectionChanged(list, data.all, checked));
  const kept = $derived(keptAnyway(list, checked));
  const totals = $derived(checkedTotals(list, checked));

  function toggle(id: string) {
    checked = checked.includes(id) ? checked.filter((x) => x !== id) : [...checked, id];
  }

  async function apply() {
    if (!data) return;
    busy = true;
    error = "";
    message = "";
    const wanted = selectionPayload(list, checked);
    let d: VendorPackages;
    try {
      d = await api.setEnabledVendors(wanted, inUse);
    } catch (e) {
      error = String(e);
      busy = false;
      return;
    }
    show(d);
    const stay = d.vendors.filter((v) => !v.always && wanted !== null && !wanted.includes(v.id) && (v.enabled || v.loaded));
    message = stay.length
      ? t("Saved. Still loaded because presets in use need them: {list}", { list: stay.map((v) => v.name).join(", ") })
      : t("Saved – the preset library was reloaded.");
    // Zapis się udał; błąd odświeżenia okna głównego to osobny komunikat.
    try {
      await onchanged();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="panel">
  <section>
    <header>
      <h3>{t("Manufacturers")}</h3>
      <span class="sub">{t("Only presets of the chosen manufacturers are loaded and listed. Fewer manufacturers – faster start.")}</span>
    </header>
    <div class="tools">
      <div class="search">
        <Icon name="search" size={14} />
        <input type="search" placeholder={t("Search manufacturers")} bind:value={query} aria-label={t("Search manufacturers")} />
      </div>
      <label class="all">
        <input type="checkbox" checked={allShown} onchange={() => (checked = toggleAll(checked, shown, !allShown))} disabled={busy || !shown.length} />
        <span class="sub">{t("Select all")}</span>
      </label>
    </div>
    {#if !data && !error}
      <div class="sub">{t("Loading…")}</div>
    {:else}
      <div class="list">
        {#each shown as v (v.id)}
          <label class="row" class:on={v.always || checked.includes(v.id)} class:fixed={v.always}>
            <input type="checkbox" checked={v.always || checked.includes(v.id)} disabled={v.always || busy} onchange={() => toggle(v.id)} />
            <span class="main">
              <span class="name">
                <b>{v.name}</b>
                {#if v.always}<span class="badge">{t("always on")}</span>{/if}
                {#if !v.enabled && v.loaded}
                  <span class="badge" title={v.needed_by.join(", ")}>{t("loaded – presets need it")}</span>
                {/if}
                {#if v.from_cache}<span class="badge">{t("updated")}</span>{/if}
              </span>
              <span class="sub">
                {#if v.always}{t("Base presets shared by all printers")}{:else}{tn(v.printers, "{n} printer|{n} printers")}{/if}
                · {formatSize(v.size)}{#if v.version} · <span class="mono">{v.version}</span>{/if}
              </span>
            </span>
          </label>
        {:else}
          <div class="sub">{t("Nothing matches the search.")}</div>
        {/each}
      </div>
    {/if}
    {#each kept as k (k.vendor.id)}
      <div class="callout warn">
        <Icon name="info" size={15} />
        <span>{t("{vendor} stays loaded – used by: {presets}", { vendor: k.vendor.name, presets: k.presets.slice(0, 5).join(", ") + (k.presets.length > 5 ? "…" : "") })}</span>
      </div>
    {/each}
    <div class="foot">
      <span class="sub grow">
        {t("{vendors} manufacturers, {printers} printers, {size}", { vendors: totals.vendors, printers: totals.printers, size: formatSize(totals.size) })}
      </span>
      <button class="small" onclick={() => data && (checked = initialChecked(list))} disabled={busy || !changed}>{t("Undo changes")}</button>
      <button class="primary small with-icon" onclick={apply} disabled={busy || !changed}><Icon name="check" size={14} />{t("Apply")}</button>
    </div>
  </section>

  {#if error}<div class="callout err"><Icon name="warning" size={15} /><span>{error}</span></div>{/if}
  {#if message}<div class="callout ok"><Icon name="check" size={15} /><span>{message}</span></div>{/if}
</div>

<style>
  .panel {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px 12px;
    background: var(--field);
    border: 1px solid var(--card-line);
    border-radius: 11px;
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  header .sub {
    flex: 1;
    min-width: 140px;
  }
  h3 {
    margin: 0;
    font-size: 13px;
    font-weight: 600;
  }
  .sub {
    color: var(--muted);
    font-size: 12px;
    line-height: 1.45;
  }
  .mono {
    font-family: var(--mono);
    font-size: 11.5px;
  }
  .tools {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .search {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--muted);
  }
  .search input {
    flex: 1;
  }
  .all {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    cursor: pointer;
  }
  .list {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 4px;
  }
  .row {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 6px 8px;
    border-radius: 8px;
    background: rgba(255, 255, 255, 0.03);
    cursor: pointer;
  }
  .row.on {
    background: rgba(245, 165, 36, 0.08);
  }
  .row.fixed {
    cursor: default;
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 12.5px;
  }
  .name {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 5px;
  }
  .badge {
    padding: 1px 6px;
    border-radius: 6px;
    background: rgba(245, 165, 36, 0.16);
    color: var(--accent);
    font-size: 11px;
  }
  .foot {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .grow {
    flex: 1;
  }
  .with-icon {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
</style>
