<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<script lang="ts">
  import { api } from "./api";
  import { t } from "./i18n.svelte";
  import PresetDialog from "./PresetDialog.svelte";

  let { enabled, onsaved, onclose }: {
    enabled: [boolean | null, boolean | null];
    onsaved: (active: boolean) => void;
    onclose: () => void;
  } = $props();
  let usage = $state(false);
  let reports = $state(false);
  $effect(() => {
    usage = enabled[0] === true;
    reports = enabled[1] === true;
  });
  let busy = $state(false);
  let error = $state("");

  async function save(allowUsage: boolean, allowReports: boolean) {
    if (busy) return;
    busy = true;
    try {
      const current = await api.analyticsConsent(allowUsage, allowReports);
      onsaved(current[1] === true);
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<PresetDialog title={t("Statistics and diagnostics")} size="small" {onclose}>
  <div class="consent">
    <p>{t("Both choices are optional. All features work with sharing off. Uncheck a choice and save to stop sharing and request deletion.")}</p>
    <label><input type="checkbox" bind:checked={usage} disabled={busy} /> {t("Usage statistics")}</label>
    <p>{t("With your consent we send a random installation ID, day, system, app version and counts of launches, slices, errors, exports and transfers.")}</p>
    <p>{t("For each slice we include the catalog printer model, first material and nozzle, layer height, slicing time, estimated weight and use of Brick Layers, Arachne or Plyline One.")}</p>
    <label><input type="checkbox" bind:checked={reports} disabled={busy} /> {t("Crash and error reports")}</label>
    <p>{t("Send a separate random installation ID, session ID, day, system, version, error category, code location, last 30 operations, uptime, catalog printer, nozzle, layer height and approximate triangle count. Unexpected exits are reported on restart.")}</p>
    <p>{t("No error messages, screenshots or memory dumps are sent.")}</p>
    <p>{t("Models, G-code, file names, custom profile names and printer addresses stay private.")}</p>
    <details>
      <summary>{t("Privacy and deletion")}</summary>
      <p>{t("Cloudflare processes the connection, including your IP address. Statistics are stored in D1 in the EU for up to 90 days. Offline events expire after 30 days.")}</p>
      <p>{t("Withdraw consent in About Plyline. This clears the queue and requests deletion from the server when online. Keep the app open until the request reaches the server.")}</p>
      <p>{t("Controller and privacy contact")} · Damian Owczarek · dowczarek@proton.me</p>
    </details>
    {#if error}<div class="callout err" role="alert">{error}</div>{/if}
  </div>
  {#snippet footer()}
    <button disabled={busy} onclick={() => save(false, false)}>
      {enabled.includes(true) ? t("Turn off both and delete data") : t("No thanks")}
    </button>
    <button disabled={busy} onclick={() => save(usage, reports)}>{t("Save choices")}</button>
  {/snippet}
</PresetDialog>

<style>
  .consent { max-width: 520px; padding: 18px 22px; font-size: 13px; line-height: 1.55; }
  p { margin: 10px 0; }
  label { display: flex; align-items: center; gap: 8px; font-weight: 650; cursor: pointer; }
  input { accent-color: var(--accent); }
  summary { cursor: pointer; color: var(--accent); }
</style>
