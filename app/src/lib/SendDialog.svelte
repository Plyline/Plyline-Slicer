<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Wysyłanie pociętego G-code do drukarki w sieci (z opcjonalnym startem druku). -->
<script lang="ts">
  import PresetDialog from "./PresetDialog.svelte";
  import Icon from "./Icon.svelte";
  import { api, PRINTER_KINDS } from "./api";
  import { listen } from "@tauri-apps/api/event";
  import type { PrinterView } from "./api";
  import { t, tn } from "./i18n.svelte";
  import { confirmPostProcess } from "./postProcess";

  interface Props {
    /** Płyta (aktywna) i klucz jej stanu w chwili cięcia – wysyłany jest jej G-code. */
    plate: number;
    plateKey: string;
    printers: PrinterView[];
    /** Proponowana nazwa pliku (bez rozszerzenia). */
    filename: string;
    /** Preset drukarki użyty do cięcia. */
    slicedPreset: string;
    presetNames: Record<string, string>;
    initial: string;
    /** Szacowany czas i filament pociętej płyty (do historii). */
    estimatedS: number | null;
    filamentMm: number | null;
    onclose: () => void;
    onadd: () => void;
    onsent: (printer: PrinterView, started: boolean) => void;
    onqueued: (copies: number) => void;
  }
  let { plate, plateKey, printers, filename, slicedPreset, presetNames, initial, estimatedS, filamentMm, onclose, onadd, onsent, onqueued }: Props =
    $props();

  let mode = $state<"now" | "queue">("now");
  /** Kolejka: "" = dowolna drukarka z presetem użytym do cięcia. */
  let queueTarget = $state("");
  let copies = $state(1);
  const compatible = $derived(printers.filter((p) => p.preset === slicedPreset));

  let target = $state((() => initial)() || (() => printers[0]?.id ?? "")());
  let name = $state((() => filename)());
  let start = $state(true);
  let sending = $state(false);
  let error = $state("");

  const printer = $derived(printers.find((p) => p.id === target) ?? printers[0]);
  const mismatch = $derived(!!printer?.preset && printer.preset !== slicedPreset);

  async function enqueue() {
    sending = true;
    error = "";
    try {
      if (!(await confirmPostProcess(plate, plateKey))) return;
      await api.farmEnqueue({
        plate,
        key: plateKey,
        name,
        preset: slicedPreset || null,
        target: queueTarget || null,
        copies: Math.max(1, Math.min(50, Math.round(copies) || 1)),
        estimatedS,
        filamentMm,
      });
      onqueued(copies);
    } catch (e) {
      error = String(e);
    } finally {
      sending = false;
    }
  }

  /** Postęp wysyłania: bajty wysłane / wszystkie, prędkość [B/s]. */
  let progress = $state<{ sent: number; total: number; rate: number } | null>(null);

  const fmtSize = (b: number) =>
    b >= 1048576 ? `${(b / 1048576).toFixed(1)} MB` : b >= 1024 ? `${Math.round(b / 1024)} kB` : `${b} B`;

  async function send() {
    if (!printer) return;
    sending = true;
    error = "";
    progress = null;
    const id = printer.id;
    const t0 = performance.now();
    const unlisten = await listen<{ id: string; sent: number; total: number }>("upload-progress", (e) => {
      if (e.payload.id !== id) return;
      const dt = (performance.now() - t0) / 1000;
      progress = { sent: e.payload.sent, total: e.payload.total, rate: dt > 0.2 ? e.payload.sent / dt : 0 };
    });
    try {
      if (!(await confirmPostProcess(plate, plateKey))) return;
      await api.sendToPrinter(plate, plateKey, id, name, start, estimatedS, filamentMm);
      onsent(printer, start);
    } catch (e) {
      error = String(e);
    } finally {
      unlisten();
      sending = false;
    }
  }
</script>

