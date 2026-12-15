<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Przegląd zmian przed instalacją aktualizacji presetów producentów: opis zmian (tekst z sieci,
     oczyszczony w backendzie i pokazywany jako zwykły tekst), polecenia firmware (czerwone
     ostrzeżenie), presety dodane/usunięte/zmienione i presety innych producentów oraz użytkownika
     zmienione przez dziedziczenie. Klucze G-code, skrypty, temperatury i limity są wyróżnione. -->
<script lang="ts">
  import Icon from "./Icon.svelte";
  import type { PresetDiffEntry, PresetKeyCategory, PresetUpdatePreview } from "./api";
  import { t, tn } from "./i18n.svelte";
  import { diffSummary, sortKeys } from "./presetUpdates";

  interface Props {
    previews: PresetUpdatePreview[];
  }
  let { previews }: Props = $props();

  const categoryLabel = (c: PresetKeyCategory) =>
    c === "gcode" ? t("G-code") : c === "script" ? t("Script") : c === "temperature" ? t("Temperature") : t("Machine limits");
  const show = (v: string | null) => (v === null ? "–" : v === "" ? '""' : v);
</script>

{#snippet presetList(title: string, list: PresetDiffEntry[], open: boolean, showKeys: boolean)}
  {#if list.length}
    <details {open}>
      <summary>{title} ({list.length})</summary>
      {#each list as p (p.id)}
        <div class="preset">
          <div class="pname">
            <b>{p.name}</b> <span class="mono sub">{p.id}</span>
            {#if p.user}<span class="tag user">{t("your preset")}</span>{/if}
          </div>
          {#if p.error}<div class="perr">{p.error}</div>{/if}
          {#if showKeys && p.keys.length}
            <ul class="keys">
              {#each sortKeys(p.keys) as k (k.key)}
                <li class:flag={k.category} class:danger={k.category === "gcode" || k.category === "script"}>
                  <span class="mono kname">{k.key}</span>
                  {#if k.category}<span class="tag">{categoryLabel(k.category)}</span>{/if}
                  <span class="vals">
                    <code class="old">{show(k.old)}</code>
                    <span class="arrow">→</span>
                    <code class="new">{show(k.new)}</code>
                  </span>
                </li>
              {/each}
            </ul>
          {/if}
        </div>
      {/each}
    </details>
  {/if}
{/snippet}

<div class="review">
  {#each previews as item (item.update.id)}
    {@const u = item.update}
    <section>
      <header>
        <b>{u.name}</b>
        <span class="mono">{u.current ?? "–"} → {u.version}</span>
        {#if u.signed}
          <span class="tag ok" title={t("The update index is signed with a trusted key")}><Icon name="lock" size={12} />{t("signed")}</span>
        {:else}
          <span class="tag bad" title={t("Unsigned custom source – the origin of this package is not verified")}><Icon name="unlock" size={12} />{t("unsigned")}</span>
        {/if}
      </header>
      {#if u.changelog}<p class="changelog">{u.changelog}</p>{/if}
      {#if item.error}
        <div class="box err"><Icon name="warning" size={15} /><span>{item.error}</span></div>
      {:else if item.diff}
        {@const d = item.diff}
        {@const s = diffSummary(d)}
        {#if d.firmware.length}
          <div class="box firmware" role="alert">
            <Icon name="warning" size={16} />
            <div>
              <b>{t("This update adds G-code that changes printer firmware settings: {codes}", { codes: s.firmware.join(", ") })}</b>
              <p>{t("These commands can save settings permanently (EEPROM), reset the printer to factory defaults, change calibration or update the firmware. Install only if you expect this.")}</p>
              <ul>
                {#each d.firmware as f, i (i)}
                  <li><span class="mono">{f.code}</span> · {f.preset} · <span class="mono">{f.key}</span>: <code>{f.line}</code></li>
                {/each}
              </ul>
            </div>
          </div>
        {/if}
        {#if s.scripts}
          <div class="box firmware"><Icon name="warning" size={16} /><span>{t("This update changes post-processing scripts – they run programs on your computer. They still need your approval before they run.")}</span></div>
        {/if}
        <div class="summary sub">
          {t("Added: {a} · removed: {r} · changed: {c} · other presets affected: {o}", { a: s.added, r: s.removed, c: s.changed, o: s.affected })}
          {#if s.flagged}· <span class="flagtxt">{tn(s.flagged, "{n} change to G-code, temperatures or limits|{n} changes to G-code, temperatures or limits")}</span>{/if}
        </div>
        {@render presetList(t("Changed presets"), d.changed, s.flagged > 0 && d.changed.length <= 5, true)}
        {@render presetList(t("New presets"), d.added, false, true)}
        {@render presetList(t("Removed presets"), d.removed, true, false)}
        {@render presetList(t("Presets of other vendors and your presets that inherit the changes"), d.affected, d.affected.some((p) => p.user), true)}
        {#if d.truncated}<div class="sub">{t("The list is shortened – the package changes more values.")}</div>{/if}
        {#if !s.added && !s.removed && !s.changed && !s.affected}<div class="sub">{t("No preset values change.")}</div>{/if}
      {/if}
    </section>
  {/each}
</div>

<style>
  .review {
    display: flex;
    flex-direction: column;
    gap: 8px;
    font-size: 12.5px;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 10px;
    border-radius: 9px;
    background: rgba(255, 255, 255, 0.03);
    border: 1px solid var(--card-line);
  }
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .mono {
    font-family: var(--mono);
    font-size: 11.5px;
  }
  .sub {
    color: var(--muted);
    font-size: 12px;
  }
  .changelog {
    margin: 0;
    color: var(--muted);
    white-space: pre-wrap;
    max-height: 140px;
    overflow: auto;
  }
  .tag {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 1px 6px;
    border-radius: 6px;
    background: var(--chip);
    font-size: 11px;
  }
  .tag.ok {
    color: #7cc79a;
  }
  .tag.bad,
  .tag.user {
    color: var(--warn);
  }
  .box {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    padding: 8px 10px;
    border-radius: 8px;
    line-height: 1.45;
  }
  .box.err {
    color: var(--danger);
    background: rgba(239, 107, 107, 0.08);
  }
  .box.firmware {
    color: #ffd6d6;
    background: rgba(239, 107, 107, 0.16);
    border: 1px solid rgba(239, 107, 107, 0.55);
  }
  .box.firmware :global(svg) {
    color: var(--danger);
    flex: none;
  }
  .box p {
    margin: 4px 0;
  }
  .box ul {
    margin: 4px 0 0;
    padding-left: 16px;
  }
  .box code,
  code {
    font-family: var(--mono);
    font-size: 11.5px;
    white-space: pre-wrap;
    word-break: break-word;
  }
  .flagtxt {
    color: var(--warn);
  }
  details summary {
    cursor: pointer;
    font-weight: 600;
    padding: 2px 0;
  }
  .preset {
    margin: 4px 0 6px 12px;
  }
  .perr {
    color: var(--danger);
  }
  .keys {
    list-style: none;
    margin: 4px 0 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
    max-height: 320px;
    overflow: auto;
  }
  .keys li {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 8px;
    align-items: baseline;
    padding: 3px 6px;
    border-radius: 6px;
  }
  .keys li.flag {
    background: rgba(227, 195, 90, 0.08);
  }
  .keys li.danger {
    background: rgba(239, 107, 107, 0.1);
  }
  .vals {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    align-items: baseline;
    flex-basis: 100%;
  }
  .old {
    color: var(--muted);
    text-decoration: line-through;
    max-height: 120px;
    overflow: auto;
  }
  .new {
    max-height: 120px;
    overflow: auto;
  }
  .arrow {
    color: var(--muted);
  }
</style>
