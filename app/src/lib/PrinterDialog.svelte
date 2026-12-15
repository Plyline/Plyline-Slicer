<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Dodawanie i edycja fizycznej drukarki: protokół, adres, uwierzytelnianie, test połączenia. -->
<script lang="ts">
  import PresetDialog from "./PresetDialog.svelte";
  import Icon from "./Icon.svelte";
  import { api, PRINTER_KINDS } from "./api";
  import { t } from "./i18n.svelte";
  import type { FoundPrinter, PresetSummary, PrinterEntry, PrinterKind, PrinterView } from "./api";

  interface Props {
    /** null = nowa drukarka */
    edit: PrinterView | null;
    presets: PresetSummary[];
    /** Preset proponowany dla nowej drukarki (aktualnie wybrany). */
    defaultPreset: string;
    onclose: () => void;
    onsaved: (entry: PrinterEntry) => void;
  }
  let { edit, presets, defaultPreset, onclose, onsaved }: Props = $props();

  // Formularz kopiuje wartości początkowe (edycja nie zmienia wpisu, dopóki nie zapiszesz).
  const init = (() => edit)();
  let name = $state(init?.name ?? "");
  let kind = $state<PrinterKind>(init?.kind ?? "moonraker");
  let host = $state(init?.host ?? "");
  let useDigest = $state(init ? !!init.user : true);
  let user = $state(init?.user ?? "maker");
  let serial = $state(init?.kind === "bambu" ? (init.user ?? "") : "");
  /** Slug drukarki Repetier-Server (pusty = pierwsza drukarka serwera). */
  let slug = $state(init?.kind === "repetier" ? (init.user ?? "") : "");
  let preset = $state(init?.preset ?? (init ? "" : (() => defaultPreset)()));
  /** Pusty przy edycji = zostaw zapisany sekret. */
  let secret = $state("");
  let clearSecret = $state(false);
  let testing = $state(false);
  let saving = $state(false);
  let result = $state<{ ok: boolean; text: string } | null>(null);
  let cameraUrl = $state(init?.camera_url ?? "");
  let searching = $state(false);
  let found = $state<FoundPrinter[] | null>(null);

  async function search() {
    searching = true;
    found = null;
    try {
      found = await api.discoverPrinters();
    } finally {
      searching = false;
    }
  }

  function pick(f: FoundPrinter) {
    kind = f.kind;
    host = f.host;
    // Bambu Lab: numer seryjny, Repetier-Server: slug drukarki serwera.
    if (f.user && f.kind === "repetier") slug = f.user;
    else if (f.user) serial = f.user;
    if (!name.trim()) name = f.name;
    found = null;
    result = null;
  }

  const digest = $derived(kind === "prusalink" && useDigest);
  /** Duet: samo hasło (bez użytkownika). */
  const password = $derived(digest || kind === "duet");
  const secretLabel = $derived(password ? t("Password") : kind === "bambu" ? t("Access code") : t("API key"));
  const hasStored = $derived(!!init?.has_secret && !clearSecret);

  function entry(): PrinterEntry {
    return {
      id: init?.id ?? "",
      name: name.trim() || host.trim(),
      kind,
      host: host.trim(),
      user: digest ? user.trim() || "maker" : kind === "bambu" ? serial.trim() || null : kind === "repetier" ? slug.trim() || null : null,
      preset: preset || null,
      camera_url: cameraUrl.trim() || null,
    };
  }

  /** null = bez zmian, "" = usuń. */
  function secretArg(): string | null {
    if (secret) return secret;
    if (clearSecret) return "";
    return init ? null : "";
  }

  async function test() {
    testing = true;
    result = null;
    try {
      const info = await api.testPrinter(entry(), secret || (clearSecret ? "" : null));
      result = { ok: true, text: t("Connected: {info}", { info: info.description }) };
    } catch (e) {
      result = { ok: false, text: String(e) };
    } finally {
      testing = false;
    }
  }

  async function save() {
    saving = true;
    try {
      onsaved(await api.savePrinter(entry(), secretArg()));
    } catch (e) {
      result = { ok: false, text: String(e) };
    } finally {
      saving = false;
    }
  }
</script>

