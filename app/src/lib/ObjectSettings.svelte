<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Modyfikatory obiektu: własne ustawienia i zakresy wysokości z innymi ustawieniami. -->
<script lang="ts">
  import { label, t } from "./i18n.svelte";
  import type { Changes, RangeSettings, SettingDef } from "./api";
  import type { PlateObject } from "./scene";
  import { placement } from "./scene";
  import { CATEGORY } from "./help";
  import fixed from "../../../crates/slicer/assets/Plyline-One.json";
  import Icon from "./Icon.svelte";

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
    "horizontal_hole_layers",
    "ironing_flow",
  ]);
  /** Ustawienia z innych kategorii, które też mogą się różnić między obiektami. */
  const OBJECT_EXTRA = new Set([
    "enable_overhang_speed",
    "overhang_1_4_speed",
    "overhang_2_4_speed",
    "overhang_3_4_speed",
    "overhang_4_4_speed",
    // Płukanie przy zmianie filamentu w wypełnienie tego obiektu albo w cały obiekt (ofiarny).
    "flush_into_infill",
    "flush_into_objects",
  ]);
  /** Grupy listy dodawania ustawień. */
  const GROUPS = [...CATEGORIES, "process.speed", "process.multimaterial"];
  const automatic = (key: string) => object.plyline_one && Object.hasOwn(fixed, key);
  const allowed = (inRange: boolean) =>
    schema.filter(
      (d) =>
        (CATEGORIES.includes(d.category) || OBJECT_EXTRA.has(d.key)) &&
        !PLATE_ONLY.has(d.key) && !automatic(d.key) &&
        (inRange || d.key !== "layer_height"),
    );
  const defs = $derived(new Map(schema.map((d) => [d.key, d])));
  const changes = $derived(object.changes ?? {});
  const ranges = $derived(object.ranges ?? []);
  const count = $derived(Object.keys(changes).filter((key) => !automatic(key)).length + ranges.length);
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
    {#if d && !automatic(key)}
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
        <button class="mini" title={t("Description (F1)")} aria-label={t("Description (F1)")} onclick={() => onhelp(key)}><Icon name="help" size={13} /></button>
        <button class="mini del" title={t("Remove – use the plate setting")} aria-label={t("Remove – use the plate setting")} onclick={() => set(without(ch, key))}><Icon name="close" size={12} stroke={2} /></button>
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
    {#each GROUPS as c (c)}
      <optgroup label={CATEGORY[c] ?? c}>
        {#each allowed(inRange).filter((d) => d.category === c && !(d.key in ch)) as d (d.key)}
          <option value={d.key}>{label(d.label)}</option>
        {/each}
      </optgroup>
    {/each}
  </select>
{/snippet}

<div class="panel">
  <button class="head" onclick={() => (open = !open)} aria-expanded={open}>
    <span class="head-title"><span class="chev" class:open><Icon name="chevron" size={14} stroke={2} /></span>{t("Object modifiers")}</span>
    {#if count}
      <span class="badge">{count}</span>
    {/if}
  </button>
  <div class="collapse" class:open inert={!open}>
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
            <button class="mini del" title={t("Remove range")} aria-label={t("Remove range")} onclick={() => onchange({ ranges: ranges.filter((_, k) => k !== i) })}><Icon name="trash" size={12} /></button>
          </div>
          {#if r.to_z <= r.from_z}<div class="warn"><Icon name="warning" size={13} />{t("“to” must be greater than “from”")}</div>{/if}
          {@render rows(r.changes, (c) => updateRange(i, { changes: c }), true)}
        </div>
      {/each}
      {#if !ranges.length}
        <div class="muted hint">{t("E.g. denser infill or thinner layers in only part of the model. A layer height set in a range applies to the whole plate at that height.")}</div>
      {/if}
    </div>
  </div>
</div>

<style>
  .panel {
    position: absolute;
    right: 12px;
    bottom: 12px;
    width: min(360px, calc(50% - 20px));
    max-height: calc(100% - 90px);
    overflow-y: auto;
    padding: 6px 12px;
    background: rgba(22, 25, 32, 0.86);
    border: 1px solid #262b34;
    border-radius: 12px;
    backdrop-filter: blur(10px);
    box-shadow: 0 10px 30px -10px rgba(0, 0, 0, 0.6);
    font-size: 12.5px;
    animation: rise 0.35s var(--ease-out) both;
    animation-delay: 0.05s;
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    width: calc(100% + 12px);
    margin: 0 -6px;
    background: none;
    border: none;
    border-radius: 8px;
    color: inherit;
    font-family: var(--display);
    font-weight: 600;
    cursor: pointer;
    padding: 5px 6px;
    font-size: 13px;
    transition: background-color 0.15s ease;
  }
  .head:hover {
    background: #20242d;
  }
  .head-title {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .chev {
    display: grid;
    place-items: center;
    color: var(--muted);
    transform: rotate(-90deg);
    transition: transform 0.3s var(--ease-spring);
  }
  .chev.open {
    transform: none;
  }
  .badge {
    min-width: 20px;
    background: var(--accent);
    color: var(--accent-ink);
    border-radius: 999px;
    padding: 1px 7px;
    font-family: var(--mono);
    font-size: 11px;
    font-weight: 700;
    text-align: center;
    animation: pop 0.3s var(--ease-spring) both;
  }
  .collapse {
    display: grid;
    grid-template-rows: 0fr;
    opacity: 0;
    transition:
      grid-template-rows 0.3s var(--ease-out),
      opacity 0.2s ease;
  }
  .collapse.open {
    grid-template-rows: 1fr;
    opacity: 1;
  }
  .body {
    min-height: 0;
    overflow: hidden;
    padding-bottom: 6px;
  }
  .sec {
    margin: 12px 0 5px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--muted);
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .muted {
    color: var(--muted);
    font-weight: 400;
  }
  .sec .muted {
    letter-spacing: 0;
    text-transform: none;
    font-size: 11.5px;
    opacity: 0.8;
  }
  .hint {
    font-size: 11.5px;
    line-height: 1.45;
    padding: 8px 10px;
    border: 1px dashed #2a2f39;
    border-radius: 9px;
  }
  .row {
    position: relative;
    display: grid;
    grid-template-columns: 1fr 96px 34px 22px 22px;
    gap: 4px;
    align-items: center;
    margin: 2px -6px;
    padding: 3px 6px 3px 9px;
    border-radius: 8px;
    transition: background-color 0.15s ease;
    animation: rise 0.3s var(--ease-out) both;
  }
  .row::before {
    content: "";
    position: absolute;
    left: 2px;
    top: 7px;
    bottom: 7px;
    width: 2px;
    border-radius: 2px;
    background: var(--accent);
  }
  .row:hover {
    background: #1c2028;
  }
  .lbl {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .unit {
    color: var(--muted);
    font-family: var(--mono);
    font-size: 11px;
  }
  .num {
    width: 100%;
    min-width: 0;
    padding: 4px 7px;
    border-radius: 7px;
    text-align: right;
    font-family: var(--mono);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
  select {
    min-width: 0;
    font-size: 12px;
    border-radius: 7px;
  }
  .add {
    width: 100%;
    margin-top: 4px;
    color: var(--muted);
    border-style: dashed;
    background: transparent;
    cursor: pointer;
  }
  .add:hover {
    color: var(--text);
  }
  .mini {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border-radius: 6px;
    border: none;
    background: none;
    cursor: pointer;
    color: var(--muted);
    transition:
      background-color 0.15s ease,
      color 0.15s ease;
  }
  .mini:hover {
    background: #262b35;
    color: var(--text);
  }
  .mini.del:hover {
    color: var(--danger);
  }
  .link {
    margin-left: auto;
    padding: 2px 8px;
    border-radius: 999px;
    background: var(--accent-bg);
    border: none;
    color: var(--accent);
    cursor: pointer;
    font-size: 11.5px;
    font-weight: 600;
    letter-spacing: 0;
    text-transform: none;
    transition:
      background-color 0.15s ease,
      color 0.15s ease;
  }
  .link:hover {
    background: #3a301c;
    color: var(--accent-hi);
  }
  .range {
    border: 1px solid #262b34;
    background: rgba(255, 255, 255, 0.025);
    border-radius: 10px;
    padding: 7px 9px;
    margin: 6px 0;
    animation: rise 0.3s var(--ease-out) both;
  }
  .range-head {
    display: grid;
    grid-template-columns: auto 64px auto 64px 1fr 22px;
    gap: 6px;
    align-items: center;
    color: var(--muted);
  }
  .warn {
    display: flex;
    align-items: center;
    gap: 5px;
    color: var(--danger);
    font-size: 11.5px;
    margin-top: 4px;
  }
</style>
