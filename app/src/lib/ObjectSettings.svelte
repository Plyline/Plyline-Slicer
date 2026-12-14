<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Modyfikatory obiektu: własne ustawienia i zakresy wysokości z innymi ustawieniami. -->
<script lang="ts">
  import { label, t } from "./i18n.svelte";
  import type { Changes, RangeSettings, SettingDef } from "./api";
  import type { PlateObject } from "./scene";
  import { placement } from "./scene";
  import { CATEGORY } from "./help";

  interface Props {
    object: PlateObject;
    schema: SettingDef[];
    /** Wartość ustawienia dla całej płyty (podpowiedź przy dodawaniu). */
    plateValue: (key: string) => unknown;
    onchange: (change: { changes?: Changes; ranges?: RangeSettings[] }) => void;
    onhelp: (key: string) => void;
  }
  let { object, schema, plateValue, onchange, onhelp }: Props = $props();

  /** Ustawienia, które mogą się różnić między obiektami (reszta dotyczy całej płyty). */
  const CATEGORIES = ["process.quality", "process.walls", "process.infill"];
  const PLATE_ONLY = new Set([
    "initial_layer_height",
    "initial_layer_line_width",
    "seam_position",
    "resolution",
    "elephant_foot_compensation",
    "spiral_mode",
    "adaptive_layer_height",
    "adaptive_layer_quality",
    "ironing_flow",
  ]);
  const allowed = (inRange: boolean) =>
    schema.filter(
      (d) => CATEGORIES.includes(d.category) && !PLATE_ONLY.has(d.key) && (inRange || d.key !== "layer_height"),
    );
  const defs = $derived(new Map(schema.map((d) => [d.key, d])));
  const changes = $derived(object.changes ?? {});
  const ranges = $derived(object.ranges ?? []);
  const height = $derived.by(() => {
    const pl = placement(object);
    return Math.round((pl.max.z - pl.min.z) * 100) / 100;
  });
  let open = $state(true);

  const fmt = (v: unknown) => (typeof v === "number" ? String(Math.round(v * 1000) / 1000) : String(v ?? ""));

  function parse(def: SettingDef, raw: string | boolean): unknown {
    if (def.type === "bool") return Boolean(raw);
    if (def.type === "int" || def.type === "float") {
      const n = Number(String(raw).trim().replace(",", "."));
      if (Number.isNaN(n)) return undefined;
      return def.type === "int" ? Math.round(n) : n;
    }
    return raw;
  }

  function setIn(ch: Changes, key: string, v: unknown): Changes {
    return v === undefined ? ch : { ...ch, [key]: v };
  }
  function without(ch: Changes, key: string): Changes {
    const out = { ...ch };
    delete out[key];
    return out;
  }

  function addRange() {
    const last = ranges[ranges.length - 1];
    const from = last ? Math.min(last.to_z, height) : Math.round(height * 50) / 100;
    onchange({ ranges: [...ranges, { from_z: from, to_z: height, changes: {} }] });
  }
  function updateRange(i: number, r: Partial<RangeSettings>) {
    onchange({ ranges: ranges.map((x, k) => (k === i ? { ...x, ...r } : x)) });
  }
</script>

