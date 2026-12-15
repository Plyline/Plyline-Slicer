<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Kreator pierwszego uruchomienia: język → drukarki (presety systemowe) → import z innych slicerów
     → drukarka w sieci → podsumowanie (wybór drukarki, filamentu i procesu). -->
<script lang="ts" module>
  export interface SetupChoice {
    printer: string;
    filament: string;
    process: string;
    /** Wszystkie wybrane drukarki („Moje drukarki”). */
    printers: string[];
  }
</script>

<script lang="ts">
  import { onMount } from "svelte";
  import { fly } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { open } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import type { IconName } from "./Icon.svelte";
  import OrcaImportDialog from "./OrcaImportDialog.svelte";
  import PrinterDialog from "./PrinterDialog.svelte";
  import { api, PRINTER_KINDS } from "./api";
  import type { BuiltinPrinter, PresetSummary, PrinterView } from "./api";
  import { AUTO, i18n, setLanguage, systemLanguageName, t, tn } from "./i18n.svelte";

  interface Props {
    /** Wszystkie presety (odświeżane po imporcie). */
    presets: PresetSummary[];
    /** Drukarki wybrane w poprzednim przebiegu kreatora. */
    initial: string[];
    /** Aktualnie wybrana drukarka. */
    current: string;
    /** Zamknięcie bez zmian (kreator zostaje oznaczony jako ukończony). */
    onclose: () => void;
    onfinish: (choice: SetupChoice) => void;
    /** Po imporcie presetów lub dodaniu drukarki w sieci – przeładowanie danych okna głównego. */
    onlibrary: () => Promise<void>;
    onprinters: () => Promise<void>;
  }
  let { presets, initial, current, onclose, onfinish, onlibrary, onprinters }: Props = $props();

  const STEPS: { label: () => string; icon: IconName }[] = [
    { label: () => t("Welcome"), icon: "globe" },
    { label: () => t("Printers"), icon: "printer" },
    { label: () => t("Import"), icon: "import" },
    { label: () => t("Network"), icon: "wifi" },
    { label: () => t("Done"), icon: "check" },
  ];
  let step = $state(0);
  /** Kierunek przejścia (1 – dalej, −1 – wstecz) do animacji. */
  let dir = $state(1);

  function go(n: number) {
    if (n < 0 || n >= STEPS.length || n === step) return;
    dir = n > step ? 1 : -1;
    step = n;
  }

  // ---------- drukarki systemowe ----------
  let builtin = $state<BuiltinPrinter[]>([]);
  let chosen = $state<string[]>((() => [...initial])());
  let query = $state("");
  let nozzle = $state<number | null>(null);
  onMount(async () => {
    try {
      builtin = await api.builtinPrinters();
    } catch {
      builtin = [];
    }
    try {
      physical = await api.listPrinters();
    } catch {
      physical = [];
    }
  });
  const nozzles = $derived([...new Set(builtin.map((p) => p.nozzle))].sort((a, b) => a - b));
  const vendors = $derived.by(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const map = new Map<string, BuiltinPrinter[]>();
    for (const p of builtin) {
      if (nozzle != null && p.nozzle !== nozzle) continue;
      const text = `${p.vendor} ${p.model} ${p.name} ${p.nozzle}`.toLowerCase();
      if (!words.every((w) => text.includes(w))) continue;
      map.set(p.vendor, [...(map.get(p.vendor) ?? []), p]);
    }
    return [...map.entries()];
  });
  function toggle(id: string) {
    chosen = chosen.includes(id) ? chosen.filter((x) => x !== id) : [...chosen, id];
  }

  // ---------- import ----------
  let importOpen = $state(false);
  let importDir = $state<string | null>(null);
  let imported = $state<string[]>([]);
  async function importBambu() {
    const d = await open({ directory: true, title: t("Bambu Studio data folder (with “system” and “user”)") });
    if (typeof d !== "string") return;
    importDir = d;
    importOpen = true;
  }

  // ---------- drukarki w sieci ----------
  let physical = $state<PrinterView[]>([]);
  let printerOpen = $state(false);

  // ---------- podsumowanie ----------
  const byId = $derived(new Map(presets.map((p) => [p.id, p])));
  const name = (id: string) => byId.get(id)?.name ?? id;
  const valid = $derived(chosen.filter((id) => byId.get(id)?.kind === "printer"));
  let primary = $state("");
  $effect(() => {
    if (!valid.includes(primary)) primary = valid[0] ?? (byId.get(current)?.kind === "printer" ? current : "");
  });
  let match = $state<{ printer: string; filament: string; process: string } | null>(null);
  $effect(() => {
    const p = primary;
    if (!p) {
      match = null;
      return;
    }
    api
      .compatible(p)
      .then((c) => {
        if (p !== primary) return;
        match = { printer: p, filament: pick(c.filaments, /\bpla\b/i), process: pick(c.processes, /0\.20/) };
      })
      .catch(() => (match = { printer: p, filament: "", process: "" }));
  });
  /** Preferuje preset systemowy pasujący do wzorca (generyczny PLA, warstwa 0.20 mm). */
  function pick(ids: string[], re: RegExp): string {
    const sys = ids.filter((id) => byId.get(id)?.origin === "system");
    return sys.find((id) => re.test(name(id))) ?? ids.find((id) => re.test(name(id))) ?? sys[0] ?? ids[0] ?? "";
  }

  let finishing = $state(false);
  let error = $state("");
  async function finish() {
    if (!match) return;
    finishing = true;
    error = "";
    try {
      await api.finishSetup(valid);
      onfinish({ ...match, printers: valid });
    } catch (e) {
      error = String(e);
      finishing = false;
    }
  }
  async function skip() {
    // Pominięcie też zapisuje znacznik – kreator nie wraca przy następnym starcie.
    await api.finishSetup(initial).catch(() => {});
    onclose();
  }

  function onkey(e: KeyboardEvent) {
    // Okna otwarte z kreatora zamykają się same (Escape trafia najpierw tutaj).
    if (e.key === "Escape" && !importOpen && !printerOpen) skip();
  }
