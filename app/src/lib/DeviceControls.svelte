<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Sterowanie drukarką: temperatury (z presetami), czujniki, ruch osi, ekstruder, wentylator, prędkość, przepływ. -->
<script lang="ts">
  import Icon from "./Icon.svelte";
  import { t } from "./i18n.svelte";
  import type { Capabilities, PrinterStatus } from "./api";

  interface Props {
    status: PrinterStatus;
    caps: Capabilities;
    /** Wysyła G-code; `note` trafia do dziennika konsoli. */
    send: (script: string, note?: string) => Promise<boolean>;
  }
  let { status, caps, send }: Props = $props();

  const PRESETS = [
    { name: "PLA", nozzle: 215, bed: 60 },
    { name: "PETG", nozzle: 240, bed: 80 },
    { name: "ABS/ASA", nozzle: 255, bed: 100 },
    { name: "TPU", nozzle: 225, bed: 50 },
  ];
  const STEPS = [0.1, 1, 10, 50];

  let nozzleTarget = $state("");
  let bedTarget = $state("");
  let step = $state(10);
  let extrudeLen = $state(10);
  // Suwaki: wartość lokalna podczas przeciągania, potem z drukarki.
  let fanDrag = $state<number | null>(null);
  let speedDrag = $state<number | null>(null);
  let flowDrag = $state<number | null>(null);

  const printing = $derived(status.state === "printing");
  const busyMotion = $derived(status.state === "printing" || status.state === "paused");
  const homed = $derived(status.homed ?? "");
  const fan = $derived(fanDrag ?? Math.round((status.fan ?? 0) * 100));
  const speed = $derived(speedDrag ?? Math.round((status.speed_factor ?? 1) * 100));
  const flow = $derived(flowDrag ?? Math.round((status.flow_factor ?? 1) * 100));

  function setTemp(which: "nozzle" | "bed") {
    const v = Number(which === "nozzle" ? nozzleTarget : bedTarget);
    if (!Number.isFinite(v) || v < 0 || v > 400) return;
    send(`${which === "nozzle" ? "M104" : "M140"} S${Math.round(v)}`);
    if (which === "nozzle") nozzleTarget = "";
    else bedTarget = "";
  }

  function jog(axis: "X" | "Y" | "Z", dir: 1 | -1) {
    const feed = axis === "Z" ? 600 : 6000;
    send(`G91\nG1 ${axis}${(dir * step).toFixed(2)} F${feed}\nG90`, `${axis} ${dir > 0 ? "+" : "−"}${step} mm`);
  }

  function extrude(dir: 1 | -1) {
    send(`M83\nG1 E${dir * extrudeLen} F${dir > 0 ? 300 : 1800}`, dir > 0 ? t("extrusion {len} mm", { len: extrudeLen }) : t("retraction {len} mm", { len: extrudeLen }));
  }

  async function applyFan() {
    if (fanDrag == null) return;
    const v = fanDrag;
    await send(v <= 0 ? "M107" : `M106 S${Math.round((v / 100) * 255)}`, t("fan {pct}%", { pct: v }));
    fanDrag = null;
  }
  async function applySpeed() {
    if (speedDrag == null) return;
    await send(`M220 S${speedDrag}`, t("speed {pct}%", { pct: speedDrag }));
    speedDrag = null;
  }
  async function applyFlow() {
    if (flowDrag == null) return;
    await send(`M221 S${flowDrag}`, t("flow {pct}%", { pct: flowDrag }));
    flowDrag = null;
  }

  /** Wypełnienie paska temperatury: do celu (grzanie) albo względem 300 °C (bez celu). */
  const heat = (v: { actual: number; target: number } | null | undefined) =>
    !v ? 0 : Math.min(100, Math.max(0, (v.actual / (v.target > 0 ? v.target : 300)) * 100));
  const fill = (v: number, min: number, max: number) => `${((v - min) / (max - min)) * 100}%`;

  const fmt = (v: number | undefined | null, d = 1) => (v == null ? "—" : v.toFixed(d));
</script>

