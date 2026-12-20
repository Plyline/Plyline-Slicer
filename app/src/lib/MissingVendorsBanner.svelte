<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Pasek „brakuje presetów producentów”: po przejściu z pełnego instalatora na mały pakiety
     wybranych producentów albo potrzebne presetom użytkownika / „Moim drukarkom” mogą nie być
     zainstalowane. Pasek je wymienia i pobiera dopiero po kliknięciu (podpisana ścieżka
     aktualizacji presetów, z postępem). Indeks wydania jest pobierany tylko, gdy czegoś brakuje.
     Presety użytkownika zostają nietknięte. -->
<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { api } from "$lib/api";
  import type { VendorDownloadProgress } from "$lib/api";
  import { t, tn } from "$lib/i18n.svelte";
  import Icon from "$lib/Icon.svelte";
  import { downloadRefs, formatSize, missingRows } from "$lib/vendorSelection";
  import type { MissingRow } from "$lib/vendorSelection";

  interface Props {
    /** Bieżący wybór presetów (producenci tych presetów też są potrzebni). */
    inUse: string[];
    /** Po pobraniu (przeładowanie biblioteki w oknie głównym). */
    onchanged: () => Promise<void>;
  }
  let { inUse, onchanged }: Props = $props();

  let rows = $state<MissingRow[]>([]);
  /** Wydanie niedostępne – komunikat; pakietów nie da się teraz pobrać. */
  let offline = $state("");
  let busy = $state(false);
  let message = $state("");
  let progress = $state<VendorDownloadProgress | null>(null);
  let hidden = $state(false);

  async function check(refresh: boolean) {
    const missing = await api.missingVendorPackages(inUse.filter(Boolean)).catch(() => []);
    if (!missing.length) {
      rows = [];
      return;
    }
    const online = await api.onlineVendors(refresh).catch((e) => ({ packages: [], error: String(e) }));
    offline = online.error ?? "";
    rows = missingRows(missing, online.error ? null : online.packages);
  }
  onMount(() => {
    check(false);
  });

  const downloadable = $derived(rows.filter((r) => r.pkg));
  const size = $derived(downloadable.reduce((s, r) => s + (r.pkg?.size ?? 0), 0));
  const needed = $derived([...new Set(rows.flatMap((r) => r.needed_by))]);

  async function download() {
    busy = true;
    message = "";
    let stop = () => {};
    try {
      stop = await listen<VendorDownloadProgress>("vendor-download", (e) => (progress = e.payload));
      const pkgs = downloadable.flatMap((r) => (r.pkg ? [r.pkg] : []));
      const r = await api.installVendorPackages(downloadRefs(pkgs, pkgs.map((p) => p.id)), false);
      if (r.installed.length) await onchanged();
      message = r.errors.length
        ? t("Some packages could not be downloaded: {list}", { list: r.errors.join("; ") })
        : r.installed.length
          ? tn(r.installed.length, "Downloaded presets of {n} manufacturer|Downloaded presets of {n} manufacturers")
          : "";
      await check(false);
      if (!rows.length && !r.errors.length) setTimeout(() => (message = ""), 4000);
    } catch (e) {
      message = String(e);
    } finally {
      stop();
      progress = null;
      busy = false;
    }
  }
</script>

{#if !hidden && (rows.length || message)}
  <div class="bar" role="status">
    <span class="badge"><Icon name="warning" size={14} /></span>
    {#if rows.length}
      <span class="text" title={needed.length ? t("Needed by: {list}", { list: needed.join(", ") }) : undefined}>
        {t("Presets for {list} are missing", { list: rows.map((r) => r.name).join(", ") })}
      </span>
      {#if offline}
        <span class="msg">{t("They cannot be downloaded right now: {error}", { error: offline })}</span>
      {:else if needed.length}
        <span class="msg">{t("Your presets and printers that need them are kept unchanged.")}</span>
      {/if}
    {/if}
    {#if progress?.phase === "download"}
      <span class="msg">{t("Downloading {name} ({n} of {total})…", { name: progress.name, n: progress.done + 1, total: progress.total })}</span>
    {:else if message}
      <span class="msg">{message}</span>
    {/if}
    <span class="actions">
      {#if downloadable.length}
        <button class="primary small with-icon" disabled={busy} onclick={download}>
          <Icon name="import" size={14} />{t("Download ({size})", { size: formatSize(size) })}
        </button>
      {:else if offline}
        <button class="small with-icon" disabled={busy} onclick={() => check(true)}><Icon name="refresh" size={13} />{t("Try again")}</button>
      {/if}
      <button class="close" disabled={busy} title={t("Remind me later")} aria-label={t("Remind me later")} onclick={() => (hidden = true)}>
        <Icon name="close" size={14} />
      </button>
    </span>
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
    background: linear-gradient(90deg, rgba(227, 195, 90, 0.12), rgba(227, 195, 90, 0.03) 60%, transparent), var(--panel);
    border-bottom: 1px solid rgba(227, 195, 90, 0.22);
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
    background: rgba(227, 195, 90, 0.16);
    color: var(--warn);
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
</style>
