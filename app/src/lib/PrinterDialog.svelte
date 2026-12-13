<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Dodawanie i edycja fizycznej drukarki: protokół, adres, uwierzytelnianie, test połączenia. -->
<script lang="ts">
  import PresetDialog from "./PresetDialog.svelte";
  import { api, PRINTER_KINDS } from "./api";
  import type { PresetSummary, PrinterEntry, PrinterKind, PrinterView } from "./api";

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
  let preset = $state(init?.preset ?? (init ? "" : (() => defaultPreset)()));
  /** Pusty przy edycji = zostaw zapisany sekret. */
  let secret = $state("");
  let clearSecret = $state(false);
  let testing = $state(false);
  let saving = $state(false);
  let result = $state<{ ok: boolean; text: string } | null>(null);

  const digest = $derived(kind === "prusalink" && useDigest);
  const secretLabel = $derived(digest ? "Hasło" : "Klucz API");
  const hasStored = $derived(!!init?.has_secret && !clearSecret);

  function entry(): PrinterEntry {
    return {
      id: init?.id ?? "",
      name: name.trim() || host.trim(),
      kind,
      host: host.trim(),
      user: digest ? user.trim() || "maker" : null,
      preset: preset || null,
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
      result = { ok: true, text: `Połączono: ${info.description}` };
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

<PresetDialog title={init ? `Drukarka: ${init.name}` : "Dodaj drukarkę"} size="small" {onclose}>
  <div class="form">
    <label>
      <span>Typ połączenia</span>
      <select bind:value={kind}>
        {#each Object.entries(PRINTER_KINDS) as [k, info] (k)}<option value={k}>{info.label}</option>{/each}
      </select>
    </label>
    <p class="hint">{PRINTER_KINDS[kind].hint}</p>

    <label>
      <span>Adres</span>
      <input type="text" bind:value={host} placeholder={kind === "moonraker" ? "192.168.1.50:7125" : "192.168.1.50"} />
    </label>
    <label>
      <span>Nazwa</span>
      <input type="text" bind:value={name} placeholder="np. K1 Max w warsztacie" />
    </label>

    {#if kind === "prusalink"}
      <label class="check">
        <input type="checkbox" bind:checked={useDigest} />
        <span>Logowanie użytkownikiem i hasłem (zamiast klucza API)</span>
      </label>
      {#if useDigest}
        <label>
          <span>Użytkownik</span>
          <input type="text" bind:value={user} />
        </label>
      {/if}
    {/if}
    <label>
      <span>{secretLabel}</span>
      <input
        type="password"
        bind:value={secret}
        placeholder={hasStored ? "zapisany – wpisz, aby zmienić" : kind === "moonraker" ? "opcjonalnie" : ""}
        autocomplete="off"
      />
    </label>
    {#if init?.has_secret}
      <label class="check">
        <input type="checkbox" bind:checked={clearSecret} />
        <span>Usuń zapisany {secretLabel.toLowerCase()}</span>
      </label>
    {/if}
    <p class="hint">{secretLabel} trafia do systemowego magazynu poświadczeń, nie do pliku ustawień.</p>

    <label>
      <span>Preset drukarki</span>
      <select bind:value={preset}>
        <option value="">— dowolny —</option>
        {#each presets as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
      </select>
    </label>
    <p class="hint">Przy wysyłce G-code pociętego innym presetem pojawi się ostrzeżenie.</p>

    {#if result}
      <div class="result" class:ok={result.ok}>{result.text}</div>
    {/if}
  </div>

  {#snippet footer()}
    <button class="ghost" onclick={test} disabled={!host.trim() || testing}>
      {testing ? "Łączenie…" : "Testuj połączenie"}
    </button>
    <div class="spacer"></div>
    <button class="ghost" onclick={onclose}>Anuluj</button>
    <button class="primary" onclick={save} disabled={!host.trim() || saving}>Zapisz</button>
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
    grid-template-columns: 130px 1fr;
    align-items: center;
    gap: 10px;
    font-size: 13px;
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
</style>
