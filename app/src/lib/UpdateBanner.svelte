<script lang="ts">
  // Pasek „dostępna nowa wersja”: sprawdzanie przy starcie, pobranie i uruchomienie instalatora.
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { api } from "$lib/api";
  import type { UpdateInfo } from "$lib/api";
  import { t } from "$lib/i18n.svelte";

  const SKIP = "slicer.skipUpdate";
  let info = $state<UpdateInfo | null>(null);
  let busy = $state(false);
  let progress = $state<{ received: number; total: number } | null>(null);
  let message = $state("");
  let notes = $state(false);

  onMount(() => {
    api
      .checkUpdate()
      .then((u) => {
        if (u && localStorage.getItem(SKIP) !== u.version) info = u;
      })
      .catch(() => {});
  });

  async function install() {
    if (!info?.asset_url || !info.asset_name) return;
    busy = true;
    message = "";
    const stop = await listen<{ received: number; total: number }>("update-progress", (e) => (progress = e.payload));
    try {
      const path = await api.installUpdate(info.asset_url, info.asset_name);
      message = t("Update downloaded to {path}. Run it to install.", { path });
    } catch (e) {
      message = String(e);
    } finally {
      stop();
      busy = false;
    }
  }

  function skip() {
    if (info) localStorage.setItem(SKIP, info.version);
    info = null;
  }

  const mb = (b: number) => (b / 1048576).toFixed(1);
</script>

{#if info}
  <div class="bar" role="status">
    <span class="text">
      {t("Version {version} is available (installed: {current}).", { version: info.version, current: info.current })}
    </span>
    {#if busy && progress}
      <span class="progress">
        <progress max={progress.total || 1} value={progress.received}></progress>
        {mb(progress.received)}{progress.total ? ` / ${mb(progress.total)}` : ""} MB
      </span>
    {:else if message}
      <span class="msg">{message}</span>
    {/if}
    <span class="actions">
      {#if info.notes}
        <button onclick={() => (notes = !notes)}>{t("What's new")}</button>
      {/if}
      {#if info.asset_url}
        <button class="primary" disabled={busy} onclick={install}>{t("Download and install")}</button>
      {:else}
        <a href={info.page} target="_blank" rel="noreferrer">{t("Release page")}</a>
      {/if}
      <button disabled={busy} onclick={skip}>{t("Skip this version")}</button>
      <button disabled={busy} title={t("Remind me later")} onclick={() => (info = null)}>✕</button>
    </span>
    {#if notes}
      <pre class="notes">{info.notes}</pre>
    {/if}
  </div>
{/if}

<style>
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 12px;
    padding: 6px 12px;
    background: var(--accent-bg, #2d4a6b);
    color: var(--text, #eee);
    font-size: 13px;
  }
  .text {
    font-weight: 600;
  }
  .actions {
    display: flex;
    gap: 6px;
    margin-left: auto;
    align-items: center;
  }
  .progress {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .msg {
    opacity: 0.9;
  }
  .notes {
    flex-basis: 100%;
    max-height: 200px;
    overflow: auto;
    margin: 0;
    white-space: pre-wrap;
    font-family: inherit;
  }
  a {
    color: inherit;
  }
</style>
