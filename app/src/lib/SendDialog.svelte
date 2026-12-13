<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Wysyłanie pociętego G-code do drukarki w sieci (z opcjonalnym startem druku). -->
<script lang="ts">
  import PresetDialog from "./PresetDialog.svelte";
  import { api, PRINTER_KINDS } from "./api";
  import type { PrinterView } from "./api";

  interface Props {
    printers: PrinterView[];
    /** Proponowana nazwa pliku (bez rozszerzenia). */
    filename: string;
    /** Preset drukarki użyty do cięcia. */
    slicedPreset: string;
    presetNames: Record<string, string>;
    initial: string;
    onclose: () => void;
    onadd: () => void;
    onsent: (printer: PrinterView, started: boolean) => void;
  }
  let { printers, filename, slicedPreset, presetNames, initial, onclose, onadd, onsent }: Props = $props();

  let target = $state((() => initial)() || (() => printers[0]?.id ?? "")());
  let name = $state((() => filename)());
  let start = $state(true);
  let sending = $state(false);
  let error = $state("");

  const printer = $derived(printers.find((p) => p.id === target) ?? printers[0]);
  const mismatch = $derived(!!printer?.preset && printer.preset !== slicedPreset);

  async function send() {
    if (!printer) return;
    sending = true;
    error = "";
    try {
      await api.sendToPrinter(printer.id, name, start);
      onsent(printer, start);
    } catch (e) {
      error = String(e);
    } finally {
      sending = false;
    }
  }
</script>

<PresetDialog title="Wyślij do drukarki" size="small" {onclose}>
  <div class="form">
    {#if printers.length === 0}
      <p>Nie dodano jeszcze żadnej drukarki.</p>
      <button class="primary" onclick={onadd}>Dodaj drukarkę…</button>
    {:else}
      <label>
        <span>Drukarka</span>
        <select bind:value={target}>
          {#each printers as p (p.id)}<option value={p.id}>{p.name} ({PRINTER_KINDS[p.kind].label})</option>{/each}
        </select>
      </label>
      <label>
        <span>Nazwa pliku</span>
        <input type="text" bind:value={name} />
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={start} />
        <span>Rozpocznij drukowanie po wysłaniu</span>
      </label>
      {#if mismatch && printer?.preset}
        <div class="warn">
          G-code pocięto presetem „{presetNames[slicedPreset] ?? slicedPreset}”, a ta drukarka jest przypisana do
          „{presetNames[printer.preset] ?? printer.preset}”. Sprawdź, czy to na pewno właściwa drukarka.
        </div>
      {/if}
      {#if error}<div class="err">{error}</div>{/if}
    {/if}
  </div>
  {#snippet footer()}
    <div class="spacer"></div>
    <button class="ghost" onclick={onclose}>Anuluj</button>
    <button class="primary" onclick={send} disabled={!printer || !name.trim() || sending}>
      {sending ? "Wysyłanie…" : start ? "Wyślij i drukuj" : "Wyślij"}
    </button>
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
    grid-template-columns: 110px 1fr;
    align-items: center;
    gap: 10px;
    font-size: 13px;
  }
  label > span {
    color: var(--muted);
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
</style>