<PresetDialog title={init ? t("Printer: {name}", { name: init.name }) : t("Add printer")} size="small" {onclose}>
  <div class="form">
    {#if !init}
      <div class="discover">
        <button class="ghost find" class:busy={searching} onclick={search} disabled={searching}>
          <span class="find-icon"><Icon name={searching ? "wifi" : "search"} size={15} /></span>
          {searching ? t("Searching the network…") : t("Find printers on the network")}
        </button>
        {#if found}
          {#if found.length === 0}
            <p class="callout info none"><Icon name="info" size={15} /><span>{t("Nothing found. Enter the address manually (printer IP from its screen or router).")}</span></p>
          {:else}
            <div class="found">
              {#each found as f (f.host + f.kind)}
                <button onclick={() => pick(f)}>
                  <span class="found-icon"><Icon name={f.kind === "marlin" ? "usb" : "printer"} size={16} /></span>
                  <b>{f.name}</b>
                  <span class="found-meta">{PRINTER_KINDS[f.kind].label} · {f.host}</span>
                  <span class="found-go"><Icon name="right" size={14} /></span>
                </button>
              {/each}
            </div>
          {/if}
        {/if}
      </div>
    {/if}
    <label>
      <span>{t("Connection type")}</span>
      <select bind:value={kind}>
        {#each Object.entries(PRINTER_KINDS) as [k, info] (k)}<option value={k}>{info.label}</option>{/each}
      </select>
    </label>
    <p class="hint">{PRINTER_KINDS[kind].hint}</p>

    <label>
      <span>{t("Address")}</span>
      <input type="text" bind:value={host} placeholder={kind === "moonraker" ? "192.168.1.50:7125" : kind === "repetier" ? "192.168.1.50:3344" : kind === "marlin" ? "COM3" : "192.168.1.50"} />
    </label>
    <label>
      <span>{t("Name")}</span>
      <input type="text" bind:value={name} placeholder={t("e.g. K1 Max in the workshop")} />
    </label>

    {#if kind === "bambu"}
      <label>
        <span>{t("Serial number")}</span>
        <input type="text" bind:value={serial} placeholder={t("e.g. {example}", { example: "01P00A123456789" })} />
      </label>
    {/if}
    {#if kind === "repetier"}
      <label>
        <span>{t("Printer slug")}</span>
        <input type="text" bind:value={slug} placeholder={t("empty = first printer on the server")} />
      </label>
    {/if}
    {#if kind === "prusalink"}
      <label class="check">
        <input type="checkbox" bind:checked={useDigest} />
        <span>{t("Log in with username and password (instead of API key)")}</span>
      </label>
      {#if useDigest}
        <label>
          <span>{t("User")}</span>
          <input type="text" bind:value={user} />
        </label>
      {/if}
    {/if}
    {#if kind !== "creality" && kind !== "marlin"}
      <label>
        <span>{secretLabel}</span>
        <input
          type="password"
          bind:value={secret}
          placeholder={hasStored ? t("saved – type to change") : kind === "moonraker" || kind === "duet" ? t("optional") : ""}
          autocomplete="off"
        />
      </label>
      {#if init?.has_secret}
        <label class="check">
          <input type="checkbox" bind:checked={clearSecret} />
          <span>{password ? t("Delete saved password") : kind === "bambu" ? t("Delete saved access code") : t("Delete saved API key")}</span>
        </label>
      {/if}
      <p class="hint">{t("{label} is stored in the system credential store, not in the settings file.", { label: secretLabel })}</p>

    {/if}

    {#if kind !== "prusalink" && kind !== "bambu"}
      <label>
        <span>{t("Camera (optional)")}</span>
        <input type="text" bind:value={cameraUrl} placeholder={t("empty = from printer settings")} />
      </label>
      <p class="hint">{t("MJPEG stream address, e.g. {example} – only when the printer does not report it.", { example: "http://192.168.1.50:8080/?action=stream" })}</p>
    {/if}

    <label>
      <span>{t("Printer preset")}</span>
      <select bind:value={preset}>
        <option value="">— {t("any")} —</option>
        {#each presets as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
      </select>
    </label>
    <p class="hint">{t("Sending G-code sliced with a different preset will show a warning.")}</p>

    {#if result}
      <div class="callout" class:ok={result.ok} class:err={!result.ok}>
        <Icon name={result.ok ? "check" : "warning"} size={15} /><span>{result.text}</span>
      </div>
    {/if}
  </div>

  {#snippet footer()}
    <button class="ghost with-icon" onclick={test} disabled={!host.trim() || testing}>
      <Icon name="wifi" size={14} />{testing ? t("Connecting…") : t("Test connection")}
    </button>
    <div class="spacer"></div>
    <button class="ghost" onclick={onclose}>{t("Cancel")}</button>
    <button class="primary" onclick={save} disabled={!host.trim() || saving}>{t("Save")}</button>
  {/snippet}
</PresetDialog>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 18px 20px;
  }
  label {
    display: grid;
    grid-template-columns: 136px minmax(0, 1fr);
    align-items: center;
    gap: 12px;
    font-size: 13px;
  }
  label > select,
  label > input:not([type="checkbox"]) {
    width: 100%;
    min-width: 0;
    height: 32px;
    box-sizing: border-box;
    text-overflow: ellipsis;
  }
  label.check {
    grid-template-columns: auto 1fr;
    gap: 8px;
    margin-left: 148px;
    cursor: pointer;
  }
  label > span {
    color: var(--muted);
  }
  label.check > span {
    color: var(--text);
  }
  .hint {
    margin: -4px 0 4px 148px;
    font-size: 12px;
    color: var(--muted);
    line-height: 1.45;
  }
  .callout {
    margin-top: 4px;
  }
  .spacer {
    flex: 1;
  }
  .with-icon {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }
  .discover {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    margin-bottom: 6px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: var(--radius);
  }
  .find {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    width: 100%;
    padding: 8px 14px;
  }
  .find-icon {
    display: grid;
    color: var(--accent);
  }
  .find.busy .find-icon {
    animation: blink 1s ease-in-out infinite alternate;
  }
  @keyframes blink {
    to {
      opacity: 0.35;
    }
  }
  .discover .none {
    margin: 0;
  }
  .found {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .found button {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    grid-template-rows: auto auto;
    column-gap: 10px;
    align-items: center;
    padding: 8px 10px;
    text-align: left;
    background: var(--field);
    border: 1px solid var(--card-line);
    border-radius: 10px;
    cursor: pointer;
    animation: rise 0.3s var(--ease-out) both;
    transition:
      border-color 0.15s ease,
      background-color 0.15s ease;
  }
  .found button:hover {
    border-color: rgba(245, 165, 36, 0.55);
    background: var(--accent-bg);
  }
  .found-icon {
    grid-row: 1 / 3;
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    border-radius: 8px;
    background: var(--chip);
    color: var(--muted);
  }
  .found button:hover .found-icon {
    color: var(--accent);
  }
  .found b {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .found-meta {
    grid-column: 2;
    color: var(--muted);
    font-size: 12px;
  }
  .found-go {
    grid-column: 3;
    grid-row: 1 / 3;
    display: grid;
    color: var(--muted);
    transition: transform 0.2s var(--ease-out);
  }
  .found button:hover .found-go {
    transform: translateX(2px);
    color: var(--accent);
  }
</style>
