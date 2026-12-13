<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Zakładka „Urządzenie”: drukarki w sieci, status na żywo, sterowanie, konsola. -->
<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import { api, formatTime, PRINTER_KINDS, PRINTER_STATES } from "./api";
  import type { PrinterCommand, PrinterStatus, PrinterView } from "./api";

  interface Props {
    printers: PrinterView[];
    selected: string;
    presetNames: Record<string, string>;
    onadd: () => void;
    onedit: (p: PrinterView) => void;
    onremoved: () => void;
  }
  let { printers, selected = $bindable(), presetNames, onadd, onedit, onremoved }: Props = $props();

  const POLL_MS = 3000;
  let statuses = $state<Record<string, PrinterStatus>>({});
  let failures = $state<Record<string, string>>({});
  let busy = $state(false);
  let actionError = $state("");
  let consoleInput = $state("");
  let consoleLog = $state<{ text: string; ok: boolean; note?: string }[]>([]);
  let nozzleTarget = $state("");
  let bedTarget = $state("");

  const current = $derived(printers.find((p) => p.id === selected) ?? printers[0]);
  const status = $derived(current ? statuses[current.id] : undefined);
  const failure = $derived(current ? failures[current.id] : undefined);
  const hasConsole = $derived(current?.kind !== "prusalink");
  const active = $derived(status?.state === "printing" || status?.state === "paused");

  async function poll(id: string) {
    try {
      const s = await api.printerStatus(id);
      statuses[id] = s;
      delete failures[id];
    } catch (e) {
      failures[id] = String(e);
    }
  }

  // Odpytywanie wszystkich drukarek (kafelki na liście) – częściej wybranej.
  $effect(() => {
    const ids = printers.map((p) => p.id);
    const sel = current?.id;
    let tick = 0;
    const run = () => {
      for (const id of ids) if (id === sel || tick % 3 === 0) poll(id);
      tick++;
    };
    run();
    const timer = setInterval(run, POLL_MS);
    return () => clearInterval(timer);
  });

  async function command(cmd: PrinterCommand) {
    if (!current) return;
    if (cmd === "cancel" && !(await ask(`Anulować wydruk na „${current.name}”?`, { title: "Anuluj wydruk", kind: "warning" })))
      return;
    busy = true;
    actionError = "";
    try {
      await api.printerCommand(current.id, cmd);
      await poll(current.id);
    } catch (e) {
      actionError = String(e);
    } finally {
      busy = false;
    }
  }

  async function sendGcode(script: string, note?: string) {
    if (!current || !script.trim()) return;
    try {
      await api.printerGcode(current.id, script);
      consoleLog = [...consoleLog.slice(-49), { text: script, ok: true, note }];
    } catch (e) {
      consoleLog = [...consoleLog.slice(-49), { text: script, ok: false, note: String(e) }];
    }
  }

  async function submitConsole(e: SubmitEvent) {
    e.preventDefault();
    const s = consoleInput;
    consoleInput = "";
    await sendGcode(s);
  }

  function setTemp(which: "nozzle" | "bed") {
    const v = Number(which === "nozzle" ? nozzleTarget : bedTarget);
    if (!Number.isFinite(v) || v < 0 || v > 400) return;
    sendGcode(`${which === "nozzle" ? "M104" : "M140"} S${Math.round(v)}`);
    if (which === "nozzle") nozzleTarget = "";
    else bedTarget = "";
  }

  async function remove() {
    if (!current) return;
    if (!(await ask(`Usunąć drukarkę „${current.name}”?`, { title: "Usuń drukarkę", kind: "warning" }))) return;
    await api.removePrinter(current.id);
    onremoved();
  }

  const fmtTemp = (t: { actual: number; target: number } | null | undefined) =>
    t ? `${t.actual.toFixed(1)} / ${t.target.toFixed(0)} °C` : "—";
</script>

