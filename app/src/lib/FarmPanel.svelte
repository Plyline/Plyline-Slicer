<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Pulpit wszystkich drukarek: kafelki ze stanem, kolejka zadań, historia wydruków, powiadomienia. -->
<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import { i18n, t, tn } from "./i18n.svelte";
  import { api, formatTime, PRINTER_STATES } from "./api";
  import type { FarmView, HistoryEntry, PrinterStatus, PrinterView } from "./api";

  interface Props {
    printers: PrinterView[];
    farm: FarmView | null;
    presetNames: Record<string, string>;
    onopen: (id: string) => void;
  }
  let { printers, farm, presetNames, onopen }: Props = $props();

  let history = $state<HistoryEntry[]>([]);
  let error = $state("");
  const names = $derived(Object.fromEntries(printers.map((p) => [p.id, p.name])));

  // Historia odświeżana przy każdej zmianie stanu farmy (zdarzenie co kilka sekund).
  $effect(() => {
    void farm;
    api.farmHistory().then(
      (h) => (history = h),
      () => {},
    );
  });

  async function run(f: () => Promise<void>) {
    error = "";
    try {
      await f();
    } catch (e) {
      error = String(e);
    }
  }

  async function clearHistory() {
    if (!(await ask(t("Remove finished history entries?"), { title: t("History"), kind: "warning" }))) return;
    await run(() => api.farmClearHistory());
    history = await api.farmHistory();
  }

  const RESULT = $derived<Record<HistoryEntry["result"], { label: string; color: string }>>({
    printing: { label: t("printing"), color: "#f0a04b" },
    completed: { label: t("completed"), color: "#7fcf8a" },
    cancelled: { label: t("cancelled"), color: "#9097a3" },
    error: { label: t("error"), color: "#ef6b6b" },
    ended: { label: t("interrupted"), color: "#c9a7f2" },
  });

  /** Klasa kropki stanu: drukuje (pulsuje), gotowa, pauza, błąd, brak połączenia. */
  function dotKind(s: PrinterStatus | null): string {
    if (!s) return "off";
    if (s.state === "printing" || s.state === "busy") return "live";
    if (s.state === "paused") return "wait";
    if (s.state === "error") return "err";
    return "idle";
  }

  const date = (time: number) =>
    new Date(time * 1000).toLocaleString(i18n.code, { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" });

  const stats = $derived.by(() => {
    const done = history.filter((h) => h.result === "completed");
    const hours = done.reduce((a, h) => a + ((h.ended ?? h.started) - h.started), 0) / 3600;
    const meters = done.reduce((a, h) => a + (h.filament_mm ?? 0), 0) / 1000;
    const failed = history.filter((h) => h.result === "error").length;
    return { count: done.length, hours, meters, failed };
  });
</script>

<div class="farm">
  <div class="head rise">
    <h2>{t("Printer dashboard")}</h2>
    <div class="spacer"></div>
    <label class="check" title={t("System notifications about print end, error and pause")}>
      <input type="checkbox" checked={farm?.notify ?? true} onchange={(e) => run(() => api.farmSettings({ notify: e.currentTarget.checked }))} />
      {t("Notifications")}
    </label>
  </div>

  <div class="tiles">
    {#each printers as p, i (p.id)}
      {@const polled = farm?.statuses[p.id]}
      {@const s = polled && "status" in polled ? polled.status : null}
      {@const clear = farm?.needs_clear.includes(p.id)}
      <div class="tile rise" class:printing={s?.state === "printing"} style:animation-delay="{60 + i * 55}ms">
        <button class="tile-head" onclick={() => onopen(p.id)} title={t("Details and control")}>
          <span class="dot {dotKind(s)}"></span>
          <b>{p.name}</b>
          <span class="state">{s ? PRINTER_STATES[s.state].label : polled ? t("offline") : p.kind === "marlin" ? t("USB – open") : "…"}</span>
          <span class="go"><Icon name="right" size={14} stroke={2} /></span>
        </button>
        {#if s}
          {#if s.file && s.state !== "idle"}<div class="file" title={s.file}><Icon name="file" size={13} /> <span>{s.file}</span></div>{/if}
          {#if s.progress != null && (s.state === "printing" || s.state === "paused")}
            <div class="pct">{(s.progress * 100).toFixed(0)}<small>%</small></div>
            <div class="progress"><div style:width="{Math.min(100, s.progress * 100)}%"></div></div>
            <div class="facts">
              {#if s.layer != null}<span>{t("layer")} {s.layer}{s.total_layers ? `/${s.total_layers}` : ""}</span>{/if}
              {#if s.remaining_s != null}<span>{t("{time} left", { time: formatTime(s.remaining_s) })}</span>{/if}
            </div>
          {/if}
          <div class="temps">
            {#if s.nozzle}<span><Icon name="temp" size={13} /> {t("nozzle")} <b>{s.nozzle.actual.toFixed(0)}</b>{s.nozzle.target ? `/${s.nozzle.target.toFixed(0)}` : ""} °C</span>{/if}
            {#if s.bed}<span><Icon name="temp" size={13} /> {t("bed")} <b>{s.bed.actual.toFixed(0)}</b>{s.bed.target ? `/${s.bed.target.toFixed(0)}` : ""} °C</span>{/if}
          </div>
          {#if s.message}<div class="msg">{s.message}</div>{/if}
        {:else if polled && "error" in polled}
          <div class="msg">{polled.error}</div>
        {/if}
        {#if clear}
          <button class="small clear" onclick={() => run(() => api.farmBedCleared(p.id))} title={t("The queue may send the next job")}>
            <Icon name="check" size={13} stroke={2.2} /> {t("Bed clear")}
          </button>
        {/if}
        {#if p.preset}<div class="preset">{presetNames[p.preset] ?? p.preset}</div>{/if}
      </div>
    {/each}
  </div>

  <section class="rise" style:animation-delay="{120 + printers.length * 55}ms">
    <div class="sec-head">
      <h3><Icon name="queue" size={13} /> {t("Job queue")}</h3>
      <div class="spacer"></div>
      <label class="check" title={t("Send jobs to idle printers with a confirmed clear bed")}>
        <input type="checkbox" checked={farm?.auto ?? false} onchange={(e) => run(() => api.farmSettings({ auto: e.currentTarget.checked }))} />
        {t("Send automatically")}
      </label>
    </div>
    {#if !farm?.queue.length}
      <p class="muted empty">{t("The queue is empty. After slicing choose “Send to printer…” → “To queue”.")}</p>
    {:else}
      <div class="queue">
        {#each farm.queue as j, i (j.id)}
          <div class="job" class:failed={j.status === "failed"} class:sending={j.status === "sending"}>
            <span class="job-no">{i + 1}</span>
            <div class="job-main">
              <div class="job-name" title={j.name}>{j.name}</div>
              <div class="job-meta">
                <span title={t("Printer")}>
                  <Icon name="printer" size={12} />
                  {#if j.target}{names[j.target] ?? j.target}{:else}{t("any:")} {presetNames[j.preset ?? ""] ?? j.preset}{/if}
                </span>
                <span title={t("Time")}><Icon name="history" size={12} /> {j.estimated_s != null ? formatTime(j.estimated_s) : "—"}</span>
              </div>
            </div>
            <span class="job-state" title={t("State")}>
              {#if j.status === "sending"}{t("sending to {printer}…", { printer: names[j.printer ?? ""] ?? j.printer ?? "" })}
              {:else if j.status === "failed"}<span class="err" title={j.error ?? ""}>{t("error:")} {j.error}</span>
              {:else}{t("waiting")}{/if}
            </span>
            <div class="actions">
              <button class="icon" onclick={() => run(() => api.farmJob(j.id, "up"))} disabled={i === 0} title={t("Up")} aria-label={t("Up")}><Icon name="up" size={15} stroke={2} /></button>
              <button class="icon" onclick={() => run(() => api.farmJob(j.id, "down"))} disabled={i === farm.queue.length - 1} title={t("Down")} aria-label={t("Down")}><Icon name="down" size={15} stroke={2} /></button>
              {#if j.status === "failed"}<button class="small" onclick={() => run(() => api.farmJob(j.id, "retry"))}><Icon name="refresh" size={13} /> {t("Retry")}</button>{/if}
              <button class="icon del" onclick={() => run(() => api.farmJob(j.id, "remove"))} disabled={j.status === "sending"} title={t("Remove")} aria-label={t("Remove")}><Icon name="trash" size={15} /></button>
            </div>
          </div>
        {/each}
      </div>
    {/if}
    {#if error}<div class="err">{error}</div>{/if}
  </section>

  <section class="rise" style:animation-delay="{170 + printers.length * 55}ms">
    <div class="sec-head">
      <h3><Icon name="history" size={13} /> {t("History")}</h3>
      <span class="muted">
        {tn(stats.count, "{n} completed|{n} completed")} · {t("{hours} h of printing", { hours: stats.hours.toFixed(1) })}{stats.meters ? ` · ${t("{m} m of filament", { m: stats.meters.toFixed(1) })}` : ""}{stats.failed ? ` · ${t("{n} with errors", { n: stats.failed })}` : ""}
      </span>
      <div class="spacer"></div>
      {#if history.some((h) => h.ended != null)}<button class="small" onclick={clearHistory}><Icon name="trash" size={13} /> {t("Clear")}</button>{/if}
    </div>
    {#if !history.length}
      <p class="muted empty">{t("History records prints of all printers while the program is open (also those started from the printer screen).")}</p>
    {:else}
      <div class="table-card">
        <table>
          <thead><tr><th>{t("Start")}</th><th>{t("Printer")}</th><th>{t("File")}</th><th>{t("Time")}</th><th>{t("Estimated")}</th><th>{t("Result")}</th></tr></thead>
          <tbody>
            {#each history.slice(0, 200) as h, i (i)}
              <tr>
                <td>{date(h.started)}</td>
                <td>{names[h.printer] ?? h.printer_name}</td>
                <td class="mono" title={h.file}>{h.file}</td>
                <td>{h.ended != null ? formatTime(h.ended - h.started) : "…"}</td>
                <td>{h.estimated_s != null ? formatTime(h.estimated_s) : "—"}</td>
                <td><span class="badge" style:--c={RESULT[h.result].color}>{RESULT[h.result].label}</span>{#if h.message}<span class="muted"> {h.message}</span>{/if}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </section>
</div>

<style>
  .farm {
    flex: 1;
    min-width: 0;
    overflow: auto;
    padding: 18px 22px 28px;
    display: flex;
    flex-direction: column;
    gap: 22px;
  }
  .head,
  .sec-head {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .sec-head {
    margin-bottom: 10px;
  }
  h2,
  h3 {
    margin: 0;
  }
  h2 {
    font-family: var(--display);
    font-size: 20px;
    font-weight: 600;
    letter-spacing: -0.01em;
  }
  h3 {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--muted);
  }
  .spacer {
    flex: 1;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12.5px;
    cursor: pointer;
  }

  /* ── Kafelki drukarek ── */
  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(250px, 1fr));
    gap: 12px;
  }
  .tile {
    position: relative;
    border: 1px solid var(--card-line);
    border-radius: var(--radius);
    padding: 14px;
    display: flex;
    flex-direction: column;
    gap: 9px;
    background: var(--card);
    transition:
      border-color 0.2s ease,
      transform 0.2s var(--ease-out),
      box-shadow 0.25s ease;
  }
  .tile:hover {
    border-color: #2c313b;
    transform: translateY(-2px);
    box-shadow: 0 14px 30px -18px rgba(0, 0, 0, 0.9);
  }
  .tile.printing {
    border-color: #3a3120;
  }
  .tile-head {
    display: flex;
    align-items: center;
    gap: 9px;
    background: none;
    border: none;
    padding: 0;
    cursor: pointer;
    text-align: left;
    color: inherit;
    min-width: 0;
  }
  .tile-head b {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tile-head .state {
    margin-left: auto;
    color: var(--muted);
    font-size: 12px;
    white-space: nowrap;
  }
  .go {
    display: grid;
    color: var(--muted);
    opacity: 0;
    transform: translateX(-4px);
    transition:
      opacity 0.18s ease,
      transform 0.2s var(--ease-out);
  }
  .tile:hover .go {
    opacity: 1;
    transform: none;
  }
  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    flex: none;
    background: #5b6270;
  }
  .dot.live {
    background: var(--ok);
    animation: pulse 1.8s ease-out infinite;
  }
  .dot.idle {
    background: var(--select);
  }
  .dot.wait {
    background: var(--warn);
  }
  .dot.err {
    background: var(--danger);
  }
  .file {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-size: 12px;
    font-family: var(--mono);
  }
  .file :global(svg) {
    flex: none;
    color: var(--muted);
  }
  .file span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pct {
    font-family: var(--display);
    font-size: 30px;
    font-weight: 600;
    line-height: 1;
    letter-spacing: -0.02em;
    font-variant-numeric: tabular-nums;
  }
  .pct small {
    font-size: 15px;
    color: var(--muted);
    margin-left: 1px;
  }
  .progress {
    height: 5px;
    border-radius: 3px;
    background: #232831;
    overflow: hidden;
  }
  .progress div {
    height: 100%;
    border-radius: inherit;
    background: var(--accent);
    transform-origin: left;
    animation: grow 0.9s var(--ease-out) both;
    transition: width 0.5s var(--ease-out);
  }
  @keyframes grow {
    from {
      transform: scaleX(0);
    }
  }
  .facts {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    font-size: 12px;
    color: var(--muted);
  }
  .temps {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    padding-top: 9px;
    border-top: 1px solid var(--card-line);
    color: var(--muted);
    font-size: 12px;
  }
  .temps span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .temps b {
    color: var(--text);
    font-family: var(--display);
    font-weight: 600;
    font-size: 13.5px;
  }
  .preset,
  .muted {
    color: var(--muted);
    font-size: 12px;
  }
  .preset {
    align-self: flex-start;
    padding: 2px 8px;
    border-radius: 999px;
    background: var(--chip);
    font-size: 11.5px;
  }
  .msg,
  .err {
    color: var(--danger, #ef6b6b);
    font-size: 12px;
    word-break: break-word;
  }
  .clear {
    align-self: flex-start;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--ok);
    border-color: #24452f;
    background: #15241a;
  }
  .empty {
    margin: 0;
    padding: 14px 16px;
    border: 1px dashed var(--card-line);
    border-radius: 12px;
  }

  /* ── Kolejka ── */
  .queue {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .job {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 12px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 12px;
    animation: rise 0.35s var(--ease-out) both;
    transition:
      border-color 0.18s ease,
      background-color 0.18s ease;
  }
  .job:hover {
    border-color: #2c313b;
  }
  .job.sending {
    border-color: #3a3120;
    background: #1a1812;
  }
  .job.failed {
    border-color: #4a2626;
  }
  .job-no {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    flex: none;
    border-radius: 8px;
    background: var(--chip);
    color: var(--muted);
    font-family: var(--display);
    font-size: 12.5px;
    font-weight: 600;
  }
  .job-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .job-name {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .job-meta {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 14px;
    font-size: 12px;
    color: var(--muted);
  }
  .job-meta span {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
  .job-state {
    max-width: 260px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    color: var(--muted);
  }
  .sending .job-state {
    color: var(--accent);
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .actions .small {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    margin: 0 4px;
  }
  button.icon {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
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
  button.icon:hover:not(:disabled) {
    background: var(--hover);
    color: var(--text);
  }
  button.icon.del:hover:not(:disabled) {
    background: #2a1a1c;
    color: var(--danger);
  }
  .sec-head .small {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  /* ── Historia ── */
  .table-card {
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: var(--radius);
    padding: 6px 10px;
    overflow-x: auto;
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
    padding: 8px 8px;
  }
  td {
    padding: 7px 8px;
    border-top: 1px solid var(--card-line);
    max-width: 280px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  tbody tr {
    transition: background-color 0.14s ease;
  }
  tbody tr:hover {
    background: var(--hover);
  }
  td.mono {
    font-family: var(--mono);
    font-size: 12px;
  }
  .badge {
    padding: 2px 9px;
    border-radius: 999px;
    font-size: 11.5px;
    font-weight: 500;
    color: var(--c);
    background: color-mix(in srgb, var(--c) 14%, transparent);
  }
</style>
