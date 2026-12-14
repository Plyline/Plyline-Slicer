<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Porównanie limitów ruchu z drukarki (Klipper) z bieżącymi ustawieniami i ich przejęcie. -->
<script lang="ts">
  import { label, t } from "./i18n.svelte";
  import PresetDialog from "./PresetDialog.svelte";
  import Icon from "./Icon.svelte";
  import { api } from "./api";
  import type { PrinterView, SettingDef } from "./api";

  interface Props {
    printer: PrinterView;
    schema: SettingDef[];
    /** Bieżąca wartość ustawienia (po presetach i zmianach). */
    current: (key: string) => unknown;
    onapply: (values: [string, unknown][]) => void;
    onclose: () => void;
  }
  let { printer, schema, current, onapply, onclose }: Props = $props();

  let rows = $state<{ key: string; label: string; unit: string; now: unknown; got: unknown; take: boolean }[]>([]);
  let notes = $state<string[]>([]);
  let error = $state("");
  let loading = $state(true);

  const same = (a: unknown, b: unknown) =>
    typeof a === "number" && typeof b === "number" ? Math.abs(a - b) < 1e-6 : String(a) === String(b);
  const show = (v: unknown) => (typeof v === "number" ? String(Math.round(v * 1000) / 1000) : v == null ? "—" : String(v));

  $effect(() => {
    api
      .printerLimits(printer.id)
      .then((l) => {
        notes = l.notes;
        rows = l.values.map(([key, got]) => {
          const def = schema.find((d) => d.key === key);
          const now = current(key);
          return { key, label: def ? label(def.label) : key, unit: def?.unit ?? "", now, got, take: !same(now, got) };
        });
      })
      .catch((e) => (error = String(e)))
      .finally(() => (loading = false));
  });

  const chosen = $derived(rows.filter((r) => r.take && !same(r.now, r.got)));
</script>

<PresetDialog title={t("Limits from printer – {name}", { name: printer.name })} size="small" {onclose}>
  <div class="form">
    {#if loading}
      <p class="hint loading"><span class="spin"><Icon name="refresh" size={14} /></span>{t("Reading Klipper configuration…")}</p>
    {:else if error}
      <div class="callout err"><Icon name="warning" size={15} /><span>{error}</span></div>
    {:else}
      <p class="hint">
        {t("Values for print time estimation. When applied, they go to the printer settings changes – save them in the preset if they should stay permanently.")}
      </p>
      <div class="table-card">
      <table>
        <thead><tr><th></th><th>{t("Setting")}</th><th>{t("Current value")}</th><th>{t("Printer")}</th></tr></thead>
        <tbody>
          {#each rows as r (r.key)}
            <tr class:same={same(r.now, r.got)}>
              <td><input type="checkbox" bind:checked={r.take} disabled={same(r.now, r.got)} /></td>
              <td title={r.key}>{r.label}</td>
              <td>{show(r.now)} {r.unit}</td>
              <td class="got"><b>{show(r.got)}</b> {r.unit}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      </div>
      {#each notes as n}<div class="callout warn"><Icon name="warning" size={15} /><span>{n}</span></div>{/each}
    {/if}
  </div>
  {#snippet footer()}
    <div class="spacer"></div>
    <button class="ghost" onclick={onclose}>{t("Cancel")}</button>
    <button class="primary" disabled={!chosen.length} onclick={() => onapply(chosen.map((r) => [r.key, r.got]))}>
      {chosen.length ? t("Apply ({n})", { n: chosen.length }) : t("No changes")}
    </button>
  {/snippet}
</PresetDialog>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 18px 20px;
  }
  .table-card {
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 12px;
    overflow: hidden;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
  }
  th {
    text-align: left;
    color: var(--muted);
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    padding: 8px 10px;
    background: rgba(255, 255, 255, 0.015);
  }
  td {
    padding: 7px 10px;
    border-top: 1px solid var(--card-line);
  }
  tbody tr {
    transition: background-color 0.15s ease;
  }
  tbody tr:not(.same):hover {
    background: var(--hover);
  }
  td.got b {
    color: var(--accent);
    font-weight: 600;
  }
  tr.same td,
  tr.same td.got b {
    color: var(--muted);
  }
  .hint {
    font-size: 12px;
    line-height: 1.45;
    color: var(--muted);
    margin: 0;
  }
  .loading {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 18px 0;
    justify-content: center;
  }
  .spin {
    display: grid;
    color: var(--accent);
    animation: spin 1s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .spacer {
    flex: 1;
  }
</style>
