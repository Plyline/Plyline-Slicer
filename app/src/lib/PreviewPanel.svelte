<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Podgląd po cięciu: legenda (typy linii z czasem i filamentem albo gradient),
     pionowy suwak zakresu warstw i poziomy suwak ścieżek w najwyższej warstwie. -->
<script lang="ts">
  import { t, tn } from "./i18n.svelte";
  import type { Role, SliceSummary } from "./api";
  import { ROLE_INFO, formatTime } from "./api";
  import type { ColorMode, PathMeta } from "./preview";
  import { COLOR_MODES, GRADIENT } from "./preview";

  interface Props {
    sliced: SliceSummary;
    range: [number, number];
    colorMode: ColorMode;
    roles: Record<Role, boolean>;
    showTravel: boolean;
    layerLo: number;
    layerHi: number;
    move: number;
    filamentDensity: number;
    filamentColors: string[];
    filamentNames: string[];
    /** Pozycja dyszy i bieżąca ścieżka (null = przed pierwszą ścieżką warstwy). */
    nozzle: PathMeta | null;
  }
  let {
    sliced,
    range,
    colorMode = $bindable(),
    roles = $bindable(),
    showTravel = $bindable(),
    layerLo = $bindable(),
    layerHi = $bindable(),
    move = $bindable(),
    filamentDensity,
    filamentColors,
    filamentNames,
    nozzle,
  }: Props = $props();

  const n = $derived(sliced.layers.length);
  const pathsInTop = $derived(sliced.layers[layerHi]?.paths.filter((p) => roles[p.role]).length ?? 0);
  const total = $derived(sliced.stats.time_s || 1);
  const statFor = $derived(new Map(sliced.stats.roles.map((r) => [r.role, r])));
  const unit = $derived(COLOR_MODES.find((m) => m.id === colorMode)?.unit ?? "");
  const gramsPerMm = $derived(sliced.stats.filament_mm > 0 ? sliced.stats.filament_g / sliced.stats.filament_mm : 0);

  function fmtValue(v: number): string {
    if (!Number.isFinite(v)) return "—";
    return Math.abs(v) >= 100 ? v.toFixed(0) : Math.abs(v) >= 10 ? v.toFixed(1) : v.toFixed(2);
  }

  // Zmiana warstwy pokazuje ją całą.
  $effect(() => {
    void layerHi;
    move = -1;
  });

  function onKey(e: KeyboardEvent) {
    if ((e.target as HTMLElement)?.closest("input, textarea, select")) return;
    if (e.key === "ArrowUp") layerHi = Math.min(n - 1, layerHi + 1);
    else if (e.key === "ArrowDown") layerHi = Math.max(layerLo, layerHi - 1);
    else if (e.key === "ArrowRight") move = move < 0 ? -1 : Math.min(pathsInTop, move + 1);
    else if (e.key === "ArrowLeft") move = move < 0 ? Math.max(0, pathsInTop - 1) : Math.max(0, move - 1);
    else return;
    e.preventDefault();
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="legend">
  <select bind:value={colorMode}>
    {#each COLOR_MODES as m (m.id)}<option value={m.id}>{m.label}</option>{/each}
  </select>

  {#if colorMode === "filament"}
    <table>
      <thead><tr><th></th><th>{t("Filament")}</th><th>m</th><th>g</th></tr></thead>
      <tbody>
        {#each filamentNames as name, i (i)}
          {@const s = sliced.stats.extruders[i]}
          <tr>
            <td></td>
            <td><i style:background={filamentColors[i]}></i>{i + 1}. {name}</td>
            <td>{s ? (s.filament_mm / 1000).toFixed(2) : i === 0 && !sliced.stats.extruders.length ? (sliced.stats.filament_mm / 1000).toFixed(2) : "—"}</td>
            <td>{s ? s.filament_g.toFixed(1) : i === 0 && !sliced.stats.extruders.length ? sliced.stats.filament_g.toFixed(1) : "—"}</td>
          </tr>
        {/each}
      </tbody>
    </table>
    <label class="check"><input type="checkbox" bind:checked={showTravel} /> {t("travel moves")}</label>
  {:else if colorMode === "role"}
    <table>
      <thead><tr><th></th><th>{t("Line type")}</th><th>{t("Time")}</th><th>%</th><th>{t("Filament")}</th></tr></thead>
      <tbody>
        {#each Object.entries(ROLE_INFO) as [r, info] (r)}
          {@const s = statFor.get(r as Role)}
          <tr class:off={!roles[r as Role]}>
            <td><input type="checkbox" bind:checked={roles[r as Role]} /></td>
            <td><i style:background={info.color}></i>{info.label}</td>
            <td>{s ? formatTime(s.time_s) : "—"}</td>
            <td>{s ? ((s.time_s / total) * 100).toFixed(1) : "—"}</td>
            <td>{s ? `${(s.filament_mm * gramsPerMm).toFixed(1)} g` : "—"}</td>
          </tr>
        {/each}
        <tr>
          <td><input type="checkbox" bind:checked={showTravel} /></td>
          <td><i style:background="#59c2ff"></i>{t("Travel, retractions")}</td>
          <td>{formatTime(sliced.stats.travel_s)}</td>
          <td>{((sliced.stats.travel_s / total) * 100).toFixed(1)}</td>
          <td></td>
        </tr>
      </tbody>
    </table>
  {:else}
    <div class="gradient">
      <div class="bar" style:background={`linear-gradient(to top, ${GRADIENT.join(", ")})`}></div>
      <div class="ticks">
        {#each [1, 0.75, 0.5, 0.25, 0] as f (f)}
          <span>{fmtValue(range[0] + (range[1] - range[0]) * f)} {unit}</span>
        {/each}
      </div>
    </div>
    <label class="check"><input type="checkbox" bind:checked={showTravel} /> {t("travel moves")}</label>
  {/if}

  <div class="summary">
    <div><span>{t("Print time")}</span><b>{formatTime(sliced.stats.time_s)}</b></div>
    <div><span>{t("Filament")}</span><b>{(sliced.stats.filament_mm / 1000).toFixed(2)} m · {sliced.stats.filament_g.toFixed(1)} g</b></div>
    {#if sliced.stats.tool_changes > 0}<div><span>{t("Filament changes")}</span><b>{sliced.stats.tool_changes}</b></div>{/if}
    {#if sliced.stats.cost > 0}<div><span>{t("Cost")}</span><b>{sliced.stats.cost.toFixed(2)}</b></div>{/if}
    <div><span>{t("Layers")}</span><b>{n}</b></div>
    {#if filamentDensity > 0}<div><span>{t("Density")}</span><b>{filamentDensity} g/cm³</b></div>{/if}
  </div>
</div>

<div class="vslider">
  <div class="vlabel top">
    <b>{sliced.layers[layerHi]?.z.toFixed(2)}</b>
    <span>{layerHi + 1}</span>
  </div>
  <div class="vtrack">
    <input class="v" type="range" min="0" max={n - 1} step="1" bind:value={layerHi}
      oninput={() => { if (layerHi < layerLo) layerLo = layerHi; }} />
    <input class="v lo" type="range" min="0" max={n - 1} step="1" bind:value={layerLo}
      oninput={() => { if (layerLo > layerHi) layerHi = layerLo; }} />
  </div>
  <div class="vlabel">
    <b>{sliced.layers[layerLo]?.z.toFixed(2)}</b>
    <span>{layerLo + 1}</span>
  </div>
</div>

<div class="hslider">
  <input type="range" min="0" max={pathsInTop} step="1"
    value={move < 0 ? pathsInTop : move}
    oninput={(e) => { const v = Number(e.currentTarget.value); move = v >= pathsInTop ? -1 : v; }} />
  <span>{tn(pathsInTop, "{cur} / {n} path|{cur} / {n} paths", { cur: move < 0 ? pathsInTop : move })} · {t("layer {time}", { time: formatTime(sliced.layers[layerHi]?.time_s ?? 0) })}</span>
</div>

{#if nozzle}
  <div class="nozzle">
    <span class="lbl">{t("Nozzle")}</span>
    <span>X <b>{nozzle.x.toFixed(2)}</b></span>
    <span>Y <b>{nozzle.y.toFixed(2)}</b></span>
    <span>Z <b>{nozzle.z.toFixed(2)}</b></span>
    <span class="sep"></span>
    <span><i style:background={ROLE_INFO[nozzle.role].color}></i>{ROLE_INFO[nozzle.role].label}</span>
    <span>{nozzle.speed.toFixed(0)} mm/s</span>
    <span>{nozzle.width.toFixed(2)} mm</span>
  </div>
{/if}

<style>
  .legend {
    position: absolute;
    right: 64px;
    top: 12px;
    width: 380px;
    max-height: calc(100% - 90px);
    overflow-y: auto;
    overflow-x: hidden;
    padding: 10px 12px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    font-size: 12px;
    box-shadow: 0 6px 24px rgba(0, 0, 0, 0.35);
  }
  .legend > select {
    width: 100%;
    margin-bottom: 8px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th {
    text-align: left;
    font-weight: 500;
    color: var(--muted);
    padding: 2px 4px;
  }
  td {
    padding: 2px 3px;
    white-space: nowrap;
  }
  td:first-child {
    width: 18px;
  }
  td:nth-child(n + 3) {
    text-align: right;
    font-family: var(--mono);
    font-size: 11.5px;
  }
  tr.off td:nth-child(n + 2) {
    opacity: 0.45;
  }
  i {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 2px;
    margin-right: 6px;
    vertical-align: -1px;
  }
  .gradient {
    display: flex;
    gap: 10px;
    height: 150px;
    margin: 4px 0 8px;
  }
  .bar {
    width: 14px;
    border-radius: 3px;
  }
  .ticks {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    font-family: var(--mono);
    font-size: 11.5px;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .summary {
    margin-top: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--line);
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .summary div {
    display: flex;
    justify-content: space-between;
  }
  .summary span {
    color: var(--muted);
  }
  .vslider {
    position: absolute;
    right: 12px;
    top: 12px;
    bottom: 60px;
    width: 44px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
  }
  .vlabel {
    display: flex;
    flex-direction: column;
    align-items: center;
    font-size: 11px;
    padding: 3px 4px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 6px;
    min-width: 44px;
  }
  .vlabel span {
    color: var(--muted);
  }
  .vtrack {
    position: relative;
    flex: 1;
    width: 24px;
  }
  input.v {
    position: absolute;
    inset: 0;
    width: 24px;
    height: 100%;
    margin: 0;
    writing-mode: vertical-lr;
    direction: rtl;
    background: transparent;
    pointer-events: none;
    accent-color: var(--accent);
  }
  input.v::-webkit-slider-thumb {
    pointer-events: auto;
  }
  input.v.lo {
    accent-color: #7da8d8;
  }
  .nozzle {
    position: absolute;
    left: 50%;
    bottom: 56px;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 5px 12px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    font-size: 12px;
    white-space: nowrap;
  }
  .nozzle b {
    font-family: var(--mono);
    font-weight: 500;
  }
  .nozzle .lbl {
    color: var(--muted);
  }
  .nozzle .sep {
    width: 1px;
    height: 14px;
    background: var(--line);
  }
  .hslider {
    position: absolute;
    left: 50%;
    bottom: 12px;
    transform: translateX(-50%);
    width: min(720px, calc(100% - 420px));
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 12px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    font-size: 12px;
  }
  .hslider input {
    flex: 1;
    accent-color: var(--accent);
  }
  .hslider span {
    white-space: nowrap;
    color: var(--muted);
  }
</style>
