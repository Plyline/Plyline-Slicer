<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- „Moje drukarki”: dodawanie i usuwanie drukarek z biblioteki producentów (ten sam wybór co
     w kreatorze). Lista drukarek w oknie głównym pokazuje tylko te drukarki oraz własne
     i zaimportowane – nie cały katalog. -->
<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "./Icon.svelte";
  import PresetDialog from "./PresetDialog.svelte";
  import PrinterPicker from "./PrinterPicker.svelte";
  import { api } from "./api";
  import type { PresetSummary, PrinterCatalog } from "./api";
  import { existingPrinters } from "./printerCatalog";
  import { t, tn } from "./i18n.svelte";

  interface Props {
    /** Wszystkie presety – zapisywane są tylko istniejące drukarki. */
    presets: PresetSummary[];
    /** Drukarki wybrane dotąd (z kreatora). */
    initial: string[];
    /** Bieżąca drukarka. */
    current: string;
    onclose: () => void;
    /** Po włączeniu producentów wybranych drukarek – przeładowanie biblioteki okna głównego. */
    onlibrary: () => Promise<void>;
    /** Po zapisaniu: nowa lista i drukarki dodane teraz. */
    onsave: (printers: string[], added: string[]) => void;
  }
  let { presets, initial, current, onclose, onlibrary, onsave }: Props = $props();

  let catalog = $state.raw<PrinterCatalog | null>(null);
  let error = $state("");
  let chosen = $state<string[]>((() => [...initial])());
  let saving = $state(false);
  async function load() {
    error = "";
    try {
      catalog = await api.printerCatalog();
    } catch (e) {
      error = String(e);
    }
  }
  onMount(load);

  /** Tylko istniejące presety drukarek (usunięte znikają z listy przy zapisie). */
  const valid = $derived(existingPrinters(chosen, presets));
  const before = $derived(existingPrinters(initial, presets));
  const added = $derived(valid.filter((id) => !before.includes(id)));
  const removed = $derived(before.filter((id) => !valid.includes(id)));
  /** Bieżąca drukarka usunięta z „Moich drukarek” zostaje na liście do zmiany drukarki. */
  const keepsCurrent = $derived(!!current && before.includes(current) && !valid.includes(current));

  async function save() {
    saving = true;
    error = "";
    try {
      // Drukarki wyłączonych producentów: producent jest włączany, biblioteka wczytana od nowa
      // (dopiero wtedy drukarki są w `presets`).
      if (chosen.length && (await api.enablePrinterVendors(chosen))) await onlibrary();
      await api.finishSetup(valid);
      onsave(valid, added);
    } catch (e) {
      error = String(e);
      saving = false;
    }
  }
</script>

<PresetDialog title={t("My printers")} {onclose}>
  <div class="mine">
    <p class="lead">{t("Pick the printers you own – only these, plus your own and imported printers, appear in the printer list.")}</p>
    <PrinterPicker {catalog} bind:chosen {current} {error} onretry={load} />
    {#if keepsCurrent}
      <p class="hint"><Icon name="info" size={14} />{t("The current printer stays in the list until you switch to another printer.")}</p>
    {/if}
  </div>
  {#snippet footer()}
    <span class="grow sub">
      {#if added.length || removed.length}
        {t("{added} to add, {removed} to remove", { added: added.length, removed: removed.length })}
      {:else}
        {tn(valid.length, "{n} printer selected|{n} printers selected")}
      {/if}
    </span>
    <button class="small" onclick={onclose}>{t("Cancel")}</button>
    <button class="primary small with-icon" onclick={save} disabled={saving}><Icon name="check" size={14} />{t("Save")}</button>
  {/snippet}
</PresetDialog>

<style>
  .mine {
    grid-row: 1 / -1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px 20px;
  }
  .lead {
    margin: 0;
    color: var(--muted);
    line-height: 1.5;
  }
  .hint {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0;
    color: var(--warn);
    font-size: 12px;
  }
  .grow {
    flex: 1;
  }
  .sub {
    color: var(--muted);
    font-size: 12px;
  }
  .with-icon {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
</style>