{#snippet rows(ch: Changes, set: (ch: Changes) => void, inRange: boolean)}
  {#each Object.entries(ch) as [key, v] (key)}
    {@const d = defs.get(key)}
    {#if d}
      <div class="row" data-key={key}>
        <span class="lbl" title={key}>{label(d.label)}</span>
        {#if d.type === "bool"}
          <input type="checkbox" checked={Boolean(v)} onchange={(e) => set(setIn(ch, key, e.currentTarget.checked))} />
        {:else if d.type === "enum"}
          <select value={String(v)} onchange={(e) => set(setIn(ch, key, e.currentTarget.value))}>
            {#each d.values ?? [] as o (o)}<option value={o}>{o}</option>{/each}
          </select>
        {:else}
          <input class="num" value={fmt(v)} onchange={(e) => set(setIn(ch, key, parse(d, e.currentTarget.value)))} />
        {/if}
        <span class="unit">{d.unit ?? ""}</span>
        <button class="mini" title={t("Description (F1)")} onclick={() => onhelp(key)}>?</button>
        <button class="mini" title={t("Remove – use the plate setting")} onclick={() => set(without(ch, key))}>×</button>
      </div>
    {/if}
  {/each}
  <select
    class="add"
    value=""
    onchange={(e) => {
      const key = e.currentTarget.value;
      e.currentTarget.value = "";
      if (key) set({ ...ch, [key]: plateValue(key) ?? defs.get(key)?.default });
    }}
  >
    <option value="">{t("+ add setting…")}</option>
    {#each CATEGORIES as c (c)}
      <optgroup label={CATEGORY[c] ?? c}>
        {#each allowed(inRange).filter((d) => d.category === c && !(d.key in ch)) as d (d.key)}
          <option value={d.key}>{label(d.label)}</option>
        {/each}
      </optgroup>
    {/each}
  </select>
{/snippet}

<div class="panel">
  <button class="head" onclick={() => (open = !open)}>
    <span>{open ? "▾" : "▸"} {t("Object modifiers")}</span>
    {#if Object.keys(changes).length || ranges.length}
      <span class="badge">{Object.keys(changes).length + ranges.length}</span>
    {/if}
  </button>
  {#if open}
    <div class="body">
      <div class="sec">{t("Object settings")} <span class="muted">{t("(instead of plate settings)")}</span></div>
      {@render rows(changes, (c) => onchange({ changes: c }), false)}

      <div class="sec">
        {t("Height ranges")} <span class="muted">{t("(object is {height} mm tall)", { height })}</span>
        <button class="link" onclick={addRange}>{t("+ range")}</button>
      </div>
      {#each ranges as r, i (i)}
        <div class="range">
          <div class="range-head">
            <span>{t("from")}</span>
            <input class="num" value={fmt(r.from_z)} onchange={(e) => updateRange(i, { from_z: Number(e.currentTarget.value.replace(",", ".")) || 0 })} />
            <span>{t("to")}</span>
            <input class="num" value={fmt(r.to_z)} onchange={(e) => updateRange(i, { to_z: Number(e.currentTarget.value.replace(",", ".")) || 0 })} />
            <span class="unit">mm</span>
            <button class="mini" title={t("Remove range")} onclick={() => onchange({ ranges: ranges.filter((_, k) => k !== i) })}>×</button>
          </div>
          {#if r.to_z <= r.from_z}<div class="warn">{t("“to” must be greater than “from”")}</div>{/if}
          {@render rows(r.changes, (c) => updateRange(i, { changes: c }), true)}
        </div>
      {/each}
      {#if !ranges.length}
        <div class="muted hint">{t("E.g. denser infill or thinner layers in only part of the model. A layer height set in a range applies to the whole plate at that height.")}</div>
      {/if}
    </div>
  {/if}
</div>

<style>
  .panel {
    position: absolute;
    right: 12px;
    bottom: 12px;
    width: 360px;
    max-height: calc(100% - 90px);
    overflow-y: auto;
    padding: 8px 12px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    font-size: 12.5px;
    box-shadow: 0 6px 24px rgba(0, 0, 0, 0.35);
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    width: 100%;
    background: none;
    border: none;
    color: inherit;
    font-weight: 600;
    cursor: pointer;
    padding: 2px 0;
    font-size: 12.5px;
  }
  .badge {
    background: var(--accent);
    color: #1b1b1b;
    border-radius: 9px;
    padding: 0 7px;
    font-size: 11px;
  }
  .sec {
    margin: 10px 0 4px;
    font-weight: 600;
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .muted {
    color: var(--muted);
    font-weight: 400;
  }
  .hint {
    font-size: 11.5px;
  }
  .row {
    display: grid;
    grid-template-columns: 1fr 96px 34px 20px 20px;
    gap: 4px;
    align-items: center;
    margin: 3px 0;
  }
  .lbl {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .unit {
    color: var(--muted);
    font-size: 11px;
  }
  .num {
    width: 100%;
    min-width: 0;
    text-align: right;
    font-family: var(--mono);
    font-size: 12px;
  }
  select {
    min-width: 0;
    font-size: 12px;
  }
  .add {
    width: 100%;
    margin-top: 3px;
    color: var(--muted);
  }
  .mini {
    width: 20px;
    height: 20px;
    padding: 0;
    border-radius: 4px;
    border: 1px solid var(--line);
    background: var(--chip);
    cursor: pointer;
    font-size: 11px;
    color: inherit;
  }
  .link {
    margin-left: auto;
    background: none;
    border: none;
    color: var(--accent);
    cursor: pointer;
    font-size: 12px;
  }
  .range {
    border: 1px solid var(--line);
    border-radius: 6px;
    padding: 6px 8px;
    margin: 6px 0;
  }
  .range-head {
    display: grid;
    grid-template-columns: auto 64px auto 64px 1fr 20px;
    gap: 6px;
    align-items: center;
  }
  .warn {
    color: #e5605a;
    font-size: 11.5px;
    margin-top: 2px;
  }
</style>
