<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Objętości płukania przy zmianie filamentu: macierz z → na (mm³ albo mm filamentu),
     mnożnik, wyliczenie z kolorów jak w OrcaSlicerze i objętość bez macierzy (`prime_volume`). -->
<script lang="ts">
  import { untrack } from "svelte";
  import { t } from "./i18n.svelte";
  import PresetDialog from "./PresetDialog.svelte";
  import { autoMatrix, clampMultiplier, formatMatrix, parseMatrix, parseNumber, resizeMatrix, toMm, toMm3 } from "./flush";

  interface Props {
    /** Kolor, średnica filamentu [mm] i czy jest rozpuszczalny – każdego filamentu płyty. */
    colours: string[];
    diameters: number[];
    soluble: boolean[];
    /** Bieżące wartości ustawień. */
    matrix: string;
    multiplier: number;
    primeVolume: number;
    /** Objętość dyszy drukarki (`nozzle_volume`) – minimum dodawane przy wyliczaniu z kolorów. */
    nozzleVolume: number;
    onapply: (values: [string, unknown][]) => void;
    onclose: () => void;
  }
  let { colours, diameters, soluble, matrix, multiplier, primeVolume, nozzleVolume, onapply, onclose }: Props = $props();

  const n = $derived(colours.length);
  // Okno edytuje kopię ustawień z chwili otwarcia (zapis dopiero przyciskiem „Zastosuj”).
  const init = untrack(() => {
    const parsed = parseMatrix(matrix);
    const fromSettings = !!parsed && parsed.side >= colours.length;
    return {
      fromSettings,
      /** Wartości [mm³]; bez macierzy w ustawieniach – wyliczone z kolorów (jak w Orce). */
      values: parsed && fromSettings
        ? resizeMatrix(parsed.values, parsed.side, colours.length, primeVolume)
        : autoMatrix(colours, soluble, nozzleVolume),
      mult: clampMultiplier(multiplier),
      prime: primeVolume,
    };
  });
  const fromSettings = init.fromSettings;
  let values = $state<number[]>(init.values);
  let mult = $state(init.mult);
  let prime = $state(init.prime);
  let unit = $state<"mm3" | "mm">("mm3");

  const shown = (v: number, to: number) => {
    const x = unit === "mm" ? toMm(v, diameters[to]) : v;
    return String(Math.round(x * 10) / 10);
  };
  /** Wpisana wartość komórki; pusta albo niepoprawna – bez zmiany, pole wraca do wartości. */
  function setCell(input: HTMLInputElement, i: number, j: number) {
    const x = parseNumber(input.value);
    if (x !== null && x >= 0) {
      const v = unit === "mm" ? toMm3(x, diameters[j]) : x;
      values = values.map((old, k) => (k === i * n + j ? v : old));
    }
    input.value = shown(values[i * n + j] ?? 0, j);
  }
  // `prime_volume` w mm – długość filamentu 1 (objętość jest wspólna dla wszystkich).
  const primeShown = () =>
    String(Math.round((unit === "mm" ? toMm(prime, diameters[0]) : prime) * 10) / 10);
  function setPrime(input: HTMLInputElement) {
    const x = parseNumber(input.value);
    if (x !== null && x >= 0) prime = unit === "mm" ? toMm3(x, diameters[0]) : x;
    input.value = primeShown();
  }
  function auto() {
    values = autoMatrix(colours, soluble, nozzleVolume);
  }
  const unitLabel = $derived(unit === "mm" ? t("mm of filament {n}", { n: 1 }) : "mm³");
</script>

