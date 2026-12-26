<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<script lang="ts">
  import fixed from "../../../crates/slicer/assets/Plyline-One.json";
  import type { SettingDef } from "./api";
  import { i18n, label, t } from "./i18n.svelte";

  let { current, schema }: {
    current: (key: string) => unknown;
    schema: SettingDef[];
  } = $props();

  const nozzle = $derived(current("nozzle_diameter"));
  const rows = $derived(schema.filter((d) => Object.hasOwn(fixed, d.key)).map((d) => ({
    def: d, from: current(d.key), to: fixed[d.key as keyof typeof fixed],
  })).filter((r) => r.from !== undefined && r.from !== r.to));

  function display(v: unknown, unit?: string) {
    if (v === true) return t("On");
    if (v === false || v === "none" || v === "disabled") return t("Off");
    if (v === "rear") return t("Rear");
    if (v === "regular") return t("Regular");
    if (v === "grid") return t("Grid");
    if (typeof v === "number") return v.toLocaleString(i18n.code === "pl" ? "pl" : "en") + (unit ? " " + unit : "");
    return String(v ?? "–");
  }
</script>

<div class="settings">
  {#if typeof nozzle === "number" && nozzle !== 0.4}
    <p class="warning">{t("Selected nozzle: {size}. The 0.90 mm wall is designed for a 0.4 mm nozzle. Check the nozzle and printer preset.", { size: display(nozzle, "mm") })}</p>
  {/if}
  {#if Number(current("pressure_advance")) > 0.1}
    <p class="warning">{t("The current PA exceeds 0.10. Use the separate PA tower to test a wider range.")}</p>
  {/if}
  {#if current("horizontal_hole_layers")}
    <p>{t("Horizontal hole optimization is on. Layers near the holes can be thinner than 0.2 mm. The PA tower keeps its 0.2 mm steps.")}</p>
  {/if}
  <details>
    <summary>{t("Automatic settings for this plate")} · {rows.length}</summary>
    <div class="body">
      <p>{t("Use the first filament, a 0.4 mm nozzle and 100% scale. Check temperature and flow before testing. Keep the model upright. The rear bar has seam marks on its front face to keep the 46 mm measurement clear. Support and color painting, seam blockers and manual layer heights are ignored.")}</p>
      <p>{t("The preset stays unchanged. Temperature, flow, acceleration, speed limits and current dimensional corrections remain in effect. The outer wall keeps its speed during cooling. Judge PA at the front corners, away from the rear seam.")}</p>
      {#if rows.length}
        <table>
          <thead><tr><th>{t("Setting")}</th><th>{t("Current value")}</th><th>Plyline One</th></tr></thead>
          <tbody>
            {#each rows as row (row.def.key)}
              <tr><td title={row.def.key}>{label(row.def.label)}</td>
                <td>{display(row.from, row.def.unit)}</td><td>{display(row.to, row.def.unit)}</td></tr>
            {/each}
          </tbody>
        </table>
      {:else}
        <p>{t("No differences from the current settings.")}</p>
      {/if}
    </div>
  </details>
</div>

<style>
  .settings { grid-column: 1 / -1; font-size: 12px; line-height: 1.45; color: var(--muted); }
  summary { cursor: pointer; color: var(--accent-hi); padding: 4px 0; }
  .body { max-height: min(32vh, 300px); overflow: auto; padding: 4px 10px; background: var(--card); border-radius: 8px; }
  p { margin: 4px 0 8px; }
  .warning { color: var(--warn); }
  table { width: 100%; border-collapse: collapse; text-align: left; }
  th, td { padding: 5px 4px; border-bottom: 1px solid var(--card-line); overflow-wrap: anywhere; }
  th { position: sticky; top: 0; background: var(--card); color: var(--text); }
  td:last-child { color: var(--accent-hi); }
</style>
