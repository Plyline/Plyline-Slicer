<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<script lang="ts">
  // Czcionki dołączone do aplikacji (działają bez internetu).
  import "@fontsource-variable/inter";
  import "@fontsource/space-grotesk/500.css";
  import "@fontsource/space-grotesk/700.css";
  import "@fontsource/jetbrains-mono/500.css";
  import "../app.css";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { api } from "$lib/api";
  import { t } from "$lib/i18n.svelte";
  let { children } = $props();
  const ready = api.waitForStartup().catch((error) => {
    document.getElementById("splash")?.remove();
    throw error;
  });
</script>

{#await ready then}
  {@render children()}
{:catch error}
  <main role="alert" data-tauri-drag-region>
    <p>{t("Could not start Plyline Slicer.")} {String(error)}</p>
    <button onclick={() => getCurrentWindow().close()}>{t("Close")}</button>
  </main>
{/await}

<style>
  main {
    display: grid;
    place-content: center;
    justify-items: center;
    height: 100vh;
    padding: 2rem;
  }
</style>
