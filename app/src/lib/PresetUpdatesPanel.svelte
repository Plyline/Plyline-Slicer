<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Aktualizacje presetów producentów (sprawdzanie, instalacja po zgodzie, ustawienia źródła)
     i migawki konfiguracji (ręczne, lista, przywracanie). Część menedżera presetów. -->
<script lang="ts">
  import { onMount } from "svelte";
  import { fade } from "svelte/transition";
  import { ask } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import { api } from "./api";
  import type { ConfigSnapshot, PresetSelection, PresetUpdate, PresetUpdatesInfo } from "./api";
  import { i18n, t, tn } from "./i18n.svelte";

  interface Props {
    selection: PresetSelection;
    /** Po zmianie biblioteki (instalacja aktualizacji). */
    onchanged: () => Promise<void>;
    /** Po przywróceniu migawki: biblioteka od nowa i zapisany w migawce wybór presetów. */
    onrestore: (selection: Partial<PresetSelection>) => Promise<void>;
  }
  let { selection, onchanged, onrestore }: Props = $props();

  let info = $state<PresetUpdatesInfo | null>(null);
  let updates = $state<PresetUpdate[] | null>(null);
  let chosen = $state<string[]>([]);
  let snapshots = $state<ConfigSnapshot[]>([]);
  let urlDraft = $state("");
  let busy = $state(false);
  let error = $state("");
  let message = $state("");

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

  async function refresh() {
    info = await api.presetUpdatesInfo();
    urlDraft = info.custom_url ?? "";
    snapshots = await api.listSnapshots();
  }
  onMount(() => run(refresh));

  function check() {
    run(async () => {
      const r = await api.checkPresetUpdates(true);
      info = await api.presetUpdatesInfo();
      if (r.error) {
        updates = null;
        error = r.error;
        return;
      }
      updates = r.updates;
      chosen = r.updates.map((u) => u.id);
      if (!r.updates.length) message = t("All vendor presets are up to date.");
    });
  }

  async function install() {
    const list = (updates ?? []).filter((u) => chosen.includes(u.id));
    if (!list.length) return;
    const lines = list.map((u) => `• ${u.name} ${u.current ?? "–"} → ${u.version}`);
    const ok = await ask(
      `${tn(list.length, "Install {n} preset update?|Install {n} preset updates?")}\n\n${lines.join("\n")}\n\n${t("A snapshot of your configuration is taken first, so you can go back.")}`,
      { title: t("Preset updates"), kind: "info", okLabel: t("Install"), cancelLabel: t("Cancel") },
    );
    if (!ok) return;
    await run(async () => {
      const r = await api.installPresetUpdates(
        list.map((u) => u.id),
        $state.snapshot(selection),
      );
      await onchanged();
      await refresh();
      const done = new Set(r.installed.map((u) => u.id));
      updates = (updates ?? []).filter((u) => !done.has(u.id));
      if (r.installed.length) message = tn(r.installed.length, "Installed {n} preset update|Installed {n} preset updates");
      if (r.errors.length) error = r.errors.join("\n");
    });
  }

  function saveSettings(auto: boolean, url: string | null) {
    run(async () => {
      info = await api.presetUpdatesSettings(auto, url);
      urlDraft = info.custom_url ?? "";
      message = t("Settings saved");
    });
  }

  function takeSnapshot() {
    run(async () => {
      await api.takeSnapshot($state.snapshot(selection));
      snapshots = await api.listSnapshots();
      message = t("Snapshot taken");
    });
  }

  async function restore(s: ConfigSnapshot) {
    const ok = await ask(
      `${t("Restore the snapshot from {date}?", { date: fmtDate(s.created) })}\n\n${t("Your presets and installed preset updates are replaced by the ones from the snapshot. The current state is saved as a new snapshot first.")}`,
      { title: t("Restore snapshot"), kind: "warning", okLabel: t("Restore"), cancelLabel: t("Cancel") },
    );
    if (!ok) return;
    await run(async () => {
      const r = await api.restoreSnapshot(s.id, $state.snapshot(selection));
      await onrestore(r.restored.selection ?? {});
      await refresh();
      message = t("Snapshot restored");
    });
  }

  const reasonLabel = (s: ConfigSnapshot) =>
    s.reason === "before_update"
      ? t("Before installing preset updates")
      : s.reason === "before_restore"
        ? t("Before restoring a snapshot")
        : t("Taken manually");
  const fmtDate = (sec: number) => new Date(sec * 1000).toLocaleString(i18n.code, { dateStyle: "medium", timeStyle: "short" });
  const kb = (b: number) => `${Math.max(1, Math.round(b / 1024))} kB`;
  const toggle = (id: string) => (chosen = chosen.includes(id) ? chosen.filter((x) => x !== id) : [...chosen, id]);
</script>

