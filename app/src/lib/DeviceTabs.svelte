<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Dolne zakładki urządzenia: konsola (z odpowiedziami drukarki), pliki na drukarce, historia, makra. -->
<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import { i18n, t } from "./i18n.svelte";
  import { api, formatTime } from "./api";
  import type { HistoryJob, LocalLine, PrinterFile, PrinterView } from "./api";

  interface Props {
    printer: PrinterView;
    /** Drukarka drukuje – start pliku i makra ruchu zablokowane. */
    active: boolean;
    /** Linie wysłane z tej aplikacji (i błędy), dla protokołów bez dziennika konsoli. */
    local: LocalLine[];
    send: (script: string, note?: string) => Promise<boolean>;
    onstarted: () => void;
  }
  let { printer, active, local, send, onstarted }: Props = $props();

  type Tab = "console" | "files" | "history" | "macros";
  const caps = $derived(printer.capabilities);
  const tabs = $derived(
    (
      [
        ["console", t("Console"), caps.console],
        ["files", t("Files on printer"), caps.files],
        ["history", t("History"), caps.history],
        ["macros", t("Macros"), caps.macros],
      ] as [Tab, string, boolean][]
    ).filter((t) => t[2]),
  );
  let tab = $state<Tab>("console");
  let remote = $state<LocalLine[]>([]);
  let input = $state("");
  let files = $state<PrinterFile[] | null>(null);
  let history = $state<HistoryJob[] | null>(null);
  let macros = $state<string[] | null>(null);
  let error = $state("");
  let logEl = $state<HTMLDivElement>();
  let preview = $state<{ url: string; x: number; y: number } | null>(null);

  function showPreview(e: MouseEvent, f: PrinterFile) {
    const url = f.thumbnail_large ?? f.thumbnail;
    if (!url) return;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    // Nad miniaturą, w granicach okna.
    preview = { url, x: r.right + 10, y: Math.max(8, Math.min(window.innerHeight - 248, r.top - 100)) };
  }

  // Zmiana drukarki: wyczyść dane poprzedniej.
  $effect(() => {
    void printer.id;
    remote = [];
    files = history = macros = null;
    error = "";
    if (!tabs.some((t) => t[0] === tab)) tab = tabs[0]?.[0] ?? "console";
  });

  // Dziennik konsoli Klippera (polecenia i odpowiedzi), odpytywany co 1.5 s.
  $effect(() => {
    if (tab !== "console" || !caps.console_log) return;
    const id = printer.id;
    let since = 0;
    let stopped = false;
    const pull = async () => {
      try {
        const lines = await api.printerConsole(id, since);
        if (stopped || !lines.length) return;
        since = lines[lines.length - 1].time;
        remote = [...remote, ...lines].slice(-300);
      } catch {
        /* status pokazuje brak połączenia */
      }
    };
    pull();
    const t = setInterval(pull, 1500);
    return () => {
      stopped = true;
      clearInterval(t);
    };
  });

  // Dane zakładek ładowane przy pierwszym otwarciu.
  $effect(() => {
    if (tab === "files" && files === null) loadFiles();
    if (tab === "history" && history === null) loadHistory();
    if (tab === "macros" && macros === null) loadMacros();
  });

  const lines = $derived.by(() => {
    // Z dziennikiem Klippera polecenia już w nim są – z lokalnych zostają tylko błędy.
    const own = caps.console_log ? local.filter((l) => l.error) : local;
    return [...remote, ...own].sort((a, b) => a.time - b.time).slice(-300);
  });

  $effect(() => {
    void lines.length;
    if (logEl) logEl.scrollTop = logEl.scrollHeight;
  });

  async function loadFiles() {
    error = "";
    try {
      files = await api.printerFiles(printer.id);
    } catch (e) {
      error = String(e);
      files = [];
    }
  }
  async function loadHistory() {
    error = "";
    try {
      history = await api.printerHistory(printer.id);
    } catch (e) {
      error = String(e);
      history = [];
    }
  }
  async function loadMacros() {
    error = "";
    try {
      macros = await api.printerMacros(printer.id);
    } catch (e) {
      error = String(e);
      macros = [];
    }
  }

  async function startFile(f: PrinterFile) {
    if (!(await ask(t("Start printing “{file}”?", { file: f.path }), { title: t("Print file") }))) return;
    try {
      await api.printerStartFile(printer.id, f.path);
      onstarted();
    } catch (e) {
      error = String(e);
    }
  }
  async function deleteFile(f: PrinterFile) {
    if (!(await ask(t("Delete “{file}” from the printer?", { file: f.path }), { title: t("Delete file"), kind: "warning" }))) return;
    try {
      await api.printerDeleteFile(printer.id, f.path);
      files = files?.filter((x) => x.path !== f.path) ?? null;
    } catch (e) {
      error = String(e);
    }
  }
  async function runMacro(m: string) {
    if (!(await ask(t("Run macro {name}?", { name: m }), { title: t("Macro") }))) return;
    send(m);
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    const s = input.trim();
    if (!s) return;
    input = "";
    await send(s);
  }

  const date = (unix: number) =>
    unix ? new Date(unix * 1000).toLocaleString(i18n.code, { dateStyle: "short", timeStyle: "short" }) : "—";
  const size = (b: number) => (b > 1e6 ? `${(b / 1e6).toFixed(1)} MB` : `${Math.round(b / 1e3)} kB`);
  const meters = (mm: number | null) => (mm == null ? "—" : `${(mm / 1000).toFixed(2)} m`);
  const jobStatus = (s: string): string | undefined =>
    ({
      completed: t("completed"),
      cancelled: t("cancelled"),
      error: t("error"),
      klippy_shutdown: t("Klipper shutdown"),
      klippy_disconnect: t("disconnected"),
      in_progress: t("in progress"),
      server_exit: t("interrupted"),
      interrupted: t("interrupted"),
    })[s];
