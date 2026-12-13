<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Sterowanie drukarką: temperatury (z presetami), czujniki, ruch osi, ekstruder, wentylator, prędkość, przepływ. -->
<script lang="ts">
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
    send(`M83\nG1 E${dir * extrudeLen} F${dir > 0 ? 300 : 1800}`, dir > 0 ? `ekstruzja ${extrudeLen} mm` : `retrakcja ${extrudeLen} mm`);
  }

  async function applyFan() {
    if (fanDrag == null) return;
    const v = fanDrag;
    await send(v <= 0 ? "M107" : `M106 S${Math.round((v / 100) * 255)}`, `wentylator ${v}%`);
    fanDrag = null;
  }
  async function applySpeed() {
    if (speedDrag == null) return;
    await send(`M220 S${speedDrag}`, `prędkość ${speedDrag}%`);
    speedDrag = null;
  }
  async function applyFlow() {
    if (flowDrag == null) return;
    await send(`M221 S${flowDrag}`, `przepływ ${flowDrag}%`);
    flowDrag = null;
  }

  const fmt = (v: number | undefined | null, d = 1) => (v == null ? "—" : v.toFixed(d));
</script>

<div class="grid">
  <section class="card temps">
    <h4>Temperatury</h4>
    {#each [["nozzle", "Dysza", status.nozzle], ["bed", "Stół", status.bed]] as const as [key, label, t] (key)}
      <div class="trow">
        <span class="label">{label}</span>
        <span class="value"><b>{fmt(t?.actual)}</b> / {fmt(t?.target, 0)} °C</span>
        {#if caps.console}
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
    {#if caps.console}
      <div class="presets">
        {#each PRESETS as p (p.name)}
          <button class="small" title="Dysza {p.nozzle} °C, stół {p.bed} °C" onclick={() => send(`M104 S${p.nozzle}\nM140 S${p.bed}`, `rozgrzewanie ${p.name}`)}>
            {p.name}
          </button>
        {/each}
        <button class="small" onclick={() => send("M104 S0\nM140 S0", "grzanie wyłączone")}>Wyłącz</button>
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
    <section class="card motion">
      <h4>
        Ruch
        <span class="pos">
          {#if status.position}X {fmt(status.position[0], 2)} · Y {fmt(status.position[1], 2)} · Z {fmt(status.position[2], 2)}{/if}
          {#if status.homed != null}<em class:warn={homed.length < 3}>{homed ? `zbazowane: ${homed.toUpperCase()}` : "niezbazowana"}</em>{/if}
        </span>
      </h4>
      <div class="jog">
        <div class="xy">
          <span></span>
          <button onclick={() => jog("Y", 1)} disabled={busyMotion} title="Y+">Y+</button>
          <span></span>
          <button onclick={() => jog("X", -1)} disabled={busyMotion} title="X−">X−</button>
          <button class="home" onclick={() => send("G28 X Y", "bazowanie XY")} disabled={busyMotion} title="Bazuj XY">⌂ XY</button>
          <button onclick={() => jog("X", 1)} disabled={busyMotion} title="X+">X+</button>
          <span></span>
          <button onclick={() => jog("Y", -1)} disabled={busyMotion} title="Y−">Y−</button>
          <span></span>
        </div>
        <div class="z">
          <button onclick={() => jog("Z", 1)} disabled={busyMotion} title="Z+ (stół w dół / głowica w górę)">Z+</button>
          <button class="home" onclick={() => send("G28 Z", "bazowanie Z")} disabled={busyMotion}>⌂ Z</button>
          <button onclick={() => jog("Z", -1)} disabled={busyMotion} title="Z−">Z−</button>
        </div>
        <div class="side">
          <div class="steps">
            {#each STEPS as s (s)}
              <button class="small" class:on={step === s} onclick={() => (step = s)}>{s}</button>
            {/each}
            <span>mm</span>
          </div>
          <button class="small" onclick={() => send("G28", "bazowanie")} disabled={busyMotion}>⌂ Bazuj wszystko</button>
          <button class="small" onclick={() => send("M84", "silniki wyłączone")} disabled={busyMotion}>Wyłącz silniki</button>
          <div class="extrude">
            <input type="number" min="1" max="200" bind:value={extrudeLen} />
            <span>mm</span>
            <button class="small" onclick={() => extrude(-1)} disabled={printing} title="Wymaga rozgrzanej dyszy">Retrakcja</button>
            <button class="small" onclick={() => extrude(1)} disabled={printing} title="Wymaga rozgrzanej dyszy">Ekstruzja</button>
          </div>
        </div>
      </div>
    </section>

    <section class="card sliders">
      <h4>Wentylator i mnożniki</h4>
      <label>
        <span>Wentylator</span>
        <input type="range" min="0" max="100" value={fan} oninput={(e) => (fanDrag = +e.currentTarget.value)} onchange={applyFan} />
        <b>{fan}%</b>
      </label>
      <label>
        <span>Prędkość</span>
        <input type="range" min="10" max="300" step="5" value={speed} oninput={(e) => (speedDrag = +e.currentTarget.value)} onchange={applySpeed} />
        <b>{speed}%</b>
      </label>
      <label>
        <span>Przepływ</span>
        <input type="range" min="50" max="150" value={flow} oninput={(e) => (flowDrag = +e.currentTarget.value)} onchange={applyFlow} />
        <b>{flow}%</b>
      </label>
      <div class="resets">
        <button class="small" onclick={() => send("M220 S100\nM221 S100", "mnożniki 100%")}>Mnożniki 100%</button>
      </div>
    </section>
  {/if}
</div>

<style>
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(300px, 1fr));
    gap: 12px;
  }
  .card {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .motion {
    grid-column: span 2;
  }
  h4 {
    margin: 0 0 2px;
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--muted);
    display: flex;
    gap: 12px;
    align-items: baseline;
  }
  .pos {
    text-transform: none;
    letter-spacing: 0;
    font-family: var(--mono);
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
  .trow {
    display: grid;
    grid-template-columns: 50px 1fr auto;
    align-items: center;
    gap: 8px;
  }
  .label {
    color: var(--muted);
    font-size: 12.5px;
  }
  .value {
    font-family: var(--mono);
    font-size: 13px;
  }
  .value b {
    font-size: 18px;
    font-weight: 600;
  }
  form {
    display: flex;
    gap: 6px;
  }
  form input {
    width: 64px;
  }
  .presets,
  .resets {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .sensors {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    font-size: 12px;
    font-family: var(--mono);
    padding-top: 6px;
    border-top: 1px solid var(--line);
  }
  .sensors i {
    font-style: normal;
    color: var(--muted);
    font-family: var(--font, inherit);
  }
  .jog {
    display: flex;
    gap: 18px;
    align-items: center;
    flex-wrap: wrap;
  }
  .xy {
    display: grid;
    grid-template-columns: repeat(3, 52px);
    grid-template-rows: repeat(3, 40px);
    gap: 4px;
  }
  .z {
    display: grid;
    grid-template-rows: repeat(3, 40px);
    gap: 4px;
    width: 52px;
  }
  .xy button,
  .z button {
    border: 1px solid var(--line);
    background: var(--chip);
    border-radius: 6px;
    cursor: pointer;
    font-weight: 600;
    font-size: 12.5px;
  }
  .xy button:hover:not(:disabled),
  .z button:hover:not(:disabled) {
    border-color: var(--accent);
  }
  .home {
    color: var(--accent);
  }
  .side {
    display: flex;
    flex-direction: column;
    gap: 6px;
    align-items: flex-start;
  }
  .steps {
    display: flex;
    gap: 4px;
    align-items: center;
    font-size: 12px;
    color: var(--muted);
  }
  .steps button.on {
    background: var(--accent-bg);
    border-color: var(--accent);
    color: var(--accent);
  }
  .extrude {
    display: flex;
    gap: 6px;
    align-items: center;
    font-size: 12px;
    color: var(--muted);
  }
  .extrude input {
    width: 60px;
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 6px;
    padding: 4px 6px;
  }
  .sliders label {
    display: grid;
    grid-template-columns: 76px 1fr 46px;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
  }
  .sliders label span {
    color: var(--muted);
  }
  .sliders input[type="range"] {
    accent-color: var(--accent);
  }
  .sliders b {
    font-family: var(--mono);
    font-weight: 500;
    text-align: right;
  }
</style>
