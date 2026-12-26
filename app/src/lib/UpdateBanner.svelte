<script lang="ts">
  // Pobranie w tle, aktywacja dopiero po osobnej zgodzie.
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { api } from "$lib/api";
  import type { UpdateChannel, UpdateInfo } from "$lib/api";
  import { t } from "$lib/i18n.svelte";
  import Icon from "$lib/Icon.svelte";

  let { blocked, apply, channel }: { blocked: boolean; apply: (info: UpdateInfo) => Promise<void>; channel: UpdateChannel } = $props();
  let ready = $state(false);
  const SKIP = "slicer.skipUpdate";
  let info = $state<UpdateInfo | null>(null);
  let busy = $state(false);
  let progress = $state<{ received: number; total: number } | null>(null);
  let message = $state("");
  let notes = $state(false);

  let request = 0;
  onMount(() => { void check(false).catch(() => {}); });

  export async function check(manual = true) {
    if (busy) throw new Error(t("Another operation is in progress."));
    const serial = ++request;
    if (info && !!info.release_tag !== (channel === "alpha")) {
      info = null;
      ready = false;
      message = "";
      notes = false;
    }
    const update = await api.checkUpdate(channel);
    if (serial !== request || busy) return false;
    if (update?.id !== info?.id) {
      ready = false;
      notes = false;
      message = "";
    }
    info = update && (manual || localStorage.getItem(SKIP) !== update.id) ? update : null;
    return !!info;
  }

  export function isBusy() {
    return busy;
  }

  async function install() {
    if (!info || busy) return;
    busy = true;
    message = "";
    let stop: (() => void) | undefined;
    try {
      if (ready) {
        await apply(info);
        info = null;
      } else {
        stop = await listen<{ received: number; total: number }>("update-progress", (e) => (progress = e.payload));
        await api.downloadUpdate(info.id, channel);
        ready = true;
      }
    } catch (e) {
      message = String(e);
    } finally {
      progress = null;
      stop?.();
      busy = false;
    }
  }

  function skip() {
    if (info) localStorage.setItem(SKIP, info.id);
    info = null;
  }

  const mb = (b: number) => (b / 1048576).toFixed(1);
</script>

{#if info}
  <div class="bar" role="status">
    <span class="badge"><Icon name="zap" size={14} /></span>
    <span class="text">
      {info.kind === "frontend" ? t("Interface update") : info.kind === "languages" ? t("Language update") : t("Application update")}
      {info.version}
      {#if info.release_tag} · {t("Alpha")}{/if}
      {#if ready} · {t("Ready to apply")}{:else if info.supported} · {mb(info.size)} MB{/if}
    </span>
    {#if busy && progress}
      {@const pct = progress.total ? Math.min(100, (progress.received / progress.total) * 100) : 0}
      <span class="progress">
        <span class="track" class:indeterminate={!progress.total}><i style:width={progress.total ? `${pct}%` : undefined}></i></span>
        <span class="num">{mb(progress.received)}{progress.total ? ` / ${mb(progress.total)}` : ""} MB</span>
      </span>
    {:else if message}
      <span class="msg">{message}</span>
    {/if}
    <span class="actions">
      {#if info.notes}
        <button class="small ghost with-icon" class:open={notes} onclick={() => (notes = !notes)}>
          <Icon name="chevron" size={13} />{t("What's new")}
        </button>
      {/if}
      {#if info.supported}
        <button class="primary small with-icon" disabled={busy || (ready && blocked)} onclick={install}>
          <Icon name="export" size={14} />
          {!ready ? t("Download") : info.kind === "frontend" ? t("Reload interface") : info.kind === "languages" ? t("Apply languages") : t("Restart and update")}
        </button>
      {/if}
      {#if !info.supported || message}
        <a class="with-icon" href={info.release_tag ? `https://github.com/Plyline/Plyline-Slicer/releases/tag/${info.release_tag}` : "https://github.com/Plyline/Plyline-Slicer/releases/latest"} target="_blank" rel="noreferrer">{t("Release page")}<Icon name="external" size={13} /></a>
      {/if}
      <button class="small ghost" disabled={busy} onclick={skip}>{t("Skip this version")}</button>
      <button class="close" disabled={busy} title={t("Remind me later")} aria-label={t("Remind me later")} onclick={() => (info = null)}>
        <Icon name="close" size={14} />
      </button>
    </span>
    {#if notes}
      <pre class="notes">{info.notes}</pre>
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
    background: linear-gradient(90deg, rgba(245, 165, 36, 0.14), rgba(245, 165, 36, 0.05) 60%, rgba(245, 165, 36, 0.02)), var(--panel);
    border-bottom: 1px solid rgba(245, 165, 36, 0.22);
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
    transition:
      background-color 0.15s ease,
      color 0.15s ease;
  }
  .close:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.06);
    color: var(--text);
  }
  .progress {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .track {
    position: relative;
    width: 160px;
    height: 6px;
    border-radius: 99px;
    background: rgba(255, 255, 255, 0.08);
    overflow: hidden;
  }
  .track i {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--accent) linear-gradient(90deg, transparent, rgba(255, 255, 255, 0.45), transparent) 0 0 / 240px 100%
      repeat-y;
    animation: shimmer 1.3s linear infinite;
    transition: width 0.2s var(--ease-out);
  }
  .track.indeterminate i {
    width: 35%;
    animation:
      shimmer 1.3s linear infinite,
      sweep 1.1s ease-in-out infinite alternate;
  }
  @keyframes sweep {
    to {
      margin-left: 65%;
    }
  }
  .num {
    color: var(--muted);
    font-family: var(--mono);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }
  .msg {
    color: var(--muted);
  }
  .notes {
    flex-basis: 100%;
    max-height: 200px;
    overflow: auto;
    margin: 2px 0 4px;
    padding: 10px 12px;
    background: rgba(0, 0, 0, 0.22);
    border: 1px solid var(--card-line);
    border-radius: 10px;
    white-space: pre-wrap;
    font-family: inherit;
    line-height: 1.5;
    animation: rise 0.3s var(--ease-out) both;
  }
  a {
    color: var(--accent);
    text-decoration: none;
    font-weight: 500;
  }
  a:hover {
    color: var(--accent-hi);
  }
</style>