{#if printers.length === 0}
  <div class="empty">
    <h2>Brak drukarek</h2>
    <p>
      Dodaj drukarkę w sieci lokalnej, żeby wysyłać G-code jednym kliknięciem i śledzić wydruk:
      Klipper (Moonraker), OctoPrint albo PrusaLink.
    </p>
    <button class="primary" onclick={onadd}>Dodaj drukarkę…</button>
  </div>
{:else}
  <div class="device">
    <aside>
      <div class="list-head">
        <h3>Drukarki</h3>
        <button class="small" onclick={onadd}>+ Dodaj</button>
      </div>
      {#each printers as p (p.id)}
        {@const s = statuses[p.id]}
        <button class="printer" class:active={p.id === current?.id} onclick={() => (selected = p.id)}>
          <span class="dot" style:background={failures[p.id] ? "var(--muted)" : s ? PRINTER_STATES[s.state].color : "var(--line)"}></span>
          <span class="pname">{p.name}</span>
          <span class="pstate">
            {failures[p.id] ? "offline" : s ? PRINTER_STATES[s.state].label : "…"}
            {#if s?.state === "printing" && s.progress != null}· {Math.round(s.progress * 100)}%{/if}
          </span>
        </button>
      {/each}
    </aside>

    {#if current}
      <section class="detail">
        <div class="title">
          <div>
            <h2>{current.name}</h2>
            <div class="sub">
              {PRINTER_KINDS[current.kind].label} · {current.host}
              {#if current.preset}· preset: {presetNames[current.preset] ?? current.preset}{/if}
            </div>
          </div>
          <div class="spacer"></div>
          <button class="small" onclick={() => onedit(current)}>Edytuj</button>
          <button class="small danger" onclick={remove}>Usuń</button>
        </div>

        {#if failure}
          <div class="card offline">
            <b>Brak połączenia</b>
            <span>{failure}</span>
          </div>
        {:else if !status}
          <div class="card">Łączenie…</div>
        {:else}
          <div class="card">
            <div class="state-row">
              <span class="badge" style:background={PRINTER_STATES[status.state].color}>{PRINTER_STATES[status.state].label}</span>
              {#if status.file}<span class="file" title={status.file}>{status.file}</span>{/if}
            </div>
            {#if status.message}<div class="message">{status.message}</div>{/if}
            {#if status.progress != null && (active || status.state === "finished")}
              <div class="progress"><div style:width="{Math.min(100, status.progress * 100)}%"></div></div>
              <div class="times">
                <span>{(status.progress * 100).toFixed(1)}%</span>
                {#if status.elapsed_s != null}<span>upłynęło {formatTime(status.elapsed_s)}</span>{/if}
                {#if status.remaining_s != null && active}<span>pozostało {formatTime(status.remaining_s)}</span>{/if}
              </div>
            {/if}
            <div class="controls">
              {#if status.state === "printing"}
                <button class="ghost" onclick={() => command("pause")} disabled={busy}>⏸ Wstrzymaj</button>
              {/if}
              {#if status.state === "paused"}
                <button class="primary" onclick={() => command("resume")} disabled={busy}>▶ Wznów</button>
              {/if}
              {#if active}
                <button class="danger" onclick={() => command("cancel")} disabled={busy}>■ Anuluj wydruk</button>
              {/if}
            </div>
            {#if actionError}<div class="message err">{actionError}</div>{/if}
          </div>

          <div class="temps">
            {#each [["nozzle", "Dysza", status.nozzle], ["bed", "Stół", status.bed]] as const as [key, label, t] (key)}
              <div class="card temp">
                <span class="label">{label}</span>
                <span class="value">{fmtTemp(t)}</span>
                {#if hasConsole}
                  <form onsubmit={(e) => { e.preventDefault(); setTemp(key); }}>
                    {#if key === "nozzle"}
                      <input type="text" inputmode="numeric" placeholder="°C" bind:value={nozzleTarget} />
                    {:else}
                      <input type="text" inputmode="numeric" placeholder="°C" bind:value={bedTarget} />
                    {/if}
                    <button class="small" type="submit">Ustaw</button>
                  </form>
                {/if}
              </div>
            {/each}
          </div>
        {/if}

        {#if hasConsole}
          <div class="card console">
            <div class="console-head">
              <b>Konsola G-code</b>
              <div class="spacer"></div>
              <button class="small" onclick={() => sendGcode("G28", "bazowanie")} disabled={active}>Bazuj (G28)</button>
              <button class="small" onclick={() => sendGcode("M104 S0\nM140 S0", "grzanie wyłączone")}>Wyłącz grzanie</button>
              <button class="small" onclick={() => sendGcode("M84", "silniki wyłączone")} disabled={active}>Wyłącz silniki</button>
            </div>
            <div class="log">
              {#each consoleLog as l, i (i)}
                <div class:err={!l.ok}><code>{l.text}</code>{#if l.note}<span> — {l.note}</span>{/if}</div>
              {:else}
                <div class="muted">Wysłane polecenia pojawią się tutaj. Odpowiedzi drukarki widać w jej panelu (Mainsail/Fluidd/OctoPrint).</div>
              {/each}
            </div>
            <form onsubmit={submitConsole}>
              <input type="text" bind:value={consoleInput} placeholder="np. M106 S128" />
              <button class="small" type="submit" disabled={!consoleInput.trim()}>Wyślij</button>
            </form>
          </div>
        {:else}
          <p class="muted">PrusaLink nie udostępnia konsoli G-code – sterowanie temperaturą i ruchem z ekranu drukarki.</p>
        {/if}
      </section>
    {/if}
  </div>
{/if}

<style>
  .empty {
    margin: auto;
    max-width: 440px;
    text-align: center;
    color: var(--muted);
  }
  .empty h2 {
    color: var(--text);
  }
  .device {
    display: grid;
    grid-template-columns: 280px minmax(0, 1fr);
    height: 100%;
    min-height: 0;
  }
  aside {
    border-right: 1px solid var(--line);
    background: var(--panel);
    padding: 10px;
    overflow-y: auto;
  }
  .list-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 8px;
  }
  h3 {
    margin: 0;
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--muted);
  }
  .printer {
    display: grid;
    grid-template-columns: 10px 1fr;
    grid-template-rows: auto auto;
    column-gap: 10px;
    align-items: center;
    width: 100%;
    padding: 8px 10px;
    margin-bottom: 4px;
    text-align: left;
    background: none;
    border: 1px solid transparent;
    border-radius: 6px;
    cursor: pointer;
  }
  .printer:hover {
    background: var(--hover);
  }
  .printer.active {
    background: var(--accent-bg);
    border-color: #5a4426;
  }
  .dot {
    grid-row: 1 / 3;
    width: 10px;
    height: 10px;
    border-radius: 50%;
  }
  .pname {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pstate {
    font-size: 12px;
    color: var(--muted);
  }
  .detail {
    padding: 16px 20px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 12px;
    max-width: 920px;
  }
  .title {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .title h2 {
    margin: 0;
    font-size: 18px;
  }
  .sub,
  .muted {
    color: var(--muted);
    font-size: 12.5px;
  }
  .spacer {
    flex: 1;
  }
  .card {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 12px 14px;
  }
  .offline {
    display: flex;
    flex-direction: column;
    gap: 4px;
    color: var(--muted);
    font-size: 13px;
  }
  .offline b {
    color: var(--danger);
  }
  .state-row {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }
  .badge {
    padding: 2px 10px;
    border-radius: 10px;
    font-size: 12px;
    font-weight: 600;
    color: #15171a;
  }
  .file {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--mono);
    font-size: 12.5px;
  }
  .message {
    margin-top: 8px;
    font-size: 12.5px;
    color: var(--warn);
  }
  .message.err {
    color: var(--danger);
  }
  .progress {
    margin-top: 12px;
    height: 8px;
    border-radius: 4px;
    background: var(--bg);
    overflow: hidden;
  }
  .progress div {
    height: 100%;
    background: var(--accent);
    transition: width 0.4s;
  }
  .times {
    display: flex;
    gap: 16px;
    margin-top: 6px;
    font-size: 12.5px;
    color: var(--muted);
  }
  .times span:first-child {
    color: var(--text);
    font-weight: 600;
  }
  .controls {
    display: flex;
    gap: 8px;
    margin-top: 12px;
  }
  .controls:empty {
    display: none;
  }
  .temps {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
  }
  .temp {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .temp .label {
    font-size: 12px;
    color: var(--muted);
  }
  .temp .value {
    font-size: 20px;
    font-family: var(--mono);
  }
  form {
    display: flex;
    gap: 6px;
  }
  .temp input {
    width: 80px;
  }
  .console {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .console-head {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .log {
    height: 150px;
    overflow-y: auto;
    padding: 6px 8px;
    background: var(--bg);
    border-radius: 6px;
    font-size: 12.5px;
  }
  .log .err {
    color: var(--danger);
  }
  .log code {
    font-family: var(--mono);
    white-space: pre-wrap;
  }
  .console form input {
    flex: 1;
    font-family: var(--mono);
  }
</style>
