<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Wysyłanie pociętego G-code do drukarki w sieci (z opcjonalnym startem druku). -->
<script lang="ts">
  import PresetDialog from "./PresetDialog.svelte";
  import { api, PRINTER_KINDS } from "./api";
  import { listen } from "@tauri-apps/api/event";
  import type { PrinterView } from "./api";
  import { t, tn } from "./i18n.svelte";

  interface Props {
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
  let { printers, filename, slicedPreset, presetNames, initial, estimatedS, filamentMm, onclose, onadd, onsent, onqueued }: Props =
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
      await api.farmEnqueue({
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
      await api.sendToPrinter(id, name, start, estimatedS, filamentMm);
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
      <p>{t("No printer has been added yet.")}</p>
      <button class="primary" onclick={onadd}>{t("Add printer…")}</button>
    {:else}
      <div class="modes">
        <button class:active={mode === "now"} onclick={() => (mode = "now")}>{t("Send now")}</button>
        <button class:active={mode === "queue"} onclick={() => (mode = "queue")}>{t("To queue")}</button>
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
          <div class="warn">{t("No printer has the preset “{preset}” assigned – assign it in the printer settings or choose a specific printer.", { preset: presetNames[slicedPreset] ?? slicedPreset })}</div>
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
        <div class="warn">
          {t("The G-code was sliced with preset “{sliced}”, but this printer is assigned to “{assigned}”. Check that this is really the right printer.", { sliced: presetNames[slicedPreset] ?? slicedPreset, assigned: presetNames[printer.preset] ?? printer.preset })}
        </div>
      {/if}
      {/if}
      {#if sending && mode === "now"}
        {@const pct = progress && progress.total ? (progress.sent / progress.total) * 100 : 0}
        <div class="progress">
          <div class="bar"><i style:width={`${pct}%`} class:wait={!progress}></i></div>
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
      {#if error}<div class="err">{error}</div>{/if}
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
    gap: 10px;
    padding: 14px;
  }
  label {
    display: grid;
    /* minmax(0, …): długa nazwa presetu w liście nie rozpycha okna. */
    grid-template-columns: 110px minmax(0, 1fr);
    align-items: center;
    gap: 10px;
    font-size: 13px;
  }
  label > span {
    color: var(--muted);
  }
  label > select,
  label > input:not([type="checkbox"]) {
    width: 100%;
    min-width: 0;
    box-sizing: border-box;
    text-overflow: ellipsis;
  }
  label.check {
    grid-template-columns: auto 1fr;
    margin-left: 120px;
  }
  label.check > span {
    color: var(--text);
  }
  .warn,
  .err {
    padding: 8px 10px;
    border-radius: 6px;
    font-size: 12.5px;
    line-height: 1.4;
  }
  .warn {
    background: #33301c;
    color: var(--warn);
  }
  .err {
    background: #2a1a1c;
    color: var(--danger);
    word-break: break-word;
  }
  .spacer {
    flex: 1;
  }
  .modes {
    display: flex;
    gap: 4px;
  }
  .modes button {
    flex: 1;
    background: none;
    border: 1px solid var(--line);
  }
  .modes button.active {
    border-color: var(--accent, #6aa9ff);
    background: rgba(106, 169, 255, 0.1);
  }
  .progress {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .bar {
    height: 8px;
    border-radius: 4px;
    background: var(--line);
    overflow: hidden;
  }
  .bar i {
    display: block;
    height: 100%;
    background: var(--accent, #6aa9ff);
    transition: width 0.15s linear;
  }
  .bar i.wait {
    width: 30% !important;
    animation: slide 1.1s ease-in-out infinite alternate;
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
    margin: 0;
    color: var(--muted);
    font-size: 12px;
  }
</style>
