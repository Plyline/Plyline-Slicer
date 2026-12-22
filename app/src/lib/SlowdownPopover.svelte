<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Dymek przyczyny spowolnienia: ustawienia odpowiedzialne za przyczynę jako pola liczbowe,
     skąd pochodzi każda wartość, „W ustawieniach” i „Zastosuj i tnij”. Wartości filamentu innego niż
     pierwszy są tylko do odczytu (edytor ustawień zmienia ustawienia filamentu tylko pierwszego). -->
<script lang="ts">
  import { t } from "./i18n.svelte";
  import type { SettingInfo } from "./slowdown";
  import { REASON_COLOR, REASON_KEYS } from "./slowdown";

  interface Props {
    reason: number;
    title: string;
    setting: (key: string) => SettingInfo | null;
    onapply: (values: Record<string, number>) => void;
    onopensetting: (key: string) => void;
  }
  let { reason, title, setting, onapply, onopensetting }: Props = $props();

  const infos = $derived((REASON_KEYS[reason] ?? []).map(setting).filter((s): s is SettingInfo => !!s));
  const sources = $derived([...new Set(infos.map((s) => s.source))]);
  /** Pola do edycji (bez wartości innych filamentów). */
  const editable = $derived(infos.filter((s) => s.readonlyFilament === undefined));
  const readonlyFilament = $derived(infos.find((s) => s.readonlyFilament !== undefined)?.readonlyFilament);
  /** Wpisane wartości (tekst pól); brak wpisu = wartość z ustawień. */
  let draft = $state<Record<string, string>>({});
  let lastKey = $state("");

  function parsed(s: SettingInfo): number | null {
    const raw = draft[s.key];
    if (raw === undefined) return s.value;
    const n = Number(raw.trim().replace(",", "."));
    if (raw.trim() === "" || !Number.isFinite(n)) return null;
    if ((s.min !== undefined && n < s.min) || (s.max !== undefined && n > s.max)) return null;
    return n;
  }
  const changed = $derived(
    editable.filter((s) => {
      const v = parsed(s);
      return v !== null && Math.abs(v - s.value) > 1e-9;
    }),
  );
  const invalid = $derived(editable.some((s) => parsed(s) === null));

  function fmt(v: number): string {
    return String(Math.round(v * 1000) / 1000);
  }

  function apply() {
    if (invalid || changed.length === 0) return;
    onapply(Object.fromEntries(changed.map((s) => [s.key, parsed(s) as number])));
  }
</script>

<div class="pop" role="dialog" aria-label={title} style:--c={REASON_COLOR[reason]}>
  <div class="head">
    <b>{title}</b>
    {#if sources.length === 1}<span class="src">{sources[0]}</span>{/if}
  </div>
  <form onsubmit={(e) => { e.preventDefault(); apply(); }}>
    {#each infos as s (s.key)}
      {@const bad = parsed(s) === null}
      <label class="field" title={sources.length > 1 ? s.source : s.key}>
        <span class="name">{s.label}</span>
        <span class="ctl">
          <input
            type="text"
            inputmode="decimal"
            class:bad
            class:edited={changed.includes(s)}
            value={draft[s.key] ?? fmt(s.value)}
            readonly={s.readonlyFilament !== undefined}
            aria-label={s.label}
            aria-invalid={bad}
            onfocus={() => (lastKey = s.key)}
            oninput={(e) => (draft[s.key] = e.currentTarget.value)}
          />
          <span class="unit">{s.unit}</span>
        </span>
      </label>
      {#if changed.includes(s)}<span class="was">{t("Changed from {value}", { value: `${fmt(s.value)} ${s.unit}`.trim() })}</span>{/if}
    {/each}
    {#if sources.length > 1}<span class="src multi">{sources.join(" · ")}</span>{/if}
    {#if readonlyFilament !== undefined}
      <span class="note">{t("These lines print with filament {n}. Only filament 1 can be edited in the settings – change this value in the preset of filament {n}.", { n: readonlyFilament })}</span>
    {/if}
    {#if editable.length}
      <div class="actions">
        <button type="button" class="small" onclick={() => onopensetting(editable.some((s) => s.key === lastKey) ? lastKey : editable[0].key)}>{t("Open in settings")}</button>
        <button type="submit" class="primary small" disabled={invalid || changed.length === 0}>{t("Apply and slice")}</button>
      </div>
    {/if}
  </form>
</div>

<style>
  .pop {
    position: absolute;
    right: calc(100% + 22px);
    bottom: 0;
    z-index: 5;
    width: 290px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 13px 14px;
    background: rgba(24, 27, 34, 0.97);
    border: 1px solid color-mix(in srgb, var(--c) 70%, transparent);
    border-radius: 12px;
    box-shadow: 0 18px 40px -10px rgba(0, 0, 0, 0.7);
    font-size: 12.5px;
    animation: pop-in 0.18s var(--ease-out) both;
    cursor: auto;
    text-align: left;
  }
  /* Niewidoczny mostek nad odstępem do plakietki: wskaźnik przechodzi na dymek bez jego zamknięcia. */
  .pop::after {
    content: "";
    position: absolute;
    top: 0;
    bottom: 0;
    left: 100%;
    width: 24px;
  }
  @media (max-width: 1330px) {
    .pop {
      position: relative;
      right: auto;
      width: 100%;
      max-height: 25vh;
      overflow: auto;
    }
    .pop::after { display: none; }
  }
  @keyframes pop-in {
    from {
      opacity: 0;
      transform: translateX(6px);
    }
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 10px;
  }
  .head b {
    font-size: 13px;
  }
  .src {
    font-size: 11px;
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  form {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .field {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 10px;
  }
  .name {
    min-width: 0;
    line-height: 1.3;
  }
  .ctl {
    display: flex;
    align-items: center;
    gap: 5px;
    flex: none;
  }
  input {
    width: 60px;
    height: 30px;
    box-sizing: border-box;
    padding: 0 8px;
    text-align: right;
    font-family: var(--mono);
    font-variant-numeric: tabular-nums;
  }
  input.edited {
    border-color: var(--accent);
  }
  input.bad {
    border-color: var(--danger);
  }
  .unit {
    width: 40px;
    color: var(--muted);
    font-size: 11.5px;
  }
  .was {
    margin-top: -4px;
    font-size: 11px;
    color: var(--accent-hi);
    text-align: right;
  }
  .multi {
    white-space: normal;
  }
  .note {
    font-size: 11px;
    line-height: 1.4;
    color: var(--muted);
  }
  input[readonly] {
    color: var(--muted);
    border-style: dashed;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 2px;
  }
</style>
