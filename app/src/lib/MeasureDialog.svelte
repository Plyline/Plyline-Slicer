<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Kreator kalibracji: pomiary wydruku testowego → nowe wartości ustawień (do zatwierdzenia). -->
<script lang="ts">
  import PresetDialog from "./PresetDialog.svelte";
  import Icon from "./Icon.svelte";
  import type { CalibKind, RangeSettings, SettingDef } from "./api";
  import { computeWizard, paAtHeight, plylineOneBands, wizardFields } from "./wizards";
  import { t } from "./i18n.svelte";
  import {
    AXIS_THRESHOLD_PCT,
    axisAdvice,
    axisConfigText,
    axisErrorPct,
    correctedAxisValue,
    roundAxisValue,
    type Firmware,
  } from "./axisCalib";

  interface Props {
    kind: CalibKind;
    ranges?: RangeSettings[];
    schema: SettingDef[];
    title: string;
    current: (key: string) => unknown;
    onapply: (values: [string, number][]) => void;
    onsave?: (values: [string, number][]) => Promise<void>;
    onclose: () => void;
  }
  let { kind, ranges = [], schema, title, current, onapply, onsave, onclose }: Props = $props();

  const fields = $derived(wizardFields(kind));
  let review = $state<HTMLDivElement>();
  let input = $state<Record<string, number | null>>({});
  const bands = $derived(plylineOneBands(ranges));
  let paHeight = $state("");
  const invalidHeight = $derived(paHeight.trim() !== "" && input.pa == null);
  const result = $derived(computeWizard(kind, input, current));
  const show = (v: unknown) => (typeof v === "number" ? String(+v.toFixed(4)).replace(".", ",") : v == null ? "—" : String(v));
  let skip = $state<Record<string, boolean>>({});
  const chosen = $derived(result.changes.filter((c) => !skip[c.key] && Math.abs(c.to - c.from) > 1e-9));
  const outside = $derived(chosen.find((c) => {
    const def = schema.find((d) => d.key === c.key);
    return !Number.isFinite(c.to) || c.to < (def?.min ?? -Infinity) || c.to > (def?.max ?? Infinity);
  }));
  let saving = $state(false);
  let saveError = $state("");
  const disabled = $derived(saving || invalidHeight || !!result.error || !!outside || !chosen.length);
  const values = () => chosen.map((c): [string, number] => [c.key, c.to]);
  async function save() {
    if (disabled || !onsave) return;
    saving = true;
    saveError = "";
    try {
      await onsave(values());
    } catch (e) {
      saveError = t("Save error: {error}", { error: String(e) });
    } finally {
      saving = false;
    }
  }

  // Kalibracja osi drukarki (tylko wyświetlenie i kopiowanie – nic nie trafia do drukarki).
  const AXIS_KEY = "plyline.axisCalib";
  const loadAxis = (): { fw: Firmware; x: number | null; y: number | null } => {
    try {
      const v = JSON.parse(localStorage.getItem(AXIS_KEY) ?? "{}");
      return { fw: v.fw === "marlin" ? "marlin" : "klipper", x: v.x ?? null, y: v.y ?? null };
    } catch {
      return { fw: "klipper", x: null, y: null };
    }
  };
  const saved = loadAxis();
  let firmware = $state<Firmware>(saved.fw);
  let curX = $state<number | null>(saved.x);
  let curY = $state<number | null>(saved.y);
  let copied = $state(false);
  $effect(() => {
    try {
      localStorage.setItem(AXIS_KEY, JSON.stringify({ fw: firmware, x: curX, y: curY }));
    } catch {
      /* brak localStorage */
    }
  });
  const signedPct = (v: number) => `${v >= 0 ? "+" : ""}${v.toFixed(2).replace(".", ",")}%`;
  const axes = $derived.by(() => {
    const sc = result.axisScale;
    if (!sc) return null;
    const row = (name: string, ratio: number, cur: number | null) => {
      const err = axisErrorPct(ratio);
      const next = typeof cur === "number" ? correctedAxisValue(firmware, cur, ratio) : NaN;
      return { name, err, cur, next: Number.isFinite(next) ? roundAxisValue(firmware, next) : null, fix: Math.abs(err) > AXIS_THRESHOLD_PCT };
    };
    const x = row("X", sc.x, curX);
    const y = row("Y", sc.y, curY);
    const advice = axisAdvice(x.err, y.err);
    const config = axisConfigText(firmware, x.fix ? x.next : null, y.fix ? y.next : null);
    return { rows: [x, y], advice, config, ex: signedPct(x.err), ey: signedPct(y.err) };
  });
  async function copyConfig(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      copied = true;
      setTimeout(() => (copied = false), 1500);
    } catch {
      /* schowek niedostępny */
    }
  }
