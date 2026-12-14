<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Pulpit wszystkich drukarek: kafelki ze stanem, kolejka zadań, historia wydruków, powiadomienia. -->
<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import { i18n, t, tn } from "./i18n.svelte";
  import { api, formatTime, PRINTER_STATES } from "./api";
  import type { FarmView, HistoryEntry, PrinterView } from "./api";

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
  <div class="head">
    <h2>{t("Printer dashboard")}</h2>
    <div class="spacer"></div>
    <label class="check" title={t("System notifications about print end, error and pause")}>
      <input type="checkbox" checked={farm?.notify ?? true} onchange={(e) => run(() => api.farmSettings({ notify: e.currentTarget.checked }))} />
      {t("Notifications")}
    </label>
  </div>

  <div class="tiles">
    {#each printers as p (p.id)}
      {@const polled = farm?.statuses[p.id]}
      {@const s = polled && "status" in polled ? polled.status : null}
      {@const clear = farm?.needs_clear.includes(p.id)}
      <div class="tile">
        <button class="tile-head" onclick={() => onopen(p.id)} title={t("Details and control")}>
          <span class="dot" style:background={s ? PRINTER_STATES[s.state].color : "var(--muted)"}></span>
          <b>{p.name}</b>
          <span class="state">{s ? PRINTER_STATES[s.state].label : polled ? t("offline") : p.kind === "marlin" ? t("USB – open") : "…"}</span>
        </button>
        {#if s}
          {#if s.file && s.state !== "idle"}<div class="file" title={s.file}>{s.file}</div>{/if}
          {#if s.progress != null && (s.state === "printing" || s.state === "paused")}
            <div class="progress"><div style:width="{Math.min(100, s.progress * 100)}%"></div></div>
            <div class="facts">
              <span>{(s.progress * 100).toFixed(0)}%</span>
              {#if s.layer != null}<span>{t("layer")} {s.layer}{s.total_layers ? `/${s.total_layers}` : ""}</span>{/if}
              {#if s.remaining_s != null}<span>{t("{time} left", { time: formatTime(s.remaining_s) })}</span>{/if}
            </div>
          {/if}
          <div class="facts temps">
            {#if s.nozzle}<span>{t("nozzle")} {s.nozzle.actual.toFixed(0)}{s.nozzle.target ? `/${s.nozzle.target.toFixed(0)}` : ""} °C</span>{/if}
            {#if s.bed}<span>{t("bed")} {s.bed.actual.toFixed(0)}{s.bed.target ? `/${s.bed.target.toFixed(0)}` : ""} °C</span>{/if}
          </div>
          {#if s.message}<div class="msg">{s.message}</div>{/if}
        {:else if polled && "error" in polled}
          <div class="msg">{polled.error}</div>
        {/if}
        {#if clear}
          <button class="small clear" onclick={() => run(() => api.farmBedCleared(p.id))} title={t("The queue may send the next job")}>
            ✓ {t("Bed clear")}
          </button>
        {/if}
        {#if p.preset}<div class="preset">{presetNames[p.preset] ?? p.preset}</div>{/if}
      </div>
    {/each}
  </div>

  <section>
    <div class="sec-head">
      <h3>{t("Job queue")}</h3>
      <div class="spacer"></div>
      <label class="check" title={t("Send jobs to idle printers with a confirmed clear bed")}>
        <input type="checkbox" checked={farm?.auto ?? false} onchange={(e) => run(() => api.farmSettings({ auto: e.currentTarget.checked }))} />
        {t("Send automatically")}
      </label>
    </div>
    {#if !farm?.queue.length}
      <p class="muted">{t("The queue is empty. After slicing choose “Send to printer…” → “To queue”.")}</p>
    {:else}
      <table>
        <thead><tr><th>{t("File")}</th><th>{t("Printer")}</th><th>{t("Time")}</th><th>{t("State")}</th><th></th></tr></thead>
        <tbody>
          {#each farm.queue as j, i (j.id)}
            <tr>
              <td>{j.name}</td>
              <td>
                {#if j.target}{names[j.target] ?? j.target}{:else}{t("any:")} {presetNames[j.preset ?? ""] ?? j.preset}{/if}
              </td>
              <td>{j.estimated_s != null ? formatTime(j.estimated_s) : "—"}</td>
              <td>
                {#if j.status === "sending"}{t("sending to {printer}…", { printer: names[j.printer ?? ""] ?? j.printer ?? "" })}
                {:else if j.status === "failed"}<span class="err" title={j.error ?? ""}>{t("error:")} {j.error}</span>
                {:else}{t("waiting")}{/if}
              </td>
              <td class="actions">
                <button class="small" onclick={() => run(() => api.farmJob(j.id, "up"))} disabled={i === 0} aria-label={t("Up")}>↑</button>
                <button class="small" onclick={() => run(() => api.farmJob(j.id, "down"))} disabled={i === farm.queue.length - 1} aria-label={t("Down")}>↓</button>
                {#if j.status === "failed"}<button class="small" onclick={() => run(() => api.farmJob(j.id, "retry"))}>{t("Retry")}</button>{/if}
                <button class="small danger" onclick={() => run(() => api.farmJob(j.id, "remove"))} disabled={j.status === "sending"}>{t("Remove")}</button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
    {#if error}<div class="err">{error}</div>{/if}
  </section>

  <section>
    <div class="sec-head">
      <h3>{t("History")}</h3>
      <span class="muted">
        {tn(stats.count, "{n} completed|{n} completed")} · {t("{hours} h of printing", { hours: stats.hours.toFixed(1) })}{stats.meters ? ` · ${t("{m} m of filament", { m: stats.meters.toFixed(1) })}` : ""}{stats.failed ? ` · ${t("{n} with errors", { n: stats.failed })}` : ""}
      </span>
      <div class="spacer"></div>
      {#if history.some((h) => h.ended != null)}<button class="small" onclick={clearHistory}>{t("Clear")}</button>{/if}
    </div>
    {#if !history.length}
      <p class="muted">{t("History records prints of all printers while the program is open (also those started from the printer screen).")}</p>
    {:else}
      <table>
        <thead><tr><th>{t("Start")}</th><th>{t("Printer")}</th><th>{t("File")}</th><th>{t("Time")}</th><th>{t("Estimated")}</th><th>{t("Result")}</th></tr></thead>
        <tbody>
          {#each history.slice(0, 200) as h, i (i)}
            <tr>
              <td>{date(h.started)}</td>
              <td>{names[h.printer] ?? h.printer_name}</td>
              <td title={h.file}>{h.file}</td>
              <td>{h.ended != null ? formatTime(h.ended - h.started) : "…"}</td>
              <td>{h.estimated_s != null ? formatTime(h.estimated_s) : "—"}</td>
              <td><span class="badge" style:background={RESULT[h.result].color}>{RESULT[h.result].label}</span>{#if h.message}<span class="muted"> {h.message}</span>{/if}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </section>
</div>

<style>
  .farm {
    flex: 1;
    min-width: 0;
    overflow: auto;
    padding: 14px 18px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .head,
  .sec-head {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  h2,
  h3 {
    margin: 0;
  }
  h3 {
    font-size: 14px;
  }
  .spacer {
    flex: 1;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12.5px;
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
    gap: 10px;
  }
  .tile {
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    background: var(--panel, rgba(255, 255, 255, 0.02));
  }
  .tile-head {
    display: flex;
    align-items: center;
    gap: 8px;
    background: none;
    border: none;
    padding: 0;
    cursor: pointer;
    text-align: left;
    color: inherit;
  }
  .tile-head .state {
    margin-left: auto;
    color: var(--muted);
    font-size: 12px;
  }
  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    flex: none;
  }
  .file {
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .progress {
    height: 6px;
    border-radius: 3px;
    background: var(--line);
    overflow: hidden;
  }
  .progress div {
    height: 100%;
    background: #f0a04b;
  }
  .facts {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 10px;
    font-size: 12px;
  }
  .temps,
  .preset,
  .muted {
    color: var(--muted);
    font-size: 12px;
  }
  .msg,
  .err {
    color: var(--danger, #ef6b6b);
    font-size: 12px;
    word-break: break-word;
  }
  .clear {
    align-self: flex-start;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12.5px;
    margin-top: 6px;
  }
  th {
    text-align: left;
    color: var(--muted);
    font-weight: 500;
    border-bottom: 1px solid var(--line);
    padding: 4px 6px;
  }
  td {
    padding: 4px 6px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.04);
    max-width: 280px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .actions {
    display: flex;
    gap: 4px;
    justify-content: flex-end;
  }
  .badge {
    padding: 1px 6px;
    border-radius: 8px;
    color: #111;
    font-size: 11.5px;
  }
</style>