<div class="grid">
  <section class="card temps rise" style:animation-delay="60ms">
    <h4><Icon name="temp" size={13} /> {t("Temperatures")}</h4>
    <div class="tiles">
      {#each [["nozzle", t("Nozzle"), status.nozzle], ["bed", t("Bed"), status.bed]] as const as [key, label, temp] (key)}
        {@const reached = !!temp && temp.target > 0 && Math.abs(temp.actual - temp.target) < 3}
        {@const heating = !!temp && temp.target > 0 && !reached}
        <div class="tile" class:heating class:reached>
          <span class="label">{label}</span>
          <span class="value"><b>{fmt(temp?.actual)}</b><span class="target"> / {fmt(temp?.target, 0)} °C</span></span>
          <span class="bar"><span style:width="{heat(temp)}%"></span></span>
          {#if caps.console}
            <form onsubmit={(e) => { e.preventDefault(); setTemp(key); }}>
              {#if key === "nozzle"}
                <input type="text" inputmode="numeric" placeholder="°C" bind:value={nozzleTarget} />
              {:else}
                <input type="text" inputmode="numeric" placeholder="°C" bind:value={bedTarget} />
              {/if}
              <button class="small" type="submit">{t("Set")}</button>
            </form>
          {/if}
        </div>
      {/each}
    </div>
    {#if caps.console}
      <div class="presets">
        {#each PRESETS as p (p.name)}
          <button class="chip" title={t("Nozzle {nozzle} °C, bed {bed} °C", { nozzle: p.nozzle, bed: p.bed })} onclick={() => send(`M104 S${p.nozzle}\nM140 S${p.bed}`, t("preheat {name}", { name: p.name }))}>
            {p.name}
          </button>
        {/each}
        <button class="chip off" onclick={() => send("M104 S0\nM140 S0", t("heating off"))}>{t("Turn off")}</button>
      </div>
    {/if}
    {#if status.sensors.length}
      <div class="sensors">
        {#each status.sensors as s (s.name)}
          <span title={s.name}><i>{s.name}</i> {s.actual.toFixed(1)}{s.target ? ` / ${s.target.toFixed(0)}` : ""} °C</span>
        {/each}
      </div>
    {/if}
  </section>

  {#if caps.motion}
    <section class="card motion rise" style:animation-delay="100ms">
      <h4>
        <Icon name="move" size={13} /> {t("Motion")}
        <span class="pos">
          {#if status.position}X {fmt(status.position[0], 2)} · Y {fmt(status.position[1], 2)} · Z {fmt(status.position[2], 2)}{/if}
          {#if status.homed != null}<em class:warn={homed.length < 3}>{homed ? t("homed: {axes}", { axes: homed.toUpperCase() }) : t("not homed")}</em>{/if}
        </span>
      </h4>
      <div class="jog">
        <div class="xy">
          <span></span>
          <button class="key" onclick={() => jog("Y", 1)} disabled={busyMotion} title="Y+" aria-label="Y+"><Icon name="up" size={16} stroke={2.2} /><small>Y</small></button>
          <span></span>
          <button class="key" onclick={() => jog("X", -1)} disabled={busyMotion} title="X−" aria-label="X−"><Icon name="left" size={16} stroke={2.2} /><small>X</small></button>
          <button class="key home" onclick={() => send("G28 X Y", t("homing XY"))} disabled={busyMotion} title={t("Home XY")} aria-label={t("Home XY")}><Icon name="home" size={16} /><small>XY</small></button>
          <button class="key" onclick={() => jog("X", 1)} disabled={busyMotion} title="X+" aria-label="X+"><Icon name="right" size={16} stroke={2.2} /><small>X</small></button>
          <span></span>
          <button class="key" onclick={() => jog("Y", -1)} disabled={busyMotion} title="Y−" aria-label="Y−"><Icon name="down" size={16} stroke={2.2} /><small>Y</small></button>
          <span></span>
        </div>
        <div class="z">
          <button class="key" onclick={() => jog("Z", 1)} disabled={busyMotion} title={t("Z+ (bed down / head up)")} aria-label={t("Z+ (bed down / head up)")}><Icon name="up" size={16} stroke={2.2} /><small>Z</small></button>
          <button class="key home" onclick={() => send("G28 Z", t("homing Z"))} disabled={busyMotion} aria-label={t("homing Z")}><Icon name="home" size={16} /><small>Z</small></button>
          <button class="key" onclick={() => jog("Z", -1)} disabled={busyMotion} title="Z−" aria-label="Z−"><Icon name="down" size={16} stroke={2.2} /><small>Z</small></button>
        </div>
        <div class="side">
          <div class="steps">
            <div class="seg" role="group">
              {#each STEPS as s (s)}
                <button class:on={step === s} onclick={() => (step = s)}>{s}</button>
              {/each}
            </div>
            <span>mm</span>
          </div>
          <div class="row">
            <button class="small" onclick={() => send("G28", t("homing"))} disabled={busyMotion}><Icon name="home" size={13} /> {t("Home all")}</button>
            <button class="small" onclick={() => send("M84", t("motors off"))} disabled={busyMotion}>{t("Disable motors")}</button>
          </div>
          <div class="extrude">
            <input type="number" min="1" max="200" bind:value={extrudeLen} />
            <span>mm</span>
            <button class="small" onclick={() => extrude(-1)} disabled={printing} title={t("Requires a heated nozzle")}><Icon name="up" size={13} stroke={2.2} /> {t("Retract")}</button>
            <button class="small" onclick={() => extrude(1)} disabled={printing} title={t("Requires a heated nozzle")}><Icon name="down" size={13} stroke={2.2} /> {t("Extrude")}</button>
          </div>
        </div>
      </div>
    </section>

    <section class="card sliders rise" style:animation-delay="140ms">
      <h4><Icon name="fan" size={13} /> {t("Fan and multipliers")}</h4>
      <label>
        <span><Icon name="fan" size={14} /> {t("Fan")}</span>
        <input type="range" min="0" max="100" value={fan} style:--fill={fill(fan, 0, 100)} oninput={(e) => (fanDrag = +e.currentTarget.value)} onchange={applyFan} />
        <b>{fan}%</b>
      </label>
      <label>
        <span><Icon name="zap" size={14} /> {t("Speed")}</span>
        <input type="range" min="10" max="300" step="5" value={speed} style:--fill={fill(speed, 10, 300)} oninput={(e) => (speedDrag = +e.currentTarget.value)} onchange={applySpeed} />
        <b>{speed}%</b>
      </label>
      <label>
        <span><Icon name="spool" size={14} /> {t("Flow")}</span>
        <input type="range" min="50" max="150" value={flow} style:--fill={fill(flow, 50, 150)} oninput={(e) => (flowDrag = +e.currentTarget.value)} onchange={applyFlow} />
        <b>{flow}%</b>
      </label>
      <div class="resets">
        <button class="small" onclick={() => send("M220 S100\nM221 S100", t("multipliers 100%"))}><Icon name="refresh" size={13} /> {t("Multipliers 100%")}</button>
      </div>
    </section>
  {/if}
</div>

<style>
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(300px, 1fr));
    gap: 14px;
  }
  .card {
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: var(--radius);
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .motion {
    grid-column: span 2;
  }
  h4 {
    margin: 0;
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--muted);
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .pos {
    margin-left: auto;
    text-transform: none;
    letter-spacing: 0;
    font-family: var(--mono);
    font-weight: 400;
    font-size: 12px;
    color: var(--text);
    display: flex;
    gap: 12px;
  }
  .pos em {
    font-style: normal;
    font-family: inherit;
    color: var(--muted);
  }
  .pos em.warn {
    color: var(--warn);
  }

  /* ── Temperatury ── */
  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(140px, 1fr));
    gap: 10px;
  }
  .tile {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 11px 12px;
    border-radius: 12px;
    background: var(--field);
    border: 1px solid var(--card-line);
    --heat: #5b6270;
    transition: border-color 0.25s ease;
  }
  .tile.heating {
    --heat: var(--accent);
    border-color: #3a3120;
  }
  .tile.reached {
    --heat: var(--ok);
  }
  .label {
    color: var(--muted);
    font-size: 12px;
  }
  .value {
    font-family: var(--display);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .value b {
    font-size: 26px;
    font-weight: 600;
    letter-spacing: -0.02em;
  }
  .target {
    font-size: 13px;
    color: var(--muted);
  }
  .bar {
    height: 4px;
    border-radius: 2px;
    background: #232831;
    overflow: hidden;
  }
  .bar span {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--heat);
    transform-origin: left;
    animation: grow 0.9s var(--ease-out) both;
    transition:
      width 0.6s var(--ease-out),
      background-color 0.3s ease;
  }
  @keyframes grow {
    from {
      transform: scaleX(0);
    }
  }
  form {
    display: flex;
    gap: 6px;
    margin-top: 2px;
  }
  form input {
    width: 0;
    flex: 1;
    min-width: 48px;
  }
  .presets,
  .resets,
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .chip {
    padding: 5px 12px;
    border-radius: 999px;
    border: 1px solid var(--card-line);
    background: var(--chip);
    font-size: 12.5px;
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color 0.16s ease,
      border-color 0.16s ease,
      color 0.16s ease,
      transform 0.12s ease;
  }
  .chip:hover {
    background: var(--accent-bg);
    border-color: #3a3120;
    color: var(--accent-hi);
  }
  .chip.off:hover {
    background: #262b35;
    border-color: #313744;
    color: var(--text);
  }
  .small {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }
  .sensors {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    font-size: 12px;
    font-family: var(--mono);
    padding-top: 10px;
    border-top: 1px solid var(--card-line);
  }
  .sensors i {
    font-style: normal;
    color: var(--muted);
    font-family: var(--font, inherit);
  }

  /* ── Ruch ── */
  .jog {
    display: flex;
    gap: 20px;
    align-items: center;
    flex-wrap: wrap;
  }
  .xy {
    display: grid;
    grid-template-columns: repeat(3, 48px);
    grid-template-rows: repeat(3, 44px);
    gap: 5px;
  }
  .z {
    display: grid;
    grid-template-rows: repeat(3, 44px);
    gap: 5px;
    width: 48px;
  }
  .key {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 1px;
    padding: 0;
    border: 1px solid var(--card-line);
    background: var(--chip);
    border-radius: 10px;
    color: #c3c9d3;
    cursor: pointer;
    transition:
      background-color 0.16s ease,
      border-color 0.16s ease,
      color 0.16s ease,
      transform 0.14s var(--ease-spring);
  }
  .key small {
    font-size: 10px;
    font-weight: 600;
    line-height: 1;
    color: var(--muted);
  }
  .key:hover:not(:disabled) {
    background: #262b35;
    border-color: #3a414e;
    color: var(--text);
    transform: translateY(-1px);
  }
  .key:active:not(:disabled) {
    transform: scale(0.92);
    background: var(--accent-bg);
    border-color: var(--accent);
    color: var(--accent);
  }
  .key.home {
    color: var(--accent);
    background: var(--accent-bg);
    border-color: #3a3120;
  }
  .key.home small {
    color: var(--accent);
  }
  .side {
    display: flex;
    flex-direction: column;
    gap: 10px;
    align-items: flex-start;
  }
  .steps {
    display: flex;
    gap: 8px;
    align-items: center;
    font-size: 12px;
    color: var(--muted);
  }
  .seg {
    display: inline-flex;
    padding: 3px;
    gap: 2px;
    border-radius: 10px;
    background: var(--field);
    border: 1px solid var(--card-line);
  }
  .seg button {
    min-width: 40px;
    padding: 4px 10px;
    border: none;
    border-radius: 7px;
    background: none;
    color: var(--muted);
    font-size: 12.5px;
    font-family: var(--mono);
    cursor: pointer;
    transition:
      background-color 0.2s var(--ease-out),
      color 0.16s ease;
  }
  .seg button:hover {
    color: var(--text);
  }
  .seg button.on {
    background: var(--accent-bg);
    color: var(--accent);
    box-shadow: inset 0 0 0 1px #3a3120;
  }
  .extrude {
    display: flex;
    gap: 6px;
    align-items: center;
    font-size: 12px;
    color: var(--muted);
  }
  .extrude input {
    width: 64px;
  }

  /* ── Suwaki ── */
  .sliders label {
    display: grid;
    grid-template-columns: 96px 1fr 48px;
    align-items: center;
    gap: 10px;
    font-size: 12.5px;
  }
  .sliders label span {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--muted);
  }
  .sliders input[type="range"] {
    appearance: none;
    -webkit-appearance: none;
    height: 18px;
    margin: 0;
    background: transparent;
    cursor: pointer;
  }
  .sliders input[type="range"]::-webkit-slider-runnable-track {
    height: 5px;
    border-radius: 3px;
    background: linear-gradient(to right, var(--accent) var(--fill, 0%), #262b34 var(--fill, 0%));
  }
  .sliders input[type="range"]::-webkit-slider-thumb {
    -webkit-appearance: none;
    width: 15px;
    height: 15px;
    margin-top: -5px;
    border-radius: 50%;
    background: var(--accent-hi);
    border: 3px solid var(--card);
    box-shadow: 0 0 0 1px var(--accent);
    transition:
      transform 0.15s var(--ease-spring),
      box-shadow 0.2s ease;
  }
  .sliders input[type="range"]:hover::-webkit-slider-thumb {
    transform: scale(1.15);
    box-shadow:
      0 0 0 1px var(--accent),
      0 0 0 5px rgba(245, 165, 36, 0.16);
  }
  .sliders input[type="range"]:active::-webkit-slider-thumb {
    transform: scale(1.25);
  }
  .sliders b {
    font-family: var(--display);
    font-weight: 600;
    font-size: 14px;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
</style>
