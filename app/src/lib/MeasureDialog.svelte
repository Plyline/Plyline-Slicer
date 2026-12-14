<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Kreator kalibracji: pomiary wydruku testowego → nowe wartości ustawień (do zatwierdzenia). -->
<script lang="ts">
  import PresetDialog from "./PresetDialog.svelte";
  import Icon from "./Icon.svelte";
  import type { CalibKind } from "./api";
  import { computeWizard, wizardFields } from "./wizards";
  import { t } from "./i18n.svelte";

  interface Props {
    kind: CalibKind;
    title: string;
    current: (key: string) => unknown;
    onapply: (values: [string, number][]) => void;
    onclose: () => void;
  }
  let { kind, title, current, onapply, onclose }: Props = $props();

  const fields = $derived(wizardFields(kind));
  let input = $state<Record<string, number | null>>({});
  const result = $derived(computeWizard(kind, input, current));
  const show = (v: unknown) => (typeof v === "number" ? String(+v.toFixed(4)).replace(".", ",") : v == null ? "—" : String(v));
  let skip = $state<Record<string, boolean>>({});
  const chosen = $derived(result.changes.filter((c) => !skip[c.key] && Math.abs(c.to - c.from) > 1e-9));
</script>

<PresetDialog title={t("Measurements: {title}", { title })} size="small" {onclose}>
  <div class="content">
    <p class="sub">{t("Enter the dimensions measured with calipers on the cooled print (mm, to 0.01).")}</p>
    <div class="fields card">
      {#each fields as f (f.id)}
        <label title={f.hint ?? ""}>
          <span>{f.label}</span>
          <input type="number" step="0.01" min="0" placeholder={String(f.nominal ?? "")} bind:value={input[f.id]} />
          <em>{f.nominal != null ? t("nominal {v}", { v: show(f.nominal) }) : ""}</em>
        </label>
      {/each}
    </div>
    {#if result.error}
      <div class="callout info"><Icon name="info" size={15} /><span>{result.error}</span></div>
    {:else}
      {#if result.details.length}
        <ul class="details">{#each result.details as d}<li>{d}</li>{/each}</ul>
      {/if}
      <div class="table-card">
      <table>
        <thead><tr><th></th><th>{t("Setting")}</th><th>{t("Current value")}</th><th>{t("New value")}</th></tr></thead>
        <tbody>
          {#each result.changes as c (c.key)}
            <tr>
              <td><input type="checkbox" checked={!skip[c.key]} onchange={(e) => (skip = { ...skip, [c.key]: !e.currentTarget.checked })} /></td>
              <td title={c.key}>{c.label}</td>
              <td>{show(c.from)} {c.unit}</td>
              <td class="new"><b>{show(c.to)}</b> {c.unit}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      </div>
      {#each result.warnings as w}<div class="callout warn"><Icon name="warning" size={15} /><span>{w}</span></div>{/each}
      <p class="sub">
        {t("The new values go to the settings changes – save the filament preset (shrinkage, flow) or process preset (compensations) to keep them. Ideally print the test again and check the result.")}
      </p>
    {/if}
  </div>
  {#snippet footer()}
    <span class="grow"></span>
    <button class="small" onclick={onclose}>{t("Cancel")}</button>
    <button class="primary small with-icon" disabled={!!result.error || !chosen.length} onclick={() => onapply(chosen.map((c) => [c.key, c.to]))}>
      <Icon name="check" size={14} />{t("Apply")}
    </button>
  {/snippet}
</PresetDialog>

<style>
  .content {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 18px 20px;
    box-sizing: border-box;
    min-width: 0;
  }
  .card {
    padding: 10px 12px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: var(--radius);
  }
  .fields {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  label {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 96px 96px;
    gap: 10px;
    align-items: center;
    font-size: 12.5px;
  }
  label input {
    width: 100%;
    height: 30px;
    box-sizing: border-box;
    font-family: var(--mono);
    font-size: 12.5px;
  }
  label em {
    color: var(--muted);
    font-style: normal;
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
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
  tbody tr:hover {
    background: var(--hover);
  }
  td.new b {
    color: var(--accent);
    font-weight: 600;
  }
  .details {
    margin: 0;
    padding-left: 18px;
    font-size: 12px;
    color: var(--muted);
    line-height: 1.5;
  }
  .sub {
    color: var(--muted);
    font-size: 12px;
    line-height: 1.45;
    margin: 0;
  }
  .with-icon {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .grow {
    flex: 1;
  }
</style>
