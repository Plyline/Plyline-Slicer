<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Nagłówek płyty w widoku 3D (jak w OrcaSlicer): nazwa płyty (kliknięcie = płyta aktywna)
     i małe przyciski: potnij, rozmieść, zablokuj, usuń płytę. -->
<script lang="ts">
  import Icon from "./Icon.svelte";
  import { t } from "./i18n.svelte";

  interface Props {
    index: number;
    name: string;
    active: boolean;
    locked: boolean;
    /** Liczba obiektów na płycie. */
    objects: number;
    canDelete: boolean;
    canSlice: boolean;
    disabled?: boolean;
    onselect: () => void;
    onslice: () => void;
    onarrange: () => void;
    onlock: () => void;
    ondelete: () => void;
  }
  let { index, name, active, locked, objects, canDelete, canSlice, disabled = false, onselect, onslice, onarrange, onlock, ondelete }: Props = $props();
  const label = $derived(name || t("Plate {n}", { n: index + 1 }));
</script>

<div class="plate-bar" class:active>
  <button class="name" onclick={onselect} title={active ? t("Active plate: slicing, preview and export use it") : t("Make this plate active")}>
    {label}<span class="count">{objects}</span>
  </button>
  <button onclick={onslice} disabled={disabled || !canSlice || !objects} title={t("Slice this plate")} aria-label={t("Slice this plate")}><Icon name="slice" size={14} /></button>
  <button onclick={onarrange} disabled={disabled || !objects} title={t("Arrange this plate")} aria-label={t("Arrange this plate")}><Icon name="arrange" size={14} /></button>
  <button class:on={locked} onclick={onlock} title={locked ? t("Unlock the plate (“Arrange all plates” may change it)") : t("Lock the plate (“Arrange all plates” leaves it as it is)")} aria-label={locked ? t("Unlock the plate") : t("Lock the plate")}>
    <Icon name={locked ? "lock" : "unlock"} size={14} />
  </button>
  {#if canDelete}
    <button onclick={ondelete} disabled={disabled} title={t("Delete the plate with its objects")} aria-label={t("Delete plate")}><Icon name="trash" size={14} /></button>
  {/if}
</div>

<style>
  .plate-bar {
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 8px;
    background: color-mix(in srgb, var(--card) 92%, transparent);
    border: 1px solid var(--card-line);
    box-shadow: 0 2px 8px rgb(0 0 0 / 0.25);
    white-space: nowrap;
    user-select: none;
  }
  .plate-bar.active {
    border-color: var(--accent);
  }
  button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    min-width: 24px;
    justify-content: center;
    padding: 0 4px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--muted);
    cursor: pointer;
    font: inherit;
    font-size: 12px;
  }
  button:hover:not(:disabled) {
    background: color-mix(in srgb, var(--accent) 18%, transparent);
    color: var(--text);
  }
  button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .name {
    padding: 0 8px;
    font-weight: 600;
    color: var(--text);
  }
  .active .name {
    color: var(--accent);
  }
  .count {
    font-weight: 500;
    font-size: 11px;
    color: var(--muted);
  }
  .on {
    color: var(--accent);
  }
</style>
