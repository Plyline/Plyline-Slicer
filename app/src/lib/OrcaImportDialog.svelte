<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Import presetów z OrcaSlicera i PrusaSlicera: wybór drukarek, import z pasującymi filamentami i procesami. -->
<script lang="ts">
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import PresetDialog from "./PresetDialog.svelte";
  import Icon from "./Icon.svelte";
  import { api } from "./api";
  import { connectionsToOffer } from "./importConnections";
  import { t, tn } from "./i18n.svelte";
  import type { ConnectionHint, ImportApp, OrcaImported, OrcaScan } from "./api";

  interface Props {
    onclose: () => void;
    /** Po imporcie: identyfikatory zaimportowanych drukarek. */
    onimported: (printers: string[]) => void;
    /** Folder do przeszukania na start (np. dane Bambu Studio); domyślnie instalacje w systemie. */
    initialDir?: string | null;
  }
  let { onclose, onimported, initialDir = null }: Props = $props();

  let dir = $state<string | null>((() => initialDir)());
  let files = $state<string[]>([]);
  /** Zaznaczone własne filamenty/procesy (i profile/drukarki Cury): "app|kind|name". */
  let own = $state<string[]>([]);
  let scan = $state<OrcaScan | null>(null);
  let loading = $state(true);
  let error = $state("");
  let query = $state("");
  let picked = $state<string[]>([]);
  let wholeLibrary = $state(false);
  let importing = $state(false);
  let result = $state<OrcaImported | null>(null);
  let showWarnings = $state(false);
  /** Dodane połączenia (indeksy propozycji) i błąd dodawania. */
  let added = $state<number[]>([]);
  let addError = $state("");

  async function addConnection(c: ConnectionHint, i: number) {
    addError = "";
    try {
      await api.savePrinter(
        { id: "", name: c.name, kind: c.kind, host: c.host, user: c.user ?? null, preset: c.preset, camera_url: null },
        null,
      );
      added = [...added, i];
    } catch (e) {
      addError = String(e);
    }
  }

  const LIMIT = 250;

  async function load() {
    loading = true;
    error = "";
    try {
      scan = await api.orcaScan(dir, files);
      // Własne drukarki i presety użytkownika są zaznaczone na start.
      picked = scan.printers.filter((p) => p.user).map((p) => p.name);
      own = scan.user_presets.map(ownKey);
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }

  onMount(load);

  async function pickDir() {
    const d = await open({
      directory: true,
      title: t("OrcaSlicer or PrusaSlicer folder (user data, installation or profiles)"),
    });
    if (typeof d === "string") {
      dir = d;
      await load();
    }
  }

  async function pickFiles() {
    const f = await open({
      multiple: true,
      title: t("Presets exported from OrcaSlicer, PrusaSlicer or Cura"),
      filters: [
        {
          name: t("OrcaSlicer, PrusaSlicer and Cura presets"),
          extensions: ["json", "orca_printer", "orca_filament", "zip", "ini", "curaprofile", "cfg"],
        },
      ],
    });
    if (Array.isArray(f) && f.length) {
      files = [...new Set([...files, ...f])];
      await load();
    }
  }

  function toggleOwn(key: string) {
    own = own.includes(key) ? own.filter((k) => k !== key) : [...own, key];
  }

  const ownKey = (u: { app: ImportApp; kind: string; name: string }) => `${u.app}|${u.kind}|${u.name}`;
  const kindLabel = (k: string) =>
    k === "filament" ? t("Filament") : k === "process" ? t("Process") : k === "machine" ? t("Printer") : k;
  const APP_LABEL: Record<ImportApp, string> = { orca: "OrcaSlicer", prusa: "PrusaSlicer", cura: "Cura" };

  const filtered = $derived.by(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    return (scan?.printers ?? []).filter((p) => {
      const text = `${p.name} ${p.vendor}`.toLowerCase();
      return words.every((w) => text.includes(w));
    });
  });

  function toggle(name: string) {
    picked = picked.includes(name) ? picked.filter((n) => n !== name) : [...picked, name];
  }

  async function run() {
    importing = true;
    error = "";
    try {
      const userPresets = own.map((k) => {
        const [app, kind, ...name] = k.split("|");
        return { app: app as ImportApp, kind, name: name.join("|") };
      });
      const imported = await api.orcaImport(dir, files, picked, wholeLibrary, userPresets);
      // Połączenia już zapisane w „Moich drukarkach” (ten sam rodzaj i adres) nie są proponowane.
      const known = await api.listPrinters().catch(() => []);
      imported.report.connections = connectionsToOffer(imported.report.connections ?? [], known);
      result = imported;
    } catch (e) {
      error = String(e);
    } finally {
      importing = false;
    }
  }
