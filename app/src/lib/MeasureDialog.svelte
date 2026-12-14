<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Kreator kalibracji: pomiary wydruku testowego → nowe wartości ustawień (do zatwierdzenia). -->
<script lang="ts">
  import PresetDialog from "./PresetDialog.svelte";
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
    <div class="fields">
      {#each fields as f (f.id)}
        <label title={f.hint ?? ""}>
          <span>{f.label}</span>
          <input type="number" step="0.01" min="0" placeholder={String(f.nominal ?? "")} bind:value={input[f.id]} />
          <em>{f.nominal != null ? t("nominal {v}", { v: show(f.nominal) }) : ""}</em>
        </label>
      {/each}
    </div>
    {#if result.error}
      <div class="sub">{result.error}</div>
    {:else}
      {#if result.details.length}
        <ul class="details">{#each result.details as d}<li>{d}</li>{/each}</ul>
      {/if}
      <table>
        <thead><tr><th></th><th>{t("Setting")}</th><th>{t("Current value")}</th><th>{t("New value")}</th></tr></thead>
        <tbody>
          {#each result.changes as c (c.key)}
            <tr>
              <td><input type="checkbox" checked={!skip[c.key]} onchange={(e) => (skip = { ...skip, [c.key]: !e.currentTarget.checked })} /></td>
              <td title={c.key}>{c.label}</td>
              <td>{show(c.from)} {c.unit}</td>
              <td><b>{show(c.to)}</b> {c.unit}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#each result.warnings as w}<div class="warn">{w}</div>{/each}
      <p class="sub">
        {t("The new values go to the settings changes – save the filament preset (shrinkage, flow) or process preset (compensations) to keep them. Ideally print the test again and check the result.")}
      </p>
    {/if}
  </div>
  {#snippet footer()}
    <span class="grow"></span>
    <button class="small" onclick={onclose}>{t("Cancel")}</button>
    <button class="primary small" disabled={!!result.error || !chosen.length} onclick={() => onapply(chosen.map((c) => [c.key, c.to]))}>
      {t("Apply")}
    </button>
  {/snippet}
</PresetDialog>

<style>
  .content {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px 14px;
    box-sizing: border-box;
    min-width: 0;
  }
  .fields {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  label {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 90px 90px;
    gap: 8px;
    align-items: center;
    font-size: 12px;
  }
  label input {
    width: 100%;
    box-sizing: border-box;
  }
  label em {
    color: var(--muted);
    font-style: normal;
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
  .details {
    margin: 0;
    padding-left: 18px;
    font-size: 12px;
    color: var(--muted);
  }
  .sub {
    color: var(--muted);
    font-size: 12px;
    margin: 0;
  }
  .warn {
    font-size: 12px;
    color: #e0b050;
  }
  .grow {
    flex: 1;
  }
</style>
