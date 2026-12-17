<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- O programie: wersja, autor, licencja AGPL (wymagane informacje prawne z §5), kod źródłowy,
     pełny tekst licencji, lista komponentów zewnętrznych (z plików LICENSE i NOTICE repozytorium)
     i pełne teksty licencji zależności (THIRD-PARTY-LICENSES.md, ~400 KB – ładowane dopiero po
     rozwinięciu sekcji, w osobnym fragmencie paczki). -->
<script lang="ts">
  import { getVersion } from "@tauri-apps/api/app";
  import { onMount } from "svelte";
  import { t } from "./i18n.svelte";
  import Icon from "./Icon.svelte";
  import PresetDialog from "./PresetDialog.svelte";
  import LICENSE from "../../../LICENSE?raw";
  import NOTICE from "../../../NOTICE?raw";

  interface Props {
    onclose: () => void;
  }
  let { onclose }: Props = $props();

  const AUTHOR = "Damian Owczarek";
  const EMAIL = "dowczarek@proton.me";
  const SOURCE = "https://github.com/damian5602/plyline";

  let version = $state("");
  let copied = $state("");
  onMount(() => {
    getVersion()
      .then((v) => (version = v))
      .catch(() => {});
  });

  /** Lista zależności z NOTICE (część od nagłówka „Third-party material”). */
  const thirdParty = NOTICE.slice(Math.max(0, NOTICE.indexOf("Third-party material"))).trim();

  /** Pełne teksty licencji zależności – wczytywane przy pierwszym rozwinięciu sekcji. */
  let licenses = $state("");
  let licensesFailed = $state(false);
  function loadLicenses(e: Event) {
    if (licenses || !(e.currentTarget as HTMLDetailsElement).open) return;
    import("../../../THIRD-PARTY-LICENSES.md?raw")
      .then((m) => (licenses = m.default))
      .catch(() => (licensesFailed = true));
  }

  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      copied = text;
      setTimeout(() => (copied = ""), 1500);
    } catch {
      /* schowek niedostępny – tekst da się zaznaczyć ręcznie */
    }
  }
</script>

<PresetDialog title={t("About Plyline")} {onclose} size="small">
  <div class="about">
    <div class="head">
      <svg width="44" height="44" viewBox="0 0 26 26" aria-hidden="true">
        <path d="M3 18 13 23 23 18" fill="none" stroke="var(--accent)" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" />
        <path d="M3 13 13 18 23 13" fill="none" stroke="var(--accent)" stroke-opacity=".7" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" />
        <path d="M3 8 13 3 23 8 13 13Z" fill="var(--accent)" fill-opacity=".18" stroke="var(--accent)" stroke-opacity=".45" stroke-width="2.2" stroke-linejoin="round" />
      </svg>
      <div>
        <h3>Plyline Slicer</h3>
        {#if version}<span class="muted">{t("Version {version}", { version })}</span>{/if}
      </div>
    </div>

    <div class="rows">
      <div class="row"><span class="muted">{t("Author")}</span><span class="sel">© 2026 {AUTHOR}</span><span></span></div>
      <div class="row">
        <span class="muted">{t("Contact")}</span>
        <span class="sel">{EMAIL}</span>
        <button class="mini" onclick={() => copy(EMAIL)} title={t("Copy")} aria-label={t("Copy")}><Icon name={copied === EMAIL ? "check" : "copy"} size={13} /></button>
      </div>
      <div class="row">
        <span class="muted">{t("Source code")}</span>
        <span class="sel">{SOURCE}</span>
        <button class="mini" onclick={() => copy(SOURCE)} title={t("Copy")} aria-label={t("Copy")}><Icon name={copied === SOURCE ? "check" : "copy"} size={13} /></button>
      </div>
      <div class="row"><span class="muted">{t("License")}</span><span>GNU AGPL-3.0-or-later</span><span></span></div>
    </div>

    <p>
      {t("Plyline is free software: you can redistribute it and/or modify it under the terms of the GNU Affero General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version.")}
    </p>
    <p class="warranty">
      {t("This program comes with ABSOLUTELY NO WARRANTY, to the extent permitted by applicable law. See the license for details.")}
    </p>

    <details>
      <summary>{t("License (full text)")}</summary>
      <pre>{LICENSE}</pre>
    </details>
    <details>
      <summary>{t("Third-party components")}</summary>
      <pre>{thirdParty}</pre>
    </details>
    <details ontoggle={loadLicenses}>
      <summary>{t("Third-party licenses (full text)")}</summary>
      {#if licenses}
        <pre>{licenses}</pre>
      {:else if licensesFailed}
        <p class="muted">{t("The license texts could not be loaded. They are in THIRD-PARTY-LICENSES.md next to the program and in the source repository.")}</p>
      {:else}
        <p class="muted">{t("Loading…")}</p>
      {/if}
    </details>
  </div>
  {#snippet footer()}
    <div class="spacer"></div>
    <button class="primary" onclick={onclose}>{t("Close")}</button>
  {/snippet}
</PresetDialog>

<style>
  .about {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 18px 20px;
    font-size: 13px;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 14px;
  }
  h3 {
    margin: 0;
    font-size: 18px;
    font-weight: 600;
  }
  .muted {
    color: var(--muted);
  }
  .rows {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 12px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 12px;
  }
  .row {
    display: grid;
    grid-template-columns: 110px 1fr 24px;
    align-items: center;
    gap: 8px;
    min-height: 24px;
  }
  .sel {
    user-select: text;
    overflow-wrap: anywhere;
  }
  .mini {
    display: inline-grid;
    place-items: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border-radius: 6px;
  }
  p {
    margin: 0;
    line-height: 1.5;
  }
  .warranty {
    color: var(--muted);
  }
  details {
    border: 1px solid var(--card-line);
    border-radius: 10px;
    padding: 6px 10px;
  }
  summary {
    cursor: pointer;
    color: var(--text);
  }
  pre {
    max-height: 260px;
    overflow: auto;
    margin: 8px 0 2px;
    font-size: 11px;
    line-height: 1.45;
    white-space: pre-wrap;
    user-select: text;
    color: var(--muted);
  }
</style>
