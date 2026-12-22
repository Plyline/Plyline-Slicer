<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Podgląd po cięciu: legenda (typy linii z czasem i filamentem albo gradient), karta warstwy
     (dlaczego warstwa jest wolniejsza, z dymkiem ustawień), pionowy suwak zakresu warstw z paskiem
     przyczyn spowolnień i poziomy suwak ścieżek w najwyższej warstwie. -->
<script lang="ts">
  import { t, tn } from "./i18n.svelte";
  import type { Role, SliceSummary } from "./api";
  import { ROLE_INFO, formatTime } from "./api";
  import type { ColorMode, PathMeta } from "./preview";
  import { COLOR_MODES, GRADIENT, shownPath } from "./preview";
  import Icon from "./Icon.svelte";
  import SlowdownPopover from "./SlowdownPopover.svelte";
  import type { SettingInfo } from "./slowdown";
  import { REASON, REASON_COLOR, REASONS, layerReason, lineArea, stripGradient } from "./slowdown";
  import type { LayerAction } from "./layerActions";
  import { describeAction, putAction, removeActionAt, resolveActions } from "./layerActions";

  interface Props {
    sliced: SliceSummary;
    range: [number, number];
    colorMode: ColorMode;
    roles: Record<Role, boolean>;
    showTravel: boolean;
    showSeams: boolean;
    showRetracts: boolean;
    animateLayers: boolean;
    layerLo: number;
    layerHi: number;
    move: number;
    filamentDensity: number;
    filamentColors: string[];
    filamentNames: string[];
    /** Pozycja dyszy i bieżąca ścieżka (null = przed pierwszą ścieżką warstwy). */
    nozzle: PathMeta | null;
    /** Ustawienie do dymku przyczyny spowolnienia dla ekstrudera `extruder` (null = nieznane). */
    setting: (key: string, extruder?: number) => SettingInfo | null;
    /** Zastosuj wartości ustawień (podgląd tnie płytę od nowa). */
    onapply: (values: Record<string, number>) => void;
    /** Pokaż ustawienie w panelu ustawień. */
    onopensetting: (key: string) => void;
    /** Akcje z suwaka warstw płyty (pauza, zmiana koloru, filamentu, własny G-code). */
    actions: LayerAction[];
    /** Nowa lista akcji płyty (płyta jest cięta od nowa). */
    onactions: (list: LayerAction[]) => void;
    /** Czy drukarka ma szablon własnego G-code (`template_custom_gcode`). */
    templateReady: boolean;
  }
  let {
    sliced,
    range,
    colorMode = $bindable(),
    roles = $bindable(),
    showTravel = $bindable(),
    showSeams = $bindable(),
    showRetracts = $bindable(),
    animateLayers = $bindable(),
    layerLo = $bindable(),
    layerHi = $bindable(),
    move = $bindable(),
    filamentDensity,
    filamentColors,
    filamentNames,
    nozzle,
    setting,
    onapply,
    onopensetting,
    actions,
    onactions,
    templateReady,
  }: Props = $props();

  // ---------- akcje na warstwach (suwak warstw: „+” na bieżącej warstwie, znaczniki) ----------
  /** Otwarte menu akcji i jego widok: lista rodzajów, wybór koloru, własny G-code, komunikat pauzy. */
  let actMenu = $state<null | "menu" | "color" | "custom" | "pause">(null);
  let draftColor = $state("#FF0000");
  let draftExtruder = $state(0);
  let draftText = $state("");
  // Jedna akcja na warstwę jak w backendzie: pozostałe na tej samej warstwie i powyżej ostatniej
  // warstwy są pomijane (ostrzeżenie z przyciskiem „Usuń”).
  const resolved = $derived(resolveActions(actions, sliced.layers));
  const marks = $derived(resolved.kept);
  const curAction = $derived(marks.find((m) => m.li === layerHi)?.a);
  const stale = $derived(resolved.stale);
  const shadowed = $derived(resolved.shadowed);
  function markColor(a: LayerAction): string {
    switch (a.kind) {
      case "pause": return "#f0a030";
      case "color_change": return a.color;
      case "tool_change": return filamentColors[a.extruder] ?? "#f2efe9";
      default: return "#8f94ff";
    }
  }
  function openActions() {
    if (actMenu) {
      actMenu = null;
      return;
    }
    const a = curAction;
    draftExtruder = a && (a.kind === "color_change" || a.kind === "tool_change") ? a.extruder : 0;
    draftColor = a?.kind === "color_change" ? a.color : "#FF0000";
    draftText = a?.kind === "custom" ? a.gcode : a?.kind === "pause" ? (a.message ?? "") : "";
    actMenu = "menu";
  }
  function put(a: LayerAction) {
    onactions(putAction(actions, sliced.layers, a, layerHi));
    actMenu = null;
  }
  const zHere = $derived(sliced.layers[layerHi]?.z ?? 0);

  const n = $derived(sliced.layers.length);
  const pathsInTop = $derived(sliced.layers[layerHi]?.paths.filter((p) => shownPath(p, roles)).length ?? 0);
  const total = $derived(sliced.stats.time_s || 1);
  const statFor = $derived(new Map(sliced.stats.roles.map((r) => [r.role, r])));
  const purge = $derived(sliced.stats.purge);
  const unit = $derived(COLOR_MODES.find((m) => m.id === colorMode)?.unit ?? "");
  const gramsPerMm = $derived(sliced.stats.filament_mm > 0 ? sliced.stats.filament_g / sliced.stats.filament_mm : 0);

  function fmtValue(v: number): string {
    if (!Number.isFinite(v)) return "—";
    return Math.abs(v) >= 100 ? v.toFixed(0) : Math.abs(v) >= 10 ? v.toFixed(1) : v.toFixed(2);
  }

  // Zmiana warstwy pokazuje ją całą.
  $effect(() => {
    void layerHi;
    move = -1;
  });

  // Po odjęciu obu paneli bocznych i legendy środek stołu musi pozostać widoczny.
  const LEGEND_KEY = "plyline.legendOpen";
  let winH = $state(900);
  let winW = $state(1400);
  let legendChoice = $state<boolean | null>(
    typeof localStorage !== "undefined" && localStorage.getItem(LEGEND_KEY) !== null
      ? localStorage.getItem(LEGEND_KEY) === "1"
      : null,
  );
  const legendOpen = $derived(legendChoice ?? (winH >= 820 && winW >= 1640));
  function toggleLegend() {
    legendChoice = !legendOpen;
    try {
      localStorage.setItem(LEGEND_KEY, legendChoice ? "1" : "0");
    } catch {
      /* brak dostępu do pamięci – tylko na tę sesję */
    }
  }

  // ---------- przyczyny spowolnień ----------
  const reasons = $derived(sliced.layers.map(layerReason));
  const strip = $derived(stripGradient(reasons));
  const reasonCount = $derived.by(() => {
    const c: Record<number, number> = {};
    for (const r of reasons) if (r.reason) c[r.reason] = (c[r.reason] ?? 0) + 1;
    return c;
  });
  const cur = $derived(sliced.layers[layerHi]);
  const curReason = $derived(reasons[layerHi]);

  function reasonLabel(r: number): string {
    switch (r) {
      case REASON.firstLayer: return t("First layer speed");
      case REASON.layerTime: return t("Minimum layer time");
      case REASON.flow: return t("Flow limit");
      case REASON.overhang: return t("Overhangs");
      case REASON.smallPerimeter: return t("Small perimeters");
      case REASON.resonance: return t("Resonance avoidance");
      case REASON.slowDownLayers: return t("Gradual speed-up");
      default: return "";
    }
  }
  function secs(v: number): string {
    return v < 60 ? `${v.toFixed(1)} s` : formatTime(v);
  }
  function num(v: number | undefined): number {
    return v ?? NaN;
  }
  /** Jedno zdanie: dlaczego warstwa zwolniła, z liczbami tej warstwy. */
  const explain = $derived.by(() => {
    if (!cur || !curReason?.reason) return "";
    switch (curReason.reason) {
      case REASON.layerTime:
        return t("The layer would take {fast} – less than the minimum layer time of {min} s, so all lines slowed down to let the plastic cool.", {
          fast: secs(cur.time_unslowed_s),
          min: fmtValue(num(setting("slow_down_layer_time")?.value)),
        });
      case REASON.firstLayer:
        return t("On the first layer walls are limited to {speed} mm/s and other lines to {infill} mm/s for better bed adhesion.", {
          speed: fmtValue(num(setting("initial_layer_speed")?.value)),
          infill: fmtValue(num(setting("initial_layer_infill_speed")?.value)),
        });
      case REASON.flow: {
        const r = curReason.roles.find((x) => x.reason === REASON.flow);
        if (!r) return "";
        return t("{role} {width} × {height} mm at {speed} mm/s would need {need} mm³/s, but the filament allows {max} mm³/s.", {
          role: ROLE_INFO[r.role as Role]?.label ?? r.role,
          width: r.width.toFixed(2),
          height: cur.height.toFixed(2),
          speed: fmtValue(r.nominal),
          need: fmtValue(r.nominal * lineArea(r.width, cur.height)),
          max: fmtValue(num(setting("filament_max_volumetric_speed", curReason.extruder)?.value)),
        });
      }
      case REASON.overhang:
        return t("Wall segments hanging over the layer below print at the lower overhang speeds so they don't droop.");
      case REASON.smallPerimeter:
        return t("Wall loops no longer than a circle of radius {r} mm (holes, thin details) print at the small perimeter speed ({speed} mm/s).", {
          r: fmtValue(num(setting("small_perimeter_threshold")?.value)),
          speed: fmtValue(num(setting("small_perimeter_speed")?.value)),
        });
      case REASON.slowDownLayers:
        return t("Speeds rise gradually from the first layer speeds to the normal ones over the first {count} layers, for better adhesion.", {
          count: fmtValue(num(setting("slow_down_layers")?.value)),
        });
      case REASON.resonance:
        return t("Outer walls avoid the printer's resonance band {min}–{max} mm/s: speeds in its lower half drop to {min} mm/s.", {
          min: fmtValue(num(setting("min_resonance_avoidance_speed")?.value)),
          max: fmtValue(num(setting("max_resonance_avoidance_speed")?.value)),
        });
      default:
        return "";
    }
  });

  // Karta warstwy zwijana jak legenda (zapamiętywane; bez wyboru – zwinięta w niskim oknie).
  const CARD_KEY = "plyline.layerCardOpen";
  let cardChoice = $state<boolean | null>(
    typeof localStorage !== "undefined" && localStorage.getItem(CARD_KEY) !== null
      ? localStorage.getItem(CARD_KEY) === "1"
      : null,
  );
  const cardOpen = $derived(cardChoice ?? (winH >= 820 && winW >= 1400));
  function toggleCard() {
    cardChoice = !cardOpen;
    try {
      localStorage.setItem(CARD_KEY, cardChoice ? "1" : "0");
    } catch {
      /* brak dostępu do pamięci – tylko na tę sesję */
    }
  }

  // Dymek ustawień przy plakietce przyczyny: najechanie otwiera go na chwilę, kliknięcie (też Enter /
  // spacja) przypina; sam fokus plakietki go nie otwiera. Zostaje otwarty, gdy wskaźnik przejdzie na
  // dymek albo fokus jest w polach dymku; Escape / klik obok zamyka.
  let pop = $state(0);
  let pinned = false;
  let closeTimer: ReturnType<typeof setTimeout> | undefined;
  let popWrap = $state<HTMLElement | null>(null);
  let badgeEl = $state<HTMLButtonElement | null>(null);
  function openPop() {
    clearTimeout(closeTimer);
    if (curReason?.reason) pop = curReason.reason;
  }
  function closePop() {
    clearTimeout(closeTimer);
    pop = 0;
    pinned = false;
  }
  function leavePop() {
    clearTimeout(closeTimer);
    closeTimer = setTimeout(() => {
      // Fokus na samej plakietce (po kliknięciu) nie trzyma dymku – tylko fokus w dymku.
      const a = document.activeElement;
      if (pinned || (a && a !== badgeEl && popWrap?.contains(a))) return;
      pop = 0;
    }, 280);
  }
  function clickBadge() {
    if (pop && pinned) return closePop();
    pinned = true;
    openPop();
  }
  // Inna warstwa – inna przyczyna: dymek się zamyka.
  $effect(() => {
    void curReason?.reason;
    closePop();
  });
  function onPointerDown(e: PointerEvent) {
    if (pop && !popWrap?.contains(e.target as Node)) closePop();
  }
  function applyAndSlice(values: Record<string, number>) {
    closePop();
    onapply(values);
  }
  function openSetting(key: string) {
    closePop();
    onopensetting(key);
  }
  /** Ustawienia dymku. Silnik bierze minimalny czas warstwy z pierwszego filamentu, a limit
   *  przepływu z filamentu ścieżki – dla przepływu pokazujemy filament spowolnionych ścieżek. */
  const popSetting = (key: string) => setting(key, curReason?.reason === REASON.flow ? curReason.extruder : 0);

  function onKey(e: KeyboardEvent) {
    if (pop && e.key === "Escape") {
      // Fokus z dymku wraca na plakietkę (fokus jej nie otwiera dymku ponownie).
      const inside = popWrap?.contains(document.activeElement);
      closePop();
      if (inside) badgeEl?.focus();
      e.preventDefault();
      return;
    }
    if ((e.target as HTMLElement)?.closest("input, textarea, select")) return;
    if (e.key === "ArrowUp") layerHi = Math.min(n - 1, layerHi + 1);
    else if (e.key === "ArrowDown") layerHi = Math.max(layerLo, layerHi - 1);
    else if (e.key === "ArrowRight") move = move < 0 ? -1 : Math.min(pathsInTop, move + 1);
    else if (e.key === "ArrowLeft") move = move < 0 ? Math.max(0, pathsInTop - 1) : Math.max(0, move - 1);
    else return;
    e.preventDefault();
  }
