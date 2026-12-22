<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Położenie, obrót, skala i wymiary zaznaczonego obiektu. -->
<script lang="ts">
  import { t } from "./i18n.svelte";
  import type { PlateObject } from "./scene";
  import { placement } from "./scene";
  import type { ObjectChange } from "./Viewport.svelte";
  import Icon from "./Icon.svelte";

  interface Props {
    object: PlateObject;
    onchange: (change: ObjectChange) => void;
    oncenter: () => void;
    /** Otwiera edytor zmiennej wysokości warstw obiektu. */
    onlayers?: () => void;
  }
  let { object, onchange, oncenter, onlayers }: Props = $props();

  let uniform = $state(true);

  /** Wymiary w osiach obiektu przy skali 100%. */
  const base = $derived.by(() => {
    const p = object.positions;
    const min = [Infinity, Infinity, Infinity];
    const max = [-Infinity, -Infinity, -Infinity];
    for (let i = 0; i < p.length; i += 3)
      for (let k = 0; k < 3; k++) {
        if (p[i + k] < min[k]) min[k] = p[i + k];
        if (p[i + k] > max[k]) max[k] = p[i + k];
      }
    return [0, 1, 2].map((k) => max[k] - min[k]);
  });
  const world = $derived.by(() => {
    const pl = placement(object);
    return [pl.max.x - pl.min.x, pl.max.y - pl.min.y, pl.max.z - pl.min.z];
  });

  const AX = ["X", "Y", "Z"];
  const fmt = (v: number, d = 2) => String(Math.round(v * 10 ** d) / 10 ** d);

  function num(raw: string): number | null {
    const n = Number(raw.trim().replace(",", "."));
    return raw.trim() === "" || Number.isNaN(n) ? null : n;
  }

  function setScale(axis: number, factor: number) {
    if (factor <= 0) return;
    if (uniform) {
      const k = factor / object.scale[axis];
      onchange({ scale: object.scale.map((s) => s * k) as [number, number, number] });
    } else {
      const s = [...object.scale] as [number, number, number];
      s[axis] = factor;
      onchange({ scale: s });
    }
  }

  function setRot(axis: number, deg: number) {
    const r = [...object.rot] as [number, number, number];
    r[axis] = deg;
    onchange({ rot: r });
  }
</script>