<PresetDialog title={t("Purge volumes")} size="small" {onclose}>
  <div class="form">
    <p class="hint">
      {t("How much filament the nozzle purges after a change from the filament in the row to the filament in the column. Dark to light needs the most. The volume goes to the prime tower, or partly into infill, supports or objects when purging into them is on.")}
    </p>
    {#if !fromSettings}
      <p class="hint note">{t("No matrix is set yet – the values below are calculated from the filament colours. Without a matrix every change purges the same volume (below).")}</p>
    {/if}
    <div class="row">
      <span>{t("Unit")}</span>
      <label class="radio"><input type="radio" bind:group={unit} value="mm3" /> mm³</label>
      <label class="radio"><input type="radio" bind:group={unit} value="mm" /> {t("mm of filament")}</label>
    </div>
    <div class="table-card">
      <table>
        <thead>
          <tr>
            <th class="corner" title={t("From (row) → to (column)")}>{t("from → to")}</th>
            {#each colours as c, j (j)}
              <th><span class="sw" style:background={c}>{j + 1}</span></th>
            {/each}
          </tr>
        </thead>
        <tbody>
          {#each colours as c, i (i)}
            <tr>
              <th><span class="sw" style:background={c}>{i + 1}</span></th>
              {#each colours as _, j (j)}
                <td>
                  {#if i === j}
                    <span class="diag">—</span>
                  {:else}
                    <input
                      type="text"
                      inputmode="decimal"
                      value={shown(values[i * n + j] ?? 0, j)}
                      title={t("{volume} mm³ ≈ {length} mm of filament {n}", {
                        volume: String(Math.round(values[i * n + j] ?? 0)),
                        length: String(Math.round(toMm(values[i * n + j] ?? 0, diameters[j]) * 10) / 10),
                        n: j + 1,
                      })}
                      onchange={(e) => setCell(e.currentTarget, i, j)}
                    />
                  {/if}
                </td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    <div class="row">
      <button class="ghost" onclick={auto} title={t("Calculate the volumes from the filament colours (OrcaSlicer formula) plus the printer's nozzle volume; soluble filaments are treated like support filaments.")}>{t("Calculate from colours")}</button>
      <label class="field">
        <span>{t("Multiplier")}</span>
        <input type="number" min="0" max="5" step="0.1" bind:value={mult} />
      </label>
    </div>
    <label class="field wide">
      <span>{t("Purge volume per filament change without a matrix")} ({unitLabel})</span>
      <input type="text" inputmode="decimal" value={primeShown()} onchange={(e) => setPrime(e.currentTarget)} />
    </label>
    <p class="hint">
      {t("Printers with separate nozzles (IDEX, tool changer) do not use the matrix – each change only primes the nozzle with this volume. Bambu Lab printers flush the matrix volume themselves in the change G-code; the tower gets this volume.")}
    </p>
  </div>
  {#snippet footer()}
    <button class="ghost" onclick={() => onapply([["flush_volumes_matrix", ""], ["prime_volume", prime]])} title={t("Remove the matrix – every change purges the volume per filament change")}>{t("No matrix")}</button>
    <div class="spacer"></div>
    <button class="ghost" onclick={onclose}>{t("Cancel")}</button>
    <button
      class="primary"
      onclick={() =>
        onapply([
          ["flush_volumes_matrix", formatMatrix(values)],
          ["flush_multiplier", clampMultiplier(mult)],
          ["prime_volume", Math.round(prime * 10) / 10],
        ])}>{t("Apply")}</button
    >
  {/snippet}
</PresetDialog>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 18px 20px;
  }
  .hint {
    font-size: 12px;
    line-height: 1.45;
    color: var(--muted);
    margin: 0;
  }
  .note {
    color: var(--accent);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 14px;
    font-size: 12.5px;
  }
  .radio {
    display: flex;
    align-items: center;
    gap: 5px;
  }
  .field {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
  }
  .field.wide {
    justify-content: space-between;
  }
  .field input {
    width: 90px;
  }
  .table-card {
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 12px;
    overflow: auto;
  }
  table {
    border-collapse: collapse;
    font-size: 12.5px;
    font-variant-numeric: tabular-nums;
  }
  th {
    color: var(--muted);
    font-size: 11px;
    font-weight: 600;
    padding: 6px 8px;
  }
  th.corner {
    text-align: left;
    white-space: nowrap;
  }
  td {
    padding: 4px 6px;
    border-top: 1px solid var(--card-line);
    text-align: center;
  }
  td input {
    width: 64px;
    text-align: right;
  }
  .diag {
    color: var(--muted);
  }
  .sw {
    display: inline-grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: 6px;
    color: #000;
    font-weight: 700;
    text-shadow: 0 0 2px #fff;
    border: 1px solid var(--card-line);
  }
  .spacer {
    flex: 1;
  }
</style>
