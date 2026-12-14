<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Dolne zakładki urządzenia: konsola (z odpowiedziami drukarki), pliki na drukarce, historia, makra. -->
<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import type { IconName } from "./Icon.svelte";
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
  const TAB_ICONS: Record<Tab, IconName> = { console: "terminal", files: "folder", history: "history", macros: "zap" };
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

<section class="card rise" style:animation-delay="160ms">
  <nav>
    <div class="seg" role="tablist">
      {#each tabs as [id, label] (id)}
        <button role="tab" aria-selected={tab === id} class:active={tab === id} onclick={() => (tab = id)}>
          <Icon name={TAB_ICONS[id]} size={14} />
          {label}
        </button>
      {/each}
    </div>
    <div class="spacer"></div>
    {#if tab === "files"}<button class="icon" onclick={loadFiles} title={t("Refresh")} aria-label={t("Refresh")}><Icon name="refresh" size={15} /></button>{/if}
    {#if tab === "history"}<button class="icon" onclick={loadHistory} title={t("Refresh")} aria-label={t("Refresh")}><Icon name="refresh" size={15} /></button>{/if}
    {#if tab === "macros"}<button class="icon" onclick={loadMacros} title={t("Refresh")} aria-label={t("Refresh")}><Icon name="refresh" size={15} /></button>{/if}
  </nav>
  {#if error}<div class="err"><Icon name="warning" size={14} /> {error}</div>{/if}

  {#key tab}
    <div class="pane">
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
          <span class="prompt"><Icon name="right" size={14} stroke={2.2} /></span>
          <input type="text" bind:value={input} placeholder={t("G-code or macro, e.g. M106 S128, BED_MESH_CALIBRATE")} />
          <button class="primary" type="submit" disabled={!input.trim()}><Icon name="send" size={14} stroke={2} /> {t("Send")}</button>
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
                        <span class="nothumb"><Icon name="file" size={18} stroke={1.5} /></span>
                      {/if}
                    </td>
                    <td class="name" title={f.path}>{f.path}</td>
                    <td>{f.estimated_s != null ? formatTime(f.estimated_s) : "—"}</td>
                    <td>{meters(f.filament_mm)}</td>
                    <td>{date(f.modified)}</td>
                    <td>{size(f.size)}</td>
                    <td class="actions">
                      <button class="small" onclick={() => startFile(f)} disabled={active}><Icon name="play" size={12} stroke={2} /> {t("Print")}</button>
                      <button class="icon del" onclick={() => deleteFile(f)} title={t("Delete")} aria-label={t("Delete")}><Icon name="trash" size={14} /></button>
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
            {#each macros as m (m)}<button class="macro" onclick={() => runMacro(m)} disabled={active}><Icon name="play" size={12} stroke={2} />{m}</button>{/each}
          </div>
        {/if}
      {/if}
    </div>
  {/key}
</section>
{#if preview}
  <img class="preview" src={preview.url} alt={t("Preview")} style:left="{preview.x}px" style:top="{preview.y}px" />
{/if}

<style>
  .card {
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: var(--radius);
    padding: 12px 16px 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  nav {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .seg {
    display: inline-flex;
    flex-wrap: wrap;
    gap: 2px;
    padding: 3px;
    border-radius: 11px;
    background: var(--field);
    border: 1px solid var(--card-line);
  }
  .seg button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 6px 12px;
    border: none;
    border-radius: 8px;
    background: none;
    color: var(--muted);
    font-size: 12.5px;
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color 0.22s var(--ease-out),
      color 0.16s ease,
      box-shadow 0.22s ease;
  }
  .seg button:hover {
    color: var(--text);
  }
  .seg button.active {
    background: var(--chip);
    color: var(--text);
    box-shadow:
      inset 0 0 0 1px #2c313b,
      0 2px 8px -3px rgba(0, 0, 0, 0.6);
  }
  .seg button.active :global(svg) {
    color: var(--accent);
  }
  .spacer {
    flex: 1;
  }
  button.icon {
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    padding: 0;
    border: none;
    border-radius: 8px;
    background: none;
    color: var(--muted);
    cursor: pointer;
    transition:
      background-color 0.16s ease,
      color 0.16s ease,
      transform 0.12s ease;
  }
  button.icon:hover {
    background: var(--hover);
    color: var(--text);
  }
  button.icon.del:hover {
    background: #2a1a1c;
    color: var(--danger);
  }
  .pane {
    display: flex;
    flex-direction: column;
    gap: 10px;
    animation: rise 0.3s var(--ease-out) both;
  }
  .err {
    display: flex;
    align-items: center;
    gap: 6px;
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
    padding: 10px 12px;
    background: var(--field);
    border: 1px solid var(--card-line);
    border-radius: 10px;
    font-family: var(--mono);
    font-size: 12px;
    line-height: 1.55;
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
    position: relative;
    display: flex;
    gap: 8px;
  }
  .prompt {
    position: absolute;
    left: 9px;
    top: 50%;
    transform: translateY(-50%);
    display: grid;
    color: var(--accent);
    pointer-events: none;
  }
  form input {
    flex: 1;
    padding-left: 28px;
    font-family: var(--mono);
  }
  form button,
  .actions .small {
    display: inline-flex;
    align-items: center;
    gap: 6px;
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
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--muted);
    padding: 4px 8px 8px;
    position: sticky;
    top: 0;
    background: var(--card);
    z-index: 1;
  }
  td {
    padding: 6px 8px;
    border-top: 1px solid var(--card-line);
    white-space: nowrap;
  }
  tbody tr {
    transition: background-color 0.14s ease;
  }
  tbody tr:hover {
    background: var(--hover);
  }
  td.name {
    max-width: 340px;
    overflow: hidden;
    text-overflow: ellipsis;
    font-family: var(--mono);
  }
  td.thumb {
    width: 56px;
    padding: 4px 8px 4px 4px;
  }
  td.thumb img {
    display: block;
    width: 44px;
    height: 44px;
    object-fit: contain;
    border-radius: 8px;
    background: var(--field);
    transition: transform 0.2s var(--ease-out);
  }
  td.thumb img:hover {
    transform: scale(1.06);
  }
  .preview {
    position: fixed;
    width: 240px;
    height: 240px;
    object-fit: contain;
    z-index: 40;
    border: 1px solid #262b34;
    border-radius: 14px;
    box-shadow: 0 16px 40px -12px rgba(0, 0, 0, 0.7);
    background: rgba(22, 25, 32, 0.92);
    backdrop-filter: blur(10px);
    pointer-events: none;
    animation: pop 0.22s var(--ease-spring) both;
  }
  .nothumb {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: 8px;
    background: var(--field);
    color: var(--muted);
  }
  td.actions {
    text-align: right;
    display: flex;
    gap: 4px;
    align-items: center;
    justify-content: flex-end;
  }
  .status {
    padding: 2px 9px;
    border-radius: 999px;
    background: var(--chip);
    font-size: 11.5px;
    font-weight: 500;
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
  .s-in_progress {
    background: var(--accent-bg);
    color: var(--accent);
  }
  .macros {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(170px, 1fr));
    gap: 6px;
  }
  .macro {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 11px;
    border-radius: 10px;
    border: 1px solid var(--card-line);
    background: var(--field);
    font-family: var(--mono);
    font-size: 12px;
    text-align: left;
    cursor: pointer;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    transition:
      background-color 0.16s ease,
      border-color 0.16s ease,
      transform 0.16s var(--ease-out);
  }
  .macro :global(svg) {
    flex: none;
    color: var(--accent);
  }
  .macro:hover:not(:disabled) {
    background: var(--hover);
    border-color: #3a3120;
    transform: translateY(-1px);
  }
</style>
