<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Edytor ręcznej zmiennej wysokości warstw obiektu (jak „Variable layer height” w PrusaSlicerze
     i Orca): pionowy wykres wysokości warstwy od Z, pędzel (lewy – grubiej, prawy / Shift – cieniej),
     profil automatyczny, wygładzanie, reset i własna historia cofania (Ctrl+Z). -->
<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { t, tn } from "./i18n.svelte";
  import Icon from "./Icon.svelte";
  import type { Samples } from "./layerProfile";
  import { applyBrush, flatten, heightColor, layersOf, resample, sameSamples, smooth, toProfile, undoShortcut } from "./layerProfile";

  interface Props {
    name: string;
    /** Wysokość obiektu na stole [mm]. */
    top: number;
    /** Profil obiektu `[z0, h0, …]`; brak = stała wysokość warstwy. */
    profile: number[] | undefined;
    /** Wysokość warstwy, pierwszej warstwy i granice drukarki [mm]. */
    base: number;
    first: number;
    min: number;
    max: number;
    /** Jakość profilu automatycznego na start (0..1, 1 = najcieńsze warstwy). */
    quality: number;
    /** Zatwierdzona zmiana profilu (undefined = bez profilu). */
    onchange: (profile: number[] | undefined) => void;
    /** Próbki w trakcie edycji (do kolorowania modelu); null = koniec edycji. */
    onpreview: (s: Samples | null) => void;
    /** Profil automatyczny dla jakości 0..1. */
    onadaptive: (quality: number) => Promise<number[]>;
    onclose: () => void;
  }
  let { name, top, profile, base, first, min, max, quality, onchange, onpreview, onadaptive, onclose }: Props = $props();

  let samples = $state.raw<Samples>(resample(undefined, 1, 0.2));
  let dragging = $state(false);
  // Profil z zewnątrz (cofanie, inny obiekt, zmiana skali) – próbki od nowa, poza edycją.
  $effect(() => {
    const p = profile, tp = top, b = base;
    untrack(() => {
      if (!dragging) samples = resample(p, tp, b);
    });
  });

  // ---------- historia ----------
  let undoStack = $state.raw<(number[] | undefined)[]>([]);
  let redoStack = $state.raw<(number[] | undefined)[]>([]);
  // Inna wysokość obiektu (zmiana skali poza edytorem) – stare profile do niej nie pasują.
  let lastTop = untrack(() => top);
  $effect(() => {
    const tp = top;
    untrack(() => {
      if (Math.abs(tp - lastTop) > 1e-9) {
        lastTop = tp;
        undoStack = [];
        redoStack = [];
      }
    });
  });
  function commit(next: number[] | undefined) {
    undoStack = [...undoStack, profile].slice(-100);
    redoStack = [];
    onchange(next);
  }
  function undo() {
    if (!undoStack.length) return;
    redoStack = [...redoStack, profile];
    const prev = undoStack.at(-1);
    undoStack = undoStack.slice(0, -1);
    onchange(prev);
  }
  function redo() {
    if (!redoStack.length) return;
    undoStack = [...undoStack, profile];
    const next = redoStack.at(-1);
    redoStack = redoStack.slice(0, -1);
    onchange(next);
  }
  /** Fokus w polu, w którym się pisze (suwaki i pola wyboru się nie liczą). */
  function typingIn(el: EventTarget | null): boolean {
    if (!(el instanceof HTMLElement)) return false;
    if (el.isContentEditable || el.tagName === "TEXTAREA" || el.tagName === "SELECT") return true;
    return el instanceof HTMLInputElement && !["range", "checkbox", "radio", "button"].includes(el.type);
  }
  function onkey(e: KeyboardEvent) {
    const action = undoShortcut(e, {
      typing: typingIn(e.target) || typingIn(document.activeElement),
      modal: !!document.querySelector('[aria-modal="true"], dialog[open]'),
      dragging,
    });
    if (!action) return;
    (action === "undo" ? undo : redo)();
    e.preventDefault();
    e.stopImmediatePropagation();
  }

  // ---------- wykres ----------
  let w = $state(260);
  let h = $state(320);
  const M = { l: 40, r: 10, t: 8, b: 22 };
  const lo = $derived(Math.max(0, min - (max - min) * 0.08));
  const hi = $derived(max + (max - min) * 0.08);
  const xOf = (v: number) => M.l + ((v - lo) / Math.max(1e-9, hi - lo)) * Math.max(1, w - M.l - M.r);
  const yOf = (z: number) => M.t + (1 - z / Math.max(1e-9, top)) * Math.max(1, h - M.t - M.b);
  const zOf = (y: number) => Math.min(top, Math.max(0, (1 - (y - M.t) / Math.max(1, h - M.t - M.b)) * top));

  /** Krzywa profilu (najwyżej ~2 punkty na piksel wysokości). */
  const curve = $derived.by(() => {
    const n = samples.h.length;
    const every = Math.max(1, Math.floor(n / Math.max(50, h * 2)));
    let d = "";
    for (let i = 0; i < n; i += every) d += `${d ? "L" : "M"}${xOf(samples.h[i]).toFixed(1)},${yOf(i * samples.step).toFixed(1)}`;
    d += `L${xOf(samples.h[n - 1]).toFixed(1)},${yOf(top).toFixed(1)}`;
    return d;
  });
  const area = $derived(`${curve}L${M.l},${yOf(top).toFixed(1)}L${M.l},${yOf(0).toFixed(1)}Z`);
  const gradStops = $derived(
    [0, 0.25, 0.5, 0.75, 1].map((f) => {
      const c = heightColor(min + (max - min) * f, min, max);
      return { off: f, color: `rgb(${c.map((v) => Math.round(v * 255)).join(",")})` };
    }),
  );
  /** Podziałka Z: ~6 kresek, krok 1/2/5 × 10^n. */
  const zTicks = $derived.by(() => {
    const raw = top / 6;
    const p = 10 ** Math.floor(Math.log10(Math.max(raw, 1e-6)));
    const step = [1, 2, 5, 10].map((k) => k * p).find((s) => s >= raw) ?? raw;
    const out: number[] = [];
    for (let z = 0; z <= top + 1e-9; z += step) out.push(z);
    return out;
  });
  const fmt = (v: number, d = 2) => String(Math.round(v * 10 ** d) / 10 ** d);

  const layerCount = $derived(layersOf(dragging || profile ? flatten(samples) : undefined, top, first, base, min, max).length);
  const plainCount = $derived(layersOf(undefined, top, first, base, min, max).length);

  // ---------- pędzel ----------
  let radius = $state(3);
  let cursor = $state<number | null>(null);
  let cursorH = $derived(cursor === null ? null : samples.h[Math.min(samples.h.length - 1, Math.round(cursor / samples.step))]);
  let dir = $state(0);
  let frame = 0;
  let last = 0;
  /** Próbki na początku przeciągania (bez zmian = bez zatwierdzania). */
  let startSamples: Samples | null = null;
  let svg: SVGSVGElement;

  function zFromEvent(e: PointerEvent | WheelEvent): number {
    const r = svg.getBoundingClientRect();
    return zOf(((e.clientY - r.top) / r.height) * h);
  }
  function down(e: PointerEvent) {
    if ((e.button !== 0 && e.button !== 2) || working) return;
    e.preventDefault();
    svg.setPointerCapture(e.pointerId);
    dir = e.button === 2 || e.shiftKey ? -1 : 1;
    cursor = zFromEvent(e);
    dragging = true;
    startSamples = resample(profile, top, base);
    samples = { step: startSamples.step, h: startSamples.h.slice() };
    last = performance.now();
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(tick);
  }
  function tick(now: number) {
    const dt = Math.min(0.1, (now - last) / 1000);
    last = now;
    if (cursor !== null && dir !== 0) {
      // Pełny zakres grubości w ~1,5 s trzymania przycisku.
      applyBrush(samples, cursor, radius, (dir * (max - min) * dt) / 1.5, min, max);
      samples = { step: samples.step, h: samples.h };
      onpreview(samples);
    }
    frame = requestAnimationFrame(tick);
  }
  function move(e: PointerEvent) {
    cursor = zFromEvent(e);
    if (dir !== 0 && e.shiftKey && dir > 0) dir = -1;
  }
  function up(e: PointerEvent) {
    if (!dragging) return;
    cancelAnimationFrame(frame);
    if (svg.hasPointerCapture(e.pointerId)) svg.releasePointerCapture(e.pointerId);
    dir = 0;
    dragging = false;
    onpreview(null);
    const start = startSamples;
    startSamples = null;
    // Klik bez zmiany (np. pędzel przy granicy) nie tworzy płaskiego profilu, który
    // zastąpiłby zakresy wysokości i automatyczną wysokość warstw.
    if (start && sameSamples(samples, start, 1e-6)) {
      samples = resample(profile, top, base);
      return;
    }
    commit(toProfile(samples));
  }
  function wheel(e: WheelEvent) {
    e.preventDefault();
    radius = Math.min(20, Math.max(0.5, Math.round((radius - Math.sign(e.deltaY) * 0.5) * 2) / 2));
    cursor = zFromEvent(e);
  }
  // Kółko z preventDefault – zwykły onwheel w Svelte jest pasywny.
  $effect(() => {
    const el = svg;
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
  });
  onDestroy(() => {
    cancelAnimationFrame(frame);
    onpreview(null);
  });

  // ---------- przyciski ----------
  let q = $state(untrack(() => Math.round(quality * 100)));
  let smoothRadius = $state(2);
  let keepMin = $state(true);
  let working = $state(false);
  let error = $state("");

  let closed = false;
  onDestroy(() => (closed = true));

  async function adaptive() {
    // Wynik dotyczy obiektu w tym stanie: inna wysokość albo zmieniony w międzyczasie
    // profil (cofanie, inny obiekt) albo zamknięty panel – wynik jest odrzucany.
    const atTop = top;
    const atProfile = profile;
    working = true;
    error = "";
    try {
      const p = await onadaptive(q / 100);
      if (closed || top !== atTop || profile !== atProfile) return;
      commit(p);
    } catch (e) {
      if (!closed) error = String(e);
    } finally {
      working = false;
    }
  }
  function doSmooth() {
    // Bez profilu nie ma czego wygładzać (stała wysokość zastąpiłaby zakresy i automat).
    if (!profile?.length) return;
    commit(toProfile(smooth(samples, smoothRadius, keepMin, min, max)));
  }
