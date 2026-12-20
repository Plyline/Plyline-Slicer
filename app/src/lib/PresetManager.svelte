<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Menedżer presetów użytkownika: lista drukarek / filamentów / procesów, zmiana nazwy, kopia,
     usuwanie, eksport i import pakietu (.json), folder presetów, kopia w Git; grupowanie i sortowanie;
     aktualizacje presetów producentów i migawki konfiguracji (PresetUpdatesPanel), wybór producentów
     (ManufacturersPanel). -->
<script lang="ts">
  import { onMount } from "svelte";
  import { flip } from "svelte/animate";
  import { fade } from "svelte/transition";
  import { ask, open, save as saveDialog } from "@tauri-apps/plugin-dialog";
  import PresetDialog from "./PresetDialog.svelte";
  import PresetUpdatesPanel from "./PresetUpdatesPanel.svelte";
  import ManufacturersPanel from "./ManufacturersPanel.svelte";
  import Icon from "./Icon.svelte";
  import { api } from "./api";
  import type { GitBackupInfo, PresetSelection, PresetType, UserPresetInfo } from "./api";
  import { i18n, t, tn } from "./i18n.svelte";

  type Kind = Extract<PresetType, "printer" | "filament" | "process">;
  type Sort = "name" | "modified" | "printer";

  interface Props {
    /** Nazwy wszystkich presetów (id → nazwa), także systemowych. */
    names: Record<string, string>;
    /** Wybrane teraz presety (drukarka, filamenty, proces). */
    inUse: string[];
    /** „Moje drukarki” (z kreatora, własne, zaimportowane) – zgodność filamentów i procesów
     *  oraz grupa „Wszystkie drukarki” liczone tylko z nimi, nie z całą biblioteką producentów. */
    printers: string[];
    onclose: () => void;
    /** Po każdej zmianie na dysku (przeładowanie biblioteki, zastępstwo usuniętego wyboru). */
    onchanged: () => Promise<void>;
    /** Wybrane presety (do migawek konfiguracji). */
    selection: PresetSelection;
    /** Po przywróceniu migawki: biblioteka od nowa i wybór presetów z migawki. */
    onrestore: (selection: Partial<PresetSelection>) => Promise<void>;
  }
  let { names, inUse, printers, onclose, onchanged, selection, onrestore }: Props = $props();
  /** Widok aktualizacji presetów i migawek zamiast listy. */
  let updatesOpen = $state(false);
  /** Widok wyboru producentów zamiast listy. */
  let vendorsOpen = $state(false);

  let list = $state<UserPresetInfo[]>([]);
  let loading = $state(true);
  let kind = $state<Kind>("filament");
  let query = $state("");
  let sort = $state<Sort>("name");
  let picked = $state<string[]>([]);
  let renaming = $state<string | null>(null);
  let draft = $state("");
  let error = $state("");
  let message = $state("");
  let busy = $state(false);

  const KINDS: { id: Kind; label: () => string; icon: "printer" | "spool" | "layers" }[] = [
    { id: "printer", label: () => t("Printers"), icon: "printer" },
    { id: "filament", label: () => t("Filaments"), icon: "spool" },
    { id: "process", label: () => t("Processes"), icon: "layers" },
  ];

  async function load() {
    try {
      list = await api.userPresets(printers);
      const ids = new Set(list.map((p) => p.id));
      picked = picked.filter((id) => ids.has(id));
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }
  onMount(async () => {
    await load();
    // Pierwsza zakładka z presetami.
    const firstKind = KINDS.find((k) => list.some((p) => p.kind === k.id));
    if (firstKind && !list.some((p) => p.kind === kind)) kind = firstKind.id;
  });

  /** Po zmianie: lista, biblioteka w oknie głównym. */
  async function changed(msg = "") {
    await load();
    await onchanged();
    message = msg;
  }

  async function run(f: () => Promise<void>) {
    busy = true;
    error = "";
    message = "";
    try {
      await f();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  const count = (k: Kind) => list.filter((p) => p.kind === k).length;
  const imported = (p: UserPresetInfo) => p.tags.includes("source:orca") || p.tags.includes("source:prusaslicer");

  const visible = $derived.by(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const items = list.filter((p) => {
      if (p.kind !== kind) return false;
      const text = `${p.name} ${p.base_name ?? ""} ${p.id}`.toLowerCase();
      return words.every((w) => text.includes(w));
    });
    const byName = (a: UserPresetInfo, b: UserPresetInfo) => a.name.localeCompare(b.name, i18n.code, { numeric: true });
    return sort === "modified" ? items.sort((a, b) => (b.modified ?? 0) - (a.modified ?? 0) || byName(a, b)) : items.sort(byName);
  });

  /** Grupy: zgodność z drukarkami (filament/proces) albo preset bazowy (drukarka). */
  const groups = $derived.by((): [string, UserPresetInfo[]][] => {
    if (sort !== "printer") return [["", visible]];
    const map = new Map<string, UserPresetInfo[]>();
    const add = (label: string, p: UserPresetInfo) => map.set(label, [...(map.get(label) ?? []), p]);
    for (const p of visible) {
      if (kind === "printer") add(p.base_name ? t("Based on “{name}”", { name: p.base_name }) : t("Standalone"), p);
      else if (p.printers.length === 0) add(t("No compatible printer"), p);
      else if (printers.length > 1 && p.printers.length >= printers.length) add(t("All printers"), p);
      else for (const pr of p.printers) add(names[pr] ?? pr, p);
    }
    return [...map.entries()].sort(([a], [b]) => a.localeCompare(b, i18n.code));
  });

  function toggle(id: string) {
    picked = picked.includes(id) ? picked.filter((x) => x !== id) : [...picked, id];
  }
  const pickedHere = $derived(picked.filter((id) => list.some((p) => p.id === id && p.kind === kind)));
  const allHere = $derived(visible.length > 0 && visible.every((p) => picked.includes(p.id)));
  function toggleAll() {
    const ids = visible.map((p) => p.id);
    picked = allHere ? picked.filter((id) => !ids.includes(id)) : [...new Set([...picked, ...ids])];
  }

  function startRename(p: UserPresetInfo) {
    renaming = p.id;
    draft = p.name;
  }
  function commitRename() {
    const id = renaming;
    const name = draft.trim();
    renaming = null;
    const p = list.find((x) => x.id === id);
    if (!id || !p || !name || name === p.name) return;
    run(async () => {
      await api.renamePreset(id, name);
      await changed(t("Renamed to “{name}”", { name }));
    });
  }
  function renameKey(e: KeyboardEvent) {
    if (e.key === "Enter") commitRename();
    if (e.key === "Escape") {
      // Zamyka tylko edycję nazwy, nie całe okno.
      e.stopPropagation();
      renaming = null;
    }
  }
  /** Zaznacza tekst pola nazwy po pojawieniu się. */
  function focusSelect(el: HTMLInputElement) {
    el.focus();
    el.select();
  }

  function duplicate(p: UserPresetInfo) {
    run(async () => {
      const id = await api.duplicatePreset(p.id);
      await changed();
      const copy = list.find((x) => x.id === id);
      if (copy) startRename(copy);
    });
  }

  async function remove(ids: string[]) {
    const items = list.filter((p) => ids.includes(p.id));
    if (!items.length) return;
    const used = items.filter((p) => inUse.includes(p.id));
    const lines = items.slice(0, 12).map((p) => `• ${p.name}`);
    if (items.length > 12) lines.push(t("…and {n} more", { n: items.length - 12 }));
    let text = `${tn(items.length, "Delete {n} preset?|Delete {n} presets?")}\n\n${lines.join("\n")}`;
    if (used.length) text += `\n\n${t("Presets in use will be replaced by their base preset.")}`;
    const ok = await ask(text, {
      title: t("Delete presets"),
      kind: "warning",
      okLabel: t("Delete"),
      cancelLabel: t("Cancel"),
    });
    if (!ok) return;
    await run(async () => {
      await api.deletePresets(ids);
      picked = picked.filter((id) => !ids.includes(id));
      await changed(tn(items.length, "Deleted {n} preset|Deleted {n} presets"));
    });
  }

  async function exportPicked() {
    const ids = pickedHere.length ? pickedHere : picked;
    if (!ids.length) return;
    const path = await saveDialog({
      title: t("Export presets"),
      defaultPath: ids.length === 1 ? `${list.find((p) => p.id === ids[0])?.name ?? "preset"}.json` : "plyline-presets.json",
      filters: [{ name: t("Plyline presets"), extensions: ["json"] }],
    });
    if (!path) return;
    await run(async () => {
      await api.exportPresets(ids, path);
      message = tn(ids.length, "Exported {n} preset to {file}|Exported {n} presets to {file}", {
        file: path.split(/[\\/]/).pop() ?? path,
      });
    });
  }

  async function importFiles() {
    const f = await open({
      multiple: true,
      title: t("Import presets"),
      filters: [{ name: t("Plyline presets"), extensions: ["json"] }],
    });
    const paths = Array.isArray(f) ? f : typeof f === "string" ? [f] : [];
    if (!paths.length) return;
    await run(async () => {
      const r = await api.importPresets(paths);
      await changed();
      const first = list.find((p) => p.id === r.imported[0]);
      if (first) kind = first.kind as Kind;
      picked = r.imported;
      message = tn(r.imported.length, "Imported {n} preset|Imported {n} presets");
      if (r.skipped.length) error = `${t("Skipped:")} ${r.skipped.join("; ")}`;
    });
  }

  function reveal() {
    run(() => api.revealPresetsFolder());
  }

  // ---------- kopia w Git ----------
  let gitOpen = $state(false);
  let git = $state<GitBackupInfo | null>(null);

  async function toggleGit() {
    gitOpen = !gitOpen;
    if (gitOpen && !git) await run(async () => void (git = await api.gitBackupInfo()));
  }
  async function pickFolder(title: string): Promise<string | null> {
    const d = await open({ directory: true, title, defaultPath: git?.dir ?? undefined });
    return typeof d === "string" ? d : null;
  }
  /** Kopia do zapamiętanego folderu (albo wybranego, gdy `choose` lub brak zapamiętanego). */
  async function backupGit(choose = false) {
    const dir = !choose && git?.dir ? git.dir : await pickFolder(t("Folder for the preset backup (Git repository)"));
    if (!dir) return;
    await run(async () => {
      const r = await api.gitBackup(dir);
      git = { dir: r.dir, has_remote: r.has_remote };
      message = r.committed
        ? tn(r.presets, "Backed up {n} preset to Git|Backed up {n} presets to Git")
        : t("Nothing changed since the last backup – no new commit.");
    });
  }
  async function pushGit() {
    const dir = git?.dir;
    if (!dir) return;
    await run(async () => {
      await api.gitPush(dir);
      message = t("The backup was pushed to the remote repository.");
    });
  }
  async function restoreGit() {
    const dir = await pickFolder(t("Restore presets from a Git backup folder"));
    if (!dir) return;
    await run(async () => {
      const r = await api.gitRestore(dir);
      await changed();
      const first = list.find((p) => p.id === r.imported[0]);
      if (first) kind = first.kind as Kind;
      picked = r.imported;
      message = tn(r.imported.length, "Imported {n} preset|Imported {n} presets");
      if (r.skipped.length) error = `${t("Skipped:")} ${r.skipped.join("; ")}`;
    });
  }

  const fmtDate = (s: number | null) =>
    s == null
      ? ""
      : new Date(s * 1000).toLocaleString(i18n.code, { dateStyle: "medium", timeStyle: "short" });
</script>

<PresetDialog title={t("Preset manager")} {onclose}>
  <div class="content">
    <nav class="kinds" style:--i={KINDS.findIndex((k) => k.id === kind)}>
      <span class="kind-indicator" aria-hidden="true"></span>
      {#each KINDS as k (k.id)}
        <button class:active={kind === k.id} onclick={() => { kind = k.id; renaming = null; }}>
          <Icon name={k.icon} size={15} />{k.label()}<span class="count">{count(k.id)}</span>
        </button>
      {/each}
    </nav>

    <div class="toolbar">
      <div class="search">
        <Icon name="search" size={15} />
        <input type="search" placeholder={t("Search presets")} bind:value={query} />
      </div>
      <label class="sort" title={t("Sort and group")}>
        <select bind:value={sort} aria-label={t("Sort and group")}>
          <option value="name">{t("Sort: name")}</option>
          <option value="modified">{t("Sort: last modified")}</option>
          <option value="printer">{kind === "printer" ? t("Group: base preset") : t("Group: compatible printer")}</option>
        </select>
      </label>
      <button class="small with-icon" onclick={importFiles} disabled={busy} title={t("Add presets from a .json file exported by Plyline")}>
        <Icon name="import" size={14} />{t("Import…")}
      </button>
      <button class="small with-icon" onclick={reveal} title={t("Open the folder with your preset files")}>
        <Icon name="folder" size={14} />{t("Show folder")}
      </button>
      <button class="small with-icon" class:active={gitOpen} onclick={toggleGit} aria-expanded={gitOpen} title={t("Version and back up your presets in a Git repository")}>
        <Icon name="history" size={14} />{t("Git backup")}
      </button>
      <button class="small with-icon" class:active={vendorsOpen} onclick={() => { vendorsOpen = !vendorsOpen; updatesOpen = false; }} aria-expanded={vendorsOpen} title={t("Choose which printer manufacturers' presets are loaded")}>
        <Icon name="printer" size={14} />{t("Manufacturers")}
      </button>
      <button class="small with-icon" class:active={updatesOpen} onclick={() => { updatesOpen = !updatesOpen; vendorsOpen = false; }} aria-expanded={updatesOpen} title={t("Online updates of vendor presets and snapshots of your configuration")}>
        <Icon name="refresh" size={14} />{t("Updates & snapshots")}
      </button>
    </div>

    {#if gitOpen}
      <div class="git-bar" in:fade={{ duration: 140 }}>
        <span class="git-dir sub" title={git?.dir ?? ""}>
          {git?.dir ? t("Folder: {dir}", { dir: git.dir }) : t("No backup folder chosen yet.")}
        </span>
        <button class="small with-icon" onclick={() => backupGit()} disabled={busy} title={t("Copy all your presets into the folder and commit the changes")}>
          <Icon name="save" size={14} />{t("Back up to Git…")}
        </button>
        {#if git?.dir}
          <button class="small" onclick={() => backupGit(true)} disabled={busy}>{t("Change folder…")}</button>
        {/if}
        {#if git?.has_remote}
          <button class="small with-icon" onclick={pushGit} disabled={busy} title={t("Run git push in the backup folder")}>
            <Icon name="upload" size={14} />{t("Push")}
          </button>
        {/if}
        <button class="small with-icon" onclick={restoreGit} disabled={busy} title={t("Import presets from a backup folder (identical presets are skipped)")}>
          <Icon name="import" size={14} />{t("Restore from Git folder…")}
        </button>
      </div>
    {/if}

    {#if vendorsOpen}
      <ManufacturersPanel
        {inUse}
        onchanged={async () => {
          await load();
          await onchanged();
        }}
      />
    {:else if updatesOpen}
      <PresetUpdatesPanel
        {selection}
        onchanged={async () => {
          await load();
          await onchanged();
        }}
        onrestore={async (sel) => {
          await load();
          await onrestore(sel);
        }}
      />
    {:else}
    <div class="list">
      {#if loading}
        <div class="empty sub">{t("Loading…")}</div>
      {:else if visible.length === 0}
        <div class="empty" in:fade={{ duration: 160 }}>
          <span class="empty-icon"><Icon name={KINDS.find((k) => k.id === kind)?.icon ?? "file"} size={22} /></span>
          <b>{query ? t("Nothing matches the search.") : t("No presets of your own yet.")}</b>
          {#if !query}
            <span class="sub">{t("Change settings and use “Save as new”, import from another slicer, or import a .json file.")}</span>
          {/if}
        </div>
      {:else}
        <label class="row head">
          <input type="checkbox" checked={allHere} onchange={toggleAll} aria-label={t("Select all")} />
          <span class="sub">{t("Select all")}</span>
        </label>
        {#each groups as [group, items] (group)}
          {#if group}<div class="group">{group}<span class="count">{items.length}</span></div>{/if}
          {#each items as p (group + p.id)}
            <div class="row" class:on={picked.includes(p.id)} animate:flip={{ duration: 220 }} in:fade={{ duration: 160 }}>
              <input type="checkbox" checked={picked.includes(p.id)} onchange={() => toggle(p.id)} aria-label={p.name} />
              <div class="main">
                {#if renaming === p.id}
                  <input
                    class="rename"
                    type="text"
                    bind:value={draft}
                    use:focusSelect
                    onkeydown={renameKey}
                    onblur={commitRename}
                    aria-label={t("New name")}
                  />
                {:else}
                  <span class="name-line">
                    <button class="name" ondblclick={() => startRename(p)} onclick={() => toggle(p.id)} title={t("Double-click to rename")}>{p.name}</button>
                    {#if inUse.includes(p.id)}<span class="badge use">{t("in use")}</span>{/if}
                    {#if imported(p)}<span class="badge">{t("imported")}</span>{/if}
                  </span>
                {/if}
                <span class="meta">
                  {#if p.base_name}
                    <span title={p.base ?? ""}><Icon name="link" size={12} />{t("based on “{name}”", { name: p.base_name })}</span>
                  {:else}
                    <span>{t("standalone")}</span>
                  {/if}
                  {#if p.inherits && p.inherits !== p.base}<span>· {t("via “{name}”", { name: names[p.inherits] ?? p.inherits })}</span>{/if}
                  <span>· {tn(p.settings, "{n} setting|{n} settings")}</span>
                  {#if p.modified}<span>· {fmtDate(p.modified)}</span>{/if}
                </span>
              </div>
              <span class="actions">
                <button class="icon" onclick={() => startRename(p)} title={t("Rename")} aria-label={t("Rename")} disabled={busy}><Icon name="edit" size={14} /></button>
                <button class="icon" onclick={() => duplicate(p)} title={t("Duplicate")} aria-label={t("Duplicate")} disabled={busy}><Icon name="copy" size={14} /></button>
                <button class="icon del" onclick={() => remove([p.id])} title={t("Delete")} aria-label={t("Delete")} disabled={busy}><Icon name="trash" size={14} /></button>
              </span>
            </div>
          {/each}
        {/each}
      {/if}
    </div>
    {/if}
    {#if error}<div class="callout err"><Icon name="warning" size={15} /><span>{error}</span></div>{/if}
    {#if message}<div class="callout ok"><Icon name="check" size={15} /><span>{message}</span></div>{/if}
  </div>
  {#snippet footer()}
    <span class="sub grow">
      {picked.length ? tn(picked.length, "{n} selected|{n} selected") : t("Select presets to export or delete them together.")}
    </span>
    <button class="small with-icon" onclick={exportPicked} disabled={!picked.length || busy}><Icon name="export" size={14} />{t("Export…")}</button>
    <button class="danger small with-icon" onclick={() => remove(picked)} disabled={!picked.length || busy}><Icon name="trash" size={14} />{t("Delete")}</button>
    <button class="primary small" onclick={onclose}>{t("Close")}</button>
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
  .kinds {
    position: relative;
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    padding: 3px;
    background: var(--field);
    border: 1px solid var(--card-line);
    border-radius: 11px;
  }
  .kind-indicator {
    position: absolute;
    top: 3px;
    bottom: 3px;
    left: 3px;
    width: calc((100% - 6px) / 3);
    border-radius: 8px;
    background: var(--chip);
    box-shadow: 0 0 0 1px #2c313b inset;
    transform: translateX(calc(var(--i) * 100%));
    transition: transform 0.32s var(--ease-out);
  }
  .kinds button {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    padding: 7px 10px;
    background: none;
    border: none;
    color: var(--muted);
    cursor: pointer;
    font-weight: 500;
    transition: color 0.16s ease;
  }
  .kinds button.active,
  .kinds button:hover {
    color: var(--text);
  }
  .count {
    min-width: 20px;
    padding: 0 6px;
    border-radius: 99px;
    background: rgba(255, 255, 255, 0.06);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    color: var(--muted);
  }
  .toolbar {
    display: flex;
    align-items: center;
    gap: 8px;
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
  }
  .search input {
    width: 100%;
    height: 32px;
    padding-left: 32px;
  }
  .sort select {
    height: 32px;
  }
  .with-icon {
    display: inline-flex;
    align-items: center;
    gap: 6px;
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
  .group {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 10px 10px 4px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 7px 8px 7px 10px;
    border: 1px solid transparent;
    border-radius: 9px;
    transition:
      background-color 0.14s ease,
      border-color 0.14s ease;
  }
  .row.head {
    padding-top: 4px;
    padding-bottom: 4px;
    cursor: pointer;
  }
  .row:not(.head):hover {
    background: var(--hover);
  }
  .row.on {
    background: var(--accent-bg);
    border-color: rgba(245, 165, 36, 0.28);
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .name-line {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  .name {
    min-width: 0;
    padding: 0;
    background: none;
    border: none;
    text-align: left;
    font-weight: 550;
    cursor: pointer;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .rename {
    width: 100%;
    height: 26px;
  }
  .badge {
    flex: none;
    padding: 1px 7px;
    border-radius: 99px;
    font-size: 10.5px;
    font-weight: 600;
    color: var(--muted);
    background: var(--chip);
  }
  .badge.use {
    color: var(--accent-ink);
    background: var(--accent);
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
    color: var(--muted);
    font-size: 12px;
  }
  .meta :global(svg) {
    vertical-align: -2px;
    margin-right: 3px;
  }
  .actions {
    display: flex;
    gap: 2px;
    opacity: 0.55;
    transition: opacity 0.15s ease;
  }
  .row:hover .actions,
  .row:focus-within .actions {
    opacity: 1;
  }
  .icon {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    background: none;
    border: none;
    border-radius: 7px;
    color: var(--muted);
    cursor: pointer;
    transition:
      background-color 0.15s ease,
      color 0.15s ease;
  }
  .icon:hover:not(:disabled) {
    background: #262b35;
    color: var(--text);
  }
  .icon.del:hover:not(:disabled) {
    color: var(--danger);
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 48px 20px;
    text-align: center;
  }
  .empty-icon {
    display: grid;
    place-items: center;
    width: 46px;
    height: 46px;
    border-radius: 50%;
    background: var(--chip);
    color: var(--muted);
  }
  .sub {
    color: var(--muted);
    font-size: 12px;
    line-height: 1.45;
  }
  .grow {
    flex: 1;
  }
  .git-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    background: var(--field);
    border: 1px solid var(--card-line);
    border-radius: 11px;
  }
  .git-dir {
    flex: 1;
    min-width: 160px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