</script>

<svelte:window onkeydown={onkey} />

<div class="backdrop" role="presentation">
  <div class="wizard" role="dialog" aria-modal="true" aria-label={t("Setup wizard")}>
    <header>
      <ol class="steps" style:--p={step / (STEPS.length - 1)}>
        <span class="track" aria-hidden="true"><i></i></span>
        {#each STEPS as s, i (i)}
          <li class:done={i < step} class:active={i === step}>
            <button onclick={() => go(i)} aria-current={i === step ? "step" : undefined}>
              <span class="dot">
                {#if i < step}<Icon name="check" size={13} stroke={2.6} />{:else}<Icon name={s.icon} size={13} stroke={2} />{/if}
              </span>
              <span class="lbl">{s.label()}</span>
            </button>
          </li>
        {/each}
      </ol>
      <button class="close" onclick={skip} aria-label={t("Close")} title={t("Skip setup")}><Icon name="close" size={16} /></button>
    </header>

    <div class="stage">
      {#key step}
        <section
          class="pane"
          in:fly={{ x: 44 * dir, duration: 380, easing: cubicOut, opacity: 0 }}
          out:fly={{ x: -44 * dir, duration: 200, easing: cubicOut, opacity: 0 }}
        >
          {#if step === 0}
            <div class="hero">
              <svg class="logo" width="64" height="64" viewBox="0 0 26 26" aria-hidden="true">
                <path class="l1" d="M3 18 13 23 23 18" fill="none" stroke="var(--accent)" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
                <path class="l2" d="M3 13 13 18 23 13" fill="none" stroke="var(--accent)" stroke-opacity=".7" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
                <path class="l3" d="M3 8 13 3 23 8 13 13Z" fill="var(--accent)" fill-opacity=".18" stroke="var(--accent)" stroke-opacity=".45" stroke-width="1.8" stroke-linejoin="round" />
              </svg>
              <h2>{t("Welcome to Plyline")}</h2>
              <p class="lead">{t("A few quick steps to get your printer ready. Everything can be changed later – this wizard is in the header too.")}</p>
              <div class="langs" role="radiogroup" aria-label={t("Language")}>
                <button class="tile" class:on={i18n.choice === AUTO} role="radio" aria-checked={i18n.choice === AUTO} onclick={() => setLanguage(AUTO)}>
                  <Icon name="globe" size={16} />
                  <span>{t("Automatic ({name})", { name: systemLanguageName() })}</span>
                </button>
                {#each i18n.languages as l (l.code)}
                  <button class="tile" class:on={i18n.choice === l.code} role="radio" aria-checked={i18n.choice === l.code} onclick={() => setLanguage(l.code)}>
                    <span class="code">{l.code.toUpperCase()}</span><span>{l.name}</span>
                  </button>
                {/each}
              </div>
            </div>
          {:else if step === 1}
            <h2>{t("Which printers do you have?")}</h2>
            <p class="lead">{t("Pick one or more. Matching filament and process presets come with them.")}</p>
            <div class="filters">
              <div class="search">
                <Icon name="search" size={15} />
                <input type="search" placeholder={t("Search printers (e.g. K1 Max 0.4)")} bind:value={query} />
              </div>
              <div class="chips" role="radiogroup" aria-label={t("Nozzle")}>
                <span class="sub">{t("Nozzle")}</span>
                <button class="chip" class:on={nozzle === null} onclick={() => (nozzle = null)}>{t("All")}</button>
                {#each nozzles as n (n)}
                  <button class="chip" class:on={nozzle === n} onclick={() => (nozzle = n)}>{n} mm</button>
                {/each}
              </div>
            </div>
            <div class="scroll">
              {#each vendors as [vendor, items], vi (vendor)}
                <div class="vendor" style:animation-delay="{vi * 50}ms">
                  <h3><span class="vmark">{vendor.slice(0, 1)}</span>{vendor}<span class="count">{items.length}</span></h3>
                  <div class="grid">
                    {#each items as p (p.id)}
                      <button class="card" class:on={chosen.includes(p.id)} onclick={() => toggle(p.id)} aria-pressed={chosen.includes(p.id)}>
                        <span class="pic"><Icon name="printer" size={22} stroke={1.5} /></span>
                        <span class="txt"><b>{p.model}</b><span class="sub">{t("nozzle {size} mm", { size: p.nozzle })}</span></span>
                        <span class="tick"><Icon name="check" size={13} stroke={2.8} /></span>
                      </button>
                    {/each}
                  </div>
                </div>
              {:else}
                <div class="sub empty">{t("No printer matches the search.")}</div>
              {/each}
            </div>
            <p class="sub foot-note">
              {chosen.length ? tn(chosen.length, "{n} printer selected|{n} printers selected") : t("Not on the list? Import it from another slicer in the next step.")}
            </p>
          {:else if step === 2}
            <h2>{t("Bring your profiles along")}</h2>
            <p class="lead">{t("Already using another slicer? Import its printers, filaments and processes. Optional – you can skip this.")}</p>
            <div class="options">
              <button class="option" onclick={() => { importDir = null; importOpen = true; }}>
                <span class="opt-icon"><Icon name="import" size={20} /></span>
                <span class="txt"><b>{t("OrcaSlicer / PrusaSlicer")}</b><span class="sub">{t("Installations on this computer are found automatically.")}</span></span>
                <Icon name="right" size={16} />
              </button>
              <button class="option" onclick={importBambu}>
                <span class="opt-icon"><Icon name="folder" size={20} /></span>
                <span class="txt"><b>{t("Bambu Studio")}</b><span class="sub">{t("Choose its data folder (it has the same layout as OrcaSlicer's).")}</span></span>
                <Icon name="right" size={16} />
              </button>
            </div>
            {#if imported.length}
              <p class="section">{t("Imported printers")}</p>
              <div class="grid">
                {#each imported as id (id)}
                  <button class="card" class:on={chosen.includes(id)} onclick={() => toggle(id)} aria-pressed={chosen.includes(id)}>
                    <span class="pic"><Icon name="printer" size={22} stroke={1.5} /></span>
                    <span class="txt"><b>{name(id)}</b><span class="sub">{t("imported")}</span></span>
                    <span class="tick"><Icon name="check" size={13} stroke={2.8} /></span>
                  </button>
                {/each}
              </div>
            {/if}
          {:else if step === 3}
            <h2>{t("Connect a printer on the network")}</h2>
            <p class="lead">{t("Send prints and watch them from Plyline (Klipper, OctoPrint, PrusaLink, Bambu Lab, Creality, Duet, Repetier-Server). Optional.")}</p>
            <div class="callout"><Icon name="info" size={15} /><span>{t("Nothing is contacted until you press “Find printers on the network” or “Test connection” yourself.")}</span></div>
            <div class="options">
              {#each physical as p (p.id)}
                <div class="option static">
                  <span class="opt-icon ok"><Icon name={p.kind === "marlin" ? "usb" : "printer"} size={20} /></span>
                  <span class="txt"><b>{p.name}</b><span class="sub">{PRINTER_KINDS[p.kind].label} · {p.host}</span></span>
                  <Icon name="check" size={16} />
                </div>
              {/each}
              <button class="option" onclick={() => (printerOpen = true)}>
                <span class="opt-icon"><Icon name="plus" size={20} /></span>
                <span class="txt"><b>{physical.length ? t("Add another printer…") : t("Add network printer…")}</b><span class="sub">{t("Address, access code or API key")}</span></span>
                <Icon name="right" size={16} />
              </button>
            </div>
          {:else}
            <div class="done-head">
              <span class="done-icon"><Icon name="check" size={22} stroke={2.4} /></span>
              <h2>{t("All set")}</h2>
            </div>
            {#if valid.length > 1}
              <p class="section">{t("Start with")}</p>
              <div class="grid">
                {#each valid as id (id)}
                  <button class="card" class:on={primary === id} onclick={() => (primary = id)} role="radio" aria-checked={primary === id}>
                    <span class="pic"><Icon name="printer" size={22} stroke={1.5} /></span>
                    <span class="txt"><b>{name(id)}</b></span>
                    <span class="tick"><Icon name="check" size={13} stroke={2.8} /></span>
                  </button>
                {/each}
              </div>
            {/if}
            <dl class="summary">
              <div style:animation-delay="40ms"><dt><Icon name="printer" size={15} />{t("Printer")}</dt><dd>{match ? name(match.printer) : "–"}</dd></div>
              <div style:animation-delay="100ms"><dt><Icon name="spool" size={15} />{t("Filament")}</dt><dd>{match?.filament ? name(match.filament) : "–"}</dd></div>
              <div style:animation-delay="160ms"><dt><Icon name="layers" size={15} />{t("Process")}</dt><dd>{match?.process ? name(match.process) : "–"}</dd></div>
              <div style:animation-delay="220ms"><dt><Icon name="wifi" size={15} />{t("Network printers")}</dt><dd>{physical.length}</dd></div>
            </dl>
            {#if !primary}<div class="callout warn"><Icon name="warning" size={15} /><span>{t("No printer chosen – go back and pick one.")}</span></div>{/if}
            {#if error}<div class="callout err"><Icon name="warning" size={15} /><span>{error}</span></div>{/if}
          {/if}
        </section>
      {/key}
    </div>

    <footer>
      {#if step > 0}
        <button class="small with-icon" onclick={() => go(step - 1)}><Icon name="left" size={14} />{t("Back")}</button>
      {:else}
        <button class="small" onclick={skip}>{t("Skip setup")}</button>
      {/if}
      <span class="grow sub">{t("Step {n} of {total}", { n: step + 1, total: STEPS.length })}</span>
      {#if step < STEPS.length - 1}
        {#if step === 2 || step === 3}<button class="small" onclick={() => go(step + 1)}>{t("Skip")}</button>{/if}
        <button class="primary small with-icon" onclick={() => go(step + 1)}>{t("Next")}<Icon name="right" size={14} /></button>
      {:else}
        <button class="primary small with-icon" onclick={finish} disabled={!match || finishing}><Icon name="check" size={14} />{t("Start slicing")}</button>
      {/if}
    </footer>
  </div>
</div>

{#if importOpen}
  <OrcaImportDialog
    initialDir={importDir}
    onclose={() => (importOpen = false)}
    onimported={async (ids) => {
      importOpen = false;
      await onlibrary();
      imported = [...new Set([...imported, ...ids])];
      chosen = [...new Set([...chosen, ...ids])];
    }}
  />
{/if}

{#if printerOpen}
  <PrinterDialog
    edit={null}
    presets={presets.filter((p) => p.kind === "printer")}
    defaultPreset={primary || valid[0] || current}
    onclose={() => (printerOpen = false)}
    onsaved={async () => {
      printerOpen = false;
      physical = await api.listPrinters().catch(() => physical);
      await onprinters();
    }}
  />
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgba(6, 7, 10, 0.7);
    display: flex;
    align-items: center;
    justify-content: center;
    z-index: 45;
  }
  .wizard {
    width: min(860px, 94vw);
    height: min(660px, 92vh);
    display: grid;
    grid-template-rows: auto 1fr auto;
    grid-template-columns: minmax(0, 1fr);
    background:
      radial-gradient(120% 60% at 50% -10%, rgba(245, 165, 36, 0.07), transparent 60%),
      var(--panel);
    border: 1px solid #262b34;
    border-radius: 18px;
    box-shadow:
      0 40px 100px -24px rgba(0, 0, 0, 0.75),
      0 0 0 1px rgba(255, 255, 255, 0.02) inset;
    overflow: hidden;
  }
  header {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 16px 14px 14px 24px;
    border-bottom: 1px solid var(--line);
  }
  .steps {
    position: relative;
    flex: 1;
    display: flex;
    justify-content: space-between;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .track {
    position: absolute;
    left: 14px;
    right: 14px;
    top: 13px;
    height: 2px;
    border-radius: 2px;
    background: var(--chip);
  }
  .track i {
    display: block;
    height: 100%;
    width: calc(var(--p) * 100%);
    border-radius: inherit;
    background: var(--accent);
    box-shadow: 0 0 10px -1px rgba(245, 165, 36, 0.6);
    transition: width 0.45s var(--ease-out);
  }
  .steps li {
    position: relative;
  }
  .steps button {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 0;
    background: none;
    border: none;
    color: var(--muted);
    cursor: pointer;
  }
  .steps button:disabled {
    opacity: 1;
    cursor: default;
  }
  .dot {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: 50%;
    background: var(--panel);
    border: 1.5px solid var(--card-line);
    color: var(--muted);
    transition:
      background-color 0.25s ease,
      border-color 0.25s ease,
      color 0.25s ease,
      transform 0.35s var(--ease-spring);
  }
  .active .dot {
    border-color: var(--accent);
    color: var(--accent);
    transform: scale(1.12);
    box-shadow: 0 0 0 4px rgba(245, 165, 36, 0.14);
  }
  .done .dot {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-ink);
  }
  .lbl {
    font-size: 11.5px;
    font-weight: 500;
  }
  .active .lbl {
    color: var(--text);
  }
  .close {
    flex: none;
    align-self: flex-start;
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    padding: 0;
    background: none;
    border: none;
    border-radius: 8px;
    color: var(--muted);
    cursor: pointer;
    transition:
      background-color 0.15s ease,
      color 0.15s ease;
  }
  .close:hover {
    background: #22262f;
    color: var(--text);
  }
  .stage {
    min-height: 0;
    display: grid;
    overflow: hidden;
  }
  .pane {
    grid-area: 1 / 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 22px 28px;
    overflow: auto;
  }
  h2 {
    margin: 0;
    font-family: var(--display);
    font-size: 22px;
    font-weight: 600;
    letter-spacing: -0.015em;
  }
  .lead {
    margin: -4px 0 4px;
    color: var(--muted);
    line-height: 1.5;
    max-width: 62ch;
  }
  .hero {
    margin: auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    text-align: center;
  }
  .hero .lead {
    margin: 0 0 10px;
  }
  .logo path {
    animation: rise 0.6s var(--ease-out) both;
  }
  .logo .l2 {
    animation-delay: 90ms;
  }
  .logo .l1 {
    animation-delay: 180ms;
  }
  .langs {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
  }
  .tile {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 9px 14px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 11px;
    cursor: pointer;
    transition:
      background-color 0.16s ease,
      border-color 0.16s ease;
  }
  .tile:hover {
    border-color: #313744;
  }
  .tile.on {
    background: var(--accent-bg);
    border-color: rgba(245, 165, 36, 0.5);
  }
  .code {
    font-family: var(--mono);
    font-size: 11px;
    color: var(--accent);
  }
  .filters {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
  }
  .search {
    position: relative;
    flex: 1;
    min-width: 220px;
    display: flex;
    align-items: center;
    color: var(--muted);
  }
  .search :global(svg) {
    position: absolute;
    left: 10px;
    pointer-events: none;
  }
  .search input {
    width: 100%;
    height: 34px;
    padding-left: 32px;
  }
  .chips {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .chip {
    padding: 4px 11px;
    border-radius: 99px;
    border: 1px solid var(--card-line);
    background: var(--card);
    font-size: 12.5px;
    cursor: pointer;
    transition:
      background-color 0.16s ease,
      border-color 0.16s ease,
      color 0.16s ease;
  }
  .chip.on {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-ink);
    font-weight: 600;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
    margin: 0 -6px;
    padding: 0 6px;
  }
  .vendor {
    margin-bottom: 14px;
    animation: rise 0.4s var(--ease-out) both;
  }
  .vendor h3,
  .section {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 4px 0 8px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .vmark {
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border-radius: 6px;
    background: var(--chip);
    color: var(--text);
    font-family: var(--display);
    letter-spacing: 0;
  }
  .count {
    padding: 0 6px;
    border-radius: 99px;
    background: rgba(255, 255, 255, 0.06);
    letter-spacing: 0;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 8px;
  }
  .card,
  .option {
    position: relative;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 11px 12px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 12px;
    text-align: left;
    cursor: pointer;
    transition:
      background-color 0.16s ease,
      border-color 0.16s ease,
      transform 0.14s ease,
      box-shadow 0.2s ease;
  }
  .card:hover,
  .option:not(.static):hover {
    border-color: #343a46;
    transform: translateY(-1px);
  }
  .card.on {
    background: var(--accent-bg);
    border-color: rgba(245, 165, 36, 0.55);
    box-shadow: 0 8px 24px -14px rgba(245, 165, 36, 0.6);
  }
  .pic,
  .opt-icon {
    flex: none;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 10px;
    background: var(--chip);
    color: var(--muted);
    transition: color 0.16s ease;
  }
  .card.on .pic {
    color: var(--accent);
  }
  .opt-icon.ok {
    color: var(--ok);
    background: rgba(74, 222, 128, 0.1);
  }
  .txt {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .txt b {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tick {
    position: absolute;
    top: 8px;
    right: 8px;
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: var(--accent);
    color: var(--accent-ink);
    opacity: 0;
    transform: scale(0.4);
    transition:
      opacity 0.18s ease,
      transform 0.3s var(--ease-spring);
  }
  .card.on .tick {
    opacity: 1;
    transform: none;
  }
  .options {
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-width: 560px;
  }
  .option.static {
    cursor: default;
  }
  .option > :global(svg:last-child) {
    color: var(--muted);
  }
  .callout {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    max-width: 560px;
    padding: 9px 12px;
    border-radius: 10px;
    border: 1px solid var(--card-line);
    background: var(--card);
    color: var(--muted);
    font-size: 12.5px;
    line-height: 1.45;
  }
  .callout.warn {
    background: rgba(227, 195, 90, 0.08);
    border-color: rgba(227, 195, 90, 0.28);
    color: var(--warn);
  }
  .callout.err {
    background: rgba(239, 107, 107, 0.08);
    border-color: rgba(239, 107, 107, 0.3);
    color: #f59a9a;
  }
  .callout > :global(svg) {
    flex: none;
    margin-top: 1px;
  }
  .done-head {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .done-icon {
    display: grid;
    place-items: center;
    width: 42px;
    height: 42px;
    border-radius: 50%;
    color: var(--ok);
    background: rgba(74, 222, 128, 0.14);
    animation: pop 0.5s var(--ease-spring) 0.1s both;
  }
  .summary {
    display: grid;
    gap: 6px;
    max-width: 560px;
    margin: 4px 0 0;
  }
  .summary > div {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 14px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: 11px;
    animation: rise 0.4s var(--ease-out) both;
  }
  .summary dt {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--muted);
  }
  .summary dd {
    margin: 0;
    font-weight: 600;
    text-align: right;
  }
  .sub {
    color: var(--muted);
    font-size: 12px;
  }
  .empty {
    padding: 30px;
    text-align: center;
  }
  .foot-note {
    margin: 0;
  }
  footer {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 12px 16px 12px 20px;
    border-top: 1px solid var(--line);
    background: rgba(255, 255, 255, 0.012);
  }
  .with-icon {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .grow {
    flex: 1;
    text-align: center;
  }
</style>