<div class="panel">
  <div class="title" title={object.name}>
    <span class="ico"><Icon name="cube" size={14} /></span>
    <span class="name">{object.name}</span>
  </div>
  <div class="grid">
    <span></span>
    {#each AX as a (a)}<span class="ax">{a}</span>{/each}
    <span></span>

    <span class="lbl">{t("Position")}</span>
    <input value={fmt(object.x)} onchange={(e) => { const v = num(e.currentTarget.value); if (v !== null) onchange({ x: v }); }} />
    <input value={fmt(object.y)} onchange={(e) => { const v = num(e.currentTarget.value); if (v !== null) onchange({ y: v }); }} />
    <input value="0" disabled title={t("The object always rests on the bed")} />
    <span class="unit">mm</span>

    <span class="lbl">{t("Rotation")}</span>
    {#each [0, 1, 2] as k (k)}
      <input value={fmt(object.rot[k])} onchange={(e) => { const v = num(e.currentTarget.value); if (v !== null) setRot(k, v); }} />
    {/each}
    <span class="unit">°</span>

    <span class="lbl">{t("Scale")}</span>
    {#each [0, 1, 2] as k (k)}
      <input value={fmt(object.scale[k] * 100)} onchange={(e) => { const v = num(e.currentTarget.value); if (v !== null) setScale(k, v / 100); }} />
    {/each}
    <span class="unit">%</span>

    <span class="lbl">{t("Dimensions")}</span>
    {#each [0, 1, 2] as k (k)}
      <input
        value={fmt(base[k] * object.scale[k])}
        title={t("Size along the object axes")}
        onchange={(e) => { const v = num(e.currentTarget.value); if (v !== null && base[k] > 0) setScale(k, v / base[k]); }}
      />
    {/each}
    <span class="unit">mm</span>
  </div>
  <div class="foot">
    <label class="switch"><input type="checkbox" role="switch" bind:checked={uniform} /><span class="track"></span> {t("scale uniformly")}</label>
    <span class="muted">{t("on the bed: {size} mm", { size: world.map((v) => fmt(v, 1)).join(" × ") })}</span>
  </div>
  <div class="buttons">
    <button onclick={oncenter}><Icon name="home" size={14} />{t("Center")}</button>
    <button onclick={() => onchange({ rot: [0, 0, 0] })}><Icon name="rotate" size={14} />{t("Reset rotation")}</button>
    <button onclick={() => onchange({ scale: [1, 1, 1] })}><Icon name="scale" size={14} />{t("Scale 100%")}</button>
    {#if onlayers}
      <button onclick={onlayers} title={t("Edit the layer height along the object height (variable layer height)")}>
        <Icon name="layers" size={14} />{t("Variable layer height")}{#if object.layer_profile?.length}<b class="on">•</b>{/if}
      </button>
    {/if}
  </div>
</div>

<style>
  .panel {
    position: absolute;
    /* Obok pionowego paska narzędzi; dwa panele nie zachodzą na siebie w wąskim oknie. */
    left: 66px;
    bottom: 12px;
    width: min(340px, calc(50% - 82px));
    padding: 12px;
    background: rgba(22, 25, 32, 0.86);
    border: 1px solid #262b34;
    border-radius: 12px;
    backdrop-filter: blur(10px);
    box-shadow: 0 10px 30px -10px rgba(0, 0, 0, 0.6);
    font-size: 12.5px;
    animation: rise 0.35s var(--ease-out) both;
  }
  .title {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 10px;
    font-family: var(--display);
    font-weight: 600;
    font-size: 13.5px;
    min-width: 0;
  }
  .ico {
    display: grid;
    place-items: center;
    flex: none;
    width: 24px;
    height: 24px;
    border-radius: 7px;
    background: var(--select-bg);
    color: var(--select);
  }
  .name {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .grid {
    display: grid;
    grid-template-columns: 66px 1fr 1fr 1fr 24px;
    gap: 5px 6px;
    align-items: center;
  }
  .ax {
    justify-self: center;
    min-width: 20px;
    padding: 1px 6px;
    border-radius: 999px;
    text-align: center;
    font-family: var(--mono);
    font-size: 10.5px;
    font-weight: 700;
  }
  .ax:nth-child(2) {
    color: #ef7a74;
    background: rgba(229, 96, 90, 0.14);
  }
  .ax:nth-child(3) {
    color: #7bd87b;
    background: rgba(108, 207, 108, 0.13);
  }
  .ax:nth-child(4) {
    color: #74abec;
    background: rgba(90, 155, 229, 0.15);
  }
  .lbl {
    font-size: 12px;
  }
  .lbl,
  .unit,
  .muted {
    color: var(--muted);
  }
  .unit {
    font-family: var(--mono);
    font-size: 11px;
  }
  .grid input {
    width: 100%;
    min-width: 0;
    background: var(--field);
    border: 1px solid var(--card-line);
    padding: 4px 7px;
    border-radius: 7px;
    text-align: right;
    font-family: var(--mono);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
  .grid input:disabled {
    opacity: 0.45;
  }
  @media (max-width: 1399px), (max-height: 740px) {
    .grid {
      grid-template-columns: 54px repeat(3, minmax(0, 1fr)) 17px;
      column-gap: 3px;
    }
    .grid input {
      padding-inline: 2px;
      font-size: 11px;
    }
  }
  .foot {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    margin-top: 10px;
    gap: 8px;
    font-size: 12px;
  }
  .foot .muted {
    font-family: var(--mono);
    font-size: 11px;
  }
  .switch {
    display: flex;
    align-items: center;
    gap: 7px;
    cursor: pointer;
    white-space: nowrap;
  }
  .switch input {
    position: absolute;
    opacity: 0;
    width: 1px;
    height: 1px;
    margin: 0;
  }
  .track {
    position: relative;
    flex: none;
    width: 28px;
    height: 16px;
    border-radius: 999px;
    background: #2a2f39;
    transition: background-color 0.2s ease;
  }
  .track::after {
    content: "";
    position: absolute;
    top: 2px;
    left: 2px;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: #c9ced6;
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.4);
    transition:
      transform 0.3s var(--ease-spring),
      background-color 0.2s ease;
  }
  .switch input:checked + .track {
    background: var(--accent);
  }
  .switch input:checked + .track::after {
    transform: translateX(12px);
    background: var(--accent-ink);
  }
  .switch input:focus-visible + .track {
    box-shadow: 0 0 0 3px rgba(245, 165, 36, 0.22);
  }
  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 10px;
  }
  .buttons button {
    flex: 1 1 auto;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    min-width: 0;
    padding: 5px 6px;
    border-radius: 8px;
    border: 1px solid #2a2f39;
    background: rgba(255, 255, 255, 0.035);
    color: #c3c9d2;
    cursor: pointer;
    font-size: 12px;
    white-space: nowrap;
    transition:
      background-color 0.15s ease,
      border-color 0.15s ease,
      color 0.15s ease,
      transform 0.12s ease;
  }
  .buttons button :global(svg) {
    flex: none;
    color: var(--muted);
    transition: color 0.15s ease;
  }
  .buttons button:hover {
    background: #20242d;
    border-color: #343a46;
    color: var(--text);
  }
  .buttons button:hover :global(svg) {
    color: var(--accent);
  }
  .on {
    color: var(--accent);
  }
</style>
