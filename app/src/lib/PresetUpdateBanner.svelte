<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Pasek „nowe wersje presetów producentów”: sprawdzanie przy starcie (najwyżej raz dziennie,
     do wyłączenia w menedżerze presetów), opis zmian, przegląd różnic presetów (G-code,
     temperatury, limity, polecenia firmware) i instalacja dopiero po potwierdzeniu dokładnie
     przejrzanych pakietów. Błędy sieci przy starcie są pomijane (bez nękania). -->
<script lang="ts">
  import { onMount } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import { api } from "$lib/api";
  import type { PresetSelection, PresetUpdate, PresetUpdatePreview } from "$lib/api";
  import { t, tn } from "$lib/i18n.svelte";
  import Icon from "$lib/Icon.svelte";
  import PresetUpdateReview from "$lib/PresetUpdateReview.svelte";
  import { updateRef } from "$lib/presetUpdates";

  interface Props {
    selection: PresetSelection;
    /** Po instalacji (przeładowanie biblioteki). */
    oninstalled: () => Promise<void>;
  }
  let { selection, oninstalled }: Props = $props();

  const SKIP = "plyline.skipPresetUpdates";
  let updates = $state<PresetUpdate[]>([]);
  let busy = $state(false);
  let message = $state("");
  let notes = $state(false);
  let previews = $state<PresetUpdatePreview[] | null>(null);

  const key = (u: PresetUpdate) => `${u.id}@${u.version}`;
  function skipped(): string[] {
    try {
      const v = JSON.parse(localStorage.getItem(SKIP) ?? "[]");
      return Array.isArray(v) ? v : [];
    } catch {
      return [];
    }
  }

  onMount(() => {
    api
      .checkPresetUpdates(false)
      .then((r) => {
        const skip = skipped();
        updates = r.updates.filter((u) => !skip.includes(key(u)));
      })
      .catch(() => {});
  });

  /** Krok zgody: różnice presetów przed instalacją. */
  async function review() {
    busy = true;
    message = "";
    try {
      previews = await api.previewPresetUpdates(updates.map(updateRef));
      notes = false;
    } catch (e) {
      message = String(e);
    } finally {
      busy = false;
    }
  }

  async function install() {
    const list = (previews ?? []).filter((p) => !p.error).map((p) => p.update);
    if (!list.length) return;
    const firmware = (previews ?? []).some((p) => p.diff?.firmware.length);
    const lines = list.map((u) => `• ${u.name} ${u.current ?? "–"} → ${u.version}`);
    const ok = await ask(
      `${tn(list.length, "Install {n} preset update?|Install {n} preset updates?")}\n\n${lines.join("\n")}\n\n${firmware ? t("WARNING: the update contains G-code that changes printer firmware settings.") + "\n\n" : ""}${t("A snapshot of your configuration is taken first, so you can go back.")}`,
      { title: t("Preset updates"), kind: firmware ? "warning" : "info", okLabel: t("Install"), cancelLabel: t("Cancel") },
    );
    if (!ok) return;
    busy = true;
    message = "";
    try {
      const r = await api.installPresetUpdates(list.map(updateRef), $state.snapshot(selection));
      await oninstalled();
      const done = new Set(r.installed.map((u) => u.id));
      updates = updates.filter((u) => !done.has(u.id));
      previews = null;
      message = r.errors.length
        ? r.errors.join("; ")
        : tn(r.installed.length, "Installed {n} preset update|Installed {n} preset updates");
      if (!updates.length && !r.errors.length) setTimeout(() => (message = ""), 4000);
    } catch (e) {
      message = String(e);
    } finally {
      busy = false;
    }
  }

  function skip() {
    localStorage.setItem(SKIP, JSON.stringify([...new Set([...skipped(), ...updates.map(key)])]));
    updates = [];
    previews = null;
  }
</script>

{#if updates.length || message}
  <div class="bar" role="status">
    <span class="badge"><Icon name="presets" size={14} /></span>
    {#if updates.length}
      <span class="text">
        {t("New vendor presets: {list}", { list: updates.map((u) => `${u.name} ${u.version}`).join(", ") })}
      </span>
    {/if}
    {#if message}<span class="msg">{message}</span>{/if}
    <span class="actions">
      {#if updates.some((u) => u.changelog)}
        <button class="small ghost with-icon" class:open={notes} onclick={() => (notes = !notes)}>
          <Icon name="chevron" size={13} />{t("What's new")}
        </button>
      {/if}
      {#if updates.length && previews}
        <button class="primary small with-icon" disabled={busy || !previews.some((p) => !p.error)} onclick={install}>
          <Icon name="export" size={14} />{t("Install reviewed updates")}
        </button>
        <button class="small ghost" disabled={busy} onclick={() => (previews = null)}>{t("Back")}</button>
      {:else if updates.length}
        <button class="primary small with-icon" disabled={busy} onclick={review}><Icon name="search" size={14} />{t("Review changes…")}</button>
        <button class="small ghost" disabled={busy} onclick={skip}>{t("Skip these versions")}</button>
      {/if}
      <button
        class="close"
        disabled={busy}
        title={t("Remind me later")}
        aria-label={t("Remind me later")}
        onclick={() => {
          updates = [];
          previews = null;
          message = "";
        }}
      >
        <Icon name="close" size={14} />
      </button>
    </span>
    {#if previews && updates.length}
      <div class="notes review"><PresetUpdateReview {previews} /></div>
    {:else if notes && updates.length}
      <div class="notes">
        {#each updates as u (u.id)}
          <p><b>{u.name} {u.version}</b>{#if u.changelog}<br />{u.changelog}{/if}</p>
        {/each}
      </div>
    {/if}
  </div>
{/if}

<style>
  .bar {
    position: relative;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 12px;
    padding: 6px 10px 6px 12px;
    background: linear-gradient(90deg, rgba(245, 165, 36, 0.1), rgba(245, 165, 36, 0.03) 60%, transparent), var(--panel);
    border-bottom: 1px solid rgba(245, 165, 36, 0.18);
    color: var(--text);
    font-size: 12.5px;
    animation: slide-down 0.42s var(--ease-out) both;
  }
  @keyframes slide-down {
    from {
      opacity: 0;
      transform: translateY(-100%);
    }
  }
  .badge {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: 7px;
    background: rgba(245, 165, 36, 0.16);
    color: var(--accent);
  }
  .text {
    font-weight: 600;
  }
  .msg {
    color: var(--muted);
  }
  .actions {
    display: flex;
    gap: 6px;
    margin-left: auto;
    align-items: center;
  }
  .with-icon {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
  .ghost :global(svg) {
    transform: rotate(-90deg);
    transition: transform 0.2s var(--ease-out);
  }
  .ghost.open :global(svg) {
    transform: none;
  }
  .close {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    padding: 0;
    background: none;
    border: none;
    border-radius: 7px;
    color: var(--muted);
    cursor: pointer;
  }
  .close:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.06);
    color: var(--text);
  }
  .notes {
    flex-basis: 100%;
    max-height: 200px;
    overflow: auto;
    margin: 2px 0 4px;
    padding: 8px 12px;
    background: rgba(0, 0, 0, 0.22);
    border: 1px solid var(--card-line);
    border-radius: 10px;
    white-space: pre-wrap;
    line-height: 1.5;
  }
  .notes p {
    margin: 4px 0;
  }
  .notes.review {
    max-height: min(60vh, 520px);
    white-space: normal;
  }
</style>
