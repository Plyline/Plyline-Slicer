<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Pulpit wszystkich drukarek: kafelki ze stanem, kolejka zadań, historia wydruków, powiadomienia. -->
<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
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
    if (!(await ask("Usunąć zakończone wpisy historii?", { title: "Historia", kind: "warning" }))) return;
    await run(() => api.farmClearHistory());
    history = await api.farmHistory();
  }

  const RESULT: Record<HistoryEntry["result"], { label: string; color: string }> = {
    printing: { label: "drukuje", color: "#f0a04b" },
    completed: { label: "zakończony", color: "#7fcf8a" },
    cancelled: { label: "anulowany", color: "#9097a3" },
    error: { label: "błąd", color: "#ef6b6b" },
    ended: { label: "przerwany", color: "#c9a7f2" },
  };

  const date = (t: number) =>
    new Date(t * 1000).toLocaleString("pl-PL", { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" });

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
    <h2>Pulpit drukarek</h2>
    <div class="spacer"></div>
    <label class="check" title="Powiadomienia systemowe o końcu wydruku, błędzie i pauzie">
      <input type="checkbox" checked={farm?.notify ?? true} onchange={(e) => run(() => api.farmSettings({ notify: e.currentTarget.checked }))} />
      Powiadomienia
    </label>
  </div>

  <div class="tiles">
    {#each printers as p (p.id)}
      {@const polled = farm?.statuses[p.id]}
      {@const s = polled && "status" in polled ? polled.status : null}
      {@const clear = farm?.needs_clear.includes(p.id)}
      <div class="tile">
        <button class="tile-head" onclick={() => onopen(p.id)} title="Szczegóły i sterowanie">
          <span class="dot" style:background={s ? PRINTER_STATES[s.state].color : "var(--muted)"}></span>
          <b>{p.name}</b>
          <span class="state">{s ? PRINTER_STATES[s.state].label : polled ? "offline" : p.kind === "marlin" ? "USB – otwórz" : "…"}</span>
        </button>
        {#if s}
          {#if s.file && s.state !== "idle"}<div class="file" title={s.file}>{s.file}</div>{/if}
          {#if s.progress != null && (s.state === "printing" || s.state === "paused")}
            <div class="progress"><div style:width="{Math.min(100, s.progress * 100)}%"></div></div>
            <div class="facts">
              <span>{(s.progress * 100).toFixed(0)}%</span>
              {#if s.layer != null}<span>warstwa {s.layer}{s.total_layers ? `/${s.total_layers}` : ""}</span>{/if}
              {#if s.remaining_s != null}<span>zostało {formatTime(s.remaining_s)}</span>{/if}
            </div>
          {/if}
          <div class="facts temps">
            {#if s.nozzle}<span>dysza {s.nozzle.actual.toFixed(0)}{s.nozzle.target ? `/${s.nozzle.target.toFixed(0)}` : ""} °C</span>{/if}
            {#if s.bed}<span>stół {s.bed.actual.toFixed(0)}{s.bed.target ? `/${s.bed.target.toFixed(0)}` : ""} °C</span>{/if}
          </div>
          {#if s.message}<div class="msg">{s.message}</div>{/if}
        {:else if polled && "error" in polled}
          <div class="msg">{polled.error}</div>
        {/if}
        {#if clear}
          <button class="small clear" onclick={() => run(() => api.farmBedCleared(p.id))} title="Kolejka może wysłać następne zadanie">
            ✓ Płyta pusta
          </button>
        {/if}
        {#if p.preset}<div class="preset">{presetNames[p.preset] ?? p.preset}</div>{/if}
      </div>
    {/each}
  </div>

  <section>
    <div class="sec-head">
      <h3>Kolejka zadań</h3>
      <div class="spacer"></div>
      <label class="check" title="Wysyłaj zadania na bezczynne drukarki z potwierdzoną pustą płytą">
        <input type="checkbox" checked={farm?.auto ?? false} onchange={(e) => run(() => api.farmSettings({ auto: e.currentTarget.checked }))} />
        Wysyłaj automatycznie
      </label>
    </div>
    {#if !farm?.queue.length}
      <p class="muted">Kolejka jest pusta. Po pocięciu wybierz „Wyślij do drukarki…” → „Do kolejki”.</p>
    {:else}
      <table>
        <thead><tr><th>Plik</th><th>Drukarka</th><th>Czas</th><th>Stan</th><th></th></tr></thead>
        <tbody>
          {#each farm.queue as j, i (j.id)}
            <tr>
              <td>{j.name}</td>
              <td>
                {#if j.target}{names[j.target] ?? j.target}{:else}dowolna: {presetNames[j.preset ?? ""] ?? j.preset}{/if}
              </td>
              <td>{j.estimated_s != null ? formatTime(j.estimated_s) : "—"}</td>
              <td>
                {#if j.status === "sending"}wysyłanie na {names[j.printer ?? ""] ?? j.printer}…
                {:else if j.status === "failed"}<span class="err" title={j.error ?? ""}>błąd: {j.error}</span>
                {:else}czeka{/if}
              </td>
              <td class="actions">
                <button class="small" onclick={() => run(() => api.farmJob(j.id, "up"))} disabled={i === 0} aria-label="W górę">↑</button>
                <button class="small" onclick={() => run(() => api.farmJob(j.id, "down"))} disabled={i === farm.queue.length - 1} aria-label="W dół">↓</button>
                {#if j.status === "failed"}<button class="small" onclick={() => run(() => api.farmJob(j.id, "retry"))}>Ponów</button>{/if}
                <button class="small danger" onclick={() => run(() => api.farmJob(j.id, "remove"))} disabled={j.status === "sending"}>Usuń</button>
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
      <h3>Historia</h3>
      <span class="muted">
        {stats.count} zakończonych · {stats.hours.toFixed(1)} h druku{stats.meters ? ` · ${stats.meters.toFixed(1)} m filamentu` : ""}{stats.failed ? ` · ${stats.failed} z błędem` : ""}
      </span>
      <div class="spacer"></div>
      {#if history.some((h) => h.ended != null)}<button class="small" onclick={clearHistory}>Wyczyść</button>{/if}
    </div>
    {#if !history.length}
      <p class="muted">Historia zapisuje wydruki wszystkich drukarek, gdy program jest otwarty (także uruchomione z ekranu drukarki).</p>
    {:else}
      <table>
        <thead><tr><th>Start</th><th>Drukarka</th><th>Plik</th><th>Czas</th><th>Szacowany</th><th>Wynik</th></tr></thead>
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