<PresetDialog title={t("Send to printer")} size="small" {onclose}>
  <div class="form">
    {#if printers.length === 0}
      <div class="empty">
        <span class="empty-icon"><Icon name="printer" size={22} /></span>
        <p>{t("No printer has been added yet.")}</p>
        <button class="primary" onclick={onadd}>{t("Add printer…")}</button>
      </div>
    {:else}
      <div class="modes" class:right={mode === "queue"} role="tablist">
        <span class="thumb" aria-hidden="true"></span>
        <button role="tab" aria-selected={mode === "now"} class:active={mode === "now"} onclick={() => (mode = "now")}>
          <Icon name="send" size={15} />{t("Send now")}
        </button>
        <button role="tab" aria-selected={mode === "queue"} class:active={mode === "queue"} onclick={() => (mode = "queue")}>
          <Icon name="queue" size={15} />{t("To queue")}
        </button>
      </div>
      {#if mode === "queue"}
        <label>
          <span>{t("Printer")}</span>
          <select bind:value={queueTarget}>
            <option value="">{t("any with preset “{preset}” ({n})", { preset: presetNames[slicedPreset] ?? slicedPreset, n: compatible.length })}</option>
            {#each printers as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
          </select>
        </label>
        <label>
          <span>{t("File name")}</span>
          <input type="text" bind:value={name} />
        </label>
        <label>
          <span>{t("Number of copies")}</span>
          <input type="number" min="1" max="50" bind:value={copies} />
        </label>
        <p class="hint">
          {t("The queue sends a job when the printer is idle and you confirm the plate is empty (dashboard in the “Device” tab). Automatic sending is enabled on the dashboard.")}
        </p>
        {#if queueTarget === "" && compatible.length === 0}
          <div class="callout warn"><Icon name="warning" size={15} /><span>{t("No printer has the preset “{preset}” assigned – assign it in the printer settings or choose a specific printer.", { preset: presetNames[slicedPreset] ?? slicedPreset })}</span></div>
        {/if}
      {:else}
      <label>
        <span>{t("Printer")}</span>
        <select bind:value={target}>
          {#each printers as p (p.id)}<option value={p.id}>{p.name} ({PRINTER_KINDS[p.kind].label})</option>{/each}
        </select>
      </label>
      <label>
        <span>{t("File name")}</span>
        <input type="text" bind:value={name} />
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={start} />
        <span>{t("Start printing after sending")}</span>
      </label>
      {#if mismatch && printer?.preset}
        <div class="callout warn">
          <Icon name="warning" size={15} />
          <span>{t("The G-code was sliced with preset “{sliced}”, but this printer is assigned to “{assigned}”. Check that this is really the right printer.", { sliced: presetNames[slicedPreset] ?? slicedPreset, assigned: presetNames[printer.preset] ?? printer.preset })}</span>
        </div>
      {/if}
      {/if}
      {#if sending && mode === "now"}
        {@const pct = progress && progress.total ? (progress.sent / progress.total) * 100 : 0}
        <div class="progress">
          <div class="progress-bar"><i style:width={`${pct}%`} class:wait={!progress}></i></div>
          <div class="ptext">
            {#if !progress}
              {t("Connecting to printer…")}
            {:else if progress.sent >= progress.total}
              {start
                ? t("Sent {size} – the printer is saving the file and starting the print…", { size: fmtSize(progress.total) })
                : t("Sent {size} – the printer is saving the file…", { size: fmtSize(progress.total) })}
            {:else}
              {pct.toFixed(0)}% · {t("{sent} of {total}", { sent: fmtSize(progress.sent), total: fmtSize(progress.total) })}{#if progress.rate > 0} · {fmtSize(progress.rate)}/s · {t("about {s} s left", { s: Math.max(1, Math.round((progress.total - progress.sent) / progress.rate)) })}{/if}
            {/if}
          </div>
        </div>
      {/if}
      {#if error}<div class="callout err"><Icon name="warning" size={15} /><span>{error}</span></div>{/if}
    {/if}
  </div>
  {#snippet footer()}
    <div class="spacer"></div>
    <button class="ghost" onclick={onclose}>{t("Cancel")}</button>
    {#if mode === "queue"}
      <button class="primary" onclick={enqueue} disabled={!printers.length || !name.trim() || sending}>
        {copies > 1 ? tn(copies, "Add {n} job to queue|Add {n} jobs to queue") : t("Add to queue")}
      </button>
    {:else}
      <button class="primary" onclick={send} disabled={!printer || !name.trim() || sending}>
        {sending ? t("Sending…") : start ? t("Send and print") : t("Send")}
      </button>
    {/if}
  {/snippet}
</PresetDialog>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 18px 20px;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    padding: 18px 0 8px;
    text-align: center;
  }
  .empty p {
    margin: 0;
    color: var(--muted);
  }
  .empty-icon {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: 12px;
    background: var(--card);
    border: 1px solid var(--card-line);
    color: var(--muted);
  }
  label {
    display: grid;
    /* minmax(0, …): długa nazwa presetu w liście nie rozpycha okna. */
    grid-template-columns: 120px minmax(0, 1fr);
    align-items: center;
    gap: 12px;
    font-size: 13px;
  }
  label > span {
    color: var(--muted);
  }
  label > select,
  label > input:not([type="checkbox"]) {
    width: 100%;
    min-width: 0;
    height: 32px;
    box-sizing: border-box;
    text-overflow: ellipsis;
  }
  label.check {
    grid-template-columns: auto 1fr;
    gap: 8px;
    margin-left: 132px;
    cursor: pointer;
  }
  label.check > span {
    color: var(--text);
  }
  .spacer {
    flex: 1;
  }
  /* Przełącznik segmentowy z przesuwanym wskaźnikiem. */
  .modes {
    position: relative;
    display: grid;
    grid-template-columns: 1fr 1fr;
    padding: 3px;
    margin-bottom: 2px;
    background: var(--field);
    border: 1px solid var(--card-line);
    border-radius: 11px;
  }
  .thumb {
    position: absolute;
    top: 3px;
    bottom: 3px;
    left: 3px;
    width: calc(50% - 3px);
    border-radius: 8px;
    background: var(--chip);
    border: 1px solid #2e3440;
    box-shadow: 0 4px 12px -4px rgba(0, 0, 0, 0.6);
    transition: transform 0.32s var(--ease-spring);
  }
  .modes.right .thumb {
    transform: translateX(100%);
  }
  .modes button {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    padding: 7px 10px;
    background: none;
    border: none;
    border-radius: 8px;
    color: var(--muted);
    font-size: 13px;
    font-weight: 500;
    cursor: pointer;
    transition: color 0.18s ease;
  }
  .modes button:hover {
    color: var(--text);
  }
  .modes button.active {
    color: var(--accent);
  }
  .progress {
    display: flex;
    flex-direction: column;
    gap: 7px;
    padding: 12px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 12px;
    animation: rise 0.3s var(--ease-out) both;
  }
  .progress :global(.progress-bar > i.wait) {
    width: 30% !important;
    animation:
      shimmer 1.3s linear infinite,
      slide 1.1s ease-in-out infinite alternate;
  }
  @keyframes slide {
    from {
      margin-left: 0;
    }
    to {
      margin-left: 70%;
    }
  }
  .ptext {
    font-size: 12px;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .hint {
    margin: 0 0 0 132px;
    color: var(--muted);
    font-size: 12px;
    line-height: 1.45;
  }
</style>
