<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Narzędzie „Maluj”: tryb pędzla (szew / wymuszenie podpór / blokada podpór / gumka),
     promień pędzla, cofanie / ponawianie pociągnięć i czyszczenie malowania zaznaczonych obiektów. -->
<script lang="ts">
  import { t } from "./i18n.svelte";
  import type { PaintMode } from "./Viewport.svelte";
  import Icon from "./Icon.svelte";

  interface Props {
    mode: PaintMode;
    brush: number;
    /** Liczba pomalowanych trójkątów zaznaczonych obiektów (szew, podpory). */
    painted: { seam: number; support: number };
    /** Czy coś jest zaznaczone (czyszczenie dotyczy zaznaczenia). */
    hasSelection: boolean;
    onclear: (what: "seam" | "support") => void;
    /** Historia malowania: czy jest co cofnąć / ponowić. */
    canUndo: boolean;
    canRedo: boolean;
    onundo: () => void;
    onredo: () => void;
  }
  let { mode = $bindable(), brush = $bindable(), painted, hasSelection, onclear, canUndo, canRedo, onundo, onredo }: Props = $props();

  const MODES: { id: PaintMode; label: string; swatch: string }[] = $derived([
    { id: "seam", label: t("Seam"), swatch: "var(--paint-seam)" },
    { id: "enforce", label: t("Support enforcer"), swatch: "var(--paint-enforce)" },
    { id: "block", label: t("Support blocker"), swatch: "var(--paint-block)" },
    { id: "erase", label: t("Erase"), swatch: "transparent" },
  ]);
  const fill = $derived(`${(brush / 10) * 100}%`);
</script>

<div class="panel">
  <div class="title">
    <span class="ico"><Icon name="brush" size={14} /></span>
    <span>{t("Paint")}</span>
    <span class="history">
      <button disabled={!canUndo} onclick={onundo} title={t("Undo (Ctrl+Z)")} aria-label={t("Undo (Ctrl+Z)")}><Icon name="undo" size={15} /></button>
      <button disabled={!canRedo} onclick={onredo} title={t("Redo (Ctrl+Y)")} aria-label={t("Redo (Ctrl+Y)")}><Icon name="redo" size={15} /></button>
    </span>
  </div>
  <div class="modes" role="radiogroup" aria-label={t("Brush mode")}>
    {#each MODES as m (m.id)}
      <button role="radio" aria-checked={mode === m.id} class:active={mode === m.id} onclick={() => (mode = m.id)}>
        <span class="sw" class:erase={m.id === "erase"} style:background={m.swatch}></span>{m.label}
      </button>
    {/each}
  </div>
  <label class="brush">
    <span class="lbl">{t("Brush")}</span>
    <input type="range" min="0" max="10" step="0.5" bind:value={brush} style:--fill={fill} />
    <b>{brush === 0 ? t("1 triangle") : `${brush} mm`}</b>
  </label>
  <p class="hint">{t("Click or drag over a model. Shift erases, dragging off the model rotates the view. Ctrl+Z undoes a stroke.")}</p>
  <div class="buttons">
    <button disabled={!hasSelection || !painted.seam} onclick={() => onclear("seam")}><Icon name="trash" size={14} />{t("Clear seam")}</button>
    <button disabled={!hasSelection || !painted.support} onclick={() => onclear("support")}><Icon name="trash" size={14} />{t("Clear supports")}</button>
  </div>
</div>

<style>
  .panel {
    position: absolute;
    /* To samo miejsce co panel obiektu (który przy malowaniu jest ukryty). */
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
  }
  .history {
    display: flex;
    gap: 4px;
    margin-left: auto;
  }
  .history button {
    display: grid;
    place-items: center;
    width: 26px;
    height: 24px;
    padding: 0;
    border-radius: 7px;
    border: 1px solid #2a2f39;
    background: rgba(255, 255, 255, 0.035);
    color: #c3c9d2;
    cursor: pointer;
    transition:
      background-color 0.15s ease,
      color 0.15s ease;
  }
  .history button:hover:not(:disabled) {
    background: #20242d;
    color: var(--text);
  }
  .history button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .ico {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: 7px;
    background: var(--accent-bg);
    color: var(--accent);
  }
  .modes {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 5px;
  }
  .modes button {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    padding: 6px 8px;
    border-radius: 8px;
    border: 1px solid #2a2f39;
    background: rgba(255, 255, 255, 0.035);
    color: #c3c9d2;
    cursor: pointer;
    font-size: 12px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    transition:
      background-color 0.15s ease,
      border-color 0.15s ease,
      color 0.15s ease;
  }
  .modes button:hover {
    background: #20242d;
    color: var(--text);
  }
  .modes button.active {
    background: var(--accent-bg);
    border-color: rgba(245, 165, 36, 0.45);
    color: var(--text);
  }
  .sw {
    flex: none;
    width: 10px;
    height: 10px;
    border-radius: 3px;
  }
  .sw.erase {
    border: 1.5px dashed var(--muted);
  }
  .brush {
    display: grid;
    grid-template-columns: 52px 1fr 70px;
    align-items: center;
    gap: 8px;
    margin-top: 10px;
  }
  .lbl,
  .hint {
    color: var(--muted);
  }
  .brush b {
    font-family: var(--mono);
    font-size: 11.5px;
    font-weight: 500;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .brush input[type="range"] {
    appearance: none;
    -webkit-appearance: none;
    height: 18px;
    margin: 0;
    background: transparent;
    cursor: pointer;
  }
  .brush input[type="range"]::-webkit-slider-runnable-track {
    height: 5px;
    border-radius: 3px;
    background: linear-gradient(to right, var(--accent) var(--fill, 0%), #262b34 var(--fill, 0%));
  }
  .brush input[type="range"]::-webkit-slider-thumb {
    -webkit-appearance: none;
    width: 15px;
    height: 15px;
    margin-top: -5px;
    border-radius: 50%;
    background: var(--accent-hi);
    border: 3px solid var(--card);
    box-shadow: 0 0 0 1px var(--accent);
    transition: transform 0.15s var(--ease-spring);
  }
  .brush input[type="range"]:hover::-webkit-slider-thumb {
    transform: scale(1.15);
  }
  .hint {
    margin: 8px 0 0;
    font-size: 11.5px;
    line-height: 1.4;
  }
  .buttons {
    display: flex;
    gap: 6px;
    margin-top: 10px;
  }
  .buttons button {
    flex: 1 1 auto;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    padding: 5px 6px;
    border-radius: 8px;
    border: 1px solid #2a2f39;
    background: rgba(255, 255, 255, 0.035);
    color: #c3c9d2;
    cursor: pointer;
    font-size: 12px;
    white-space: nowrap;
  }
  .buttons button :global(svg) {
    color: var(--muted);
  }
  .buttons button:hover:not(:disabled) {
    background: #20242d;
    color: var(--text);
  }
  .buttons button:disabled {
    opacity: 0.45;
    cursor: default;
  }
</style>