</script>

<PresetDialog title={t("Measurements: {title}", { title })} size="small" onclose={() => { if (!saving) onclose(); }}>
  <div class="content" inert={saving}>
    <p class="sub">{t("Enter the dimensions measured with calipers on the cooled print (mm, to 0.01).")}</p>
    {#if kind === "plyline_one" && bands.length}
      <div class="fields card">
        <span class="sub" id="pa-guide">{t("Measure from the top surface where the tower starts. Long marks are at {a}, {b} and {c} mm. Enter a height or choose a band.", {
          a: bands[0].from, b: bands[5]?.from, c: bands[10]?.from,
        })}</span>
        <label class="pa">
          <span>{t("Height of the best PA corner (mm)")}</span>
          <input type="text" inputmode="decimal" aria-describedby="pa-guide" aria-invalid={invalidHeight}
            placeholder={`${bands[0].from}–${bands[bands.length - 1].to} mm`}
            value={paHeight} oninput={(e) => {
              paHeight = e.currentTarget.value;
              input.pa = paAtHeight(bands, paHeight) ?? null;
            }} />
        </label>
        <label class="pa">
          <span>{t("PA band above the base")}</span>
          <select bind:value={input.pa} onchange={() => paHeight = ""}>
            <option value={null}>–</option>
            {#each bands as s}
              <option value={s.value}>{s.from}–{s.to} mm · PA {show(s.value)}</option>
            {/each}
          </select>
        </label>
        {#if invalidHeight}
          <span role="alert" class="warn">{t("Enter a height from {min} mm up to, but below, {max} mm, with up to two decimal places.", {
            min: bands[0].from, max: bands[bands.length - 1].to,
          })}</span>
        {/if}
      </div>
    {/if}
    <div class="fields card">
      {#each fields as f (f.id)}
        {#if f.section}<b>{f.section}</b>{/if}
        <label title={f.hint ?? ""}>
          <span>{f.label}</span>
          <input type="number" step="0.01" min="0" placeholder={String(f.nominal ?? "")} bind:value={input[f.id]} />
          <em>{f.nominal != null ? t("nominal {v}", { v: show(f.nominal) }) : ""}</em>
        </label>
      {/each}
    </div>
    {#if result.error}
      <div class="callout info" bind:this={review} tabindex="-1"><Icon name="info" size={15} /><span>{result.error}</span></div>
    {:else}
      {#if result.details.length}
        <ul class="details">{#each result.details as d}<li>{d}</li>{/each}</ul>
      {/if}
      <div class="table-card" bind:this={review} tabindex="-1">
      <table>
        <thead><tr><th></th><th>{t("Setting")}</th><th>{t("Current value")}</th><th>{t("New value")}</th></tr></thead>
        <tbody>
          {#each result.changes as c (c.key)}
            <tr>
              <td><input type="checkbox" aria-label={c.label} checked={!skip[c.key]} onchange={(e) => (skip = { ...skip, [c.key]: !e.currentTarget.checked })} /></td>
              <td title={c.key}>{c.label}</td>
              <td>{show(c.from)} {c.unit}</td>
              <td class="new"><b>{show(c.to)}</b> {c.unit}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      </div>
      {#if outside}<div class="callout warn">{t("Check the measurements. The result for {field} is outside the allowed range.", { field: outside.label })}</div>{/if}
      {#each result.warnings as w}<div class="callout warn"><Icon name="warning" size={15} /><span>{w}</span></div>{/each}
      {#if axes}
        <details class="axes card">
          <summary>{t("Printer axis calibration (optional)")}</summary>
          <div class="axes-body">
            <p class="sub">
              {t("Corrects the printer itself (rotation_distance in Klipper, steps/mm in Marlin), not the slicer. Only correct an axis if its error is repeatable and larger than typical shrinkage (over 0.5%). Do not combine it with the shrinkage and compensation values above from the same print: correct the axes first, print the test again, then set shrinkage from the new measurement.")}
            </p>
            {#if axes.advice === "small"}
              <div class="callout info"><Icon name="info" size={15} /><span>{t("Both axes are within ±0.5% (X {x}, Y {y}) – this is normal shrinkage. Leave the axes alone and use the shrinkage setting.", { x: axes.ex, y: axes.ey })}</span></div>
            {:else if axes.advice === "uniform"}
              <div class="callout warn"><Icon name="warning" size={15} /><span>{t("X and Y are off by a similar amount (X {x}, Y {y}) – this is most likely filament shrinkage, not steps. Use the shrinkage setting instead of changing the axes.", { x: axes.ex, y: axes.ey })}</span></div>
            {:else}
              <div class="callout warn"><Icon name="warning" size={15} /><span>{t("X and Y are off by different amounts (X {x}, Y {y}) – an axis error (steps, belt, pulley) is likely. Check belt tension first and correct only the axis with the large error.", { x: axes.ex, y: axes.ey })}</span></div>
            {/if}
            <label>
              <span>{t("Firmware")}</span>
              <select class="fw" bind:value={firmware}>
                <option value="klipper">{t("Klipper (rotation_distance)")}</option>
                <option value="marlin">{t("Marlin (steps/mm, M92)")}</option>
              </select>
            </label>
            <label>
              <span>{t("Current value X")}</span>
              <input type="number" step="0.001" min="0" bind:value={curX} />
              <em></em>
            </label>
            <label>
              <span>{t("Current value Y")}</span>
              <input type="number" step="0.001" min="0" bind:value={curY} />
              <em></em>
            </label>
            <p class="sub">
              {firmware === "klipper"
                ? t("Klipper: rotation_distance from [stepper_x] and [stepper_y] in printer.cfg.")
                : t("Marlin: send M503 and read the M92 line (steps per mm).")}
            </p>
            <div class="table-card">
              <table>
                <thead><tr><th>{t("Axis")}</th><th>{t("Error")}</th><th>{t("Current value")}</th><th>{t("New value")}</th></tr></thead>
                <tbody>
                  {#each axes.rows as r (r.name)}
                    <tr>
                      <td>{r.name}</td>
                      <td>{signedPct(r.err)}</td>
                      <td>{show(r.cur)}</td>
                      <td class="new">
                        {#if r.next == null}—{:else if r.fix}<b>{show(r.next)}</b>{:else}<span class="muted">{t("no change needed")}</span>{/if}
                      </td>
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
            {#if axes.config}
              <pre class="config">{axes.config}</pre>
              <div class="row">
                <span class="sub grow">
                  {firmware === "klipper"
                    ? t("Paste into printer.cfg and run FIRMWARE_RESTART.")
                    : t("Send from the printer terminal; M500 saves to EEPROM.")}
                </span>
                <button class="small with-icon" onclick={() => copyConfig(axes.config)}>
                  <Icon name={copied ? "check" : "copy"} size={14} />{copied ? t("Copied") : t("Copy")}
                </button>
              </div>
            {:else if axes.rows.some((r) => r.fix)}
              <p class="sub">{t("Enter the current values to see the corrected ones.")}</p>
            {/if}
            <p class="sub">
              {t("On CoreXY printers (e.g. Bambu Lab, Voron) both motors move X and Y together – a different error in X and Y is a belt problem, not steps. Nothing is sent to the printer.")}
            </p>
          </div>
        </details>
      {/if}
      <p class="sub">
        {onsave
          ? t("Saving updates PA and shrinkage in the active filament profile and compensations in the active process profile. System profiles are copied and the copies become active.")
          : t("The new values go to the settings changes – save the filament preset (shrinkage, flow) or process preset (compensations) to keep them. Ideally print the test again and check the result.")}
      </p>
    {/if}
  </div>
  {#snippet footer()}
    <div class="actions">
      {#if saveError}<div class="callout warn" role="alert">{saveError}</div>{/if}
      {#if kind === "plyline_one" && (result.changes.length || Object.keys(input).length)}
        <button class="small" disabled={saving} onclick={() => { review?.focus(); review?.scrollIntoView({ block: "center" }); }}>{t("Review changes…")}</button>
      {/if}
      <span class="grow"></span>
      <button class="small" disabled={saving} onclick={onclose}>{t("Cancel")}</button>
      {#if onsave}
        <button class="small" {disabled} onclick={() => onapply(values())}>{t("Apply only")}</button>
      {/if}
      <button class="primary small with-icon" {disabled} onclick={onsave ? save : () => onapply(values())}>
        <Icon name="check" size={14} />{onsave ? t("Save to profiles") : t("Apply")}
      </button>
    </div>
  {/snippet}
</PresetDialog>

<style>
  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    width: 100%;
    min-width: 0;
  }
  .actions .warn {
    flex-basis: 100%;
    overflow-wrap: anywhere;
  }
  .content {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 18px 20px;
    box-sizing: border-box;
    min-width: 0;
  }
  .card {
    padding: 10px 12px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: var(--radius);
  }
  .fields {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .pa {
    grid-template-columns: 1fr 202px;
  }
  .fields b {
    font-size: 13px;
    color: var(--accent-hi);
  }
  label + b {
    margin-top: 8px;
  }
  label {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 96px 96px;
    gap: 10px;
    align-items: center;
    font-size: 12.5px;
  }
  label input {
    width: 100%;
    height: 30px;
    box-sizing: border-box;
    font-family: var(--mono);
    font-size: 12.5px;
  }
  label em {
    color: var(--muted);
    font-style: normal;
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }
  .table-card {
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 12px;
    overflow: hidden;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
  }
  th {
    text-align: left;
    color: var(--muted);
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    padding: 8px 10px;
    background: rgba(255, 255, 255, 0.015);
  }
  td {
    padding: 7px 10px;
    border-top: 1px solid var(--card-line);
  }
  tbody tr {
    transition: background-color 0.15s ease;
  }
  tbody tr:hover {
    background: var(--hover);
  }
  td.new b {
    color: var(--accent);
    font-weight: 600;
  }
  .details {
    margin: 0;
    padding-left: 18px;
    font-size: 12px;
    color: var(--muted);
    line-height: 1.5;
  }
  .sub {
    color: var(--muted);
    font-size: 12px;
    line-height: 1.45;
    margin: 0;
  }
  .with-icon {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .grow {
    flex: 1;
  }
  .axes {
    padding: 0;
  }
  .axes summary {
    cursor: pointer;
    padding: 10px 12px;
    font-size: 12.5px;
    font-weight: 600;
  }
  .axes-body {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 0 12px 12px;
  }
  .axes select.fw {
    grid-column: span 2;
    height: 30px;
    font-size: 12.5px;
  }
  .config {
    margin: 0;
    padding: 8px 10px;
    font-family: var(--mono);
    font-size: 12px;
    background: var(--bg, rgba(0, 0, 0, 0.2));
    border: 1px solid var(--card-line);
    border-radius: 8px;
    white-space: pre-wrap;
    user-select: text;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .muted {
    color: var(--muted);
  }
</style>
