<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Import presetów z OrcaSlicera i PrusaSlicera: wybór drukarek, import z pasującymi filamentami i procesami. -->
<script lang="ts">
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import PresetDialog from "./PresetDialog.svelte";
  import { api } from "./api";
  import type { ImportApp, OrcaImported, OrcaScan } from "./api";

  interface Props {
    onclose: () => void;
    /** Po imporcie: identyfikatory zaimportowanych drukarek. */
    onimported: (printers: string[]) => void;
  }
  let { onclose, onimported }: Props = $props();

  let dir = $state<string | null>(null);
  let files = $state<string[]>([]);
  /** Zaznaczone własne filamenty/procesy: "kind|name". */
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

  const LIMIT = 250;

  async function load() {
    loading = true;
    error = "";
    try {
      scan = await api.orcaScan(dir, files);
      // Własne drukarki i presety użytkownika są zaznaczone na start.
      picked = scan.printers.filter((p) => p.user).map((p) => p.name);
      own = scan.user_presets.map((u) => `${u.kind}|${u.name}`);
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
      title: "Folder OrcaSlicera lub PrusaSlicera (dane użytkownika, instalacja albo profile)",
    });
    if (typeof d === "string") {
      dir = d;
      await load();
    }
  }

  async function pickFiles() {
    const f = await open({
      multiple: true,
      title: "Presety wyeksportowane z OrcaSlicera lub PrusaSlicera",
      filters: [
        { name: "Presety Orca i PrusaSlicer", extensions: ["json", "orca_printer", "orca_filament", "zip", "ini"] },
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

  const KIND_LABEL: Record<string, string> = { filament: "Filament", process: "Proces" };
  const APP_LABEL: Record<ImportApp, string> = { orca: "OrcaSlicer", prusa: "PrusaSlicer" };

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
        const i = k.indexOf("|");
        return { kind: k.slice(0, i), name: k.slice(i + 1) };
      });
      result = await api.orcaImport(dir, files, picked, wholeLibrary, userPresets);
    } catch (e) {
      error = String(e);
    } finally {
      importing = false;
    }
  }
</script>

