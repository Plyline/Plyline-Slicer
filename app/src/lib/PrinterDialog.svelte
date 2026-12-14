<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Dodawanie i edycja fizycznej drukarki: protokół, adres, uwierzytelnianie, test połączenia. -->
<script lang="ts">
  import PresetDialog from "./PresetDialog.svelte";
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
    if (f.user) serial = f.user;
    if (!name.trim()) name = f.name;
    found = null;
    result = null;
  }

  const digest = $derived(kind === "prusalink" && useDigest);
  const secretLabel = $derived(digest ? t("Password") : kind === "bambu" ? t("Access code") : t("API key"));
  const hasStored = $derived(!!init?.has_secret && !clearSecret);

  function entry(): PrinterEntry {
    return {
      id: init?.id ?? "",
      name: name.trim() || host.trim(),
      kind,
      host: host.trim(),
      user: digest ? user.trim() || "maker" : kind === "bambu" ? serial.trim() || null : null,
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
        <button class="ghost" onclick={search} disabled={searching}>
          {searching ? t("Searching the network…") : "🔍 " + t("Find printers on the network")}
        </button>
        {#if found}
          {#if found.length === 0}
            <p class="hint none">{t("Nothing found. Enter the address manually (printer IP from its screen or router).")}</p>
          {:else}
            <div class="found">
              {#each found as f (f.host + f.kind)}
                <button onclick={() => pick(f)}>
                  <b>{f.name}</b>
                  <span>{PRINTER_KINDS[f.kind].label} · {f.host}</span>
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
      <input type="text" bind:value={host} placeholder={kind === "moonraker" ? "192.168.1.50:7125" : kind === "marlin" ? "COM3" : "192.168.1.50"} />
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
          placeholder={hasStored ? t("saved – type to change") : kind === "moonraker" ? t("optional") : ""}
          autocomplete="off"
        />
      </label>
      {#if init?.has_secret}
        <label class="check">
          <input type="checkbox" bind:checked={clearSecret} />
          <span>{digest ? t("Delete saved password") : kind === "bambu" ? t("Delete saved access code") : t("Delete saved API key")}</span>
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
      <div class="result" class:ok={result.ok}>{result.text}</div>
    {/if}
  </div>

  {#snippet footer()}
    <button class="ghost" onclick={test} disabled={!host.trim() || testing}>
      {testing ? t("Connecting…") : t("Test connection")}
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
    gap: 8px;
    padding: 14px;
  }
  label {
    display: grid;
    grid-template-columns: 130px minmax(0, 1fr);
    align-items: center;
    gap: 10px;
    font-size: 13px;
  }
  label > select,
  label > input:not([type="checkbox"]) {
    width: 100%;
    min-width: 0;
    box-sizing: border-box;
    text-overflow: ellipsis;
  }
  label.check {
    grid-template-columns: auto 1fr;
    margin-left: 140px;
  }
  label > span {
    color: var(--muted);
  }
  label.check > span {
    color: var(--text);
  }
  .hint {
    margin: -2px 0 4px 140px;
    font-size: 12px;
    color: var(--muted);
    line-height: 1.4;
  }
  .result {
    margin-top: 6px;
    padding: 8px 10px;
    border-radius: 6px;
    font-size: 12.5px;
    background: #2a1a1c;
    color: var(--danger);
    word-break: break-word;
  }
  .result.ok {
    background: #1e3326;
    color: #9ad9a4;
  }
  .spacer {
    flex: 1;
  }
  .discover {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding-bottom: 10px;
    margin-bottom: 4px;
    border-bottom: 1px solid var(--line);
  }
  .discover .none {
    margin-left: 0;
  }
  .found {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .found button {
    display: flex;
    justify-content: space-between;
    gap: 10px;
    padding: 7px 10px;
    text-align: left;
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 6px;
    cursor: pointer;
  }
  .found button:hover {
    border-color: var(--accent);
  }
  .found span {
    color: var(--muted);
    font-size: 12px;
  }
</style>
