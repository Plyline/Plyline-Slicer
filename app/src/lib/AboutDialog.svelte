<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- O programie: wersja, autor, licencja AGPL (wymagane informacje prawne z §5), kod źródłowy,
     pełny tekst licencji, lista komponentów zewnętrznych (z plików LICENSE i NOTICE repozytorium)
     i pełne teksty licencji zależności (THIRD-PARTY-LICENSES.md, ~400 KB – ładowane dopiero po
     rozwinięciu sekcji, w osobnym fragmencie paczki). -->
<script lang="ts">
  import { getVersion } from "@tauri-apps/api/app";
  import type { UpdateChannel } from "./api";
  import Logo from "./Logo.svelte";
  import { onMount } from "svelte";
  import { t } from "./i18n.svelte";
  import Icon from "./Icon.svelte";
  import PresetDialog from "./PresetDialog.svelte";
  import LICENSE from "../../../LICENSE?raw";
  import NOTICE from "../../../NOTICE?raw";

  interface Props {
    onclose: () => void;
    onprivacy: () => void;
    channel: UpdateChannel;
    oncheck: (channel: UpdateChannel) => Promise<boolean>;
    blocked: boolean;
  }
  let { onclose, onprivacy, channel, oncheck, blocked }: Props = $props();
  let checking = $state(false);
  let status = $state("");

  async function check(next: UpdateChannel) {
    checking = true;
    status = "";
    try {
      const available = await oncheck(next);
      status = available ? t("An update is available. Close this window to download it.") : t("No newer version on this channel.");
    } catch (e) {
      status = String(e);
    } finally {
      checking = false;
    }
  }

  const AUTHOR = "Damian Owczarek";
  const EMAIL = "dowczarek@proton.me";
  const SOURCE = "https://github.com/Plyline/Plyline-Slicer";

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
      <Logo size={44} />
      <div>
        <h3>Plyline Slicer</h3>
        <p class="muted">{t("This application is released with the help of AI.")}</p>
        {#if version}<span class="muted">{t("Version {version}", { version })}</span>{/if}
      </div>
    </div>

    <div class="rows">
      <div class="updates">
        <label for="update-channel">{t("Update channel")}</label>
        <select id="update-channel" value={channel} disabled={checking || blocked}
          onchange={(e) => check(e.currentTarget.value === "alpha" ? "alpha" : "stable")}>
          <option value="stable">{t("Stable")}</option>
          <option value="alpha">{t("Alpha")}</option>
        </select>
        <button class="small" disabled={checking || blocked} onclick={() => check(channel)}>{t("Check for updates")}</button>
      </div>
      {#if channel === "alpha"}<p class="muted">{t("Alpha updates are test releases.")}</p>{/if}
      {#if checking || status}<p class="sel" role="status">{checking ? t("Checking for updates…") : status}</p>{/if}
    </div>

    <button class="small" onclick={onprivacy}>{t("Statistics and diagnostics")}</button>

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
      <div class="row"><span class="muted">{t("License")}</span><span>GNU AGPL-3.0-only</span><span></span></div>
    </div>

    <p>
      {t("You can redistribute and modify Plyline under the GNU Affero General Public License, version 3. Original Plyline code is available under version 3 or later.")}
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
  .updates {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }
  .updates button {
    margin-left: auto;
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
