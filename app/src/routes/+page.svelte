<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<script lang="ts">
  import { onMount } from "svelte";
  import BedView from "$lib/BedView.svelte";
  import SettingsPanel from "$lib/SettingsPanel.svelte";
  import { api, first } from "$lib/api";
  import type { Changes, LibraryInfo, PresetSummary, PresetType, ResolvedConfig, SettingDef } from "$lib/api";

  type Tab = "printer" | "filament" | "process";
  const TABS: { id: Tab; label: string }[] = [
    { id: "printer", label: "Drukarka" },
    { id: "filament", label: "Filament" },
    { id: "process", label: "Proces" },
  ];

  let schema = $state<SettingDef[]>([]);
  let library = $state<LibraryInfo | null>(null);
  let printer = $state("");
  let filament = $state("");
  let process = $state("");
  let compatible = $state<{ filaments: string[]; processes: string[] }>({ filaments: [], processes: [] });
  let changes = $state<Changes>({});
  let config = $state<ResolvedConfig | null>(null);
  let error = $state("");
  let tab = $state<Tab>("process");
  let saveName = $state("");
  let saveMessage = $state("");

  const presets = $derived(library?.presets ?? []);
  const byId = $derived(new Map(presets.map((p) => [p.id, p])));
  const names = $derived(Object.fromEntries(presets.map((p) => [p.id, p.name])));
  const printers = $derived(presets.filter((p) => p.kind === "printer"));
  const ownerOf = $derived(new Map(schema.map((d) => [d.key, d.owner])));
  const changedIn = (owner: PresetType) => Object.keys(changes).filter((k) => ownerOf.get(k) === owner);
  const selectedFor: Record<Tab, () => string> = {
    printer: () => printer,
    filament: () => filament,
    process: () => process,
  };

  const value = (key: string) => first(config?.entries[key])?.value;
  const bed = $derived({
    shape: String(value("bed_shape") ?? "rectangle"),
    x: Number(value("bed_size_x") ?? 220),
    y: Number(value("bed_size_y") ?? 220),
    h: Number(value("max_print_height") ?? 250),
  });
  const errors = $derived((config?.diagnostics ?? []).filter((d) => d.severity === "error"));

  async function loadLibrary() {
    library = await api.presets();
  }

  onMount(async () => {
    try {
      [schema] = await Promise.all([api.schema(), loadLibrary()]);
      printer = printers[0]?.id ?? "";
    } catch (e) {
      error = String(e);
    }
  });

  // Zmiana drukarki → lista kompatybilnych filamentów i procesów.
  $effect(() => {
    const p = printer;
    if (!p) return;
    api.compatible(p).then((c) => {
      if (p !== printer) return;
      compatible = c;
      if (!c.filaments.includes(filament)) filament = c.filaments[0] ?? "";
      if (!c.processes.includes(process)) process = c.processes[0] ?? "";
    });
  });

  // Każda zmiana wyboru lub wartości → ponowne rozwiązanie konfiguracji.
  let request = 0;
  $effect(() => {
    const p = printer;
    const f = filament;
    const pr = process;
    const ch = $state.snapshot(changes);
    if (!p) return;
    const id = ++request;
    api
      .resolve(p, f ? [f] : [], pr || null, ch)
      .then((c) => {
        if (id !== request) return;
        config = c;
        error = "";
      })
      .catch((e) => {
        if (id === request) error = String(e);
      });
  });

  function setValue(key: string, v: unknown) {
    changes = { ...changes, [key]: v };
  }

  function resetValue(key: string) {
    const { [key]: _, ...rest } = changes;
    changes = rest;
  }

  function discard(owner: PresetType) {
    changes = Object.fromEntries(Object.entries(changes).filter(([k]) => ownerOf.get(k) !== owner));
  }

  async function save(owner: Tab) {
    const parent = selectedFor[owner]();
    const keys = changedIn(owner);
    if (!parent || !saveName.trim() || keys.length === 0) return;
    try {
      const subset = Object.fromEntries(keys.map((k) => [k, changes[k]]));
      const id = await api.saveUserPreset(parent, saveName.trim(), subset);
      await loadLibrary();
      if (owner === "printer") printer = id;
      if (owner === "filament") filament = id;
      if (owner === "process") process = id;
      if (owner !== "printer") {
        const c = await api.compatible(printer);
        compatible = c;
      }
      discard(owner);
      saveMessage = `Zapisano „${saveName.trim()}”`;
      saveName = "";
    } catch (e) {
      saveMessage = `Błąd zapisu: ${e}`;
    }
  }

  function grouped(ids: string[]): [string, PresetSummary[]][] {
    const list = ids.map((id) => byId.get(id)).filter((p): p is PresetSummary => !!p);
    return [
      ["Moje presety", list.filter((p) => p.origin === "user")],
      ["Systemowe", list.filter((p) => p.origin === "system")],
    ].filter(([, l]) => (l as PresetSummary[]).length > 0) as [string, PresetSummary[]][];
  }
