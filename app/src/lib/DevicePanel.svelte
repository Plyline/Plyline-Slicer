<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Zakładka „Urządzenie”: drukarki w sieci, status na żywo, kamera, sterowanie, konsola, pliki, historia, makra. -->
<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import CameraView from "./CameraView.svelte";
  import DeviceControls from "./DeviceControls.svelte";
  import DeviceTabs from "./DeviceTabs.svelte";
  import FarmPanel from "./FarmPanel.svelte";
  import Icon from "./Icon.svelte";
  import { listen } from "@tauri-apps/api/event";
  import { i18n, t } from "./i18n.svelte";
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
      return { name: t("camera"), stream_url: current.camera_url, snapshot_url: null, flip_h: false, flip_v: false, rotation: 0 };
    }
    return cams[camIndex] ?? null;
  });

  /** Klasa kropki stanu: drukuje (pulsuje), gotowa, pauza, błąd, brak połączenia. */
  function dotKind(s: PrinterStatus | undefined, offline: boolean): string {
    if (offline || !s) return "off";
    if (s.state === "printing" || s.state === "busy") return "live";
    if (s.state === "paused") return "wait";
    if (s.state === "error") return "err";
    return "idle";
  }

  /** Pierścień postępu zadania. */
  const RING_R = 50;
  const RING_C = 2 * Math.PI * RING_R;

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
    if (cmd === "cancel" && !(await ask(t("Cancel the print on “{name}”?", { name: current.name }), { title: t("Cancel print"), kind: "warning" })))
      return;
    if (cmd === "firmware_restart" && !(await ask(current.kind === "duet" ? t("Restart the printer firmware (M999)?") : t("Restart the Klipper firmware?"), { title: t("Firmware restart") }))) return;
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
    if (!(await ask(t("Remove printer “{name}”?", { name: current.name }), { title: t("Remove printer"), kind: "warning" }))) return;
    await api.removePrinter(current.id);
    onremoved();
  }
</script>

