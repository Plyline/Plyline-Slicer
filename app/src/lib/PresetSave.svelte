<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<script lang="ts">
  import type { PresetSummary } from "./api";
  import { t } from "./i18n.svelte";

  let { preset, onsave, ondiscard }: {
    preset: PresetSummary;
    onsave: (name?: string) => Promise<void>;
    ondiscard: () => void;
  } = $props();
  let copy = $state(false);
  let name = $state("");
  let saving = $state(false);
  let error = $state("");
  const create = $derived(copy || preset.origin !== "user");

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (saving || (create && !name.trim())) return;
    saving = true;
    error = "";
    try {
      await onsave(create ? name.trim() : undefined);
    } catch (e) {
      error = t("Save error: {error}", { error: String(e) });
    } finally {
      saving = false;
    }
  }
</script>

<form onsubmit={submit}>
  {#if error}<span role="alert">{error}</span>{/if}
  {#if create}
    {@const label = preset.kind === "process" ? t("New process name") : t("New preset name")}
    <input type="text" placeholder={label} aria-label={label} bind:value={name} disabled={saving} />
  {/if}
  <button type="submit" class="primary small" disabled={saving || (create && !name.trim())}>
    {create ? t("Save as new") : t("Save")}
  </button>
  {#if !create}
    <button type="button" class="small" disabled={saving} onclick={() => { copy = true; error = ""; }}>{t("Save as new")}</button>
  {/if}
  {#if copy}
    <button type="button" class="small" disabled={saving} onclick={() => { copy = false; error = ""; }}>{t("Cancel")}</button>
  {:else}
    <button type="button" class="small" disabled={saving} onclick={ondiscard}>{preset.kind === "process" ? t("Discard") : t("Discard changes")}</button>
  {/if}
</form>

<style>
  form {
    display: flex;
    gap: 6px;
    width: 100%;
    min-width: 0;
    flex-wrap: wrap;
  }
  input { flex: 1 1 150px; min-width: 0; }
  [role="alert"] { flex-basis: 100%; color: var(--danger); overflow-wrap: anywhere; }
</style>
