<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Porównanie limitów ruchu z drukarki (Klipper) z bieżącymi ustawieniami i ich przejęcie. -->
<script lang="ts">
  import { label, t } from "./i18n.svelte";
  import PresetDialog from "./PresetDialog.svelte";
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
      <p class="hint">{t("Reading Klipper configuration…")}</p>
    {:else if error}
      <div class="err">{error}</div>
    {:else}
      <p class="hint">
        {t("Values for print time estimation. When applied, they go to the printer settings changes – save them in the preset if they should stay permanently.")}
      </p>
      <table>
        <thead><tr><th></th><th>{t("Setting")}</th><th>{t("Current value")}</th><th>{t("Printer")}</th></tr></thead>
        <tbody>
          {#each rows as r (r.key)}
            <tr class:same={same(r.now, r.got)}>
              <td><input type="checkbox" bind:checked={r.take} disabled={same(r.now, r.got)} /></td>
              <td title={r.key}>{r.label}</td>
              <td>{show(r.now)} {r.unit}</td>
              <td><b>{show(r.got)}</b> {r.unit}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#each notes as n}<div class="warn">{n}</div>{/each}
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
    gap: 10px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
  th {
    text-align: left;
    color: var(--muted);
    font-weight: normal;
    padding: 3px 6px;
  }
  td {
    padding: 3px 6px;
    border-top: 1px solid var(--line);
  }
  tr.same td {
    color: var(--muted);
  }
  .hint {
    font-size: 12px;
    color: var(--muted);
    margin: 0;
  }
  .warn {
    font-size: 12px;
    color: #e0b050;
  }
  .err {
    color: #e06060;
    font-size: 12px;
  }
  .spacer {
    flex: 1;
  }
</style>