</script>

<section class="card">
  <nav>
    {#each tabs as [id, label] (id)}
      <button class:active={tab === id} onclick={() => (tab = id)}>{label}</button>
    {/each}
    <div class="spacer"></div>
    {#if tab === "files"}<button class="small" onclick={loadFiles}>{t("Refresh")}</button>{/if}
    {#if tab === "history"}<button class="small" onclick={loadHistory}>{t("Refresh")}</button>{/if}
    {#if tab === "macros"}<button class="small" onclick={loadMacros}>{t("Refresh")}</button>{/if}
  </nav>
  {#if error}<div class="err">{error}</div>{/if}

  {#if tab === "console"}
    <div class="log" bind:this={logEl}>
      {#each lines as l, i (i)}
        <div class:cmd={l.command} class:error={l.error}>{l.command ? "› " : ""}{l.text}</div>
      {:else}
        <div class="muted">
          {caps.console_log ? t("Commands and printer responses will appear here.") : t("Sent commands will appear here.")}
        </div>
      {/each}
    </div>
    <form onsubmit={submit}>
      <input type="text" bind:value={input} placeholder={t("G-code or macro, e.g. M106 S128, BED_MESH_CALIBRATE")} />
      <button class="small" type="submit" disabled={!input.trim()}>{t("Send")}</button>
    </form>
  {:else if tab === "files"}
    <div class="table">
      {#if files === null}
        <div class="muted">{t("Loading…")}</div>
      {:else if files.length === 0}
        <div class="muted">{t("No G-code files on the printer.")}</div>
      {:else}
        <table>
          <thead><tr><th></th><th>{t("File")}</th><th>{t("Time")}</th><th>{t("Filament")}</th><th>{t("Added")}</th><th>{t("Size")}</th><th></th></tr></thead>
          <tbody>
            {#each files as f (f.path)}
              <tr>
                <td class="thumb">
                  {#if f.thumbnail}
                    <img
                      src={f.thumbnail}
                      alt=""
                      loading="lazy"
                      onerror={(e) => ((e.currentTarget as HTMLImageElement).style.visibility = "hidden")}
                      onmouseenter={(e) => showPreview(e, f)}
                      onmouseleave={() => (preview = null)}
                    />
                  {:else}
                    <span class="nothumb">G</span>
                  {/if}
                </td>
                <td class="name" title={f.path}>{f.path}</td>
                <td>{f.estimated_s != null ? formatTime(f.estimated_s) : "—"}</td>
                <td>{meters(f.filament_mm)}</td>
                <td>{date(f.modified)}</td>
                <td>{size(f.size)}</td>
                <td class="actions">
                  <button class="small" onclick={() => startFile(f)} disabled={active}>{t("Print")}</button>
                  <button class="small danger" onclick={() => deleteFile(f)} aria-label={t("Delete")}>✕</button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </div>
  {:else if tab === "history"}
    <div class="table">
      {#if history === null}
        <div class="muted">{t("Loading…")}</div>
      {:else if history.length === 0}
        <div class="muted">{t("History is empty.")}</div>
      {:else}
        <table>
          <thead><tr><th>{t("File")}</th><th>{t("Result")}</th><th>{t("Start")}</th><th>{t("Print time")}</th><th>{t("Filament")}</th></tr></thead>
          <tbody>
            {#each history as j, i (i)}
              <tr>
                <td class="name" title={j.file}>{j.file}</td>
                <td><span class="status s-{j.status}">{jobStatus(j.status) ?? j.status}</span></td>
                <td>{date(j.start)}</td>
                <td>{formatTime(j.duration_s)}</td>
                <td>{meters(j.filament_mm)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </div>
  {:else if tab === "macros"}
    {#if macros === null}
      <div class="muted">{t("Loading…")}</div>
    {:else if macros.length === 0}
      <div class="muted">{t("No macros.")}</div>
    {:else}
      <div class="macros">
        {#each macros as m (m)}<button class="small" onclick={() => runMacro(m)} disabled={active}>{m}</button>{/each}
      </div>
    {/if}
  {/if}
</section>
{#if preview}
  <img class="preview" src={preview.url} alt={t("Preview")} style:left="{preview.x}px" style:top="{preview.y}px" />
{/if}

<style>
  .card {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 0 14px 12px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  nav {
    display: flex;
    align-items: center;
    gap: 2px;
    border-bottom: 1px solid var(--line);
    margin: 0 -14px;
    padding: 0 10px;
  }
  nav > button:not(.small) {
    background: none;
    border: none;
    border-bottom: 2px solid transparent;
    padding: 9px 12px 7px;
    cursor: pointer;
    color: var(--muted);
    font-size: 13px;
  }
  nav > button.active {
    color: var(--text);
    border-bottom-color: var(--accent);
  }
  .spacer {
    flex: 1;
  }
  .err {
    color: var(--danger);
    font-size: 12.5px;
  }
  .muted {
    color: var(--muted);
    font-size: 12.5px;
    padding: 6px 0;
  }
  .log {
    height: 220px;
    overflow-y: auto;
    padding: 6px 8px;
    background: var(--bg);
    border-radius: 6px;
    font-family: var(--mono);
    font-size: 12px;
    white-space: pre-wrap;
    word-break: break-word;
  }
  .log .cmd {
    color: var(--accent);
  }
  .log .error {
    color: var(--danger);
  }
  form {
    display: flex;
    gap: 6px;
  }
  form input {
    flex: 1;
    font-family: var(--mono);
  }
  .table {
    max-height: 320px;
    overflow-y: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12.5px;
  }
  th {
    text-align: left;
    font-weight: 500;
    color: var(--muted);
    padding: 4px 8px;
    position: sticky;
    top: 0;
    background: var(--panel);
  }
  td {
    padding: 5px 8px;
    border-top: 1px solid var(--line);
    white-space: nowrap;
  }
  td.name {
    max-width: 340px;
    overflow: hidden;
    text-overflow: ellipsis;
    font-family: var(--mono);
  }
  td.thumb {
    width: 52px;
    padding: 3px 8px 3px 0;
  }
  td.thumb img {
    display: block;
    width: 44px;
    height: 44px;
    object-fit: contain;
    border-radius: 4px;
    background: var(--bg);
  }
  .preview {
    position: fixed;
    width: 240px;
    height: 240px;
    object-fit: contain;
    z-index: 40;
    border: 1px solid var(--line);
    border-radius: 6px;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.5);
    background: var(--panel);
    pointer-events: none;
  }
  .nothumb {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: 4px;
    background: var(--bg);
    color: var(--muted);
    font-family: var(--mono);
    font-size: 11px;
  }
  td.actions {
    text-align: right;
    display: flex;
    gap: 4px;
    justify-content: flex-end;
  }
  .status {
    padding: 1px 8px;
    border-radius: 8px;
    background: var(--chip);
    font-size: 11.5px;
  }
  .s-completed {
    background: #1e3326;
    color: #9ad9a4;
  }
  .s-cancelled {
    color: var(--muted);
  }
  .s-error,
  .s-klippy_shutdown {
    background: #2a1a1c;
    color: var(--danger);
  }
  .macros {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
</style>