{#if printers.length === 0}
  <div class="empty rise">
    <div class="empty-icon"><Icon name="printer" size={30} stroke={1.5} /></div>
    <h2>{t("No printers")}</h2>
    <p>
      {t("Add a printer on your local network to send G-code with one click, watch the print on camera and control it from the program: Klipper (Moonraker), OctoPrint, PrusaLink, Bambu Lab, Creality, Duet (RepRapFirmware), Repetier-Server or Marlin over USB.")}
    </p>
    <button class="primary" onclick={onadd}>{t("Add printer…")}</button>
  </div>
{:else}
  <div class="device">
    <aside>
      <div class="list-head">
        <h3>{t("Printers")}</h3>
        <button class="small add" onclick={onadd}><Icon name="plus" size={14} stroke={2} /> {t("Add")}</button>
      </div>
      <button class="printer farm-item" class:active={dashboard} onclick={() => (selected = FARM)}>
        <span class="farm-icon"><Icon name="arrange" size={14} /></span>
        <span class="pname">{t("Dashboard")}</span>
        <span class="pstate">
          {t("all printers")}{farm?.queue.length ? ` · ${t("queue: {n}", { n: farm.queue.length })}` : ""}
        </span>
      </button>
      {#each printers as p, i (p.id)}
        {@const s = statuses[p.id]}
        <button
          class="printer rise"
          class:active={p.id === current?.id}
          style:animation-delay="{40 + i * 40}ms"
          onclick={() => (selected = p.id)}
        >
          <span class="dot {dotKind(s, !!failures[p.id])}"></span>
          <span class="pname">{p.name}</span>
          <span class="pstate">
            {failures[p.id] ? t("offline") : s ? PRINTER_STATES[s.state].label : "…"}
            {#if s?.state === "printing" && s.progress != null}· {Math.round(s.progress * 100)}%{/if}
            {#if s?.nozzle}· {s.nozzle.actual.toFixed(0)}/{s.bed?.actual.toFixed(0) ?? "—"} °C{/if}
          </span>
          {#if !failures[p.id] && (s?.state === "printing" || s?.state === "paused") && s.progress != null}
            <span class="mini-bar"><span style:width="{Math.min(100, s.progress * 100)}%"></span></span>
          {/if}
        </button>
      {/each}
    </aside>

    {#if dashboard}
      <FarmPanel {printers} {farm} {presetNames} onopen={(id) => (selected = id)} />
    {:else if current && caps}
      <section class="detail">
        <div class="title rise">
          <div class="title-icon"><Icon name="printer" size={20} stroke={1.6} /></div>
          <div class="title-text">
            <h2>{current.name}</h2>
            <div class="sub">
              {PRINTER_KINDS[current.kind].label} · {current.host}
              {#if current.preset}· {t("preset:")} {presetNames[current.preset] ?? current.preset}{/if}
            </div>
          </div>
          <div class="spacer"></div>
          {#if caps.emergency_stop}
            <button class="estop" onclick={emergencyStop} title={t("Immediate stop (M112) – firmware restart needed afterwards")}>
              <Icon name="zap" size={15} stroke={2} /> STOP
            </button>
          {/if}
          {#if onlimits && current.kind === "moonraker"}
            <button class="small" onclick={() => onlimits(current)} title={t("Read accelerations and speeds from Klipper for time estimation")}>
              {t("Fetch limits")}
            </button>
          {/if}
          <button class="small" onclick={() => onedit(current)}><Icon name="edit" size={13} /> {t("Edit")}</button>
          <button class="small danger" onclick={remove}><Icon name="trash" size={13} /> {t("Remove")}</button>
        </div>

        <div class="top" class:with-cam={!!camera}>
          <div class="card status rise" style:animation-delay="40ms">
            {#if failure}
              <div class="offline">
                <span class="offline-icon"><Icon name="warning" size={18} /></span>
                <div title={failure}>
                  <b>{t("No connection to the printer")}</b>
                  <span>{t("Check that the printer is on and connected to the same network.")}</span>
                </div>
              </div>
            {:else if !status}
              <span class="muted connecting"><span class="dot off"></span>{t("Connecting…")}</span>
            {:else}
              <div class="state-row">
                <span class="badge" style:--c={PRINTER_STATES[status.state].color}>
                  <span class="dot {dotKind(status, false)}"></span>{PRINTER_STATES[status.state].label}
                </span>
              </div>
              {#if status.message}<div class="message">{status.message}</div>{/if}
              {#if status.progress != null && (active || status.state === "finished")}
                {@const pct = Math.min(100, Math.max(0, status.progress * 100))}
                <div class="job">
                  <div class="ring">
                    <svg viewBox="0 0 120 120" aria-hidden="true">
                      <circle class="ring-bg" cx="60" cy="60" r={RING_R} />
                      <circle
                        class="ring-fg"
                        cx="60"
                        cy="60"
                        r={RING_R}
                        stroke-dasharray={RING_C}
                        style:--c="{RING_C}"
                        style:stroke-dashoffset={RING_C * (1 - pct / 100)}
                      />
                    </svg>
                    <div class="ring-label">
                      <span class="big">{(status.progress * 100).toFixed(1)}<small>%</small></span>
                    </div>
                  </div>
                  <div class="job-info">
                    {#if status.file}<div class="file" title={status.file}><Icon name="file" size={14} /> <span>{status.file}</span></div>{/if}
                    <div class="facts">
                      {#if status.layer != null}<span><i>{t("layer")}</i> <b>{status.layer}{status.total_layers ? ` / ${status.total_layers}` : ""}</b></span>{/if}
                      {#if status.elapsed_s != null}<span><i>{t("elapsed")}</i> <b>{formatTime(status.elapsed_s)}</b></span>{/if}
                      {#if status.remaining_s != null && active}<span><i>{t("remaining")}</i> <b>{formatTime(status.remaining_s)}</b></span>{/if}
                      {#if status.remaining_s != null && active}
                        <span><i>{t("ends approx.")}</i> <b>{new Date(Date.now() + status.remaining_s * 1000).toLocaleTimeString(i18n.code, { hour: "2-digit", minute: "2-digit" })}</b></span>
                      {/if}
                    </div>
                  </div>
                </div>
              {:else}
                {#if status.file}<div class="file" title={status.file}><Icon name="file" size={14} /> <span>{status.file}</span></div>{/if}
                {#if status.state === "idle"}
                  <div class="muted">{t("The printer is waiting for a job. Slice the plate and use “Send to printer…” or start a file from the tab below.")}</div>
                {/if}
              {/if}
              <div class="controls">
                {#if status.state === "printing"}
                  <button class="ghost" onclick={() => command("pause")} disabled={busy}><Icon name="pause" size={15} stroke={2} /> {t("Pause")}</button>
                {/if}
                {#if status.state === "paused"}
                  <button class="primary" onclick={() => command("resume")} disabled={busy}><Icon name="play" size={15} stroke={2} /> {t("Resume")}</button>
                {/if}
                {#if active}
                  <button class="danger" onclick={() => command("cancel")} disabled={busy}><Icon name="stop" size={15} stroke={2} /> {t("Cancel print")}</button>
                {/if}
                {#if status.state === "error" && caps.emergency_stop}
                  <button class="primary" onclick={() => command("firmware_restart")} disabled={busy}><Icon name="refresh" size={15} stroke={2} /> {t("Firmware restart")}</button>
                {/if}
              </div>
            {/if}
            {#if actionError}<div class="message err">{actionError}</div>{/if}
          </div>

          {#if camera}
            <div class="card cam rise" style:animation-delay="90ms">
              <CameraView {camera} />
              {#if cams.length > 1 && !current.camera_url}
                <select bind:value={camIndex}>
                  {#each cams as c, i (i)}<option value={i}>{c.name}</option>{/each}
                </select>
              {/if}
            </div>
          {/if}
        </div>

        {#if camError && !failure}<p class="muted cam-note"><Icon name="camera" size={13} /> {t("Camera:")} {camError}</p>{/if}

        {#if caps.filaments && !failure && (slots?.length || slotsError)}
          <div class="card slots rise" style:animation-delay="120ms">
            <div class="slots-head">
              <h4><Icon name="spool" size={13} /> {t("Filaments in the printer")}</h4>
              {#if onuseall && loaded.length > 1}
                <button
                  class="small"
                  disabled={loaded.some((l) => !l.preset)}
                  title={loaded.some((l) => !l.preset)
                    ? t("Not every slot has a matching filament preset")
                    : t("Set filaments 1…{n} in the slicer from the slots (with colors) – for multicolor printing", { n: loaded.length })}
                  onclick={() => onuseall(loaded.map((l) => ({ preset: l.preset!, slot: l.slot })))}
                >
                  {t("Use all ({n})", { n: loaded.length })}
                </button>
              {/if}
            </div>
            {#if slotsError}<div class="message err">{slotsError}</div>{/if}
            <div class="slot-list">
              {#each slots ?? [] as s (s.unit + s.slot)}
                {@const match = s.material ? matchFilament(s, filamentPresets) : null}
                <div class="slot" class:active-slot={s.active}>
                  <span class="swatch" style:background={s.color ?? "transparent"} class:empty={!s.material}></span>
                  <span class="slot-id">{s.unit === "external" ? t("External spool") : s.unit}{s.unit === "Spoolman" ? ` #${s.slot}` : s.unit === "external" ? "" : ` · ${s.slot}`}</span>
                  <span class="slot-mat">{s.material ?? t("empty")}</span>
                  <span class="slot-name" title={s.name ?? ""}>{s.name ?? ""}</span>
                  <span class="slot-rem">
                    {#if s.remaining_g != null}{s.remaining_g.toFixed(0)} g{:else if s.remaining != null}{Math.round(s.remaining * 100)}%{/if}
                  </span>
                  {#if s.active}<span class="badge-small">{t("in use")}</span>{/if}
                  {#if s.material}
                    <button
                      class="small"
                      disabled={!match}
                      title={match ? t("Set the filament in the slicer: {name}", { name: presetNames[match] ?? match }) : t("No matching filament preset for the selected printer")}
                      onclick={() => match && onusefilament(match, s)}
                    >
                      {t("Use")}
                    </button>
                  {/if}
                </div>
              {/each}
            </div>
          </div>
        {/if}

        {#if status && !failure}
          <DeviceControls {status} {caps} {send} />
        {/if}

        {#if caps.console || caps.files}
          <DeviceTabs printer={current} {active} {local} {send} onstarted={() => poll(current.id)} />
        {:else}
          <p class="muted note"><Icon name="info" size={14} /> {t("PrusaLink provides no G-code console or file list – control the printer from its screen.")}</p>
        {/if}
      </section>
    {/if}
  </div>
{/if}

<style>
  /* ── Pusty stan ── */
  .empty {
    margin: auto;
    max-width: 460px;
    text-align: center;
    color: var(--muted);
    line-height: 1.55;
  }
  .empty-icon {
    display: grid;
    place-items: center;
    width: 64px;
    height: 64px;
    margin: 0 auto 6px;
    border-radius: 18px;
    background: var(--card);
    border: 1px solid var(--card-line);
    color: var(--accent);
  }
  .empty h2 {
    color: var(--text);
    font-family: var(--display);
    font-weight: 600;
    letter-spacing: -0.01em;
  }

  .device {
    display: grid;
    grid-template-columns: 264px minmax(0, 1fr);
    height: 100%;
    min-height: 0;
  }

  /* ── Lista drukarek ── */
  aside {
    border-right: 1px solid var(--line);
    background: var(--panel);
    padding: 14px 12px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .list-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: 0 2px 4px;
  }
  h3,
  h4 {
    margin: 0;
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--muted);
  }
  h4 {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .add {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .printer {
    position: relative;
    display: grid;
    grid-template-columns: 18px 1fr;
    grid-template-rows: auto auto;
    column-gap: 8px;
    row-gap: 2px;
    align-items: center;
    width: 100%;
    padding: 10px 12px;
    text-align: left;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 12px;
    cursor: pointer;
    overflow: hidden;
    transition:
      background-color 0.18s ease,
      border-color 0.18s ease,
      transform 0.18s var(--ease-out),
      box-shadow 0.25s ease;
  }
  .printer:hover {
    background: var(--hover);
    border-color: #2c313b;
    transform: translateY(-1px);
    box-shadow: 0 8px 20px -14px rgba(0, 0, 0, 0.8);
  }
  .printer.active {
    background: #1a1812;
    border-color: #3a3120;
  }
  .printer.active .pname {
    color: var(--accent-hi);
  }
  .farm-item {
    margin-bottom: 4px;
  }
  .farm-icon {
    grid-row: 1 / 3;
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    color: var(--accent);
  }
  .printer > .dot {
    grid-row: 1 / 3;
    justify-self: center;
  }
  .dot {
    display: inline-block;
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
  .dot.off {
    background: #5b6270;
  }
  .pname {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    transition: color 0.18s ease;
  }
  .pstate {
    grid-column: 2;
    font-size: 12px;
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mini-bar {
    grid-column: 1 / 3;
    height: 3px;
    margin-top: 7px;
    border-radius: 2px;
    background: #232831;
    overflow: hidden;
  }
  .mini-bar span {
    display: block;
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
    to {
      transform: scaleX(1);
    }
  }

  /* ── Szczegóły ── */
  .detail {
    padding: 18px 22px 28px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .title {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .title-icon {
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 11px;
    background: var(--card);
    border: 1px solid var(--card-line);
    color: var(--accent);
    flex: none;
  }
  .title-text {
    min-width: 0;
  }
  .title h2 {
    margin: 0;
    font-family: var(--display);
    font-size: 20px;
    font-weight: 600;
    letter-spacing: -0.01em;
  }
  .title .small {
    display: inline-flex;
    align-items: center;
    gap: 5px;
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
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 7px 14px;
    border-radius: 9px;
    border: 1px solid #7a2c2c;
    background: #3a1517;
    color: #ffc9c9;
    font-weight: 700;
    letter-spacing: 0.06em;
    cursor: pointer;
    margin-right: 6px;
    transition:
      background-color 0.16s ease,
      box-shadow 0.25s ease,
      transform 0.12s ease;
  }
  .estop:hover {
    background: #571d20;
    box-shadow:
      0 0 0 4px rgba(239, 107, 107, 0.16),
      0 8px 22px -8px rgba(239, 107, 107, 0.6);
  }
  .top {
    display: grid;
    grid-template-columns: 1fr;
    gap: 14px;
  }
  .top.with-cam {
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.1fr);
    align-items: start;
  }
  .card {
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: var(--radius);
    padding: 14px 16px;
  }

  /* ── Stan i zadanie ── */
  .status {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .connecting {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .offline {
    display: flex;
    gap: 10px;
    color: var(--muted);
    font-size: 13px;
  }
  .offline > div {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
    word-break: break-word;
  }
  .offline-icon {
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border-radius: 9px;
    background: #2a1a1c;
    color: var(--danger);
    flex: none;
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
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 4px 11px 4px 9px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
    color: var(--c);
    background: color-mix(in srgb, var(--c) 13%, transparent);
    border: 1px solid color-mix(in srgb, var(--c) 28%, transparent);
  }
  .badge .dot {
    width: 7px;
    height: 7px;
    background: var(--c);
  }
  .badge .dot.live {
    animation: badge-pulse 1.8s ease-out infinite;
  }
  @keyframes badge-pulse {
    0% {
      box-shadow: 0 0 0 0 color-mix(in srgb, var(--c) 55%, transparent);
    }
    100% {
      box-shadow: 0 0 0 6px transparent;
    }
  }
  .file {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-family: var(--mono);
    font-size: 12.5px;
    color: var(--text);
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
  .message {
    font-size: 12.5px;
    color: var(--warn);
  }
  .message.err {
    color: var(--danger);
  }
  .job {
    display: flex;
    align-items: center;
    gap: 18px;
  }
  .ring {
    position: relative;
    width: 128px;
    height: 128px;
    flex: none;
  }
  .ring svg {
    width: 100%;
    height: 100%;
    transform: rotate(-90deg);
  }
  .ring circle {
    fill: none;
    stroke-width: 9;
  }
  .ring-bg {
    stroke: #232831;
  }
  .ring-fg {
    stroke: var(--accent);
    stroke-linecap: round;
    filter: drop-shadow(0 0 6px rgba(245, 165, 36, 0.35));
    animation: ring-in 1.1s var(--ease-out) both;
    transition: stroke-dashoffset 0.6s var(--ease-out);
  }
  @keyframes ring-in {
    from {
      stroke-dashoffset: var(--c);
    }
  }
  .ring-label {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
  }
  .big {
    font-family: var(--display);
    font-size: 28px;
    font-weight: 600;
    letter-spacing: -0.02em;
    font-variant-numeric: tabular-nums;
  }
  .big small {
    font-size: 15px;
    color: var(--muted);
    margin-left: 1px;
  }
  .job-info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .facts {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(110px, 1fr));
    gap: 8px 14px;
    font-size: 12.5px;
  }
  .facts span {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  .facts i {
    font-style: normal;
    font-size: 11px;
    color: var(--muted);
  }
  .facts b {
    color: var(--text);
    font-weight: 600;
    font-family: var(--display);
    font-size: 15px;
    font-variant-numeric: tabular-nums;
  }
  .controls {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  .controls:empty {
    display: none;
  }
  .controls button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  /* ── Kamera ── */
  .cam {
    position: relative;
    padding: 6px;
    border-radius: 18px;
  }
  .cam select {
    position: absolute;
    right: 16px;
    bottom: 16px;
    max-width: 50%;
    background: rgba(22, 25, 32, 0.86);
    border-color: #262b34;
    backdrop-filter: blur(10px);
  }
  .cam-note,
  .note {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0;
  }

  /* ── Szpule ── */
  .slots {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .slots-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
  }
  .slot-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .slot {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 8px;
    border-radius: 9px;
    border: 1px solid transparent;
    font-size: 12.5px;
    transition: background-color 0.16s ease;
  }
  .slot:hover {
    background: var(--hover);
  }
  .slot.active-slot {
    background: #1a1812;
    border-color: #3a3120;
  }
  .slot.active-slot .slot-id {
    font-weight: 600;
  }
  .swatch {
    width: 16px;
    height: 16px;
    border-radius: 50%;
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: inset 0 0 0 2px rgba(0, 0, 0, 0.18);
    flex: none;
  }
  .swatch.empty {
    border: 1px dashed #4a515e;
    box-shadow: none;
  }
  .slot-id {
    width: 90px;
  }
  .slot-mat {
    width: 60px;
    font-weight: 500;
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
    font-family: var(--mono);
    font-size: 12px;
  }
  .badge-small {
    font-size: 11px;
    font-weight: 600;
    padding: 2px 8px;
    border-radius: 999px;
    background: var(--accent-bg);
    color: var(--accent);
    border: 1px solid #3a3120;
  }
</style>
