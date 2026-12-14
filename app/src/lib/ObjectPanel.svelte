<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Położenie, obrót, skala i wymiary zaznaczonego obiektu. -->
<script lang="ts">
  import { t } from "./i18n.svelte";
  import type { PlateObject } from "./scene";
  import { placement } from "./scene";
  import type { ObjectChange } from "./Viewport.svelte";

  interface Props {
    object: PlateObject;
    onchange: (change: ObjectChange) => void;
    oncenter: () => void;
  }
  let { object, onchange, oncenter }: Props = $props();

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
  <div class="title" title={object.name}>{object.name}</div>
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
    <label><input type="checkbox" bind:checked={uniform} /> {t("scale uniformly")}</label>
    <span class="muted">{t("on the bed: {size} mm", { size: world.map((v) => fmt(v, 1)).join(" × ") })}</span>
  </div>
  <div class="buttons">
    <button onclick={oncenter}>{t("Center")}</button>
    <button onclick={() => onchange({ rot: [0, 0, 0] })}>{t("Reset rotation")}</button>
    <button onclick={() => onchange({ scale: [1, 1, 1] })}>{t("Scale 100%")}</button>
  </div>
</div>

<style>
  .panel {
    position: absolute;
    left: 12px;
    bottom: 12px;
    width: 330px;
    padding: 10px 12px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    font-size: 12.5px;
    box-shadow: 0 6px 24px rgba(0, 0, 0, 0.35);
  }
  .title {
    font-weight: 600;
    margin-bottom: 8px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .grid {
    display: grid;
    grid-template-columns: 62px 1fr 1fr 1fr 24px;
    gap: 4px 6px;
    align-items: center;
  }
  .ax {
    text-align: center;
    font-size: 11px;
    font-weight: 700;
  }
  .ax:nth-child(2) {
    color: #e5605a;
  }
  .ax:nth-child(3) {
    color: #6ccf6c;
  }
  .ax:nth-child(4) {
    color: #5a9be5;
  }
  .lbl,
  .unit,
  .muted {
    color: var(--muted);
  }
  input {
    width: 100%;
    min-width: 0;
    text-align: right;
    font-family: var(--mono);
    font-size: 12px;
  }
  .foot {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-top: 8px;
    gap: 8px;
  }
  .foot label {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .buttons {
    display: flex;
    gap: 6px;
    margin-top: 8px;
  }
  .buttons button {
    flex: 1;
    padding: 4px 6px;
    border-radius: 6px;
    border: 1px solid var(--line);
    background: var(--chip);
    cursor: pointer;
    font-size: 12px;
  }
  .buttons button:hover {
    background: var(--hover);
  }
</style>
