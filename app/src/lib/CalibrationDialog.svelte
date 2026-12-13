<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Kalibracje: wybór testu i zakresu wartości; model trafia na płytę z gotowymi zakresami wysokości. -->
<script lang="ts">
  import PresetDialog from "./PresetDialog.svelte";
  import { api } from "./api";
  import type { CalibKind, CalibModel } from "./api";

  interface Props {
    onclose: () => void;
    oncreated: (model: CalibModel, title: string) => void;
    /** Bieżąca wartość ustawienia (z wybranych presetów i zmian). */
    current: (key: string) => unknown;
  }
  let { onclose, oncreated, current }: Props = $props();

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

  const TESTS: Test[] = [
    {
      kind: "temperature",
      title: "Wieża temperatur",
      unit: "°C",
      desc: "Sekcje po 10 mm, od najgorętszej na dole. Ocenisz nitkowanie, nawisy, połysk i łączenie warstw.",
      perStep: 10,
      defaults: () => {
        const t = round(num("nozzle_temperature", 210), 5);
        return { start: t - 15, end: t + 15, step: 5 };
      },
    },
    {
      kind: "flow",
      title: "Przepływ",
      unit: "",
      desc: "Osobne płytki 20 × 20 mm z różnym współczynnikiem przepływu. Wybierzesz najgładszą górną powierzchnię.",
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
      desc: "Pusta wieża 40 × 40 mm, PA rośnie co 2 mm. Typowo 0,02–0,1 dla direct drive, 0,3–1 dla bowdena.",
      perStep: 2,
      defaults: () => ({ start: 0, end: 0.1, step: 0.005 }),
    },
    {
      kind: "retraction",
      title: "Retrakcja",
      unit: "mm",
      desc: "Dwa słupki na wspólnej podstawie, długość retrakcji rośnie co 5 mm. Ocenisz nitki między słupkami.",
      perStep: 5,
      defaults: () => {
        const r = num("retraction_length", 0.8);
        return r > 2.5 ? { start: 1, end: 6, step: 0.5 } : { start: 0.2, end: 2, step: 0.2 };
      },
    },
  ];

  let kind = $state<CalibKind>("temperature");
  const test = $derived(TESTS.find((t) => t.kind === kind)!);
  let start = $state(0);
  let end = $state(0);
  let step = $state(1);
  let error = $state("");
  let busy = $state(false);

  function pick(k: CalibKind) {
    kind = k;
    const d = TESTS.find((t) => t.kind === k)!.defaults();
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

<PresetDialog title="Kalibracja" size="small" {onclose}>
  <div class="content">
    <div class="tests">
      {#each TESTS as t (t.kind)}
        <button class="test" class:active={kind === t.kind} onclick={() => pick(t.kind)}>
          <b>{t.title}</b>
          <span>{t.desc}{t.kind === "pressure_advance" ? (klipper ? " Polecenie: SET_PRESSURE_ADVANCE." : " Polecenie: M900 K / M572.") : ""}</span>
        </button>
      {/each}
    </div>
    <div class="range">
      <label>Od <input type="number" bind:value={start} step={step} /> {test.unit}</label>
      <label>do <input type="number" bind:value={end} step={step} /> {test.unit}</label>
      <label>co <input type="number" bind:value={step} min="0" step="any" /> {test.unit}</label>
    </div>
    <div class="sub">
      {#if count >= 2}
        {count} wartości: {fmt(start)} … {fmt(end)}{test.perStep ? ` · wysokość ok. ${fmt(count * test.perStep)} mm` : ` · ${count} płytek`}
      {:else}
        Podaj zakres z co najmniej dwiema wartościami.
      {/if}
    </div>
    <div class="sub">
      Model trafi na płytę z gotowymi zakresami wysokości (widać je w ustawieniach obiektu). Potnij, wydrukuj,
      a potem wpisz najlepszą wartość w pasku kalibracji – trafi do ustawień filamentu.
    </div>
    {#if error}<div class="err">{error}</div>{/if}
  </div>
  {#snippet footer()}
    <span class="grow"></span>
    <button class="small" onclick={onclose}>Anuluj</button>
    <button class="primary small" onclick={create} disabled={busy || count < 2}>Dodaj na płytę</button>
  {/snippet}
</PresetDialog>

<style>
  .content {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px 14px;
    width: min(560px, 90vw);
  }
  .tests {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }
  .test {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 4px;
    text-align: left;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: none;
    cursor: pointer;
  }
  .test span {
    color: var(--muted);
    font-size: 12px;
  }
  .test.active {
    border-color: var(--accent, #6aa9ff);
    background: rgba(106, 169, 255, 0.08);
  }
  .range {
    display: flex;
    gap: 12px;
    align-items: center;
  }
  .range input {
    width: 80px;
  }
  .sub {
    color: var(--muted);
    font-size: 12px;
  }
  .err {
    color: #ff8a8a;
    font-size: 12px;
  }
  .grow {
    flex: 1;
  }
</style>
