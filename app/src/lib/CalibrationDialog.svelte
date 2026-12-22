<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Kalibracje: wybór testu i zakresu wartości; model trafia na płytę z gotowymi zakresami wysokości. -->
<script lang="ts">
  import PresetDialog from "./PresetDialog.svelte";
  import PlylineOneSettings from "./PlylineOneSettings.svelte";
  import Icon from "./Icon.svelte";
  import { api, WIZARD_KINDS } from "./api";
  import type { CalibKind, CalibModel, SettingDef } from "./api";
  import { t, tn } from "./i18n.svelte";

  interface Props {
    onclose: () => void;
    oncreated: (model: CalibModel, title: string) => void;
    /** Bieżąca wartość ustawienia (z wybranych presetów i zmian). */
    current: (key: string) => unknown;
    schema: SettingDef[];
  }
  let { onclose, oncreated, current, schema }: Props = $props();

  const num = (key: string, fallback: number) => {
    const v = current(key);
    return typeof v === "number" && Number.isFinite(v) ? v : fallback;
  };
  const round = (v: number, step: number) => Math.round(v / step) * step;
  const klipper = $derived(String(current("gcode_flavor") ?? "") === "klipper");

  interface Test {
    kind: CalibKind;
    title: string;
    unit: string;
    desc: string;
    /** Długość: mm na wartość (wieże) albo 0 (osobne obiekty). */
    perStep: number;
    defaults: () => { start: number; end: number; step: number };
  }

  // $derived – tytuły i opisy w bieżącym języku.
  const WIZARDS: Test[] = $derived([
    {
      kind: "plyline_one",
      title: "Plyline One",
      unit: "",
      desc: t("One print for dimensions, vertical and horizontal holes, elephant foot, bridges and PA (0–0.10 in steps of 0.01)."),
      perStep: 2,
      defaults: () => ({ start: 0, end: 0.1, step: 0.01 }),
    },
    {
      kind: "dimensions",
      title: t("Dimensions and holes"),
      unit: "",
      desc: t("Two 60 × 12 × 20 mm bars and plates with Ø6/10/15 holes. From measurements: XY and Z shrinkage, contour and hole compensation."),
      perStep: 0,
      defaults: () => ({ start: 0, end: 0, step: 0 }),
    },
    {
      kind: "horizontal_holes",
      title: t("Horizontal holes"),
      unit: "",
      desc: t("Blocks with Ø6/10/14 holes parallel to the bed. From hole width and height: ceiling sag compensation."),
      perStep: 0,
      defaults: () => ({ start: 0, end: 0, step: 0 }),
    },
    {
      kind: "elephant_foot",
      title: t("Elephant foot"),
      unit: "",
      desc: t("A 20 × 20 × 10 mm cube. From width at the bottom and at mid-height: first layer compensation."),
      perStep: 0,
      defaults: () => ({ start: 0, end: 0, step: 0 }),
    },
    {
      kind: "wall_flow",
      title: t("Flow from wall"),
      unit: "",
      desc: t("An open box with a two-perimeter wall. From wall thickness: flow ratio."),
      perStep: 0,
      defaults: () => ({ start: 0, end: 0, step: 0 }),
    },
  ]);

  const TESTS: Test[] = $derived([
    {
      kind: "temperature",
      title: t("Temperature tower"),
      unit: "°C",
      desc: t("10 mm sections, hottest at the bottom. Judge stringing, overhangs, gloss and layer bonding."),
      perStep: 10,
      defaults: () => {
        const t = round(num("nozzle_temperature", 210), 5);
        return { start: t - 15, end: t + 15, step: 5 };
      },
    },
    {
      kind: "flow",
      title: t("Flow"),
      unit: "",
      desc: t("Separate 20 × 20 mm plates with different flow ratios. Pick the smoothest top surface."),
      perStep: 0,
      defaults: () => {
        const f = num("filament_flow_ratio", 1);
        const s = 0.025;
        return { start: +(round(f * 0.92, s)).toFixed(3), end: +(round(f * 1.08, s)).toFixed(3), step: s };
      },
    },
    {
      kind: "pressure_advance",
      title: "Pressure advance",
      unit: "",
      desc: t("Hollow 40 × 40 mm tower, PA increases every 2 mm. Typically 0.02–0.1 for direct drive, 0.3–1 for Bowden."),
      perStep: 2,
      defaults: () => ({ start: 0, end: 0.1, step: 0.005 }),
    },
    {
      kind: "retraction",
      title: t("Retraction"),
      unit: "mm",
      desc: t("Two pillars on a common base, retraction length increases every 5 mm. Judge the strings between the pillars."),
      perStep: 5,
      defaults: () => {
        const r = num("retraction_length", 0.8);
        return r > 2.5 ? { start: 1, end: 6, step: 0.5 } : { start: 0.2, end: 2, step: 0.2 };
      },
    },
  ]);

  let kind = $state<CalibKind>("temperature");
  const ALL = $derived([...TESTS, ...WIZARDS]);
  const test = $derived(ALL.find((x) => x.kind === kind)!);
  const wizard = $derived(WIZARD_KINDS.includes(kind));
  let start = $state(0);
  let end = $state(0);
  let step = $state(1);
  let error = $state("");
  let busy = $state(false);

  function pick(k: CalibKind) {
    kind = k;
    const d = ALL.find((x) => x.kind === k)!.defaults();
    start = d.start;
    end = d.end;
    step = d.step;
    error = "";
  }
  pick("temperature");

  const count = $derived(step > 0 && end >= start ? Math.floor((end - start) / step + 1e-6) + 1 : 0);
  const fmt = (v: number) => String(+v.toFixed(4)).replace(".", ",");

  async function create() {
    busy = true;
    error = "";
    try {
      const model = await api.createCalibration({ kind, start, end, step });
      oncreated(model, test.title);
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<PresetDialog title={t("Calibration")} size="small" {onclose}>
  <div class="content">
    <div class="tests">
      {#each TESTS as x (x.kind)}
        <button class="test" class:active={kind === x.kind} aria-pressed={kind === x.kind} onclick={() => pick(x.kind)}>
          <span class="mark" aria-hidden="true"><Icon name="check" size={11} stroke={2.6} /></span>
          <b>{x.title}</b>
          <span class="desc">{x.desc}{x.kind === "pressure_advance" ? " " + t("Command: {cmd}.", { cmd: klipper ? "SET_PRESSURE_ADVANCE" : "M900 K / M572" }) : ""}</span>
        </button>
      {/each}
    </div>
    <div class="section-label">{t("Wizards with caliper measurement")}</div>
    <div class="tests">
      {#each WIZARDS as x (x.kind)}
        <button class="test" class:one={x.kind === "plyline_one"} class:active={kind === x.kind} aria-pressed={kind === x.kind} onclick={() => pick(x.kind)}>
          <span class="mark" aria-hidden="true"><Icon name="check" size={11} stroke={2.6} /></span>
          <b>{x.title}</b>
          <span class="desc">{x.desc}</span>
          {#if x.kind === "plyline_one" && kind === x.kind}
            <span class="sub">{t("100 × 60 × 44 mm. Use a 0.4 mm nozzle and firmware with PA support. This plate uses 0.2 mm layers, two walls, 15% infill and no supports, brim or adaptive PA. Check the printer’s PA after printing, especially if the preset uses zero.")}</span>
          {/if}
        </button>
        {#if x.kind === "plyline_one" && kind === x.kind}
          <PlylineOneSettings {schema} {current} />
        {/if}
      {/each}
    </div>
    {#if wizard && kind !== "plyline_one"}
      <div class="callout info">
        <Icon name="info" size={15} />
        <span>{t("The model will be placed on the plate. Print it with your usual settings, measure it with calipers and click “Enter measurements” in the calibration bar – the wizard will calculate new values and show them before applying.")}</span>
      </div>
    {:else if !wizard}
    <div class="range-card">
    <div class="range">
      <label>{t("From")} <input type="number" bind:value={start} step={step} /> {test.unit}</label>
      <label>{t("to")} <input type="number" bind:value={end} step={step} /> {test.unit}</label>
      <label>{t("every")} <input type="number" bind:value={step} min="0" step="any" /> {test.unit}</label>
    </div>
    <div class="sub count">
      {#if count >= 2}
        {tn(count, "{n} value: {a} … {b}|{n} values: {a} … {b}", { a: fmt(start), b: fmt(end) })} ·
        {test.perStep ? t("height approx. {h} mm", { h: fmt(count * test.perStep) }) : tn(count, "{n} plate|{n} plates")}
      {:else}
        {t("Enter a range with at least two values.")}
      {/if}
    </div>
    </div>
    <div class="sub">
      {t("The model will be placed on the plate with ready height ranges (visible in the object settings). Slice, print, then enter the best value in the calibration bar – it will go to the filament settings.")}
    </div>
    {/if}
    {#if error}<div class="callout err"><Icon name="warning" size={15} /><span>{error}</span></div>{/if}
  </div>
  {#snippet footer()}
    <span class="grow"></span>
    <button class="small" onclick={onclose}>{t("Cancel")}</button>
    <button class="primary small with-icon" onclick={create} disabled={busy || (!wizard && count < 2)}><Icon name="plus" size={14} />{t("Add to plate")}</button>
  {/snippet}
</PresetDialog>

<style>
  .content {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 18px 20px;
    box-sizing: border-box;
    min-width: 0;
  }
  .tests {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 8px;
  }
  .test {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 4px;
    text-align: left;
    padding: 10px 30px 10px 12px;
    border: 1px solid var(--card-line);
    border-radius: 12px;
    background: var(--card);
    cursor: pointer;
    transition:
      border-color 0.16s ease,
      background-color 0.16s ease,
      box-shadow 0.2s ease,
      transform 0.12s ease;
  }
  .test:hover {
    border-color: #313744;
    background: var(--hover);
  }
  .test.one {
    grid-column: 1 / -1;
  }
  .test b {
    font-weight: 600;
    font-size: 13px;
  }
  .test .desc {
    color: var(--muted);
    font-size: 12px;
    line-height: 1.4;
  }
  .test.active {
    border-color: rgba(245, 165, 36, 0.7);
    background: var(--accent-bg);
    box-shadow: 0 0 0 3px rgba(245, 165, 36, 0.1);
  }
  .test.active b {
    color: var(--accent-hi);
  }
  .mark {
    position: absolute;
    top: 10px;
    right: 10px;
    display: grid;
    place-items: center;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    border: 1.5px solid #3a404c;
    color: transparent;
    transition:
      background-color 0.16s ease,
      border-color 0.16s ease,
      color 0.16s ease,
      transform 0.25s var(--ease-spring);
  }
  .test.active .mark {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-ink);
    transform: scale(1.08);
  }
  .range-card {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: var(--radius);
  }
  .range {
    display: flex;
    flex-wrap: wrap;
    gap: 14px;
    align-items: center;
  }
  .range label {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
    color: var(--muted);
  }
  .range input {
    width: 76px;
    height: 30px;
    font-family: var(--mono);
    font-size: 12.5px;
    color: var(--text);
  }
  .test b,
  .test .desc {
    overflow-wrap: anywhere;
  }
  .sub {
    color: var(--muted);
    font-size: 12px;
    line-height: 1.45;
  }
  .count {
    font-variant-numeric: tabular-nums;
    color: var(--text);
  }
  .with-icon {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .grow {
    flex: 1;
  }
</style>