</script>

<PresetDialog title={t("Import from OrcaSlicer / PrusaSlicer / Cura")} {onclose}>
  <div class="content">
    {#if result}
      {@const r = result.report}
      <div class="summary">
        <div class="done-head">
          <span class="done-icon"><Icon name="check" size={20} stroke={2.4} /></span>
          <h3>{t("Imported")}</h3>
        </div>
        <p class="stats">
          <span>{t("printers:")} <b>{r.printers}</b></span><span>{t("filaments:")} <b>{r.filaments}</b></span><span>{t("processes:")} <b>{r.processes}</b></span>
        </p>
        <p class="sub">
          {t("The presets are in the lists in the “Imported” group and inherit missing settings from the generic presets.")}
          {t("Settings without an equivalent in this slicer: {n}.", { n: Object.keys(r.unmapped).length })}
        </p>
        {#each r.errors as e, i (i)}<div class="callout err"><Icon name="warning" size={15} /><span>{e}</span></div>{/each}
        {#if r.connections?.length}
          <div class="connections">
            <h4>{t("Printer connections")}</h4>
            <p class="sub">{t("Your printers in OrcaSlicer / PrusaSlicer have a network connection. API keys and passwords are not imported – enter them in My printers.")}</p>
            {#each r.connections as c, i (i)}
              <div class="conn">
                <span><b>{c.name}</b> · {c.kind} · {c.host}{c.had_secret ? " · " + t("needs the API key or password") : ""}</span>
                {#if added.includes(i)}
                  <span class="sub">{t("Added")}</span>
                {:else}
                  <button class="small" onclick={() => addConnection(c, i)}>{t("Add to My printers")}</button>
                {/if}
              </div>
            {/each}
            {#if addError}<div class="callout err"><Icon name="warning" size={15} /><span>{addError}</span></div>{/if}
          </div>
        {/if}
        {#if r.warnings.length}
          <button class="small with-icon toggle" class:open={showWarnings} onclick={() => (showWarnings = !showWarnings)}>
            <Icon name="chevron" size={14} />{showWarnings ? t("Hide notes ({n})", { n: r.warnings.length }) : t("Show notes ({n})", { n: r.warnings.length })}
          </button>
          {#if showWarnings}
            <ul class="warnings">{#each r.warnings as w, i (i)}<li>{w}</li>{/each}</ul>
          {/if}
        {/if}
      </div>
    {:else}
      <div class="source">
        {#if loading}
          <span class="sub">{t("Looking for OrcaSlicer and PrusaSlicer profiles…")}</span>
        {:else if scan}
          <span class="sub">
            {#if scan.printers.length}
              {tn(scan.printers.length, "{n} printer|{n} printers")}
              {tn(scan.vendors.length, "from {n} vendor|from {n} vendors")}{scan.user_dir || scan.prusa_data ? " + " + t("your presets") : ""}
            {:else}
              {t("No OrcaSlicer or PrusaSlicer profiles found – choose a folder or file.")}
            {/if}
            <span class="info" title={[...scan.system_dirs, scan.user_dir ?? "", scan.prusa_data ?? ""].filter(Boolean).join("\n")}><Icon name="info" size={14} /></span>
          </span>
        {/if}
        <button
          class="small with-icon"
          onclick={pickFiles}
          title={t(".json, .orca_printer, .orca_filament files from Orca, .ini from PrusaSlicer (preset, config bundle) or .curaprofile, .inst.cfg, .def.json from Cura")}
        ><Icon name="file" size={14} />{t("From file…")}</button>
        <button class="small with-icon" onclick={pickDir}><Icon name="folder" size={14} />{t("Choose folder…")}</button>
        {#if dir}<button class="small" onclick={() => { dir = null; load(); }}>{t("Default")}</button>{/if}
      </div>
      {#if scan?.errors.length}
        <div class="callout err"><Icon name="warning" size={15} /><span>{t("Could not read: {list}", { list: scan.errors.join("; ") })}</span></div>
      {/if}
      {#if files.length}
        <div class="sub files"><Icon name="file" size={13} />{t("Files: {list}", { list: files.map((f) => f.split(/[\\/]/).pop()).join(", ") })}
          <button class="link" onclick={() => { files = []; load(); }}>{t("remove")}</button>
        </div>
      {/if}
      {#if scan?.user_presets.length}
        <details class="own" open>
          <summary><span class="chev"><Icon name="chevron" size={14} /></span>{t("Your filaments and processes ({n}/{total})", { n: own.length, total: scan.user_presets.length })}</summary>
          <div class="own-list">
            {#each scan.user_presets as u (ownKey(u))}
              {@const key = ownKey(u)}
              <label class="row" class:on={own.includes(key)}>
                <input type="checkbox" checked={own.includes(key)} onchange={() => toggleOwn(key)} />
                <span class="name">{u.name}</span>
                <span class="meta">{kindLabel(u.kind)} · {APP_LABEL[u.app]} · {u.source}{u.inherits ? " · " + t("based on “{name}”", { name: u.inherits }) : ""}</span>
              </label>
            {/each}
          </div>
        </details>
      {/if}
      <div class="sub">{t("Printers (matching vendor filaments and processes come with them):")}</div>
      <div class="search">
        <Icon name="search" size={15} />
        <input type="search" placeholder={t("Search printers (e.g. K1 Max 0.4)")} bind:value={query} />
      </div>
      <div class="list">
        {#each filtered.slice(0, LIMIT) as p (p.name)}
          <label class="row" class:user={p.user} class:on={picked.includes(p.name)}>
            <input type="checkbox" checked={picked.includes(p.name)} onchange={() => toggle(p.name)} />
            <span class="name">{p.name}</span>
            {#if p.user}<span class="star" title={t("Your preset")}><Icon name="star" size={12} /></span>{/if}
            <span class="meta">{p.user ? t("Your preset") + " · " : ""}{APP_LABEL[p.app]} · {p.vendor} · {p.nozzle} mm</span>
          </label>
        {/each}
        {#if filtered.length > LIMIT}
          <div class="sub more">{t("…and {n} more – narrow the search.", { n: filtered.length - LIMIT })}</div>
        {/if}
      </div>
      <label class="opt">
        <input type="checkbox" bind:checked={wholeLibrary} />
        {t("Entire Orca filament library")}
        <span class="sub">
          ({scan?.selected_filaments
            ? t("default: printer vendor filaments and {n} enabled in Orca", { n: scan.selected_filaments })
            : t("default: printer vendor filaments")})
        </span>
      </label>
    {/if}
    {#if error}<div class="callout err"><Icon name="warning" size={15} /><span>{error}</span></div>{/if}
  </div>
  {#snippet footer()}
    {#if result}
      <span class="sub grow">{t("Done.")}</span>
      <button class="primary small" onclick={() => onimported(result?.printers ?? [])}>{t("Close")}</button>
    {:else}
      <span class="sub grow">
        {picked.length || own.length
          ? t("Selected: printers {p}, own presets {o}", { p: picked.length, o: own.length })
          : t("Select printers or your own presets.")}
      </span>
      <button class="small" onclick={onclose}>{t("Cancel")}</button>
      <button class="primary small with-icon" onclick={run} disabled={!(picked.length || own.length) || importing}>
        <Icon name="import" size={14} />{importing ? t("Importing…") : t("Import")}
      </button>
    {/if}
  {/snippet}
</PresetDialog>

<style>
  .content {
    grid-row: 1 / -1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 16px 20px;
  }
  .source {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 12px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 12px;
  }
  .source .sub {
    flex: 1;
  }
  .info {
    display: inline-grid;
    vertical-align: -2px;
    margin-left: 4px;
    color: var(--muted);
    cursor: help;
  }
  .with-icon {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .files {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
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
  .list {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 4px;
    background: var(--field);
    border: 1px solid var(--card-line);
    border-radius: 12px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 10px;
    border: 1px solid transparent;
    border-radius: 8px;
    cursor: pointer;
    transition:
      background-color 0.14s ease,
      border-color 0.14s ease;
  }
  .row + .row {
    margin-top: 1px;
  }
  .row:hover {
    background: var(--hover);
  }
  .row.on {
    background: var(--accent-bg);
    border-color: rgba(245, 165, 36, 0.28);
  }
  .row.user .name {
    font-weight: 600;
  }
  .name {
    flex: 1;
    min-width: 0;
  }
  .star {
    display: grid;
    color: var(--accent);
  }
  .meta,
  .sub {
    color: var(--muted);
    font-size: 12px;
  }
  .meta {
    text-align: right;
  }
  .more {
    padding: 8px 10px;
  }
  .own {
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 12px;
    padding: 8px 10px;
  }
  .own summary {
    display: flex;
    align-items: center;
    gap: 6px;
    cursor: pointer;
    list-style: none;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .own summary::-webkit-details-marker {
    display: none;
  }
  .chev {
    display: grid;
    transform: rotate(-90deg);
    transition: transform 0.2s var(--ease-out);
  }
  .own[open] .chev {
    transform: none;
  }
  .own-list {
    max-height: 26vh;
    overflow: auto;
    margin-top: 6px;
  }
  .link {
    background: none;
    border: none;
    color: var(--accent);
    cursor: pointer;
    padding: 0 4px;
    text-decoration: underline;
    text-decoration-color: rgba(245, 165, 36, 0.4);
    text-underline-offset: 2px;
  }
  .link:hover {
    color: var(--accent-hi);
  }
  .opt {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    cursor: pointer;
  }
  .grow {
    flex: 1;
  }
  .summary {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 10px;
    animation: rise 0.4s var(--ease-out) both;
  }
  .done-head {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .done-icon {
    display: grid;
    place-items: center;
    width: 38px;
    height: 38px;
    border-radius: 50%;
    color: var(--ok);
    background: rgba(74, 222, 128, 0.14);
    animation: pop 0.45s var(--ease-spring) both;
  }
  .summary h3 {
    margin: 0;
    font-family: var(--display);
    font-size: 18px;
    font-weight: 600;
  }
  .summary p {
    margin: 0;
  }
  .stats {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .stats span {
    padding: 6px 12px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 10px;
    color: var(--muted);
  }
  .stats b {
    color: var(--text);
    font-family: var(--display);
    font-size: 15px;
    margin-left: 2px;
  }
  .sub {
    line-height: 1.45;
  }
  .toggle :global(svg) {
    transform: rotate(-90deg);
    transition: transform 0.2s var(--ease-out);
  }
  .toggle.open :global(svg) {
    transform: none;
  }
  .warnings {
    align-self: stretch;
    max-height: 50vh;
    overflow: auto;
    margin: 0;
    padding: 10px 12px 10px 28px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 12px;
    font-size: 12px;
    line-height: 1.5;
    color: var(--muted);
  }
  .connections { display: flex; flex-direction: column; gap: 6px; margin-top: 8px; }
  .connections h4 { margin: 0; font-size: 13px; }
  .conn { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
</style>
