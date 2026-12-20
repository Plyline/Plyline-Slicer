<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Producenci: które pakiety presetów producentów wczytywać (lista z nazwą, liczbą drukarek
     i rozmiarem, wyszukiwanie, zaznacz wszystkie) oraz pakiety z wydania presetów, których nie ma
     (mały instalator) – zaznaczone są pobierane podpisaną ścieżką aktualizacji i włączane.
     Zastosowanie wczytuje bibliotekę od nowa; pakiety używanych presetów zostają wczytane.
     Część menedżera presetów. -->
<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import Icon from "./Icon.svelte";
  import { api } from "./api";
  import type { OnlineVendors, VendorDownloadProgress, VendorPackages } from "./api";
  import { t, tn } from "./i18n.svelte";
  import {
    availableUpdates,
    checkedTotals,
    downloadable,
    downloadRefs,
    downloadTotals,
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
  let online = $state<OnlineVendors | null>(null);
  let onlineLoading = $state(false);
  let checked = $state<string[]>([]);
  let query = $state("");
  let busy = $state(false);
  let error = $state("");
  let message = $state("");
  let progress = $state<VendorDownloadProgress | null>(null);

  function show(d: VendorPackages) {
    data = d;
    checked = initialChecked(d.vendors);
  }
  /** Pakiety z wydania presetów (indeks pobierany przy otwarciu sekcji; błąd sieci nie przeszkadza
   *  w zarządzaniu zainstalowanymi). */
  /** Numer ostatniego wczytania – starsza odpowiedź nie nadpisuje nowszej. */
  let onlineSeq = 0;
  async function loadOnline(refresh: boolean) {
    const seq = ++onlineSeq;
    onlineLoading = true;
    let next: OnlineVendors;
    try {
      next = await api.onlineVendors(refresh);
    } catch (e) {
      next = { packages: [], error: String(e), has_catalog: false, catalog_error: null, vendors: null, rev: 0 };
    }
    if (seq !== onlineSeq) return;
    online = next;
    onlineLoading = false;
  }
  onMount(async () => {
    loadOnline(false);
    try {
      show(await api.vendorPackages(inUse));
    } catch (e) {
      error = String(e);
    }
  });

  const list = $derived(data?.vendors ?? []);
  const avail = $derived(online && data ? downloadable(online.packages, list) : []);
  const updates = $derived(online ? availableUpdates(online.packages, list) : new Map<string, string>());
  const shown = $derived(searchVendors(list, query));
  const shownAvail = $derived(searchVendors(avail, query));
  const allShown = $derived(shown.filter((v) => !v.always).every((v) => checked.includes(v.id)));
  const downloads = $derived(downloadTotals(avail, checked));
  const changed = $derived(!!data && (selectionChanged(list, data.all, checked) || downloads.count > 0));
  const kept = $derived(keptAnyway(list, checked));
  const totals = $derived(checkedTotals(list, checked));

  function toggle(id: string) {
    checked = checked.includes(id) ? checked.filter((x) => x !== id) : [...checked, id];
  }

  /** Pobiera zaznaczone pakiety (dokładnie wpisy z listy), potem zapisuje wybór producentów. */
  async function apply() {
    if (!data) return;
    busy = true;
    error = "";
    message = "";
    const refs = downloadRefs(avail, checked);
    let downloaded: string[] = [];
    let saved = false;
    if (refs.length) {
      let stop = () => {};
      try {
        stop = await listen<VendorDownloadProgress>("vendor-download", (e) => (progress = e.payload));
        const r = await api.installVendorPackages(refs, true);
        downloaded = r.installed;
        if (r.errors.length) error = t("Some packages could not be downloaded: {list}", { list: r.errors.join("; ") });
      } catch (e) {
        error = String(e);
      } finally {
        stop();
        progress = null;
      }
    }
    let d: VendorPackages;
    try {
      const fresh = await api.vendorPackages(inUse);
      if (refs.length) {
        // Zainstalowane według stanu po pobieraniu (także gdy polecenie zgłosiło błąd po
        // zainstalowaniu części pakietów); nieudane pobrania nie trafiają do wyboru producentów.
        const now = new Set(fresh.vendors.map((v) => v.id));
        downloaded = refs.map((r) => r.id).filter((id) => now.has(id));
        checked = checked.filter((id) => !refs.some((r) => r.id === id) || now.has(id));
      }
      saved = selectionChanged(fresh.vendors, fresh.all, checked);
      d = saved ? await api.setEnabledVendors(selectionPayload(fresh.vendors, checked), inUse) : fresh;
    } catch (e) {
      error = error ? `${error}\n${e}` : String(e);
      busy = false;
      return;
    }
    const wanted = selectionPayload(d.vendors, checked);
    show(d);
    loadOnline(false);
    const stay = d.vendors.filter((v) => !v.always && wanted !== null && !wanted.includes(v.id) && (v.enabled || v.loaded));
    const parts: string[] = [];
    if (downloaded.length) {
      const names = d.vendors.filter((v) => downloaded.includes(v.id)).map((v) => v.name);
      parts.push(t("Downloaded and turned on: {list}.", { list: names.join(", ") }));
    }
    if (saved || downloaded.length)
      parts.push(
        stay.length
          ? t("Saved. Still loaded because presets in use need them: {list}", { list: stay.map((v) => v.name).join(", ") })
          : t("Saved – the preset library was reloaded."),
      );
    message = parts.join(" ");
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
                {#if v.from_cache && !v.bundled}<span class="badge">{t("downloaded")}</span>
                {:else if v.from_cache}<span class="badge">{t("updated")}</span>{/if}
                {#if updates.get(v.id)}
                  <span class="badge new" title={t("Install it under Updates & snapshots (with a review of the changes).")}>
                    {t("update {version} available", { version: updates.get(v.id) ?? "" })}
                  </span>
                {/if}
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
  </section>

  <section>
    <header>
      <h3>{t("Available to download")}</h3>
      <span class="sub">{t("Manufacturers whose presets are not installed. Check them and press Apply – the signed packages are downloaded, checked and turned on.")}</span>
      <button class="small with-icon" onclick={() => loadOnline(true)} disabled={busy || onlineLoading} title={t("Check the preset release again")}>
        <Icon name="refresh" size={13} />{t("Refresh")}
      </button>
    </header>
    {#if onlineLoading && !online}
      <div class="sub">{t("Checking which manufacturers can be downloaded…")}</div>
    {:else if online?.error}
      <div class="callout warn">
        <Icon name="warning" size={15} />
        <span>{t("Manufacturers that are not installed cannot be listed right now: {error}", { error: online.error })}</span>
      </div>
    {:else if online && !avail.length}
      <div class="sub">{t("Every manufacturer of the preset release is installed.")}</div>
    {:else}
      <div class="list">
        {#each shownAvail as p (p.id)}
          <label class="row" class:on={checked.includes(p.id)}>
            <input type="checkbox" checked={checked.includes(p.id)} disabled={busy} onchange={() => toggle(p.id)} />
            <span class="main">
              <span class="name">
                <b>{p.name}</b>
                <span class="badge muted">{t("not installed")}</span>
                {#if !p.signed}<span class="badge err">{t("unsigned")}</span>{/if}
              </span>
              <span class="sub">
                {#if p.printers !== null}{tn(p.printers, "{n} printer|{n} printers")} · {/if}{t("download {size}", { size: formatSize(p.size) })} · <span class="mono">{p.version}</span>
              </span>
            </span>
          </label>
        {:else}
          <div class="sub">{t("Nothing matches the search.")}</div>
        {/each}
      </div>
    {/if}
  </section>

  {#if progress && progress.phase === "download"}
    <div class="callout info">
      <Icon name="import" size={15} />
      <span>{t("Downloading {name} ({n} of {total})…", { name: progress.name, n: progress.done + 1, total: progress.total })}</span>
    </div>
  {/if}
  <div class="foot">
    <span class="sub grow">
      {t("{vendors} manufacturers, {printers} printers, {size}", { vendors: totals.vendors, printers: totals.printers, size: formatSize(totals.size) })}
      {#if downloads.count}
        · {tn(downloads.count, "{n} to download|{n} to download")} ({formatSize(downloads.size)})
      {/if}
    </span>
    <button class="small" onclick={() => data && (checked = initialChecked(list))} disabled={busy || !changed}>{t("Undo changes")}</button>
    <button class="primary small with-icon" onclick={apply} disabled={busy || !changed}>
      <Icon name={downloads.count ? "import" : "check"} size={14} />{downloads.count ? t("Download and apply") : t("Apply")}
    </button>
  </div>

  {#if error}<div class="callout err"><Icon name="warning" size={15} /><span class="pre">{error}</span></div>{/if}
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
  .badge.muted {
    background: rgba(255, 255, 255, 0.06);
    color: var(--muted);
  }
  .badge.new {
    background: rgba(74, 222, 128, 0.12);
    color: var(--ok);
  }
  .badge.err {
    background: rgba(239, 107, 107, 0.14);
    color: #f59a9a;
  }
  .pre {
    white-space: pre-wrap;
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