</script>

<svelte:window bind:innerHeight={winH} bind:innerWidth={winW} onkeydown={onKey} onpointerdown={onPointerDown} />

<!-- Legendę można zwinąć do jednego wiersza (zapamiętywane), żeby nie zasłaniała modelu. -->

<div class="controls">
<div class="side">
<div class="legend glass" class:collapsed={!legendOpen}>
  <div class="mode">
    <Icon name="layers" size={15} />
    <select bind:value={colorMode} aria-label={t("Color mode")}>
      {#each COLOR_MODES as m (m.id)}<option value={m.id}>{m.label}</option>{/each}
    </select>
    <button
      class="fold"
      class:open={legendOpen}
      onclick={toggleLegend}
      title={legendOpen ? t("Collapse") : t("Expand")}
      aria-label={legendOpen ? t("Collapse") : t("Expand")}
      aria-expanded={legendOpen}><Icon name="chevron" size={15} /></button>
  </div>

  {#if !legendOpen}
    <div class="mini">
      <span>{t("Print time")}</span><b>{formatTime(sliced.stats.time_s)}</b>
      <span>{sliced.stats.filament_g.toFixed(1)} g</span>
    </div>
  {:else}

  {#if colorMode === "filament"}
    <table>
      <thead><tr><th></th><th>{t("Filament")}</th><th>m</th><th>g</th></tr></thead>
      <tbody>
        {#each filamentNames as name, i (i)}
          {@const s = sliced.stats.extruders[i]}
          <tr style:--i={i}>
            <td></td>
            <td><i class="chip" style:background={filamentColors[i]}></i>{i + 1}. {name}</td>
            <td>{s ? (s.filament_mm / 1000).toFixed(2) : i === 0 && !sliced.stats.extruders.length ? (sliced.stats.filament_mm / 1000).toFixed(2) : "—"}</td>
            <td>{s ? s.filament_g.toFixed(1) : i === 0 && !sliced.stats.extruders.length ? sliced.stats.filament_g.toFixed(1) : "—"}</td>
          </tr>
          {#each (sliced.stats.colors ?? []).filter((c) => c.extruder === i) as c, k (k)}
            <tr class="sub" style:--i={i} title={t("From layer {n}", { n: c.from_layer + 1 })}>
              <td></td>
              <td><i class="chip" style:background={c.color}></i>{t("from layer {n}", { n: c.from_layer + 1 })}</td>
              <td>{(c.filament_mm / 1000).toFixed(2)}</td>
              <td>{c.filament_g.toFixed(1)}</td>
            </tr>
          {/each}
        {/each}
      </tbody>
    </table>
    <label class="check"><input type="checkbox" bind:checked={showTravel} /> {t("travel moves")}</label>
  {:else if colorMode === "role"}
    <table>
      <thead><tr><th></th><th>{t("Line type")}</th><th>{t("Time")}</th><th>%</th><th>{t("Filament")}</th></tr></thead>
      <tbody>
        {#each Object.entries(ROLE_INFO) as [r, info], idx (r)}
          {@const s = statFor.get(r as Role)}
          <tr class:off={!roles[r as Role]} style:--i={idx}>
            <td><input type="checkbox" bind:checked={roles[r as Role]} /></td>
            <td class="name">
              <i class="chip" style:background={info.color}></i>{info.label}
              {#if s}<span class="pbar" style:--c={info.color} style:--w={`${Math.min(100, (s.time_s / total) * 100)}%`}></span>{/if}
            </td>
            <td>{s ? formatTime(s.time_s) : "—"}</td>
            <td>{s ? ((s.time_s / total) * 100).toFixed(1) : "—"}</td>
            <td>{s ? `${(s.filament_mm * gramsPerMm).toFixed(1)} g` : r === "purge" && purge?.objects_g ? `${purge.objects_g.toFixed(1)} g` : "—"}</td>
          </tr>
        {/each}
        <tr class:off={!showTravel} style:--i={Object.keys(ROLE_INFO).length}>
          <td><input type="checkbox" bind:checked={showTravel} /></td>
          <td class="name">
            <i class="chip" style:background="#59c2ff"></i>{t("Travel, retractions")}
            <span class="pbar" style:--c="#59c2ff" style:--w={`${Math.min(100, (sliced.stats.travel_s / total) * 100)}%`}></span>
          </td>
          <td>{formatTime(sliced.stats.travel_s)}</td>
          <td>{((sliced.stats.travel_s / total) * 100).toFixed(1)}</td>
          <td></td>
        </tr>
      </tbody>
    </table>
  {:else}
    <div class="gradient">
      <div class="bar" style:background={`linear-gradient(to top, ${GRADIENT.join(", ")})`}></div>
      <div class="ticks">
        {#each [1, 0.75, 0.5, 0.25, 0] as f (f)}
          <span><b>{fmtValue(range[0] + (range[1] - range[0]) * f)}</b> {unit}</span>
        {/each}
      </div>
    </div>
    <label class="check"><input type="checkbox" bind:checked={showTravel} /> {t("travel moves")}</label>
    {#if colorMode === "speed" || colorMode === "layer_time" || colorMode === "flow"}
      <div class="reasons" title={t("Number of layers slowed down mainly by each reason; the strip next to the layer slider shows them per layer")}>
        <span class="rhead">{t("Slowdown reasons")}</span>
        {#each REASONS as r (r)}
          <span class="ritem" class:none={!reasonCount[r]}><i class="chip" style:background={REASON_COLOR[r]}></i>{reasonLabel(r)}<b>{reasonCount[r] ?? 0}</b></span>
        {/each}
      </div>
    {/if}
  {/if}

  <div class="marks">
    <span>{t("Show")}</span>
    <label class="mark"><input type="checkbox" bind:checked={showSeams} /><i class="dot seam"></i>{t("seams")}</label>
    <label class="mark"><input type="checkbox" bind:checked={showRetracts} /><i class="dot retract"></i>{t("retractions")}</label>
    <label class="mark" title={t("Layers build up one by one when you enter the preview")}><input type="checkbox" bind:checked={animateLayers} />{t("animation")}</label>
  </div>

  <div class="summary">
    <div class="wide"><span>{t("Print time")}</span><b class="big">{formatTime(sliced.stats.time_s)}</b></div>
    <div class="wide"><span>{t("Filament")}</span><b>{(sliced.stats.filament_mm / 1000).toFixed(2)} m · {sliced.stats.filament_g.toFixed(1)} g</b></div>
    {#if sliced.stats.tool_changes > 0}<div><span>{t("Filament changes")}</span><b>{sliced.stats.tool_changes}</b></div>{/if}
    {#if purge && purge.tower_mm + purge.objects_mm + purge.nozzle_mm > 0}
      <div class="wide" title={t("Filament purged at filament changes: on the prime tower, into infill, supports or sacrificial objects, and flushed by the printer itself (Bambu)")}>
        <span>{t("Purge")}</span>
        <b>
          {[
            purge.tower_g > 0 ? t("tower {g} g", { g: purge.tower_g.toFixed(1) }) : "",
            purge.objects_g > 0 ? t("into objects {g} g", { g: purge.objects_g.toFixed(1) }) : "",
            purge.nozzle_g > 0 ? t("printer {g} g", { g: purge.nozzle_g.toFixed(1) }) : "",
          ].filter(Boolean).join(" · ")}
        </b>
      </div>
    {/if}
    {#if sliced.stats.cost > 0}<div><span>{t("Cost")}</span><b>{sliced.stats.cost.toFixed(2)}</b></div>{/if}
    <div><span>{t("Layers")}</span><b>{n}</b></div>
    {#if filamentDensity > 0}<div><span>{t("Density")}</span><b>{filamentDensity} g/cm³</b></div>{/if}
  </div>
  {/if}
</div>

{#if cur && curReason}
  {@const color = REASON_COLOR[curReason.reason]}
  <section class="layer-card glass" class:collapsed={!cardOpen} aria-label={t("Layer {n}", { n: layerHi + 1 })}>
    <div class="lc-head">
      <b>{t("Layer {n}", { n: layerHi + 1 })}</b>
      <span class="zh">Z {cur.z.toFixed(2)} mm · {cur.height.toFixed(2)} mm{#if cur.object} · {cur.object}{/if}</span>
      <button
        class="fold"
        class:open={cardOpen}
        onclick={toggleCard}
        title={cardOpen ? t("Collapse") : t("Expand")}
        aria-label={cardOpen ? t("Collapse") : t("Expand")}
        aria-expanded={cardOpen}><Icon name="chevron" size={15} /></button>
    </div>
    {#if curReason.reason}
      <div class="badge-wrap" bind:this={popWrap} role="group" onpointerenter={openPop} onpointerleave={leavePop}
        onfocusout={(e) => { if (e.relatedTarget && !popWrap?.contains(e.relatedTarget as Node)) closePop(); }}>
        <button
          class="badge"
          style:--c={color}
          bind:this={badgeEl}
          aria-haspopup="dialog"
          aria-expanded={pop !== 0}
          title={t("Settings responsible for the slowdown")}
          onclick={clickBadge}>
          <span class="clock" aria-hidden="true"></span>
          <span class="btext">
            <b>{t("Slowed to {pct}%", { pct: Math.round(curReason.ratio * 100) })}</b>
            <small>{reasonLabel(curReason.reason)}</small>
          </span>
          <Icon name="settings" size={14} />
        </button>
        {#if pop}
          <SlowdownPopover reason={pop} title={reasonLabel(pop)} setting={popSetting} onapply={applyAndSlice} onopensetting={openSetting} />
        {/if}
      </div>
    {:else}
      <div class="unslowed">{t("Printed at the configured speeds")}</div>
    {/if}
    {#if cardOpen}
      <div class="layer-details">
        <div class="lc-stats">
          <div><span>{t("without slowdown")}</span><b>{secs(cur.time_unslowed_s ?? cur.time_s)}</b></div>
          <div><span>{t("after slowdown")}</span><b>{secs(cur.time_s)}</b></div>
          <div><span>{t("fan")}</span><b>{Math.round(cur.fan ?? 0)}%</b></div>
          {#if cur.aux_fan != null}
            <div><span>{t("side fan")}</span><b>{Math.round(cur.aux_fan)}%</b></div>
          {/if}
        </div>
        {#if curReason.roles.length}
          <table class="lc-roles">
            <thead><tr><th>{t("Line type")}</th><th>{t("configured")}</th><th>{t("actual")}</th></tr></thead>
            <tbody>
              {#each curReason.roles as r (r.role)}
                {@const slow = r.reason !== 0 && r.actual < r.nominal - 0.05}
                <tr>
                  <td><i class="chip" style:background={ROLE_INFO[r.role as Role]?.color}></i>{ROLE_INFO[r.role as Role]?.label ?? r.role}</td>
                  <td>{fmtValue(r.nominal)}</td>
                  <td class:slow style:--c={REASON_COLOR[r.reason]} title={slow ? reasonLabel(r.reason) : ""}>{fmtValue(r.actual)} mm/s</td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
        {#if explain}<p class="why">{explain}</p>{/if}
      </div>
    {/if}
  </section>
{/if}
</div>

<div class="vslider">
  <div class="vlabel glass top" title={sliced.layers[layerHi]?.object ? t("Printing object by object: {name}", { name: sliced.layers[layerHi].object ?? "" }) : undefined}>
    <b>{sliced.layers[layerHi]?.z.toFixed(2)}</b>
    <span>{layerHi + 1}</span>
    <button class="act-add" class:has={!!curAction} class:open={!!actMenu} onclick={openActions}
      title={curAction ? describeAction(curAction, t) : t("Add a pause, colour change or custom G-code at this layer")}
      aria-label={t("Layer actions")} aria-expanded={!!actMenu}>{curAction ? "✎" : "+"}</button>
  </div>
  <div class="vtrack glass" style:--hi={n > 1 ? layerHi / (n - 1) : 1} style:--lo={n > 1 ? layerLo / (n - 1) : 0}>
    <span class="rail" aria-hidden="true"></span>
    <span class="reason-strip" aria-hidden="true" style:background={strip}></span>
    <span class="fill" aria-hidden="true"></span>
    {#each marks as m, i (i)}
      <button class="act-mark" style:--at={n > 1 ? m.li / (n - 1) : 1} style:--c={markColor(m.a)}
        title={`${t("Layer {n}", { n: m.li + 1 })} (${sliced.layers[m.li].z.toFixed(2)} mm): ${describeAction(m.a, t)}`}
        aria-label={describeAction(m.a, t)}
        onclick={() => { layerHi = m.li; if (layerLo > layerHi) layerLo = layerHi; actMenu = null; }}></button>
    {/each}
    <input class="v hi" type="range" min="0" max={n - 1} step="1" bind:value={layerHi}
      oninput={() => { if (layerHi < layerLo) layerLo = layerHi; }} />
    <input class="v lo" type="range" min="0" max={n - 1} step="1" bind:value={layerLo}
      oninput={() => { if (layerLo > layerHi) layerHi = layerLo; }} />
  </div>
  <div class="vlabel glass">
    <b>{sliced.layers[layerLo]?.z.toFixed(2)}</b>
    <span>{layerLo + 1}</span>
  </div>
</div>

{#if actMenu}
  <div class="act-menu glass" role="dialog" aria-label={t("Layer actions")}>
    <header>{t("Layer {n}", { n: layerHi + 1 })} · {zHere.toFixed(2)} mm</header>
    {#if sliced.layers[layerHi]?.object}
      <p class="act-note">{t("Printing object by object: the action applies in every object at this height")}</p>
    {/if}
    {#if curAction}
      <p class="act-cur"><i style:background={markColor(curAction)}></i>{describeAction(curAction, t)}</p>
    {/if}
    {#if actMenu === "menu"}
      <button onclick={() => (actMenu = "pause")}>{t("Print pause")}</button>
      <button onclick={() => (actMenu = "color")}>{t("Change filament colour")}</button>
      {#if filamentNames.length > 1}
        {#each filamentNames as name, i (i)}
          <button onclick={() => put({ z: zHere, kind: "tool_change", extruder: i })}>
            <i class="chip" style:background={filamentColors[i]}></i>{t("Switch to filament {n}", { n: i + 1 })} <small>{name}</small>
          </button>
        {/each}
      {/if}
      <button onclick={() => (actMenu = "custom")}>{t("Custom G-code…")}</button>
      {#if templateReady}
        <button onclick={() => put({ z: zHere, kind: "template" })}>{t("Custom G-code template")}</button>
      {/if}
      {#if curAction}
        <button class="danger" onclick={() => { onactions(removeActionAt(actions, sliced.layers, layerHi)); actMenu = null; }}>{t("Delete")}</button>
      {/if}
    {:else if actMenu === "pause"}
      <label>{t("Message (optional)")}<input type="text" bind:value={draftText} placeholder={t("e.g. Insert magnets")} /></label>
      <div class="act-row">
        <button onclick={() => (actMenu = "menu")}>{t("Back")}</button>
        <button class="primary" onclick={() => put({ z: zHere, kind: "pause", message: draftText.trim() || undefined })}>{t("Add pause")}</button>
      </div>
    {:else if actMenu === "color"}
      {#if filamentNames.length > 1}
        <label>{t("Filament")}
          <select bind:value={draftExtruder}>
            {#each filamentNames as name, i (i)}<option value={i}>{i + 1}. {name}</option>{/each}
          </select>
        </label>
      {/if}
      <label class="act-color">{t("New colour")}<input type="color" bind:value={draftColor} /></label>
      <div class="act-row">
        <button onclick={() => (actMenu = "menu")}>{t("Back")}</button>
        <button class="primary" onclick={() => put({ z: zHere, kind: "color_change", extruder: draftExtruder, color: draftColor.toUpperCase() })}>{t("Add colour change")}</button>
      </div>
    {:else if actMenu === "custom"}
      <label>{t("G-code inserted at the start of this layer")}<textarea rows="5" bind:value={draftText} spellcheck="false"></textarea></label>
      <div class="act-row">
        <button onclick={() => (actMenu = "menu")}>{t("Back")}</button>
        <button class="primary" disabled={!draftText.trim()} onclick={() => put({ z: zHere, kind: "custom", gcode: draftText.trim() })}>{t("Add G-code")}</button>
      </div>
    {/if}
  </div>
{/if}
{#if stale.length || shadowed.length}
  <div class="act-stale glass" role="status">
    {#if stale.length}
      <span>{tn(stale.length, "{n} layer action is above the last layer and will be skipped|{n} layer actions are above the last layer and will be skipped")}</span>
    {/if}
    {#if shadowed.length}
      <span>{tn(shadowed.length, "{n} layer action shares a layer with another one and will be skipped|{n} layer actions share a layer with another one and will be skipped")}</span>
    {/if}
    <button onclick={() => onactions(actions.filter((a) => !stale.includes(a) && !shadowed.includes(a)))}>{t("Remove")}</button>
  </div>
{/if}

<div class="hslider glass">
  <input type="range" min="0" max={pathsInTop} step="1" aria-label={t("Path")}
    value={move < 0 ? pathsInTop : move}
    oninput={(e) => { const v = Number(e.currentTarget.value); move = v >= pathsInTop ? -1 : v; }} />
  <span>{tn(pathsInTop, "{cur} / {n} path|{cur} / {n} paths", { cur: move < 0 ? pathsInTop : move })} · {t("layer {time}", { time: formatTime(sliced.layers[layerHi]?.time_s ?? 0) })}</span>
</div>

{#if nozzle}
  <div class="nozzle glass">
    <span class="lbl">{t("Nozzle")}</span>
    <span>X <b>{nozzle.x.toFixed(2)}</b></span>
    <span>Y <b>{nozzle.y.toFixed(2)}</b></span>
    <span>Z <b>{nozzle.z.toFixed(2)}</b></span>
    <span class="sep"></span>
    <span><i class="chip" style:background={ROLE_INFO[nozzle.role].color}></i>{ROLE_INFO[nozzle.role].label}</span>
    {#if nozzle.reason && nozzle.speed < nozzle.nominal - 0.05}
      <span title={t("actual / configured speed")}><b>{nozzle.speed.toFixed(0)}</b> / {nozzle.nominal.toFixed(0)} mm/s</span>
      <span class="rchip" style:--c={REASON_COLOR[nozzle.reason]}><i></i>{reasonLabel(nozzle.reason)}</span>
    {:else}
      <span><b>{nozzle.speed.toFixed(0)}</b> mm/s</span>
    {/if}
    <span><b>{nozzle.width.toFixed(2)}</b> mm</span>
    <span><b>{nozzle.temp}</b> °C</span>
  </div>
{/if}

</div>

<style>
  .controls {
    position: absolute;
    inset: 12px;
    display: grid;
    grid-template-columns: minmax(0, 1fr) 44px;
    grid-template-rows: minmax(0, 1fr);
    gap: 8px;
    pointer-events: none;
  }
  .controls > :not(.side), .side > * {
    pointer-events: auto;
  }
  .glass {
    background: rgba(22, 25, 32, 0.86);
    border: 1px solid #262b34;
    border-radius: 12px;
    backdrop-filter: blur(10px);
    box-shadow: 0 10px 30px -10px rgba(0, 0, 0, 0.6);
    animation: rise 0.35s var(--ease-out) both;
  }
  /* Legenda i karta warstwy jedna pod drugą po lewej od suwaka warstw. */
  .side {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 8px;
  }
  .legend {
    flex: 0 1 auto;
    min-height: 80px;
    width: 380px;
    max-width: 100%;
    overflow-y: auto;
    padding: 10px 12px 12px;
    font-size: 12px;
  }
  .marks {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 8px 0 2px;
    padding: 6px 4px 0;
    border-top: 1px solid var(--card-line);
    font-size: 12px;
    color: var(--muted);
  }
  .mark {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--text);
    cursor: pointer;
  }
  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    border: 1.5px solid #111318;
    box-shadow: 0 0 0 1px rgba(255, 255, 255, 0.15);
  }
  .dot.seam {
    background: #ffffff;
  }
  .dot.retract {
    background: #ff3d9a;
  }
  .legend.collapsed {
    width: 300px;
  }
  .fold {
    flex: none;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    margin-left: 6px;
    padding: 0;
    background: none;
    border: 1px solid var(--card-line);
    border-radius: 8px;
    color: var(--muted);
    cursor: pointer;
    transition: color 0.2s ease, background-color 0.2s ease;
  }
  .fold:hover {
    color: var(--text);
    background: #1c2028;
  }
  .fold :global(svg) {
    transition: transform 0.25s var(--ease-out);
  }
  .fold.open :global(svg) {
    transform: rotate(180deg);
  }
  .mini {
    display: flex;
    align-items: baseline;
    gap: 8px;
    padding: 2px 4px 0;
    color: var(--muted);
    font-size: 11.5px;
  }
  .mini b {
    font-family: var(--mono);
    font-weight: 500;
    color: var(--accent-hi);
  }
  .mini span:last-child {
    margin-left: auto;
    font-family: var(--mono);
  }
  .mode {
    position: relative;
    display: flex;
    align-items: center;
    margin-bottom: 8px;
    color: var(--muted);
  }
  .mode > :global(svg) {
    position: absolute;
    left: 10px;
    pointer-events: none;
  }
  .mode select {
    min-width: 0;
    flex: 1;
    padding-left: 32px;
    font-weight: 500;
    cursor: pointer;
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th {
    text-align: left;
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--muted);
    padding: 2px 4px 5px;
  }
  th:nth-child(n + 3) {
    text-align: right;
  }
  tbody tr {
    animation: rise 0.35s var(--ease-out) both;
    animation-delay: calc(var(--i, 0) * 25ms + 60ms);
  }
  td {
    padding: 3px 3px;
    white-space: nowrap;
    transition: opacity 0.2s ease;
  }
  tbody tr td:first-child {
    border-radius: 7px 0 0 7px;
  }
  tbody tr td:last-child {
    border-radius: 0 7px 7px 0;
  }
  tbody tr:hover td {
    background: rgba(255, 255, 255, 0.035);
  }
  td:first-child {
    width: 18px;
  }
  td:nth-child(n + 3) {
    text-align: right;
    font-family: var(--mono);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }
  td.name {
    position: relative;
  }
  .pbar {
    position: absolute;
    left: 19px;
    right: 6px;
    bottom: 0;
    height: 2px;
    border-radius: 2px;
    background: rgba(255, 255, 255, 0.05);
    overflow: hidden;
  }
  .pbar::after {
    content: "";
    position: absolute;
    inset: 0;
    width: var(--w);
    border-radius: inherit;
    background: var(--c);
    opacity: 0.75;
    transform-origin: left;
    animation: grow 0.7s var(--ease-out) both;
    animation-delay: calc(var(--i, 0) * 35ms + 120ms);
    transition: width 0.45s var(--ease-out);
  }
  @keyframes grow {
    from {
      transform: scaleX(0);
    }
  }
  tr.off td:nth-child(n + 2) {
    opacity: 0.4;
  }
  i.chip {
    display: inline-block;
    width: 10px;
    height: 10px;
    border-radius: 3px;
    margin-right: 7px;
    vertical-align: -1px;
    box-shadow:
      inset 0 0 0 1px rgba(255, 255, 255, 0.18),
      0 0 0 1px rgba(0, 0, 0, 0.35);
  }
  .gradient {
    display: flex;
    gap: 12px;
    height: 150px;
    margin: 6px 0 10px;
  }
  .bar {
    width: 12px;
    border-radius: 6px;
    box-shadow:
      inset 0 0 0 1px rgba(255, 255, 255, 0.14),
      0 4px 14px -4px rgba(0, 0, 0, 0.6);
    animation: grow-y 0.6s var(--ease-out) both;
    transform-origin: bottom;
  }
  @keyframes grow-y {
    from {
      transform: scaleY(0);
    }
  }
  .ticks {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    font-size: 11px;
    color: var(--muted);
  }
  .ticks b {
    font-family: var(--mono);
    font-weight: 500;
    font-size: 11.5px;
    color: var(--text);
  }
  .check {
    display: flex;
    align-items: center;
    gap: 7px;
    margin-top: 6px;
    color: var(--muted);
    cursor: pointer;
    transition: color 0.15s ease;
  }
  .check:hover {
    color: var(--text);
  }
  .summary {
    margin-top: 10px;
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px;
  }
  .summary div {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 7px 9px;
    background: rgba(255, 255, 255, 0.03);
    border: 1px solid #242932;
    border-radius: 9px;
    min-width: 0;
  }
  .summary .wide {
    grid-column: 1 / -1;
    flex-direction: row;
    justify-content: space-between;
    align-items: baseline;
  }
  .summary span {
    font-size: 10.5px;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .summary b {
    font-family: var(--mono);
    font-weight: 500;
    font-size: 12px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .summary b.big {
    font-size: 15px;
    font-weight: 600;
    color: var(--accent);
  }
  .reasons {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    margin: 8px 0 0;
    padding: 7px 4px 0;
    border-top: 1px solid var(--card-line);
    font-size: 11.5px;
  }
  .rhead {
    flex-basis: 100%;
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .ritem {
    display: inline-flex;
    align-items: center;
  }
  .ritem i.chip {
    margin-right: 6px;
  }
  .ritem b {
    margin-left: 5px;
    font-family: var(--mono);
    font-weight: 500;
    color: var(--muted);
  }
  .ritem.none {
    opacity: 0.5;
  }
  .layer-card {
    position: relative;
    flex: none;
    width: 300px;
    max-width: 100%;
    max-height: calc(100% - 88px);
    display: flex;
    flex-direction: column;
    gap: 9px;
    padding: 11px 12px 12px;
    font-size: 12px;
    animation-delay: 0.06s;
  }
  .layer-details {
    overflow: auto;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 9px;
  }
  .lc-head {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .lc-head b {
    font-size: 13.5px;
    font-weight: 650;
  }
  .lc-head .zh {
    margin-left: auto;
    color: var(--muted);
    font-family: var(--mono);
    font-size: 11px;
  }
  .lc-head .fold {
    width: 24px;
    height: 24px;
    margin-left: 2px;
  }
  .badge-wrap {
    position: relative;
  }
  .badge {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 7px 10px;
    border-radius: 9px;
    border: 1px dashed color-mix(in srgb, var(--c) 60%, transparent);
    background: color-mix(in srgb, var(--c) 12%, transparent);
    color: var(--text);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition: background-color 0.15s ease, border-color 0.15s ease;
  }
  .badge:hover,
  .badge[aria-expanded="true"] {
    background: color-mix(in srgb, var(--c) 20%, transparent);
    border-style: solid;
  }
  .badge :global(svg) {
    flex: none;
    color: var(--muted);
  }
  .clock {
    flex: none;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    border: 2px solid var(--c);
    background:
      linear-gradient(var(--c), var(--c)) 50% 30% / 2px 40% no-repeat,
      linear-gradient(var(--c), var(--c)) 62% 54% / 35% 2px no-repeat;
  }
  .btext {
    flex: 1;
    display: flex;
    flex-direction: column;
    line-height: 1.3;
    min-width: 0;
  }
  .btext b {
    color: color-mix(in srgb, var(--c) 55%, #fff);
    font-weight: 600;
  }
  .btext small {
    font-size: 11.5px;
    color: var(--muted);
  }
  .unslowed {
    color: var(--muted);
    font-size: 11.5px;
  }
  .lc-stats {
    display: grid;
    /* 3 albo 4 kafelki (z dodatkowym wentylatorem) w jednym rzędzie. */
    grid-auto-flow: column;
    grid-auto-columns: minmax(0, 1fr);
    gap: 6px;
    text-align: center;
  }
  .lc-stats div {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 6px 4px;
    border-radius: 8px;
    background: rgba(255, 255, 255, 0.03);
    border: 1px solid #242932;
  }
  .lc-stats span {
    font-size: 10.5px;
    color: var(--muted);
  }
  .lc-stats b {
    font-family: var(--mono);
    font-weight: 500;
    font-size: 12px;
  }
  .lc-roles tbody tr {
    animation: none;
  }
  .lc-roles th:first-child {
    text-align: left;
  }
  .lc-roles th {
    text-align: right;
  }
  .lc-roles td {
    padding: 2px 3px;
  }
  .lc-roles td:first-child {
    width: auto;
    white-space: normal;
  }
  .lc-roles td:nth-child(n + 2) {
    text-align: right;
    font-family: var(--mono);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
    color: var(--muted);
  }
  .lc-roles td.slow {
    color: color-mix(in srgb, var(--c) 60%, #fff);
    font-weight: 600;
  }
  .why {
    margin: 0;
    color: var(--muted);
    font-size: 11.5px;
    line-height: 1.45;
  }
  .reason-strip {
    position: absolute;
    left: 3px;
    top: 14px;
    bottom: 14px;
    width: 4px;
    border-radius: 2px;
    pointer-events: none;
  }
  .rchip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 1px 8px 1px 6px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--c) 16%, transparent);
    color: color-mix(in srgb, var(--c) 55%, #fff);
    font-size: 11px;
  }
  .rchip i {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--c);
  }
  .vslider {
    width: 44px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
  }
  .vlabel {
    display: flex;
    flex-direction: column;
    align-items: center;
    font-size: 11px;
    padding: 4px 4px;
    border-radius: 9px;
    min-width: 44px;
    animation-delay: 0.05s;
  }
  .vlabel b {
    font-family: var(--mono);
    font-weight: 600;
    font-size: 11px;
    color: var(--accent);
  }
  .vlabel:not(.top) b {
    color: var(--select);
  }
  .vlabel span {
    font-family: var(--mono);
    font-size: 10.5px;
    color: var(--muted);
  }
  .vtrack {
    position: relative;
    flex: 1;
    width: 30px;
    border-radius: 999px;
    animation-delay: 0.08s;
  }
  /* Dwa suwaki na jednej szynie: własna szyna i wypełnienie między nimi,
     przezroczyste tory pól (żaden nie zasłania uchwytu drugiego). */
  .rail,
  .fill {
    position: absolute;
    left: 50%;
    width: 4px;
    translate: -50% 0;
    border-radius: 4px;
    pointer-events: none;
  }
  .rail {
    top: 14px;
    bottom: 14px;
    background: #2a2f39;
  }
  .fill {
    top: calc(14px + (1 - var(--hi)) * (100% - 28px));
    bottom: calc(14px + var(--lo) * (100% - 28px));
    background: linear-gradient(var(--accent), var(--select));
    opacity: 0.85;
  }
  input.v {
    position: absolute;
    inset: 6px 3px;
    width: 24px;
    height: calc(100% - 12px);
    margin: 0;
    writing-mode: vertical-lr;
    direction: rtl;
    -webkit-appearance: none;
    appearance: none;
    background: transparent;
    pointer-events: none;
    cursor: pointer;
  }
  input.v::-webkit-slider-runnable-track {
    background: transparent;
    border: none;
  }
  input.v::-webkit-slider-thumb {
    -webkit-appearance: none;
    appearance: none;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--accent);
    border: 2px solid #111318;
    box-shadow: 0 0 0 1px rgba(255, 255, 255, 0.15), 0 2px 6px rgba(0, 0, 0, 0.5);
    pointer-events: auto;
    cursor: grab;
    transition: transform 0.15s var(--ease-spring);
  }
  input.v::-webkit-slider-thumb:hover {
    transform: scale(1.2);
  }
  input.v::-webkit-slider-thumb:active {
    cursor: grabbing;
  }
  input.v.lo::-webkit-slider-thumb {
    background: var(--select);
  }
  /* Górny uchwyt zawsze nad dolnym. */
  input.v.hi {
    z-index: 2;
  }
  .act-add {
    margin-top: 3px;
    width: 22px;
    height: 22px;
    padding: 0;
    border-radius: 50%;
    font-size: 14px;
    line-height: 1;
    color: var(--text);
    background: #2a2f39;
    border: 1px solid #3a404c;
    cursor: pointer;
  }
  .act-add:hover,
  .act-add.open {
    background: var(--accent);
    color: #111318;
  }
  .act-add.has {
    border-color: var(--accent);
  }
  /* Znaczniki akcji po lewej stronie szyny suwaka. */
  .act-mark {
    position: absolute;
    left: -9px;
    top: calc(14px + (1 - var(--at)) * (100% - 28px));
    translate: 0 -50%;
    width: 12px;
    height: 6px;
    padding: 0;
    border-radius: 3px;
    background: var(--c);
    border: 1px solid #111318;
    box-shadow: 0 0 0 1px rgba(255, 255, 255, 0.25);
    cursor: pointer;
    z-index: 3;
  }
  .act-mark:hover {
    transform: scale(1.3);
  }
  .act-menu {
    position: absolute;
    right: 52px;
    top: 0;
    width: 250px;
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 12px;
    z-index: 5;
  }
  .act-menu header {
    font-weight: 600;
    color: var(--muted);
    font-size: 11px;
  }
  .act-menu > button,
  .act-row button {
    text-align: left;
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .act-menu small {
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .act-menu label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    color: var(--muted);
  }
  .act-menu textarea {
    font-family: var(--mono);
    font-size: 11.5px;
    resize: vertical;
  }
  .act-menu .act-color {
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
  }
  .act-row {
    display: flex;
    justify-content: space-between;
    gap: 6px;
  }
  .act-menu .danger {
    color: #ff8a80;
  }
  .act-note {
    margin: 0;
    font-size: 11px;
    opacity: 0.75;
    max-width: 240px;
  }
  .act-cur {
    margin: 0;
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .act-cur i {
    width: 10px;
    height: 10px;
    border-radius: 3px;
    flex: none;
  }
  .act-stale {
    grid-column: 1 / -1;
    padding: 6px 10px;
    font-size: 12px;
    color: #ffcc80;
    display: flex;
    gap: 8px;
    align-items: center;
  }
  tr.sub td {
    font-size: 11px;
    color: var(--muted);
  }
  tr.sub td:nth-child(2) {
    padding-left: 14px;
  }
  .nozzle {
    grid-column: 1 / -1;
    justify-self: center;
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    align-items: center;
    gap: 4px 12px;
    padding: 6px 14px;
    border-radius: 10px;
    font-size: 12px;
    white-space: nowrap;
    color: var(--muted);
    animation-duration: 0.25s;
  }
  .nozzle b {
    font-family: var(--mono);
    font-weight: 500;
    color: var(--text);
    font-variant-numeric: tabular-nums;
  }
  .nozzle .lbl {
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
  }
  .nozzle .sep {
    width: 1px;
    height: 14px;
    background: #2c313b;
  }
  .hslider {
    grid-column: 1 / -1;
    order: 1;
    justify-self: center;
    width: min(720px, 100%);
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 7px 14px;
    font-size: 12px;
    animation-delay: 0.1s;
  }
  .hslider input {
    flex: 1;
    min-width: 0;
    accent-color: var(--accent);
    cursor: pointer;
  }
  .hslider span {
    white-space: nowrap;
    color: var(--muted);
    font-family: var(--mono);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }
</style>
