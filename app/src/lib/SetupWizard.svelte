<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Kreator pierwszego uruchomienia: język → drukarki (presety systemowe) → import z innych slicerów
     → drukarka w sieci → podsumowanie (wybór drukarki, filamentu i procesu). W małym instalatorze
     drukarki producentów bez pakietu pochodzą z katalogu wydania presetów; ich pakiety są pobierane
     (podpisane, z postępem) dopiero przy zakończeniu. Bez sieci: generic + import, zakończenie
     także bez drukarki. -->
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
  import { listen } from "@tauri-apps/api/event";
  import Logo from "./Logo.svelte";
  import { fly } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { open } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import type { IconName } from "./Icon.svelte";
  import OrcaImportDialog from "./OrcaImportDialog.svelte";
  import PrinterDialog from "./PrinterDialog.svelte";
  import PrinterPicker from "./PrinterPicker.svelte";
  import { api, PRINTER_KINDS } from "./api";
  import type {
    OnlinePackage,
    OnlineVendors,
    PresetBrief,
    PresetSummary,
    PresetUpdateRef,
    PrinterCatalog,
    PrinterView,
    VendorDownloadProgress,
    VendorInstallResult,
  } from "./api";
  import { downloadsFor, printersOfPackages, toggleId } from "./printerCatalog";
  import { downloadRefs, downloadTotals, formatSize } from "./vendorSelection";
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
  let catalog = $state.raw<PrinterCatalog | null>(null);
  let catalogError = $state("");
  let chosen = $state<string[]>((() => [...initial])());
  /** Wydanie presetów: pakiety do pobrania i katalog ich drukarek (`null` – jeszcze nie wiadomo). */
  let online = $state.raw<OnlineVendors | null>(null);
  /** Trwające wczytywanie katalogu (zakończenie kreatora na nie czeka) i numer ostatniego. */
  let catalogLoad: Promise<void> | null = null;
  let catalogSeq = 0;
  function loadCatalog(refresh = false): Promise<void> {
    const seq = ++catalogSeq;
    const run = async () => {
      catalogError = "";
      let local: PrinterCatalog;
      try {
        local = await api.printerCatalog();
      } catch (e) {
        if (seq === catalogSeq) catalogError = String(e);
        return;
      }
      if (seq !== catalogSeq) return;
      catalog = local;
      // Drukarki producentów, których pakietów nie ma (katalog wydania); błąd sieci – same zainstalowane.
      let next: OnlineVendors;
      try {
        next = await api.onlineVendors(refresh, true);
      } catch (e) {
        next = { packages: [], error: String(e), has_catalog: false, catalog_error: null, vendors: null, rev: 0 };
      }
      // Starsza odpowiedź nie nadpisuje nowszej (np. po pobraniu pakietu).
      if (seq !== catalogSeq) return;
      online = next;
      if (next.vendors) catalog = { rev: next.rev, vendors: next.vendors };
    };
    const p = run();
    catalogLoad = p;
    return p;
  }
  /** Pakiety z wydania, których nie ma (lista zastępcza, gdy wydanie nie publikuje katalogu drukarek). */
  const notInstalled = $derived((online?.packages ?? []).filter((p) => p.installed === null && p.compatible));
  /** Pakiety do pobrania dla wybranych drukarek. */
  const pending = $derived(catalog ? downloadsFor(catalog.vendors, chosen) : []);
  const pendingInfo = $derived(downloadTotals(online?.packages ?? [], pending));
  const pendingNames = $derived(pending.map((id) => online?.packages.find((p) => p.id === id)?.name ?? id));

  // ---------- pobieranie pakietów ----------
  let progress = $state<VendorDownloadProgress | null>(null);
  let downloading = $state(false);
  async function download(refs: PresetUpdateRef[]): Promise<VendorInstallResult> {
    downloading = true;
    let stop = () => {};
    try {
      stop = await listen<VendorDownloadProgress>("vendor-download", (e) => (progress = e.payload));
      return await api.installVendorPackages(refs, false);
    } finally {
      stop();
      progress = null;
      downloading = false;
    }
  }
  /** Lista zastępcza: pobiera pakiet producenta od razu (wydanie bez katalogu drukarek). */
  let fallbackError = $state("");
  async function downloadNow(p: OnlinePackage) {
    fallbackError = "";
    try {
      const r = await download(downloadRefs([p], [p.id]));
      if (r.errors.length) fallbackError = r.errors.join("; ");
      await onlibrary();
      await loadCatalog();
    } catch (e) {
      fallbackError = String(e);
    }
  }
  onMount(async () => {
    loadCatalog();
    try {
      physical = await api.listPrinters();
    } catch {
      physical = [];
    }
  });
  function toggle(id: string) {
    chosen = toggleId(chosen, id);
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
  // Drukarki wyłączonych producentów nie są w `presets` (biblioteka ma tylko włączonych
  // producentów) – nazwy z katalogu, zgodne presety z podglądu; producentów włącza dopiero
  // zakończenie kreatora.
  const byId = $derived(new Map(presets.map((p) => [p.id, p])));
  const catalogNames = $derived(
    new Map((catalog?.vendors ?? []).flatMap((v) => v.models.flatMap((m) => m.nozzles.map((z) => [z.printer, z.name] as const)))),
  );
  let previewNames = $state<Map<string, string>>(new Map());
  const name = (id: string) => byId.get(id)?.name ?? catalogNames.get(id) ?? previewNames.get(id) ?? id;
  const valid = $derived(chosen.filter((id) => byId.get(id)?.kind === "printer" || catalogNames.has(id)));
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
      .setupPreview(p)
      .then((c) => {
        if (p !== primary) return;
        previewNames = new Map([...c.filaments, ...c.processes].map((x) => [x.id, x.name]));
        match = { printer: p, filament: pick(c.filaments, /\bpla\b/i), process: pick(c.processes, /0\.20/) };
      })
      .catch(() => {
        if (p === primary) match = { printer: p, filament: "", process: "" };
      });
  });
  /** Preferuje preset systemowy pasujący do wzorca (generyczny PLA, warstwa 0.20 mm). */
  function pick(list: PresetBrief[], re: RegExp): string {
    const sys = list.filter((x) => x.origin === "system");
    return (sys.find((x) => re.test(x.name)) ?? list.find((x) => re.test(x.name)) ?? sys[0] ?? list[0])?.id ?? "";
  }

  let finishing = $state(false);
  let error = $state("");
  async function finish() {
    if (primary && !match) return;
    finishing = true;
    error = "";
    try {
      // Lista pakietów do pobrania musi być znana (katalog wczytuje się w tle).
      await catalogLoad;
      // Najpierw pakiety producentów wybranych drukarek, których nie ma (dokładnie wpisy wydania).
      const pkgs = pending;
      if (pkgs.length) {
        const refs = downloadRefs(online?.packages ?? [], pkgs);
        if (refs.length !== pkgs.length) throw new Error(t("The preset release changed – go back to the printers and try again."));
        const r = await download(refs);
        await onlibrary();
        if (r.errors.length) {
          const failed = pkgs.filter((id) => !r.installed.includes(id));
          const drop = new Set(catalog ? printersOfPackages(catalog.vendors, failed) : []);
          chosen = chosen.filter((id) => !drop.has(id));
          await loadCatalog();
          error = t("Some packages could not be downloaded: {list}", { list: r.errors.join("; ") }) + " " + t("Their printers were unselected – try again or pick other printers.");
          finishing = false;
          return;
        }
        await loadCatalog();
      }
      if (!primary) {
        // Bez drukarki (np. bez sieci w małym instalatorze): kreator ukończony, wybór producentów bez zmian.
        await api.finishSetup(valid);
        onclose();
        return;
      }
      let m = match;
      if (!m || m.printer !== primary || pkgs.length) {
        const c = await api.setupPreview(primary);
        m = { printer: primary, filament: pick(c.filaments, /\bpla\b/i), process: pick(c.processes, /0\.20/) };
      }
      // Włącza dokładnie producentów wybranych drukarek i ustawianego wyboru (bez drukarek
      // producentów – wybór bez zmian) i wczytuje bibliotekę od nowa.
      await api.finishSetup(valid, true, [m.printer, m.filament, m.process].filter(Boolean));
      onfinish({ ...m, printers: valid });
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
    if (e.key === "Escape" && !e.defaultPrevented && !importOpen && !printerOpen) skip();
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
              <Logo size={64} animated />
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
            <PrinterPicker {catalog} bind:chosen {current} error={catalogError} onretry={() => loadCatalog(true)} />
            {#if online?.error}
              <div class="callout warn">
                <Icon name="warning" size={15} />
                <span>
                  {t("Printers of manufacturers whose presets are not installed cannot be listed right now: {error}", { error: online.error })}
                  {t("Import profiles from another slicer in the next step, or download manufacturers later in Preset manager → Manufacturers.")}
                  <button class="link" onclick={() => loadCatalog(true)}>{t("Try again")}</button>
                </span>
              </div>
            {:else if online && !online.has_catalog && notInstalled.length}
              <div class="more">
                <span class="sub">{t("More manufacturers can be downloaded (signed preset packages) – click one to download it now:")}</span>
                <div class="chips">
                  {#each notInstalled as p (p.id)}
                    <button class="chip" disabled={downloading} onclick={() => downloadNow(p)} title={t("download {size}", { size: formatSize(p.size) })}>
                      <Icon name="import" size={12} />{p.name}
                    </button>
                  {/each}
                </div>
                {#if progress?.phase === "download"}<span class="sub">{t("Downloading {name} ({n} of {total})…", { name: progress.name, n: progress.done + 1, total: progress.total })}</span>{/if}
                {#if fallbackError}<span class="sub err-text">{fallbackError}</span>{/if}
              </div>
            {/if}
            <p class="sub foot-note">
              {chosen.length ? tn(chosen.length, "{n} printer selected|{n} printers selected") : t("Not on the list? Import it from another slicer in the next step.")}
              {#if pending.length}
                · {t("Presets of {list} ({size}) are downloaded when you finish.", { list: pendingNames.join(", "), size: formatSize(pendingInfo.size) })}
              {/if}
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
              <div style:animation-delay="100ms"><dt><Icon name="spool" size={15} />{t("Filament")}</dt><dd>{match?.filament ? name(match.filament) : pending.length ? t("chosen after the download") : "–"}</dd></div>
              <div style:animation-delay="160ms"><dt><Icon name="layers" size={15} />{t("Process")}</dt><dd>{match?.process ? name(match.process) : pending.length ? t("chosen after the download") : "–"}</dd></div>
              <div style:animation-delay="220ms"><dt><Icon name="wifi" size={15} />{t("Network printers")}</dt><dd>{physical.length}</dd></div>
            </dl>
            {#if pending.length}
              <div class="callout"><Icon name="import" size={15} /><span>{t("Presets of {list} ({size}) are downloaded when you press Start slicing.", { list: pendingNames.join(", "), size: formatSize(pendingInfo.size) })}</span></div>
            {/if}
            {#if progress?.phase === "download"}
              <div class="callout"><Icon name="import" size={15} /><span>{t("Downloading {name} ({n} of {total})…", { name: progress.name, n: progress.done + 1, total: progress.total })}</span></div>
            {/if}
            {#if !primary}
              <div class="callout warn">
                <Icon name="warning" size={15} />
                <span>
                  {t("No printer chosen – go back and pick one.")}
                  {#if online?.error}{t("Without a connection you can finish now with the generic presets and download manufacturers later in Preset manager → Manufacturers.")}{/if}
                </span>
              </div>
            {/if}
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
        <button class="primary small with-icon" onclick={finish} disabled={(!!primary && !match) || finishing}>
          <Icon name={pending.length ? "import" : "check"} size={14} />{primary ? (pending.length ? t("Download and start slicing") : t("Start slicing")) : t("Finish without a printer")}
        </button>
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
      await loadCatalog();
      imported = [...new Set([...imported, ...ids])];
      chosen = [...new Set([...chosen, ...ids])];
    }}
  />
{/if}

{#if printerOpen}
  <PrinterDialog
    edit={null}
    presets={presets.filter((p) => p.kind === "printer" && (valid.includes(p.id) || p.origin === "user" || p.id === current))}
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
  .more {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    max-height: 96px;
    overflow: auto;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 4px 9px;
    border-radius: 99px;
    background: var(--card);
    border: 1px solid var(--card-line);
    font-size: 12px;
    cursor: pointer;
  }
  .chip:hover:not(:disabled) {
    border-color: rgba(245, 165, 36, 0.5);
  }
  .err-text {
    color: #f59a9a;
  }
  .link {
    padding: 0;
    background: none;
    border: none;
    color: var(--accent);
    cursor: pointer;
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