<div class="panel">
  <section>
    <header>
      <h3>{t("Vendor presets")}</h3>
      {#if info?.last_check}<span class="sub">{t("Last checked: {date}", { date: fmtDate(info.last_check) })}</span>{/if}
      <button class="small with-icon" onclick={check} disabled={busy}><Icon name="refresh" size={14} />{t("Check for updates")}</button>
    </header>
    {#if info}
      <div class="vendors">
        {#each info.vendors as v (v.vendor)}
          <div class="vendor">
            <b>{v.name ?? v.vendor}</b>
            <span class="mono">{v.version ?? "–"}</span>
            {#if v.from_cache}
              <span class="badge" title={t("Bundled with the app: {version}", { version: v.bundled_version ?? "–" })}>{t("updated")}</span>
            {/if}
          </div>
        {/each}
      </div>
    {/if}
    {#if updates?.length}
      <div class="updates" in:fade={{ duration: 140 }}>
        {#each updates as u (u.id)}
          <label class="update">
            <input type="checkbox" checked={chosen.includes(u.id)} onchange={() => toggle(u.id)} />
            <span class="main">
              <span><b>{u.name}</b> <span class="mono">{u.current ?? "–"} → {u.version}</span> <span class="sub">({kb(u.size)})</span></span>
              {#if u.changelog}<span class="changelog">{u.changelog}</span>{/if}
            </span>
          </label>
        {/each}
        <div class="row-end">
          <button class="primary small with-icon" onclick={install} disabled={busy || !chosen.length}>
            <Icon name="export" size={14} />{t("Install selected")}
          </button>
        </div>
      </div>
    {/if}
    {#if info}
      <label class="check">
        <input type="checkbox" checked={info.auto} disabled={busy} onchange={(e) => saveSettings(e.currentTarget.checked, info?.custom_url ?? null)} />
        {t("Check for preset updates at startup (at most once a day)")}
      </label>
      <div class="source">
        <span class="sub">{t("Update source")}</span>
        <input type="url" bind:value={urlDraft} placeholder={info.default_url} aria-label={t("Update source")} spellcheck="false" />
        <button class="small" disabled={busy || urlDraft === (info.custom_url ?? "")} onclick={() => saveSettings(info?.auto ?? true, urlDraft || null)}>{t("Save")}</button>
        {#if info.custom_url}
          <button class="small ghost" disabled={busy} onclick={() => saveSettings(info?.auto ?? true, null)}>{t("Default")}</button>
        {/if}
      </div>
    {/if}
  </section>

  <section>
    <header>
      <h3>{t("Configuration snapshots")}</h3>
      <span class="sub">{t("Your presets, installed preset updates and selected presets. The last {n} are kept.", { n: 20 })}</span>
      <button class="small with-icon" onclick={takeSnapshot} disabled={busy}><Icon name="save" size={14} />{t("Take snapshot")}</button>
    </header>
    <div class="snapshots">
      {#each snapshots as s (s.id)}
        <div class="snapshot" in:fade={{ duration: 140 }}>
          <span class="main">
            <span><b>{fmtDate(s.created)}</b> · {reasonLabel(s)}{#if s.detail && s.reason === "before_update"}: <span class="mono">{s.detail}</span>{/if}</span>
            <span class="sub">
              {tn(s.presets, "{n} preset file|{n} preset files")}
              {#if Object.keys(s.vendors).length}· {Object.entries(s.vendors).map(([k, v]) => `${k} ${v}`).join(", ")}{/if}
            </span>
          </span>
          <button class="small with-icon" onclick={() => restore(s)} disabled={busy}><Icon name="undo" size={14} />{t("Restore")}</button>
        </div>
      {:else}
        <div class="sub empty">{t("No snapshots yet.")}</div>
      {/each}
    </div>
  </section>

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
    font-variant-numeric: tabular-nums;
  }
  .with-icon {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
  .vendors {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .vendor {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 9px;
    border-radius: 8px;
    background: var(--chip);
    font-size: 12px;
  }
  .badge {
    padding: 1px 6px;
    border-radius: 6px;
    background: rgba(245, 165, 36, 0.16);
    color: var(--accent);
    font-size: 11px;
  }
  .updates,
  .snapshots {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .update,
  .snapshot {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 6px 8px;
    border-radius: 8px;
    background: rgba(255, 255, 255, 0.03);
  }
  .snapshot {
    align-items: center;
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 12.5px;
  }
  .changelog,
  .pre {
    white-space: pre-wrap;
  }
  .changelog {
    color: var(--muted);
    font-size: 12px;
  }
  .row-end {
    display: flex;
    justify-content: flex-end;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
  }
  .source {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .source input {
    flex: 1;
    min-width: 220px;
  }
  .empty {
    padding: 6px 2px;
  }
</style>
