<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Zakładka „Urządzenie”: drukarki w sieci, status na żywo, kamera, sterowanie, konsola, pliki, historia, makra. -->
<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import CameraView from "./CameraView.svelte";
  import DeviceControls from "./DeviceControls.svelte";
  import DeviceTabs from "./DeviceTabs.svelte";
  import FarmPanel from "./FarmPanel.svelte";
  import { listen } from "@tauri-apps/api/event";
  import { api, formatTime, matchFilament, PRINTER_KINDS, PRINTER_STATES } from "./api";
  import type { FilamentSlot, FarmView, LocalLine, PrinterCommand, PrinterStatus, PrinterView, Webcam } from "./api";

  interface Props {
    printers: PrinterView[];
    selected: string;
    presetNames: Record<string, string>;
    onadd: () => void;
    onedit: (p: PrinterView) => void;
    /** Pobranie limitów ruchu z drukarki (Klipper). */
    onlimits?: (p: PrinterView) => void;
    onremoved: () => void;
    /** Presety filamentu zgodne z drukarką wybraną w slicerze (dobór do szpuli). */
    filamentPresets: { id: string; name: string }[];
    onusefilament: (preset: string, slot: FilamentSlot) => void;
    /** Wszystkie załadowane sloty jako kolejne filamenty (druk wielokolorowy). */
    onuseall?: (list: { preset: string; slot: FilamentSlot }[]) => void;
  }
  let { printers, selected = $bindable(), presetNames, onadd, onedit, onremoved, filamentPresets, onusefilament, onuseall, onlimits }: Props =
    $props();

  let slots = $state<FilamentSlot[] | null>(null);
  /** Załadowane sloty (AMS, CFS) z pasującymi presetami – do „Użyj wszystkich”. */
  const loaded = $derived(
    (slots ?? [])
      .filter((s) => s.material && s.unit !== "Spoolman")
      .map((s) => ({ preset: matchFilament(s, filamentPresets), slot: s })),
  );
  let slotsError = $state("");

  const POLL_MS = 2000;
  let statuses = $state<Record<string, PrinterStatus>>({});
  let failures = $state<Record<string, string>>({});
  let busy = $state(false);
  let actionError = $state("");
  let local = $state<LocalLine[]>([]);
  let cams = $state<Webcam[]>([]);
  let camIndex = $state(0);
  let camError = $state("");

  /** Pulpit wszystkich drukarek zamiast jednej. */
  const FARM = "@pulpit";
  let farm = $state<FarmView | null>(null);
  const dashboard = $derived(selected === FARM);
  const current = $derived(dashboard ? undefined : (printers.find((p) => p.id === selected) ?? printers[0]));
  const status = $derived(current ? statuses[current.id] : undefined);
  const failure = $derived(current ? failures[current.id] : undefined);
  const caps = $derived(current?.capabilities);
  const active = $derived(status?.state === "printing" || status?.state === "paused");
  const camera = $derived.by((): Webcam | null => {
    if (current?.camera_url) {
      return { name: "kamera", stream_url: current.camera_url, snapshot_url: null, flip_h: false, flip_v: false, rotation: 0 };
    }
    return cams[camIndex] ?? null;
  });

  async function poll(id: string) {
    try {
      statuses[id] = await api.printerStatus(id);
      delete failures[id];
    } catch (e) {
      failures[id] = String(e);
    }
  }

  // Stan wszystkich drukarek z monitora w tle (co ~3 s), wybrana dodatkowo co 2 s.
  function applyFarm(f: FarmView) {
    farm = f;
    for (const [id, p] of Object.entries(f.statuses)) {
      if ("status" in p) {
        statuses[id] = p.status;
        delete failures[id];
      } else failures[id] = p.error;
    }
  }
  $effect(() => {
    api.farmState().then(applyFarm, () => {});
    const un = listen<FarmView>("farm", (e) => applyFarm(e.payload));
    return () => {
      un.then((f) => f());
    };
  });
  $effect(() => {
    const sel = current?.id;
    if (!sel) return;
    poll(sel);
    const timer = setInterval(() => poll(sel), POLL_MS);
    return () => clearInterval(timer);
  });

  // Szpule wybranej drukarki (AMS, CFS, Spoolman) co 10 s.
  $effect(() => {
    const p = current;
    slots = null;
    slotsError = "";
    if (!p || !p.capabilities.filaments) return;
    const load = () =>
      api.printerFilaments(p.id).then(
        (s) => {
          if (current?.id === p.id) {
            slots = s;
            slotsError = "";
          }
        },
        (e) => {
          if (current?.id === p.id) slotsError = String(e);
        },
      );
    load();
    const timer = setInterval(load, 10000);
    return () => clearInterval(timer);
  });

  // Kamery wybranej drukarki.
  $effect(() => {
    const p = current;
    cams = [];
    camIndex = 0;
    camError = "";
    local = [];
    actionError = "";
    if (!p || !p.capabilities.camera || p.camera_url) return;
    api.printerWebcams(p.id).then(
      (c) => {
        if (current?.id === p.id) cams = c;
      },
      (e) => {
        if (current?.id === p.id) camError = String(e);
      },
    );
  });

  async function command(cmd: PrinterCommand) {
    if (!current) return;
    if (cmd === "cancel" && !(await ask(`Anulować wydruk na „${current.name}”?`, { title: "Anuluj wydruk", kind: "warning" })))
      return;
    if (cmd === "firmware_restart" && !(await ask("Zrestartować firmware Klippera?", { title: "Restart firmware" }))) return;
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

  /** Awaryjne zatrzymanie – bez potwierdzenia (liczy się czas). */
  async function emergencyStop() {
    if (!current) return;
    try {
      await api.printerCommand(current.id, "emergency_stop");
    } catch (e) {
      actionError = String(e);
    }
    poll(current.id);
  }

  async function send(script: string, note?: string): Promise<boolean> {
    if (!current || !script.trim()) return false;
    const time = Date.now() / 1000;
    try {
      await api.printerGcode(current.id, script);
      local = [...local.slice(-99), { time, command: true, text: note ? `${script.replace(/\n/g, " · ")}  (${note})` : script }];
      poll(current.id);
      return true;
    } catch (e) {
      local = [
        ...local.slice(-99),
        { time, command: true, text: script.replace(/\n/g, " · ") },
        { time: time + 0.001, command: false, text: String(e), error: true },
      ];
      actionError = String(e);
      return false;
    }
  }

  async function remove() {
    if (!current) return;
    if (!(await ask(`Usunąć drukarkę „${current.name}”?`, { title: "Usuń drukarkę", kind: "warning" }))) return;
    await api.removePrinter(current.id);
    onremoved();
  }
</script>

{#if printers.length === 0}
  <div class="empty">
    <h2>Brak drukarek</h2>
    <p>
      Dodaj drukarkę w sieci lokalnej, żeby wysyłać G-code jednym kliknięciem, śledzić wydruk na kamerze i sterować
      nią z programu: Klipper (Moonraker), OctoPrint, PrusaLink, Bambu Lab, Creality albo Marlin przez USB.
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
      <button class="printer" class:active={dashboard} onclick={() => (selected = FARM)}>
        <span class="dot" style:background="var(--accent, #6aa9ff)"></span>
        <span class="pname">Pulpit</span>
        <span class="pstate">
          wszystkie drukarki{farm?.queue.length ? ` · kolejka: ${farm.queue.length}` : ""}
        </span>
      </button>
      {#each printers as p (p.id)}
        {@const s = statuses[p.id]}
        <button class="printer" class:active={p.id === current?.id} onclick={() => (selected = p.id)}>
          <span class="dot" style:background={failures[p.id] ? "var(--muted)" : s ? PRINTER_STATES[s.state].color : "var(--line)"}></span>
          <span class="pname">{p.name}</span>
          <span class="pstate">
            {failures[p.id] ? "offline" : s ? PRINTER_STATES[s.state].label : "…"}
            {#if s?.state === "printing" && s.progress != null}· {Math.round(s.progress * 100)}%{/if}
            {#if s?.nozzle}· {s.nozzle.actual.toFixed(0)}/{s.bed?.actual.toFixed(0) ?? "—"} °C{/if}
          </span>
        </button>
      {/each}
    </aside>

    {#if dashboard}
      <FarmPanel {printers} {farm} {presetNames} onopen={(id) => (selected = id)} />
    {:else if current && caps}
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
          {#if caps.emergency_stop}
            <button class="estop" onclick={emergencyStop} title="Natychmiastowe zatrzymanie (M112) – potem restart firmware">
              ⏻ STOP
            </button>
          {/if}
          {#if onlimits && current.kind === "moonraker"}
            <button class="small" onclick={() => onlimits(current)} title="Odczytaj z Klippera przyspieszenia i prędkości do szacowania czasu">
              Pobierz limity
            </button>
          {/if}
          <button class="small" onclick={() => onedit(current)}>Edytuj</button>
          <button class="small danger" onclick={remove}>Usuń</button>
        </div>

        <div class="top" class:with-cam={!!camera}>
          <div class="card status">
            {#if failure}
              <div class="offline">
                <b>Brak połączenia</b>
                <span>{failure}</span>
              </div>
            {:else if !status}
              <span class="muted">Łączenie…</span>
            {:else}
              <div class="state-row">
                <span class="badge" style:background={PRINTER_STATES[status.state].color}>{PRINTER_STATES[status.state].label}</span>
                {#if status.file}<span class="file" title={status.file}>{status.file}</span>{/if}
              </div>
              {#if status.message}<div class="message">{status.message}</div>{/if}
              {#if status.progress != null && (active || status.state === "finished")}
                <div class="big">{(status.progress * 100).toFixed(1)}%</div>
                <div class="progress"><div style:width="{Math.min(100, status.progress * 100)}%"></div></div>
                <div class="facts">
                  {#if status.layer != null}<span>warstwa <b>{status.layer}{status.total_layers ? ` / ${status.total_layers}` : ""}</b></span>{/if}
                  {#if status.elapsed_s != null}<span>upłynęło <b>{formatTime(status.elapsed_s)}</b></span>{/if}
                  {#if status.remaining_s != null && active}<span>pozostało <b>{formatTime(status.remaining_s)}</b></span>{/if}
                  {#if status.remaining_s != null && active}
                    <span>koniec ok. <b>{new Date(Date.now() + status.remaining_s * 1000).toLocaleTimeString("pl-PL", { hour: "2-digit", minute: "2-digit" })}</b></span>
                  {/if}
                </div>
              {:else if status.state === "idle"}
                <div class="muted">Drukarka czeka na zadanie. Potnij płytę i użyj „Wyślij do drukarki…” albo uruchom plik z zakładki poniżej.</div>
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
                {#if status.state === "error" && caps.emergency_stop}
                  <button class="primary" onclick={() => command("firmware_restart")} disabled={busy}>↻ Restart firmware</button>
                {/if}
              </div>
            {/if}
            {#if actionError}<div class="message err">{actionError}</div>{/if}
          </div>

          {#if camera}
            <div class="card cam">
              {#if cams.length > 1 && !current.camera_url}
                <select bind:value={camIndex}>
                  {#each cams as c, i (i)}<option value={i}>{c.name}</option>{/each}
                </select>
              {/if}
              <CameraView {camera} />
            </div>
          {/if}
        </div>

        {#if camError}<p class="muted cam-note">Kamera: {camError}</p>{/if}

        {#if caps.filaments && (slots?.length || slotsError)}
          <div class="card slots">
            <div class="slots-head">
              <h4>Filamenty w drukarce</h4>
              {#if onuseall && loaded.length > 1}
                <button
                  class="small"
                  disabled={loaded.some((l) => !l.preset)}
                  title={loaded.some((l) => !l.preset)
                    ? "Nie dla każdego slotu jest pasujący preset filamentu"
                    : "Ustaw w slicerze filamenty 1…" + loaded.length + " według slotów (z kolorami) – do druku wielokolorowego"}
                  onclick={() => onuseall(loaded.map((l) => ({ preset: l.preset!, slot: l.slot })))}
                >
                  Użyj wszystkich ({loaded.length})
                </button>
              {/if}
            </div>
            {#if slotsError}<div class="message err">{slotsError}</div>{/if}
            {#each slots ?? [] as s (s.unit + s.slot)}
              {@const match = s.material ? matchFilament(s, filamentPresets) : null}
              <div class="slot" class:active-slot={s.active}>
                <span class="swatch" style:background={s.color ?? "transparent"} class:empty={!s.material}></span>
                <span class="slot-id">{s.unit}{s.unit === "Spoolman" ? ` #${s.slot}` : s.unit === "zewnętrzna" ? "" : ` · ${s.slot}`}</span>
                <span class="slot-mat">{s.material ?? "pusty"}</span>
                <span class="slot-name" title={s.name ?? ""}>{s.name ?? ""}</span>
                <span class="slot-rem">
                  {#if s.remaining_g != null}{s.remaining_g.toFixed(0)} g{:else if s.remaining != null}{Math.round(s.remaining * 100)}%{/if}
                </span>
                {#if s.active}<span class="badge-small">w użyciu</span>{/if}
                {#if s.material}
                  <button
                    class="small"
                    disabled={!match}
                    title={match ? `Ustaw filament w slicerze: ${presetNames[match] ?? match}` : "Brak pasującego presetu filamentu dla wybranej drukarki"}
                    onclick={() => match && onusefilament(match, s)}
                  >
                    Użyj
                  </button>
                {/if}
              </div>
            {/each}
          </div>
        {/if}

        {#if status && !failure}
          <DeviceControls {status} {caps} {send} />
        {/if}

        {#if caps.console || caps.files}
          <DeviceTabs printer={current} {active} {local} {send} onstarted={() => poll(current.id)} />
        {:else}
          <p class="muted">PrusaLink nie udostępnia konsoli G-code ani listy plików – sterowanie z ekranu drukarki.</p>
        {/if}
      </section>
    {/if}
  </div>
{/if}

<style>
  .slots-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
  }
  .slots-head h4 {
    margin: 0;
  }
  .empty {
    margin: auto;
    max-width: 460px;
    text-align: center;
    color: var(--muted);
  }
  .empty h2 {
    color: var(--text);
  }
  .device {
    display: grid;
    grid-template-columns: 260px minmax(0, 1fr);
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
    padding: 16px 20px 24px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 12px;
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
  .estop {
    padding: 6px 14px;
    border-radius: 6px;
    border: 1px solid #b33a3a;
    background: #5c1f22;
    color: #ffd0d0;
    font-weight: 700;
    cursor: pointer;
    margin-right: 8px;
  }
  .estop:hover {
    background: #7a2529;
  }
  .top {
    display: grid;
    grid-template-columns: 1fr;
    gap: 12px;
  }
  .top.with-cam {
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.1fr);
    align-items: start;
  }
  .card {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 12px 14px;
  }
  .status {
    display: flex;
    flex-direction: column;
    gap: 8px;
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
    font-size: 12.5px;
    color: var(--warn);
  }
  .message.err {
    color: var(--danger);
  }
  .big {
    font-size: 30px;
    font-weight: 700;
    font-family: var(--mono);
  }
  .progress {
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
  .facts {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 18px;
    font-size: 12.5px;
    color: var(--muted);
  }
  .facts b {
    color: var(--text);
    font-weight: 600;
  }
  .controls {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  .controls:empty {
    display: none;
  }
  .cam {
    padding: 6px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .cam select {
    align-self: flex-start;
  }
  .slots h4 {
    margin: 0 0 6px;
    font-size: 13px;
  }
  .slot {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 3px 0;
    font-size: 12.5px;
  }
  .slot.active-slot .slot-id {
    font-weight: 600;
  }
  .swatch {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    border: 1px solid var(--line);
    flex: none;
  }
  .swatch.empty {
    border-style: dashed;
  }
  .slot-id {
    width: 90px;
  }
  .slot-mat {
    width: 60px;
  }
  .slot-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--muted);
  }
  .slot-rem {
    width: 50px;
    text-align: right;
    color: var(--muted);
  }
  .badge-small {
    font-size: 11px;
    padding: 1px 6px;
    border-radius: 8px;
    background: #f0a04b;
    color: #111;
  }
</style>