</script>

<div class="app">
  <header>
    <div class="brand">Slicer</div>
    <div class="pickers">
      <label>
        <span>Drukarka{#if changedIn("printer").length}<b>•</b>{/if}</span>
        <select bind:value={printer}>
          {#each grouped(printers.map((p) => p.id)) as [group, items] (group)}
            <optgroup label={group}>
              {#each items as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
            </optgroup>
          {/each}
        </select>
      </label>
      <label>
        <span>Filament{#if changedIn("filament").length}<b>•</b>{/if}</span>
        <select bind:value={filament}>
          {#each grouped(compatible.filaments) as [group, items] (group)}
            <optgroup label={group}>
              {#each items as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
            </optgroup>
          {/each}
        </select>
      </label>
      <label>
        <span>Proces{#if changedIn("process").length}<b>•</b>{/if}</span>
        <select bind:value={process}>
          {#each grouped(compatible.processes) as [group, items] (group)}
            <optgroup label={group}>
              {#each items as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
            </optgroup>
          {/each}
        </select>
      </label>
    </div>
  </header>

  {#if error || library?.diagnostics.length || errors.length}
    <div class="banner">
      {#if error}<div>{error}</div>{/if}
      {#each library?.diagnostics ?? [] as d, i (i)}<div>{d.message}</div>{/each}
      {#each errors as d, i (i)}<div>{d.key ? `${d.key}: ` : ""}{d.message}</div>{/each}
    </div>
  {/if}

  <main>
    <section class="viewport">
      <BedView shape={bed.shape} sizeX={bed.x} sizeY={bed.y} height={bed.h} />
      <div class="overlay">
        <strong>{names[printer] ?? "—"}</strong>
        <span>{bed.x} × {bed.y} × {bed.h} mm · {String(value("gcode_flavor") ?? "")} · dysza {String(value("nozzle_diameter") ?? "")} mm</span>
      </div>
    </section>

    <aside>
      <nav>
        {#each TABS as t (t.id)}
          <button class:active={tab === t.id} onclick={() => (tab = t.id)}>
            {t.label}
            {#if changedIn(t.id).length}<span class="count">{changedIn(t.id).length}</span>{/if}
          </button>
        {/each}
      </nav>

      {#if config}
        <div class="preset-line">
          {names[selectedFor[tab]()] ?? "brak presetu"}
          {#if byId.get(selectedFor[tab]())?.origin === "system" && !byId.get(selectedFor[tab]())?.verified}
            <span class="unverified" title="Wartości orientacyjne, jeszcze niezweryfikowane na drukarce">niezweryfikowany</span>
          {/if}
        </div>
        <SettingsPanel
          owner={tab}
          {schema}
          entries={config.entries}
          diagnostics={config.diagnostics}
          {changes}
          presetNames={names}
          onchange={setValue}
          onreset={resetValue}
        />
      {/if}

      <footer>
        {#if changedIn(tab).length}
          <form onsubmit={(e) => { e.preventDefault(); save(tab); }}>
            <input type="text" placeholder="Nazwa nowego presetu" bind:value={saveName} />
            <button type="submit" class="primary" disabled={!saveName.trim()}>Zapisz jako nowy</button>
            <button type="button" onclick={() => discard(tab)}>Odrzuć zmiany</button>
          </form>
        {:else if saveMessage}
          <span class="msg">{saveMessage}</span>
        {:else}
          <span class="msg">Zmień wartość, żeby utworzyć własny preset na bazie wybranego.</span>
        {/if}
      </footer>
    </aside>
  </main>
</div>

<style>
  .app {
    display: grid;
    grid-template-rows: auto auto 1fr;
    height: 100vh;
  }
  header {
    display: flex;
    align-items: center;
    gap: 24px;
    padding: 8px 14px;
    background: var(--panel);
    border-bottom: 1px solid var(--line);
  }
  .brand {
    font-weight: 700;
    letter-spacing: 0.02em;
    color: var(--accent);
  }
  .pickers {
    display: flex;
    gap: 12px;
    flex: 1;
  }
  .pickers label {
    display: flex;
    flex-direction: column;
    gap: 2px;
    flex: 1;
    max-width: 320px;
  }
  .pickers span {
    font-size: 11px;
    color: var(--muted);
  }
  .pickers b {
    color: var(--accent);
    margin-left: 4px;
  }
  .banner {
    padding: 6px 14px;
    font-size: 12.5px;
    color: var(--danger);
    background: #2a1a1c;
    border-bottom: 1px solid var(--line);
    max-height: 96px;
    overflow-y: auto;
  }
  main {
    display: grid;
    grid-template-columns: 1fr 460px;
    min-height: 0;
  }
  .viewport {
    position: relative;
    min-width: 0;
  }
  .overlay {
    position: absolute;
    left: 14px;
    top: 12px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 12px;
    color: var(--muted);
    pointer-events: none;
  }
  .overlay strong {
    color: var(--text);
    font-size: 14px;
  }
  aside {
    display: grid;
    grid-template-rows: auto auto auto 1fr auto;
    min-height: 0;
    background: var(--panel);
    border-left: 1px solid var(--line);
  }
  aside > :global(.groups) {
    min-height: 0;
  }
  nav {
    display: flex;
    border-bottom: 1px solid var(--line);
  }
  nav button {
    flex: 1;
    padding: 10px 0;
    background: none;
    border: none;
    border-bottom: 2px solid transparent;
    color: var(--muted);
    cursor: pointer;
  }
  nav button.active {
    color: var(--text);
    border-bottom-color: var(--accent);
  }
  .count {
    margin-left: 6px;
    padding: 0 6px;
    border-radius: 999px;
    font-size: 11px;
    background: var(--accent-bg);
    color: var(--accent);
  }
  .preset-line {
    padding: 10px 12px 0;
    font-weight: 600;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .unverified {
    font-size: 10.5px;
    font-weight: 400;
    color: var(--warn);
    border: 1px solid currentColor;
    border-radius: 999px;
    padding: 0 6px;
  }
  footer {
    padding: 10px 12px;
    border-top: 1px solid var(--line);
    min-height: 52px;
    display: flex;
    align-items: center;
  }
  footer form {
    display: flex;
    gap: 6px;
    width: 100%;
  }
  footer input {
    flex: 1;
  }
  footer button {
    padding: 4px 10px;
    border-radius: 6px;
    border: 1px solid var(--line);
    background: var(--chip);
    cursor: pointer;
    font-size: 13px;
  }
  footer button.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: #1b1206;
    font-weight: 600;
  }
  footer button:disabled {
    opacity: 0.5;
    cursor: default;
  }
  .msg {
    font-size: 12px;
    color: var(--muted);
  }
</style>