<PresetDialog title="Import z OrcaSlicera / PrusaSlicera" {onclose}>
  <div class="content">
    {#if result}
      {@const r = result.report}
      <div class="summary">
        <h3>Zaimportowano</h3>
        <p>
          drukarki: <b>{r.printers}</b> · filamenty: <b>{r.filaments}</b> · procesy: <b>{r.processes}</b>
        </p>
        <p class="sub">
          Presety są na listach w grupie „Importowane” i dziedziczą brakujące ustawienia po presetach ogólnych.
          Ustawień bez odpowiednika w tym slicerze: {Object.keys(r.unmapped).length}.
        </p>
        {#each r.errors as e, i (i)}<div class="err">{e}</div>{/each}
        {#if r.warnings.length}
          <button class="small" onclick={() => (showWarnings = !showWarnings)}>
            {showWarnings ? "Ukryj" : "Pokaż"} uwagi ({r.warnings.length})
          </button>
          {#if showWarnings}
            <ul class="warnings">{#each r.warnings as w, i (i)}<li>{w}</li>{/each}</ul>
          {/if}
        {/if}
      </div>
    {:else}
      <div class="source">
        {#if loading}
          <span class="sub">Szukam profili OrcaSlicera i PrusaSlicera…</span>
        {:else if scan}
          <span class="sub">
            {#if scan.printers.length}
              {scan.printers.length} drukarek od {scan.vendors.length} producentów{scan.user_dir || scan.prusa_data ? " + Twoje presety" : ""}
            {:else}
              Nie znaleziono profili OrcaSlicera ani PrusaSlicera – wskaż folder albo plik.
            {/if}
            <span title={[...scan.system_dirs, scan.user_dir ?? "", scan.prusa_data ?? ""].filter(Boolean).join("\n")}>ⓘ</span>
          </span>
        {/if}
        <button
          class="small"
          onclick={pickFiles}
          title="Pliki .json, .orca_printer, .orca_filament z Orca albo .ini z PrusaSlicera (preset, paczka konfiguracji)"
        >Z pliku…</button>
        <button class="small" onclick={pickDir}>Wskaż folder…</button>
        {#if dir}<button class="small" onclick={() => { dir = null; load(); }}>Domyślny</button>{/if}
      </div>
      {#if scan?.errors.length}
        <div class="err">Nie odczytano: {scan.errors.join("; ")}</div>
      {/if}
      {#if files.length}
        <div class="sub">Pliki: {files.map((f) => f.split(/[\\/]/).pop()).join(", ")}
          <button class="link" onclick={() => { files = []; load(); }}>usuń</button>
        </div>
      {/if}
      {#if scan?.user_presets.length}
        <details class="own" open>
          <summary>Twoje filamenty i procesy ({own.length}/{scan.user_presets.length})</summary>
          <div class="own-list">
            {#each scan.user_presets as u (u.kind + u.name)}
              {@const key = `${u.kind}|${u.name}`}
              <label class="row">
                <input type="checkbox" checked={own.includes(key)} onchange={() => toggleOwn(key)} />
                <span class="name">{u.name}</span>
                <span class="meta">{KIND_LABEL[u.kind]} · {APP_LABEL[u.app]} · {u.source}{u.inherits ? ` · na bazie „${u.inherits}”` : ""}</span>
              </label>
            {/each}
          </div>
        </details>
      {/if}
      <div class="sub">Drukarki (z nimi przyjdą pasujące filamenty i procesy producenta):</div>
      <input class="search" type="search" placeholder="Szukaj drukarki (np. K1 Max 0.4)" bind:value={query} />
      <div class="list">
        {#each filtered.slice(0, LIMIT) as p (p.name)}
          <label class="row" class:user={p.user}>
            <input type="checkbox" checked={picked.includes(p.name)} onchange={() => toggle(p.name)} />
            <span class="name">{p.name}</span>
            <span class="meta">{p.user ? "Twój preset · " : ""}{APP_LABEL[p.app]} · {p.vendor} · {p.nozzle} mm</span>
          </label>
        {/each}
        {#if filtered.length > LIMIT}
          <div class="sub more">…i {filtered.length - LIMIT} więcej – zawęź wyszukiwanie.</div>
        {/if}
      </div>
      <label class="opt">
        <input type="checkbox" bind:checked={wholeLibrary} />
        Cała biblioteka filamentów Orca
        <span class="sub">
          (domyślnie: filamenty producenta drukarki{scan?.selected_filaments ? ` i ${scan.selected_filaments} włączonych w Orca` : ""})
        </span>
      </label>
    {/if}
    {#if error}<div class="err">{error}</div>{/if}
  </div>
  {#snippet footer()}
    {#if result}
      <span class="sub grow">Gotowe.</span>
      <button class="primary small" onclick={() => onimported(result?.printers ?? [])}>Zamknij</button>
    {:else}
      <span class="sub grow">
        {picked.length || own.length
          ? `Wybrano: drukarki ${picked.length}, własne presety ${own.length}`
          : "Zaznacz drukarki albo własne presety."}
      </span>
      <button class="small" onclick={onclose}>Anuluj</button>
      <button class="primary small" onclick={run} disabled={!(picked.length || own.length) || importing}>
        {importing ? "Importuję…" : "Importuj"}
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
    gap: 8px;
    padding: 12px 14px;
  }
  .source {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .source .sub {
    flex: 1;
  }
  .search {
    width: 100%;
  }
  .list {
    flex: 1;
    min-height: 0;
    overflow: auto;
    border: 1px solid var(--line);
    border-radius: 6px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 8px;
    cursor: pointer;
  }
  .row:hover {
    background: rgba(255, 255, 255, 0.04);
  }
  .row.user .name {
    font-weight: 600;
  }
  .name {
    flex: 1;
  }
  .meta,
  .sub {
    color: var(--muted);
    font-size: 12px;
  }
  .more {
    padding: 6px 8px;
  }
  .own summary {
    cursor: pointer;
    font-weight: 600;
  }
  .own-list {
    max-height: 26vh;
    overflow: auto;
    border: 1px solid var(--line);
    border-radius: 6px;
    margin-top: 4px;
  }
  .link {
    background: none;
    border: none;
    color: var(--accent, #6aa9ff);
    cursor: pointer;
    padding: 0 4px;
  }
  .opt {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .err {
    color: #ff8a8a;
    font-size: 12px;
  }
  .grow {
    flex: 1;
  }
  .summary h3 {
    margin: 0 0 6px;
  }
  .warnings {
    max-height: 50vh;
    overflow: auto;
    font-size: 12px;
    color: var(--muted);
  }
</style>
