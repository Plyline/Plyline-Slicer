<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<script lang="ts">
  import { onMount } from "svelte";
  import { open, save as saveDialog } from "@tauri-apps/plugin-dialog";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import BedView from "$lib/BedView.svelte";
  import SettingsPanel from "$lib/SettingsPanel.svelte";
  import { api, first, formatTime, ROLE_INFO } from "$lib/api";
  import type {
    Changes,
    LibraryInfo,
    ModelInfo,
    PresetSummary,
    PresetType,
    ResolvedConfig,
    Role,
    SettingDef,
    SliceSummary,
  } from "$lib/api";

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

  // Model, cięcie i podgląd.
  let model = $state<ModelInfo | null>(null);
  let modelPath = $state("");
  let sliced = $state<SliceSummary | null>(null);
  let showPreview = $state(true);
  let layer = $state(0);
  let busy = $state("");
  let notice = $state("");
  let dragging = $state(false);
  let roles = $state<Record<Role, boolean>>(
    Object.fromEntries(Object.keys(ROLE_INFO).map((r) => [r, true])) as Record<Role, boolean>,
  );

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
  const centered = $derived(bed.shape === "circle" || value("bed_origin") === "center");
  const modelCenter = $derived<[number, number]>(centered ? [0, 0] : [bed.x / 2, bed.y / 2]);
  const fits = $derived(
    !model ||
      (centered && bed.shape === "circle"
        ? Math.hypot(model.size[0], model.size[1]) / 2 <= bed.x / 2
        : model.size[0] <= bed.x && model.size[1] <= bed.y) && model.size[2] <= bed.h,
  );
  const errors = $derived((config?.diagnostics ?? []).filter((d) => d.severity === "error"));

  const SELECTION_KEY = "slicer.selection";

  function loadSelection(): { printer?: string; filament?: string; process?: string } {
    try {
      return JSON.parse(localStorage.getItem(SELECTION_KEY) ?? "{}");
    } catch {
      return {};
    }
  }

  // Zapamiętanie wyboru po każdej zmianie.
  $effect(() => {
    const sel = { printer, filament, process };
    if (sel.printer) localStorage.setItem(SELECTION_KEY, JSON.stringify(sel));
  });

  async function loadLibrary() {
    library = await api.presets();
  }

  onMount(async () => {
    try {
      [schema] = await Promise.all([api.schema(), loadLibrary()]);
      // Ostatni wybór z poprzedniej sesji (jeśli presety nadal istnieją).
      const saved = loadSelection();
      printer = saved.printer && byId.get(saved.printer)?.kind === "printer" ? saved.printer : (printers[0]?.id ?? "");
      if (saved.filament && byId.has(saved.filament)) filament = saved.filament;
      if (saved.process && byId.has(saved.process)) process = saved.process;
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

  async function loadModel(path: string) {
    busy = "Wczytywanie modelu…";
    notice = "";
    try {
      model = await api.loadModel(path);
      modelPath = path;
      sliced = null;
      notice = model.warnings.join("; ");
    } catch (e) {
      notice = `Nie udało się wczytać modelu: ${e}`;
    } finally {
      busy = "";
    }
  }

  async function pickModel() {
    const path = await open({ multiple: false, filters: [{ name: "Modele 3D", extensions: ["stl", "STL"] }] });
    if (typeof path === "string") await loadModel(path);
  }

  async function slice() {
    if (!model || !printer) return;
    busy = "Cięcie…";
    notice = "";
    try {
      const s = await api.slice(printer, filament ? [filament] : [], process || null, $state.snapshot(changes));
      sliced = s;
      layer = s.layers.length - 1;
      showPreview = true;
      notice = s.warnings.join("; ");
    } catch (e) {
      notice = `Cięcie nie powiodło się: ${e}`;
    } finally {
      busy = "";
    }
  }

  async function exportGcode() {
    if (!sliced) return;
    const base = modelPath.replace(/\.[^.\\/]+$/, "");
    const path = await saveDialog({ defaultPath: `${base}.gcode`, filters: [{ name: "G-code", extensions: ["gcode"] }] });
    if (!path) return;
    try {
      await api.saveGcode(path);
      notice = `Zapisano ${path}`;
    } catch (e) {
      notice = `Błąd zapisu G-code: ${e}`;
    }
  }

  // Zmiana ustawień unieważnia wynik cięcia.
  $effect(() => {
    void [printer, filament, process, JSON.stringify(changes)];
    sliced = null;
  });

  onMount(() => {
    let unlisten: (() => void) | undefined;
    getCurrentWebview()
      .onDragDropEvent((e) => {
        const p = e.payload;
        if (p.type === "enter" || p.type === "over") dragging = true;
        else if (p.type === "leave") dragging = false;
        else if (p.type === "drop") {
          dragging = false;
          const stl = p.paths.find((x) => x.toLowerCase().endsWith(".stl"));
          if (stl) loadModel(stl);
          else notice = "Upuść plik .stl";
        }
      })
      .then((u) => (unlisten = u));
    return () => unlisten?.();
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
    <div class="actions">
      <button onclick={pickModel} disabled={!!busy}>Dodaj STL…</button>
      <button class="primary" onclick={slice} disabled={!model || !!busy || errors.length > 0 || !fits}>Tnij</button>
      <button onclick={exportGcode} disabled={!sliced || !!busy}>Zapisz G-code…</button>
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
      <BedView
        shape={bed.shape}
        sizeX={bed.x}
        sizeY={bed.y}
        height={bed.h}
        model={model?.positions ?? null}
        {modelCenter}
        preview={sliced && showPreview ? sliced.layers : null}
        {layer}
        {roles}
      />
      <div class="overlay">
        <strong>{names[printer] ?? "—"}</strong>
        <span>{bed.x} × {bed.y} × {bed.h} mm · {String(value("gcode_flavor") ?? "")} · dysza {String(value("nozzle_diameter") ?? "")} mm</span>
        {#if model}
          <span class="model-line" class:bad={!fits}>
            {model.name} · {model.size.map((v) => v.toFixed(1)).join(" × ")} mm · {model.volume_cm3.toFixed(2)} cm³
            {#if !fits} · nie mieści się na stole{/if}
          </span>
        {/if}
      </div>

      {#if !model && !busy}
        <div class="empty">
          <p>Przeciągnij plik STL na okno albo</p>
          <button class="primary" onclick={pickModel}>Dodaj STL…</button>
        </div>
      {/if}
      {#if dragging}<div class="drop">Upuść plik STL</div>{/if}
      {#if busy}<div class="busy">{busy}</div>{/if}
      {#if notice}<div class="notice">{notice}</div>{/if}

      {#if sliced}
        <div class="stats">
          <div><span>Czas druku</span><b>{formatTime(sliced.stats.time_s)}</b></div>
          <div><span>Filament</span><b>{(sliced.stats.filament_mm / 1000).toFixed(2)} m · {sliced.stats.filament_g.toFixed(1)} g</b></div>
          {#if sliced.stats.cost > 0}<div><span>Koszt</span><b>{sliced.stats.cost.toFixed(2)}</b></div>{/if}
          <div><span>Warstwy</span><b>{sliced.stats.layers}</b></div>
          <label class="toggle"><input type="checkbox" bind:checked={showPreview} /> podgląd ścieżek</label>
          {#if showPreview}
            <div class="legend">
              {#each Object.entries(ROLE_INFO) as [r, info] (r)}
                <label><input type="checkbox" bind:checked={roles[r as Role]} /><i style:background={info.color}></i>{info.label}</label>
              {/each}
            </div>
          {/if}
        </div>
        {#if showPreview}
          <div class="layers">
            <span>{sliced.layers[layer]?.z.toFixed(2)} mm</span>
            <input type="range" min="0" max={sliced.layers.length - 1} bind:value={layer} />
            <span>{layer + 1} / {sliced.layers.length}</span>
          </div>
        {/if}
      {/if}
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
  .actions {
    display: flex;
    gap: 6px;
  }
  .actions button,
  .empty button {
    padding: 6px 12px;
    border-radius: 6px;
    border: 1px solid var(--line);
    background: var(--chip);
    cursor: pointer;
    font-size: 13px;
    white-space: nowrap;
  }
  .actions button.primary,
  .empty button.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: #1b1206;
    font-weight: 600;
  }
  .actions button:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .model-line.bad {
    color: var(--danger);
  }
  .empty {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    pointer-events: none;
    color: var(--muted);
  }
  .empty button {
    pointer-events: auto;
  }
  .drop {
    position: absolute;
    inset: 12px;
    border: 2px dashed var(--accent);
    border-radius: 12px;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 18px;
    color: var(--accent);
    background: rgba(0, 0, 0, 0.35);
    pointer-events: none;
  }
  .busy,
  .notice {
    position: absolute;
    left: 50%;
    transform: translateX(-50%);
    padding: 6px 12px;
    border-radius: 6px;
    background: var(--panel);
    border: 1px solid var(--line);
    font-size: 12.5px;
    max-width: 70%;
  }
  .busy {
    top: 12px;
  }
  .notice {
    bottom: 56px;
    color: var(--warn);
  }
  .stats {
    position: absolute;
    right: 12px;
    top: 12px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 10px 12px;
    min-width: 210px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    font-size: 12.5px;
  }
  .stats > div {
    display: flex;
    justify-content: space-between;
    gap: 12px;
  }
  .stats span {
    color: var(--muted);
  }
  .toggle,
  .legend label {
    display: flex;
    align-items: center;
    gap: 6px;
    cursor: pointer;
  }
  .toggle {
    margin-top: 6px;
    padding-top: 6px;
    border-top: 1px solid var(--line);
  }
  .legend {
    display: flex !important;
    flex-direction: column;
    gap: 2px !important;
  }
  .legend i {
    width: 10px;
    height: 10px;
    border-radius: 2px;
    display: inline-block;
  }
  .layers {
    position: absolute;
    left: 50%;
    bottom: 14px;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 12px;
    width: min(640px, 80%);
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    font-size: 12.5px;
  }
  .layers input {
    flex: 1;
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