</script>

<svelte:window onkeydown={onkey} />

<div class="panel">
  <div class="title">
    <span class="ico"><Icon name="layers" size={14} /></span>
    <span class="name" title={name}>{t("Variable layer height")}</span>
    <span class="history">
      <button disabled={!undoStack.length} onclick={undo} title={t("Undo (Ctrl+Z)")} aria-label={t("Undo (Ctrl+Z)")}><Icon name="undo" size={15} /></button>
      <button disabled={!redoStack.length} onclick={redo} title={t("Redo (Ctrl+Y)")} aria-label={t("Redo (Ctrl+Y)")}><Icon name="redo" size={15} /></button>
      <button onclick={onclose} title={t("Close")} aria-label={t("Close")}><Icon name="close" size={15} /></button>
    </span>
  </div>
  <div class="stats">
    <span>{tn(layerCount, "{n} layer|{n} layers")}</span>
    <span class="muted">{t("uniform: {n}", { n: plainCount })}</span>
    {#if cursor !== null && cursorH !== null}<span class="mono">Z {fmt(cursor)} · {fmt(cursorH, 3)} mm</span>{/if}
  </div>

  <div class="chart" bind:clientWidth={w} bind:clientHeight={h}>
    <svg
      bind:this={svg}
      width={w}
      height={h}
      role="application"
      aria-label={t("Layer height along the object height")}
      onpointerdown={down}
      onpointermove={move}
      onpointerup={up}
      onpointercancel={up}
      onpointerleave={() => !dragging && (cursor = null)}
      oncontextmenu={(e) => e.preventDefault()}
    >
      <defs>
        <linearGradient id="lh-grad" gradientUnits="userSpaceOnUse" x1={xOf(min)} y1="0" x2={xOf(max)} y2="0">
          {#each gradStops as s (s.off)}<stop offset={s.off} stop-color={s.color} />{/each}
        </linearGradient>
      </defs>
      {#each zTicks as z (z)}
        <line class="grid" x1={M.l} x2={w - M.r} y1={yOf(z)} y2={yOf(z)} />
        <text class="tick" x={M.l - 5} y={yOf(z) + 3.5} text-anchor="end">{fmt(z, 1)}</text>
      {/each}
      {#each [min, base, max] as v, i (i)}
        <line class={i === 1 ? "base" : "limit"} x1={xOf(v)} x2={xOf(v)} y1={M.t} y2={h - M.b} />
        <text class="tick" x={xOf(v)} y={h - 7} text-anchor={i === 0 ? "start" : i === 2 ? "end" : "middle"}>{fmt(v, 2)}</text>
      {/each}
      {#if cursor !== null}
        <rect class="brush" x={M.l} width={Math.max(0, w - M.l - M.r)} y={yOf(Math.min(top, cursor + radius))} height={Math.max(1, yOf(Math.max(0, cursor - radius)) - yOf(Math.min(top, cursor + radius)))} />
        <line class="cursor" x1={M.l} x2={w - M.r} y1={yOf(cursor)} y2={yOf(cursor)} />
      {/if}
      <path class="area" d={area} fill="url(#lh-grad)" />
      <path class="curve" d={curve} stroke="url(#lh-grad)" />
      <rect class="first" x={M.l} width={Math.max(0, w - M.l - M.r)} y={yOf(Math.min(first, top))} height={Math.max(0, yOf(0) - yOf(Math.min(first, top)))} />
    </svg>
  </div>
  <p class="hint">{t("Hold the left button over the chart for thicker layers, the right button or Shift for thinner. The wheel changes the brush size.")}</p>

  <label class="row">
    <span class="lbl">{t("Brush")}</span>
    <input type="range" min="0.5" max="20" step="0.5" bind:value={radius} style:--fill={`${((radius - 0.5) / 19.5) * 100}%`} />
    <b>{radius} mm</b>
  </label>
  <div class="row">
    <button class="act" disabled={working} onclick={adaptive} title={t("Layer heights computed from the slope of the model surface")}><Icon name="wand" size={14} />{t("Adaptive")}</button>
    <input type="range" min="0" max="100" step="5" bind:value={q} title={t("Quality: higher = thinner layers")} style:--fill={`${q}%`} />
    <b title={t("Quality: higher = thinner layers")}>{q}%</b>
  </div>
  <div class="row">
    <button class="act" disabled={!profile?.length || working} onclick={doSmooth}><Icon name="refresh" size={14} />{t("Smooth")}</button>
    <input type="range" min="0.5" max="10" step="0.5" bind:value={smoothRadius} title={t("Smoothing radius")} style:--fill={`${((smoothRadius - 0.5) / 9.5) * 100}%`} />
    <b title={t("Smoothing radius")}>{smoothRadius} mm</b>
  </div>
  <div class="row foot">
    <label class="check" title={t("Smoothing never makes a layer thicker, thin areas with details stay thin")}><input type="checkbox" bind:checked={keepMin} /> {t("keep minimum")}</label>
    <button class="act" disabled={!profile} onclick={() => commit(undefined)}><Icon name="trash" size={14} />{t("Reset")}</button>
  </div>
  {#if error}<p class="error">{error}</p>{/if}
</div>

<style>
  .panel {
    position: absolute;
    /* Miejsce panelu obiektu (który przy edycji wysokości warstw jest ukryty). */
    left: 66px;
    bottom: 12px;
    top: 60px;
    width: min(300px, calc(50% - 82px));
    display: flex;
    flex-direction: column;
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
    margin-bottom: 6px;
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
    flex: 1;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .history {
    display: flex;
    gap: 2px;
  }
  .history button {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    padding: 0;
    border: none;
    border-radius: 7px;
    background: transparent;
    color: var(--muted);
    cursor: pointer;
  }
  .history button:hover:not(:disabled) {
    background: #20242d;
    color: var(--text);
  }
  .history button:disabled {
    opacity: 0.35;
    cursor: default;
  }
  .stats {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 10px;
    font-size: 11.5px;
    margin-bottom: 6px;
  }
  .muted,
  .lbl {
    color: var(--muted);
  }
  .mono {
    margin-left: auto;
    font-family: var(--mono);
    font-size: 11px;
    color: var(--text);
  }
  .chart {
    position: relative;
    flex: 1 1 auto;
    min-height: 140px;
    border-radius: 8px;
    background: rgba(0, 0, 0, 0.18);
    overflow: hidden;
  }
  .chart svg {
    position: absolute;
    inset: 0;
    cursor: ns-resize;
    touch-action: none;
    user-select: none;
  }
  .grid {
    stroke: #272c36;
    stroke-width: 1;
  }
  .limit {
    stroke: #3a404c;
    stroke-dasharray: 2 3;
  }
  .base {
    stroke: #6b7280;
    stroke-dasharray: 4 3;
  }
  .tick {
    fill: var(--muted);
    font-family: var(--mono);
    font-size: 9.5px;
  }
  .area {
    opacity: 0.22;
  }
  .curve {
    fill: none;
    stroke-width: 2;
    stroke-linejoin: round;
  }
  .first {
    fill: rgba(255, 255, 255, 0.08);
  }
  .brush {
    fill: rgba(245, 165, 36, 0.12);
  }
  .cursor {
    stroke: var(--accent);
    stroke-width: 1;
  }
  .hint {
    margin: 6px 0 4px;
    color: var(--muted);
    font-size: 11px;
    line-height: 1.35;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 6px;
  }
  .row input[type="range"] {
    flex: 1;
    min-width: 0;
  }
  .row b {
    min-width: 44px;
    text-align: right;
    font-family: var(--mono);
    font-size: 11px;
    font-weight: 500;
  }
  .lbl {
    width: 86px;
  }
  .foot {
    justify-content: space-between;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 6px;
    cursor: pointer;
  }
  .act {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    width: 86px;
    justify-content: center;
    padding: 5px 6px;
    border-radius: 8px;
    border: 1px solid #2a2f39;
    background: rgba(255, 255, 255, 0.035);
    color: #c3c9d2;
    cursor: pointer;
    font-size: 12px;
    white-space: nowrap;
  }
  .act:hover:not(:disabled) {
    background: #20242d;
    border-color: #343a46;
    color: var(--text);
  }
  .act:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .act :global(svg) {
    color: var(--muted);
  }
  .error {
    margin: 6px 0 0;
    color: var(--danger, #ff6b6b);
    font-size: 11.5px;
  }
</style>
