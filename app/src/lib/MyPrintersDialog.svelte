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
  import type { CatalogVendor } from "./api";
  import { t, tn } from "./i18n.svelte";

  interface Props {
    /** Drukarki wybrane dotąd (z kreatora). */
    initial: string[];
    /** Bieżąca drukarka. */
    current: string;
    onclose: () => void;
    /** Po zapisaniu: nowa lista i drukarki dodane teraz. */
    onsave: (printers: string[], added: string[]) => void;
  }
  let { initial, current, onclose, onsave }: Props = $props();

  let catalog = $state.raw<CatalogVendor[] | null>(null);
  let error = $state("");
  let chosen = $state<string[]>((() => [...initial])());
  let saving = $state(false);
  onMount(async () => {
    try {
      catalog = await api.printerCatalog();
    } catch (e) {
      error = String(e);
    }
  });

  const added = $derived(chosen.filter((id) => !initial.includes(id)));
  const removed = $derived(initial.filter((id) => !chosen.includes(id)));

  async function save() {
    saving = true;
    error = "";
    try {
      await api.finishSetup(chosen);
      onsave(chosen, added);
    } catch (e) {
      error = String(e);
      saving = false;
    }
  }
</script>

<PresetDialog title={t("My printers")} {onclose}>
  <div class="mine">
    <p class="lead">{t("Pick the printers you own – only these, plus your own and imported printers, appear in the printer list.")}</p>
    <PrinterPicker {catalog} bind:chosen {current} {error} />
  </div>
  {#snippet footer()}
    <span class="grow sub">
      {#if added.length || removed.length}
        {t("{added} to add, {removed} to remove", { added: added.length, removed: removed.length })}
      {:else}
        {tn(chosen.length, "{n} printer selected|{n} printers selected")}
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
