<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Główne okno: zakładki „Przygotuj” i „Podgląd” (układ jak w OrcaSlicer). -->
<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { MediaQuery } from "svelte/reactivity";
  import Logo from "$lib/Logo.svelte";
  import { ask, open, save as saveDialog } from "@tauri-apps/plugin-dialog";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { listen } from "@tauri-apps/api/event";
  import Viewport from "$lib/Viewport.svelte";
  import type { ColorTool, ObjectChange, PaintMode, Tool } from "$lib/Viewport.svelte";
  import PaintPanel from "$lib/PaintPanel.svelte";
  import SettingsPanel from "$lib/SettingsPanel.svelte";
  import ObjectPanel from "$lib/ObjectPanel.svelte";
  import ObjectSettings from "$lib/ObjectSettings.svelte";
  import LayerHeightPanel from "$lib/LayerHeightPanel.svelte";
  import type { Samples } from "$lib/layerProfile";
  import { layerLimits, profileAfterTransform, resample } from "$lib/layerProfile";
  import PreviewPanel from "$lib/PreviewPanel.svelte";
  import PresetDialog from "$lib/PresetDialog.svelte";
  import PresetSave from "$lib/PresetSave.svelte";
  import DevicePanel from "$lib/DevicePanel.svelte";
  import PrinterDialog from "$lib/PrinterDialog.svelte";
  import LimitsDialog from "$lib/LimitsDialog.svelte";
  import FlushDialog from "$lib/FlushDialog.svelte";
  import { formatMatrix, parseMatrix, removeFromMatrix, resizeMatrix } from "$lib/flush";
  import { BED_PLATES, plateBedTemp } from "$lib/bedPlate";
  import MeasureDialog from "$lib/MeasureDialog.svelte";
  import { AUTO, systemLanguageName, i18n, label, t, tn, setLanguage, addLanguages } from "$lib/i18n.svelte";
  import type { SettingInfo } from "$lib/slowdown";
  import SendDialog from "$lib/SendDialog.svelte";
  import UpdateBanner from "$lib/UpdateBanner.svelte";
  import PresetUpdateBanner from "$lib/PresetUpdateBanner.svelte";
  import MissingVendorsBanner from "$lib/MissingVendorsBanner.svelte";
  import Icon from "$lib/Icon.svelte";
  import type { IconName } from "$lib/Icon.svelte";
  import HelpDialog from "$lib/HelpDialog.svelte";
  import AnalyticsConsent from "$lib/AnalyticsConsent.svelte";
  import AboutDialog from "$lib/AboutDialog.svelte";
  import OrcaImportDialog from "$lib/OrcaImportDialog.svelte";
  import CalibrationDialog from "$lib/CalibrationDialog.svelte";
  import PlylineOneSettings from "$lib/PlylineOneSettings.svelte";
  import PresetManager from "$lib/PresetManager.svelte";
  import PlateBar from "$lib/PlateBar.svelte";
  import type { PlateInfo } from "$lib/plates";
  import { PRIMARY as IMEX_PRIMARY, imexFromConfig, modeTools, violatesZones, zoneLayout } from "$lib/imex";
  import {
    MAX_PLATES,
    isBlankProject,
    mergeImportedPlates,
    packArea,
    packPlates,
    plateAfterRemove,
    plateFileName,
    stripGcodeExt,
    templatePlateName,
    plateOfImported,
    plateOrigin,
  } from "$lib/plates";
  import { confirmPostProcess } from "$lib/postProcess";
  import SetupWizard from "$lib/SetupWizard.svelte";
  import MyPrintersDialog from "$lib/MyPrintersDialog.svelte";
  import { ADD_PRINTER, myPrinterIds } from "$lib/printerCatalog";
  import { api, at, first, formatTime, ROLE_INFO, sameAsPreset, WIZARD_KINDS } from "$lib/api";
  import type {
    Changes,
    LibraryInfo,
    PresetSummary,
    PresetType,
    PrinterView,
    ProjectSettings,
    UpdateChannel,
    UpdateInfo,
    ExtraFilament,
    ResolvedConfig,
    CalibModel,
    CalibKind,
    CalibStep,
    Role,
    SequentialCheck,
    SettingDef,
    SliceSummary,
  } from "$lib/api";
  import type { Bed, PlateObject } from "$lib/scene";
  import { arrange, bedRect, emptyChannel, fitsBed, freeSpot, maxColorState, newPaint, paintCount, paintFromSets, paintToSets, placement } from "$lib/scene";
  import type { ObjectPaint } from "$lib/scene";
  import { bestObjectPos, importRotation } from "$lib/objectPlacement";
  import type { ColorMode, PreviewGeometry } from "$lib/preview";
  import { buildPreview, nozzleAt } from "$lib/preview";
  import type { LayerAction } from "$lib/layerActions";
  import { layerColors as actionColors, mergeActions } from "$lib/layerActions";

  const MODEL_EXT = ["stl", "obj", "3mf", "step", "stp"];
  const PROCESS_TABS: { id: string; label: string; categories: string[] }[] = $derived([
    { id: "quality", label: t("Quality"), categories: ["process.quality"] },
    { id: "strength", label: t("Strength"), categories: ["process.walls", "process.infill"] },
    { id: "speed", label: t("Speed"), categories: ["process.speed", "process.acceleration"] },
    { id: "support", label: t("Support"), categories: ["process.support"] },
    { id: "multi", label: t("Filaments"), categories: ["process.multimaterial"] },
    { id: "other", label: t("Others"), categories: ["process.adhesion", "process.advanced"] },
  ]);

  // ---------- presety ----------
  let schema = $state<SettingDef[]>([]);
  let library = $state<LibraryInfo | null>(null);
  let printer = $state("");
  let filament = $state("");
  /** Filamenty 2., 3.… (druk wielokolorowy). */
  let extra = $state<ExtraFilament[]>([]);
  let process = $state("");
  let compatible = $state<{ filaments: string[]; processes: string[] }>({ filaments: [], processes: [] });
  let changes = $state<Changes>({});
  let config = $state<ResolvedConfig | null>(null);
  /** Konfiguracja samych presetów (bez zmian z edytora) – do rozpoznania powrotu do wartości z presetu. */
  let baseConfig = $state.raw<ResolvedConfig | null>(null);
  let error = $state("");
  let processTab = $state("quality");
  let dialog = $state<"printer" | "filament" | null>(null);
  /** Okno objętości płukania (macierz z → na). */
  let flushOpen = $state(false);
  let savedPreset = $state("");

  const presets = $derived(library?.presets ?? []);
  const byId = $derived(new Map(presets.map((p) => [p.id, p])));
  const names = $derived(Object.fromEntries(presets.map((p) => [p.id, p.name])));
  const printers = $derived(presets.filter((p) => p.kind === "printer"));
  const ownerOf = $derived(new Map(schema.map((d) => [d.key, d.owner])));
  const changedIn = (owner: PresetType) => Object.keys(changes).filter((k) => ownerOf.get(k) === owner);
  const selectedFor: Record<"printer" | "filament" | "process", () => string> = {
    printer: () => printer,
    filament: () => filament,
    process: () => process,
  };
  const value = (key: string) => first(config?.entries[key])?.value;
  /** Drukarka z wyborem płyty stołu (`support_multi_bed_types`) i temperatura stołu wybranej płyty. */
  const multiPlate = $derived(value("support_multi_bed_types") === true);
  const plateBed = $derived(plateBedTemp(value, multiPlate, value("curr_bed_type")));
  /** Nazwa płyty (`curr_bed_type`) – stałe klucze tłumaczeń. */
  function plateLabel(id: string): string {
    switch (id) {
      case "cool_plate": return t("Cool Plate (smooth)");
      case "engineering_plate": return t("Engineering Plate");
      case "high_temp_plate": return t("Smooth High Temp Plate");
      case "textured_cool_plate": return t("Textured Cool Plate");
      case "supertack_plate": return t("Cool Plate SuperTack");
      default: return t("Textured PEI Plate");
    }
  }
  const filaments = $derived(filament ? [filament, ...extra.map((e) => e.preset)] : []);
  const slotChanges = $derived(extra.map((e) => (e.colour ? { filament_colour: e.colour } : {})));
  /** Kolor każdego filamentu (#RRGGBB). */
  const filamentColors = $derived(
    filaments.map((_, i) => {
      const c = String(at(config?.entries["filament_colour"], i)?.value ?? "");
      const m = /^#?([0-9a-fA-F]{6})/.exec(c.trim());
      return m ? `#${m[1]}` : "#f2efe9";
    }),
  );
  const bed = $derived<Bed>({
    shape: String(value("bed_shape") ?? "rectangle"),
    x: Number(value("bed_size_x") ?? 220),
    y: Number(value("bed_size_y") ?? 220),
    h: Number(value("max_print_height") ?? 250),
    centered: value("bed_origin") === "center",
  });
  /** IDEX/IQEX (Orca `is_imex`): tryb kopii / lustra – modele tylko w strefie głównej głowicy. */
  const imex = $derived(imexFromConfig(value));
  const imexMode = $derived(String(value("imex_parallel_mode") ?? IMEX_PRIMARY) || IMEX_PRIMARY);
  const imexZones = $derived.by(() => {
    if (!imex || imexMode === IMEX_PRIMARY) return null;
    const tools = modeTools(imex, imexMode);
    return tools ? zoneLayout(imex, tools, bedRect(bed)) : null;
  });
  /** Obiekt mieści się na stole (i w strefie głównej głowicy w trybie kopii / lustra). */
  function fitsPrint(o: PlateObject): boolean {
    const pl = placement(o);
    return fitsBed(pl, bed) && !(imexZones && violatesZones(imexZones, [pl.min.x, pl.min.y, pl.max.x, pl.max.y]));
  }
  const errors = $derived((config?.diagnostics ?? []).filter((d) => d.severity === "error"));

  // ---------- płyta ----------
  let objects = $state<PlateObject[]>([]);
  /** Płyty projektu (jak w OrcaSlicer); obiekt należy do płyty `o.plate`. */
  let plates = $state<PlateInfo[]>([{ name: "", locked: false }]);
  /** Płyta aktywna: cięcie, podgląd, eksport i wysyłka. */
  let activePlate = $state(0);
  const plateOf = (o: PlateObject) => o.plate ?? 0;
  const plateObjects = $derived(objects.filter((o) => plateOf(o) === activePlate));
  /** Lista obiektów pogrupowana wg płyt. */
  const listed = $derived(objects.toSorted((a, b) => plateOf(a) - plateOf(b)));
  let selected = $state<number[]>([]);
  let tool = $state<Tool>("move");
  let paintMode = $state<PaintMode>("seam");
  let paintColor = $state(2);
  let colorTool = $state<ColorTool>("brush");
  let fillAngle = $state(30);
  let brush = $state(2);
  let tab = $state<"prepare" | "preview" | "device">("prepare");

  // ---------- drukarki fizyczne ----------
  let physical = $state<PrinterView[]>([]);
  let devicePrinter = $state("");
  let printerDialog = $state<{ edit: PrinterView | null } | null>(null);
  let limitsFor = $state<PrinterView | null>(null);
  let sendOpen = $state(false);
  let orcaOpen = $state(false);
  let managerOpen = $state(false);
  let wizardOpen = $state(false);
  /** Drukarki wybrane w kreatorze pierwszego uruchomienia (grupa „Moje drukarki”). */
  let myPrinters = $state<string[]>([]);
  /** Okno „Moje drukarki” (dodawanie drukarek z biblioteki producentów). */
  let myPrintersOpen = $state(false);
  /** Drukarki na liście okna głównego: z kreatora, własne, zaimportowane i bieżąca – nie cała biblioteka. */
  const mine = $derived(myPrinterIds(myPrinters, presets, printer));
  const minePresets = $derived(mine.map((id) => byId.get(id)).filter((p): p is PresetSummary => !!p));
  // ---------- kalibracje ----------
  let aboutOpen = $state(false);
  let consent = $state<[boolean | null, boolean | null]>();
  let diagnostics = $state(false);

  $effect(() => {
    if (!diagnostics) return;
    const controller = new AbortController();
    const options = { signal: controller.signal, capture: true };
    const report = (kind: Parameters<typeof api.uiDiagnostic>[0]) => void api.uiDiagnostic(kind).catch(() => {});
    window.addEventListener("error", (e) => { if (e instanceof ErrorEvent) report("script"); }, options);
    window.addEventListener("unhandledrejection", () => report("rejection"), options);
    document.addEventListener("webglcontextlost", () => report("webgl"), options);
    let last = performance.now();
    document.addEventListener("visibilitychange", () => { last = performance.now(); }, options);
    const timer = setInterval(() => {
      const now = performance.now();
      // A late tick can also mean the computer slept. Record it only as a delay.
      if (!document.hidden && now - last > 15000 && now - last < 60000) report("stall");
      last = now;
    }, 5000);
    return () => { controller.abort(); clearInterval(timer); };
  });

  async function showPrivacy(firstRun = false) {
    try {
      const current = await api.analyticsConsent();
      diagnostics = current[1] === true;
      if (!firstRun || current.includes(null)) consent = current;
    } catch (e) {
      if (!firstRun) error = String(e);
    }
  }
  const CHANNEL_KEY = "plyline.updateChannel";
  const savedChannel = localStorage.getItem(CHANNEL_KEY);
  let updateChannel = $state<UpdateChannel>((savedChannel ?? import.meta.env.VITE_PLYLINE_UPDATE_CHANNEL) === "alpha" ? "alpha" : "stable");
  let updateBanner: UpdateBanner | undefined = $state();

  async function checkUpdates(channel: UpdateChannel) {
    if (!updateBanner || updateBanner.isBusy()) throw new Error(t("Another operation is in progress."));
    if (channel !== updateChannel) {
      localStorage.setItem(CHANNEL_KEY, channel);
      updateChannel = channel;
      await tick();
    }
    return updateBanner.check();
  }
  let calibOpen = $state(false);
  let activeTest = $state<{ kind: CalibKind; title: string; key: string; steps: CalibStep[]; instructions: string } | null>(null);
  let hiddenOne = $state<number | null>(null);
  const one = $derived(plateObjects.find((o) => o.plyline_one));
  const calib = $derived.by(() => {
    if (!one) return activeTest;
    if (one.id === hiddenOne) return null;
    return {
      kind: "plyline_one" as const, title: "Plyline One", key: "pressure_advance",
      steps: [],
      instructions: t("Measure the cooled base and rear bar. Measure the height of the cleanest PA corner from the top of the base where the tower starts. Inspect the 10 and 20 mm bridges and the 0.90 mm wall."),
    };
  });
  let measureOpen = $state(false);
  let calibValue = $state("");
  let calibHelp = $state(true);
  /** Preset drukarki, którym pocięto aktualny G-code. */
  let slicedPrinter = $state("");

  /** Folder dodatkowych języków (do pokazania w pomocy). */
  let langDir = $state("");
  async function loadLanguages() {
    try {
      const l = await api.listLanguages();
      langDir = l.dir;
      const errs = [...l.errors, ...addLanguages(l.files)];
      if (errs.length) error = errs.join("\n");
    } catch {
      /* bez dodatkowych języków */
    }
  }

  async function loadPrinters() {
    try {
      physical = await api.listPrinters();
    } catch (e) {
      notice = t("Cannot load the printer list: {error}", { error: String(e) });
    }
  }

  /** Nazwa pliku z obiektów płyty (domyślnie aktywnej). */
  function plateName(p = activePlate) {
    const list = objects.filter((o) => plateOf(o) === p);
    const base = list.length === 1 ? list[0].name : list.length ? t("{name}_and_others", { name: list[0].name }) : t("plate");
    return base.replace(/\.(stl|obj|3mf|step|stp)$/i, "");
  }
  /**
   * Nazwa G-code aktywnej płyty (bez rozszerzenia): z szablonu `filename_format`, gdy jest
   * własny, inaczej z nazw obiektów, przy kilku płytach z numerem płyty (`_plate_N`).
   */
  function gcodeName() {
    const custom = slicedActive
      ? templatePlateName(sliced?.file_name, String(value("filename_format") ?? ""), activePlate, plates.length)
      : "";
    if (custom) return custom;
    return plates.length > 1 ? plateFileName(plateName(), activePlate).replace(/\.gcode$/i, "") : plateName();
  }
  let lastDir = "";

  const selectedObject = $derived(selected.length === 1 ? objects.find((o) => o.id === selected[0]) : undefined);
  const dockObjectTools = new MediaQuery("(max-width: 1399px), (max-height: 740px)");
  /** Obiekty poza stołem swojej płyty (wszystkie płyty / płyta aktywna). */
  const outsideAll = $derived(objects.filter((o) => !fitsPrint(o)).map((o) => o.name));
  const outside = $derived(plateObjects.filter((o) => !fitsPrint(o)).map((o) => o.name));

  // ---------- cięcie i podgląd ----------
  // Bez głębokiej reaktywności: wynik cięcia jest tylko podmieniany w całości (duże tablice ścieżek).
  let sliced = $state.raw<SliceSummary | null>(null);
  /** Płyta, której wynik jest w `sliced`. */
  let slicedPlate = $state(0);
  let busy = $state("");
  let updating = $state(false);
  let started = $state(false);
  let slicing = $state(false);
  /** Postęp bieżącego cięcia (zdarzenia `slice-progress` z backendu) dla płyty i klucza `for`. */
  let progress = $state<{ plate: number; key: string; percent: number; stage: string } | null>(null);
  function trackProgress(plate: number, key: string) {
    progress = { plate, key, percent: 0, stage: "prepare" };
  }
  /** Nazwa etapu cięcia do wyświetlenia. */
  function stageLabel(stage: string): string {
    switch (stage) {
      case "prepare": return t("Preparing");
      case "slice": return t("Slicing the model into layers");
      case "walls": return t("Generating walls");
      case "surfaces": return t("Detecting top and bottom surfaces");
      case "infill": return t("Generating infill");
      case "supports": return t("Generating supports");
      case "ordering": return t("Ordering paths and travel moves");
      case "gcode": return t("Writing G-code");
      case "preview": return t("Preparing the preview");
      default: return "";
    }
  }
  onMount(() => {
    const un = listen<{ plate: number; key: string; stage: string; percent: number }>("slice-progress", (e) => {
      const p = e.payload;
      if (progress && progress.plate === p.plate && progress.key === p.key && p.percent >= progress.percent)
        progress = { ...progress, percent: p.percent, stage: p.stage };
    });
    return () => void un.then((f) => f());
  });
  /** Krótkie potwierdzenie po cięciu (znika samo). */
  let toast = $state<{ secs: string; time: string; weight: string; layers: number } | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | undefined;
  let notice = $state("");
  let dragging = $state(false);
  let colorMode = $state<ColorMode>("role");
  let roles = $state<Record<Role, boolean>>(
    Object.fromEntries(Object.keys(ROLE_INFO).map((r) => [r, true])) as Record<Role, boolean>,
  );
  let showTravel = $state(false);
  let showSeams = $state(false);
  let showRetracts = $state(false);
  let layerLo = $state(0);
  let layerHi = $state(0);
  let move = $state(-1);
  /** Liczba warstw poprzedniego wyniku (do zachowania wybranego zakresu po ponownym cięciu). */
  let layerCount = 0;
  /** Górna warstwa wybrana suwakiem (Infinity = do końca) i ustawiona po ostatnim cięciu. */
  let wantHi = Infinity;
  let lastHi = -1;
  const ANIM_KEY = "plyline.layerAnimation";
  let animateLayers = $state(localStorage.getItem(ANIM_KEY) !== "0");
  $effect(() => localStorage.setItem(ANIM_KEY, animateLayers ? "1" : "0"));
  let previewGeom = $state<PreviewGeometry | null>(null);
  /** Płyta geometrii podglądu: po przełączeniu płyty stary podgląd nie jest rysowany przy nowej płycie. */
  let previewPlate = $state(0);
  let viewport: Viewport | undefined = $state();
  let webglUnavailable = $state(false);

  // ---------- zapamiętany wybór ----------
  const SELECTION_KEY = "slicer.selection";
  function loadSelection(): { printer?: string; filament?: string; process?: string } {
    try {
      return JSON.parse(localStorage.getItem(SELECTION_KEY) ?? "{}");
    } catch {
      return {};
    }
  }
  $effect(() => {
    const sel = { printer, filament, process };
    if (sel.printer) localStorage.setItem(SELECTION_KEY, JSON.stringify(sel));
  });

  /** Czeka, aż konfiguracja wybranych presetów będzie gotowa (wymiary stołu). */
  async function waitForConfig() {
    for (let i = 0; i < 100 && !(config && compatible.processes.includes(process)); i++) {
      await new Promise((r) => setTimeout(r, 50));
    }
    await new Promise((r) => setTimeout(r, 200));
  }

  async function loadLibrary() {
    library = await api.presets();
  }

  /** Chowa ekran startowy z app.html (widoczny od uruchomienia do wczytania biblioteki presetów). */
  function hideSplash() {
    const s = document.getElementById("splash");
    if (!s) return;
    s.classList.add("gone");
    setTimeout(() => s.remove(), 250);
  }

  onMount(async () => {
    try {
      [schema] = await Promise.all([api.schema(), loadLibrary(), loadPrinters(), loadLanguages()]);
      const saved = loadSelection();
      printer = saved.printer && byId.get(saved.printer)?.kind === "printer" ? saved.printer : (printers[0]?.id ?? "");
      if (saved.filament && byId.has(saved.filament)) filament = saved.filament;
      if (saved.process && byId.has(saved.process)) process = saved.process;
      await tick();
      const session = await api.updateSession();
      if (session) {
        updating = true;
        const setup = await api.setupState().catch(() => null);
        if (setup) myPrinters = setup.printers;
        if (session.file) {
          await addFiles([session.file]);
          if (projectPath !== session.file || objects.length !== session.count) {
            error = t("Could not restore the project. Recovery file: {path}", { path: session.file });
            return;
          }
        } else {
          await applyProjectSettings(session.settings);
          plates = (session.settings.plates ?? [{ name: "", locked: false }]).map((p, i) => ({
            name: p.name ?? "", locked: !!p.locked, actions: session.settings.layer_actions?.[i],
          }));
        }
        activePlate = Math.min(session.activePlate, plates.length - 1);
        projectPath = session.path;
        if (projectPath) lastDir = projectPath.replace(/[\\/][^\\/]*$/, "");
        savedState = session.dirty ? "" : projectState;
        notice = session.rollback ? t("Update failed. The previous version was restored.") : t("Update applied.");
        if (session.error) error = session.error;
        await api.finishUpdate();
        return;
      }
      hideSplash();
      const args = await api.startupArgs();
      // Kreator przy pierwszym uruchomieniu: bez presetów użytkownika i bez zapisanego „ukończono”.
      const setup = await api.setupState().catch(() => null);
      if (setup) {
        myPrinters = setup.printers;
        if (!setup.done && setup.user_presets === 0 && !args.files.length) wizardOpen = true;
      }
      if (args.device) tab = "device";
      if (args.help != null) help = args.help;
      if (args.files.length) {
        if (printer) await waitForConfig();
        await addFiles(args.files);
        if (args.slice) await slice();
      }
    } catch (e) {
      error = String(e);
    } finally {
      updating = false;
      started = true;
      hideSplash();
      void showPrivacy(true);
    }
  });

  $effect(() => {
    const p = printer;
    if (!p) {
      compatible = { filaments: [], processes: [] };
      return;
    }
    api.compatible(p).then((c) => {
      if (p !== printer) return;
      compatible = c;
      if (!c.filaments.includes(filament)) filament = c.filaments[0] ?? "";
      extra = extra.map((e) => (c.filaments.includes(e.preset) ? e : { ...e, preset: c.filaments[0] ?? "" }));
      if (!c.processes.includes(process)) process = c.processes[0] ?? "";
    });
  });

  let baseRequest = 0;
  $effect(() => {
    const p = printer, fs = filaments, pr = process, sc = slotChanges;
    void library?.rev; // zmienione presety – konfiguracja od nowa
    const id = ++baseRequest;
    if (!p) {
      baseConfig = null;
      return;
    }
    api
      .resolve(p, fs, pr || null, {}, sc)
      .then((c) => {
        if (id === baseRequest) baseConfig = c;
      })
      .catch(() => {
        if (id === baseRequest) baseConfig = null;
      });
  });

  let request = 0;
  $effect(() => {
    const p = printer, fs = filaments, pr = process, sc = slotChanges;
    const ch = $state.snapshot(changes);
    void library?.rev;
    const id = ++request;
    if (!p) {
      config = null;
      return;
    }
    api
      .resolve(p, fs, pr || null, ch, sc)
      .then((c) => {
        if (id !== request) return;
        config = c;
        error = "";
      })
      .catch((e) => {
        if (id === request) error = String(e);
      });
  });

  // Każda zmiana ustawień albo obiektów płyty unieważnia wynik jej cięcia. Wyniki płyt są
  // zapamiętane z kluczem (ustawienia + obiekty płyty): powrót na płytę bez zmian nie tnie jej od nowa.
  // Wersja biblioteki presetów: edycja, import, aktualizacja albo przywrócenie presetów unieważnia wyniki.
  const settingsKey = $derived(JSON.stringify([library?.rev ?? 0, printer, filaments, slotChanges, process, changes]));
  function plateKeyOf(p: number) {
    const list = objects.filter((o) => plateOf(o) === p);
    const objs = list.map((o) => `${o.id}:${o.x},${o.y},${o.rot},${o.scale},${o.paint?.rev ?? 0},${o.layer_profile?.join(";") ?? ""},${JSON.stringify(o.changes ?? {})},${JSON.stringify(o.ranges ?? [])},${o.name}`);
    return `${settingsKey}#${p}#${objs.join("|")}#${JSON.stringify(plates[p]?.actions ?? [])}`;
  }
  const sliceKey = $derived(plateKeyOf(activePlate));
  /** Akcje z suwaka warstw płyty `p` (pauza, zmiana koloru…). */
  function actionsOf(p: number): LayerAction[] {
    return $state.snapshot(plates[p]?.actions ?? []) as LayerAction[];
  }
  /** Zmienia akcje aktywnej płyty (płyta jest cięta od nowa). */
  function setPlateActions(list: LayerAction[]) {
    plates = plates.map((pl, i) => (i === activePlate ? { ...pl, actions: list.length ? list : undefined } : pl));
  }
  /** Podsumowania pociętych płyt; G-code każdej płyty trzyma backend pod numerem płyty i tym samym
   *  kluczem (`slice_model`), a eksport i wysyłka podają płytę i klucz – nie ma „bieżącego” G-code. */
  const sliceCache = new Map<number, { key: string; summary: SliceSummary; printer: string }>();
  function clearSliceCache() {
    sliceCache.clear();
    api.clearPlateGcode().catch(() => {});
  }
  $effect(() => {
    const k = sliceKey, p = activePlate;
    untrack(() => {
      autoFailed = false;
      const hit = sliceCache.get(p);
      if (!hit || hit.key !== k) {
        sliced = null;
        return;
      }
      if (sliced !== hit.summary || slicedPlate !== p) showSliced(hit.summary, hit.printer, p, true);
    });
  });
  /** Wynik pokazany w podglądzie należy do aktywnej płyty w jej obecnym stanie. */
  const slicedActive = $derived(!!sliced && slicedPlate === activePlate);

  // Druk po obiekcie: kolizje głowicy z obiektami aktywnej płyty (te same reguły co przy cięciu),
  // sprawdzane z krótką zwłoką po każdej zmianie płyty albo ustawień.
  let seqCheck = $state<SequentialCheck | null>(null);
  $effect(() => {
    const k = sliceKey;
    const on = value("print_sequence") === "by_object" && plateObjects.length > 1 && !!printer;
    if (!on) {
      seqCheck = null;
      return;
    }
    const timer = setTimeout(
      () =>
        untrack(() => {
          api
            .sequentialCheck(printer, filaments, process || null, $state.snapshot(changes), placedFor(activePlate), slotChanges)
            .then((r) => {
              if (k === sliceKey) seqCheck = r;
            })
            .catch((e) => {
              // Kontrola się nie udała – ostrzeżenie zamiast cichego braku (kolizje nieznane).
              if (k === sliceKey) seqCheck = { order: [], errors: [t("collision check failed: {error}", { error: String(e) })], warnings: [] };
            });
        }),
      300,
    );
    return () => clearTimeout(timer);
  });

  // W podglądzie płyta jest cięta automatycznie po każdej zmianie (z krótką zwłoką,
  // żeby seria zmian dała jedno cięcie). Po błędzie czeka na następną zmianę.
  let autoFailed = $state(false);
  $effect(() => {
    if (tab !== "preview" || sliced || !canSlice || autoFailed) return;
    const timer = setTimeout(() => untrack(() => slice()), 450);
    return () => clearTimeout(timer);
  });

  // ---------- animacja narastania warstw przy wejściu w podgląd ----------
  let animFrame = 0;
  /** Cel animacji i ostatnia pokazana przez nią warstwa (inna wartość = ruch użytkownika). */
  let animTarget = -1;
  let animShown = -1;
  /** Wejście w podgląd przed gotowym wynikiem: animacja po zakończeniu cięcia. */
  let animPending = false;
  let prevTab = "";
  /** Zatrzymuje animację; przerwana nie przez użytkownika wraca do docelowego zakresu. */
  function stopLayerAnimation() {
    if (animFrame) {
      cancelAnimationFrame(animFrame);
      if (layerHi === animShown && animTarget >= 0) layerHi = animTarget;
    }
    animFrame = 0;
    animTarget = -1;
  }
  /** Odsłania warstwy od `layerLo` do bieżącego `layerHi`; ruch suwaka przez użytkownika ją przerywa. */
  function playLayerAnimation() {
    stopLayerAnimation();
    const to = layerHi, from = layerLo;
    const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    if (!animateLayers || reduced || to - from < 2) return;
    const dur = Math.min(2600, Math.max(900, (to - from) * 18));
    const t0 = performance.now();
    animTarget = to;
    animShown = from;
    layerHi = from;
    const step = (now: number) => {
      if (layerHi !== animShown) {
        // Użytkownik przesunął suwak: zostaje jego wybór.
        animFrame = 0;
        animTarget = -1;
        return;
      }
      const k = Math.min(1, (now - t0) / dur);
      const eased = 1 - (1 - k) ** 3;
      animShown = from + Math.round((to - from) * eased);
      layerHi = animShown;
      animFrame = k < 1 ? requestAnimationFrame(step) : 0;
      if (!animFrame) animTarget = -1;
    };
    animFrame = requestAnimationFrame(step);
  }
  $effect(() => {
    const t = tab;
    untrack(() => {
      if (t === "preview" && prevTab !== "preview") {
        if (sliced) playLayerAnimation();
        else animPending = true;
      }
      if (t !== "preview") {
        animPending = false;
        stopLayerAnimation();
      }
      prevTab = t;
    });
  });

  // Geometria podglądu.
  $effect(() => {
    const s = sliced, sp = slicedPlate, mode = colorMode, r = $state.snapshot(roles);
    const colors = s && mode === "filament" ? actionColors(s.layers, untrack(() => actionsOf(sp)), filamentColors) : null;
    const g = s ? buildPreview(s.layers, mode, r, filamentColors, colors) : null;
    const old = untrack(() => previewGeom);
    previewGeom = g;
    previewPlate = sp;
    old?.mesh.dispose();
    old?.travel.dispose();
  });

  async function addCalibration(model: CalibModel, title: string) {
    calibOpen = false;
    if (one || (model.kind === "plyline_one" && (plateObjects.length || actionsOf(activePlate).length || plates[activePlate].locked))) {
      if (plates.length >= MAX_PLATES) {
        api.removeObjects(model.objects.map((o) => o.id)).catch(() => {});
        notice = t("The objects need more than {max} plates.", { max: MAX_PLATES });
        return;
      }
      addPlate();
    } else if (plateObjects.length) {
      const clear = await ask(t("Remove the current objects from the plate? A calibration model is best printed alone."), {
        title: t("Calibration"),
        kind: "warning",
        okLabel: t("Remove and add"),
        cancelLabel: t("Keep them"),
      });
      if (clear) {
        const gone = plateObjects.map((o) => o.id);
        api.removeObjects(gone).catch(() => {});
        objects = objects.filter((o) => !gone.includes(o.id));
        clearPaintHistory();
        // Nowa płyta: zakres warstw od zera do końca.
        layerCount = 0;
        layerLo = 0;
      }
    }
    const added: PlateObject[] = model.objects.map((l) => ({
      id: l.id,
      plyline_one: l.state?.plyline_one,
      name: l.name,
      positions: new Float32Array(l.positions),
      triangles: l.triangles,
      volume_cm3: l.volume_cm3,
      x: 0,
      y: 0,
      rot: [0, 0, 0],
      scale: [1, 1, 1],
      changes: l.state?.changes ?? {},
      ranges: l.state?.ranges ?? [],
      paint: paintFromSets(l.paint, l.triangles),
      plate: activePlate,
    }));
    const all = [...plateObjects, ...added];
    const spots = arrange(all, bed, arrangeGap(), bestObjectPos(value("best_object_pos")));
    all.forEach((o, i) => Object.assign(o, spots[i]));
    objects = [...objects.filter((o) => plateOf(o) !== activePlate), ...all];
    // Panel z 11 zakresami PA zasłaniałby wieżę po dodaniu modelu.
    selected = model.kind === "plyline_one" ? [] : added.map((o) => o.id);
    sliced = null;
    tab = "prepare";
    activeTest = model.kind === "plyline_one" ? null : { kind: model.kind, title, key: model.key, steps: model.steps, instructions: model.instructions };
    hiddenOne = null;
    calibValue = "";
    calibHelp = true;
  }

  function applyCalibration() {
    if (!calib) return;
    const v = parseFloat(calibValue.replace(",", "."));
    if (!Number.isFinite(v)) return;
    setValue(calib.key, v);
    notice = t("Set {key} = {value} – save the filament (or printer) preset to keep the value.", { key: calib.key, value: v });
  }

  // ---------- ustawienia z podglądu (przyczyny spowolnień) ----------
  /** Ustawienie do pokazania w panelu ustawień (z podglądu); czyszczone po chwili. */
  let settingFocus = $state<{ key: string; n: number } | null>(null);
  let settingFocusTimer: ReturnType<typeof setTimeout> | undefined;
  function openSetting(key: string) {
    const def = schema.find((d) => d.key === key);
    if (!def) return;
    if (def.owner === "process") {
      processTab = PROCESS_TABS.find((pt) => pt.categories.includes(def.category))?.id ?? processTab;
    } else if (def.owner === "printer" || def.owner === "filament") {
      dialog = def.owner;
    } else return;
    settingFocus = { key, n: (settingFocus?.n ?? 0) + 1 };
    clearTimeout(settingFocusTimer);
    settingFocusTimer = setTimeout(() => (settingFocus = null), 1500);
  }
  function settingSource(r: { source: { layer: { kind: string }; preset?: string } }): string {
    const name = r.source.preset ? (names[r.source.preset] ?? r.source.preset) : "";
    switch (r.source.layer.kind) {
      case "printer": return t("printer: {name}", { name });
      case "filament": return t("filament: {name}", { name });
      case "filament_override": return t("filament override: {name}", { name });
      case "process": return t("process: {name}", { name });
      case "user": return t("unsaved change");
      default: return t("default value");
    }
  }
  /** Ustawienie dla ekstrudera `extruder`. Zmiany ustawień filamentu w edytorze dotyczą tylko
   *  pierwszego filamentu (`selection` w backendzie), więc wartość innego jest tylko do odczytu. */
  function settingInfo(key: string, extruder = 0): SettingInfo | null {
    const def = schema.find((d) => d.key === key);
    const other = extruder > 0 && filaments.length > 1 && !!def?.per_extruder && def.owner === "filament";
    const r = other ? at(config?.entries[key], extruder) : first(config?.entries[key]);
    const v = Number(r?.value);
    if (!def || !r || !Number.isFinite(v)) return null;
    return {
      key,
      label: label(def.label),
      unit: def.unit ?? "",
      value: v,
      source: settingSource(r),
      min: def.min,
      max: def.max,
      readonlyFilament: other ? extruder + 1 : undefined,
    };
  }
  /** „Zastosuj i tnij” z podglądu: zmiana ustawień unieważnia wynik, podgląd tnie płytę od nowa. */
  function applySettings(values: Record<string, number>) {
    for (const [k, v] of Object.entries(values)) editValue(k, v);
  }

  // ---------- presety: edycja ----------
  function setValue(key: string, v: unknown) {
    // Powrót do wartości z presetu usuwa zmianę (ustawienie przestaje być oznaczone jako zmienione).
    const base = first(baseConfig?.entries[key]);
    if (base && sameAsPreset(v, base)) {
      resetValue(key);
      return;
    }
    changes = { ...changes, [key]: v };
  }
  /** Zmiana wpisana w edytorze ustawień. Skrypty przetwarzania końcowego są zatwierdzane od
   *  razu tylko, gdy poprzedni tekst był pusty albo już zatwierdzony (użytkownik zmienia skrypt,
   *  któremu ufa); zmieniony skrypt z obcego presetu wymaga potwierdzenia przy zapisie G-code. */
  function editValue(key: string, v: unknown) {
    if (key === "post_process" && typeof v === "string") {
      const prev = key in changes ? changes[key] : value(key);
      api.approvePostProcessEdit(typeof prev === "string" ? prev : "", v).catch(() => {});
    }
    setValue(key, v);
  }
  function resetValue(key: string) {
    const { [key]: _, ...rest } = changes;
    changes = rest;
  }
  function discard(owner: PresetType) {
    savedPreset = "";
    changes = Object.fromEntries(Object.entries(changes).filter(([k]) => ownerOf.get(k) !== owner));
  }
  async function save(owner: keyof typeof selectedFor, name?: string) {
    const parent = selectedFor[owner]();
    const keys = changedIn(owner);
    if (!parent || !keys.length) return;
    const subset = Object.fromEntries(keys.map((k) => [k, changes[k]]));
    let id = parent;
    if (name === undefined) await api.updateUserPreset(parent, subset);
    else id = await api.saveUserPreset(parent, name, subset);
    // Podczas zapisu użytkownik mógł już zmienić kolejną wartość.
    changes = Object.fromEntries(Object.entries(changes).filter(([k, v]) => !Object.hasOwn(subset, k) || subset[k] !== v));
    savedPreset = id;
    try {
      if (id === parent) {
        await presetsChanged();
        return;
      }
      await loadLibrary();
      if (parent !== selectedFor[owner]()) return;
      if (owner === "printer") printer = id;
      else {
        const c = await api.compatible(printer);
        if (parent !== selectedFor[owner]()) return;
        compatible = c;
        if (owner === "filament") filament = id;
        if (owner === "process") process = id;
      }
    } catch (e) {
      notice = t("Preset saved. Could not refresh profiles: {error}", { error: String(e) });
    }
  }
  async function saveCalibration(values: [string, number][]) {
    const selected = Object.fromEntries(values);
    const ids = await api.saveCalibration(filament, process, selected);
    if (ids.filament) filament = ids.filament;
    if (ids.process) process = ids.process;
    changes = Object.fromEntries(Object.entries(changes).filter(([key]) => !Object.hasOwn(selected, key)));
    measureOpen = false;
    try {
      await loadLibrary();
      compatible = await api.compatible(printer);
      notice = t("Calibration saved to {profiles}.", { profiles: Object.values(ids).map((id) => names[id] ?? id).join(", ") });
    } catch (e) {
      notice = t("Calibration saved. Could not refresh profiles: {error}", { error: String(e) });
    }
  }
  function grouped(ids: string[]): [string, PresetSummary[]][] {
    const list = ids.map((id) => byId.get(id)).filter((p): p is PresetSummary => !!p);
    const orca = (p: PresetSummary) => p.tags.includes("source:orca") || p.tags.includes("source:prusaslicer");
    const mine = (p: PresetSummary) => p.kind === "printer" && myPrinters.includes(p.id);
    return [
      [t("My printers"), list.filter((p) => p.origin === "system" && mine(p))],
      [t("Custom"), list.filter((p) => p.origin === "user" && !orca(p))],
      [t("Imported presets"), list.filter((p) => p.origin === "user" && orca(p))],
      [t("System"), list.filter((p) => p.origin === "system" && !mine(p))],
    ].filter(([, l]) => (l as PresetSummary[]).length > 0) as [string, PresetSummary[]][];
  }

  /** Po przywróceniu migawki konfiguracji: biblioteka od nowa i zapisany wybór presetów
   *  (tylko te, które nadal istnieją i pasują do drukarki). */
  async function applySnapshotSelection(sel: { printer?: string; filaments?: string[]; process?: string }) {
    await presetsChanged();
    if (sel.printer && byId.get(sel.printer)?.kind === "printer" && sel.printer !== printer) {
      printer = sel.printer;
      compatible = await api.compatible(printer);
    }
    const first = sel.filaments?.[0];
    if (first && compatible.filaments.includes(first)) filament = first;
    if (sel.process && compatible.processes.includes(sel.process)) process = sel.process;
  }

  /** Po zmianach w menedżerze presetów: biblioteka od nowa; usunięty wybór zastępuje najbliższy
   *  istniejący preset bazowy, a gdy go nie ma – pierwszy zgodny. */
  async function presetsChanged() {
    const old = byId;
    await loadLibrary();
    const base = (id: string) => {
      for (let cur = old.get(id)?.inherits ?? null, n = 0; cur && n < 32; cur = old.get(cur)?.inherits ?? null, n++) {
        if (byId.has(cur)) return cur;
      }
      return "";
    };
    if (!byId.has(printer)) printer = base(printer) || myPrinters.find((id) => byId.has(id)) || printers[0]?.id || "";
    if (!printer) return;
    const c = await api.compatible(printer);
    compatible = c;
    const keep = (id: string, list: string[]) => (list.includes(id) ? id : list.includes(base(id)) ? base(id) : (list[0] ?? ""));
    filament = keep(filament, c.filaments);
    extra = extra.map((e) => ({ ...e, preset: keep(e.preset, c.filaments) }));
    process = keep(process, c.processes);
  }

  // ---------- projekt ----------
  /** Ścieżka otwartego/zapisanego projektu 3MF. */
  let projectPath = $state("");
  /** Stan płyty i ustawień w chwili ostatniego zapisu/otwarcia (do wykrywania zmian). */
  let savedState = $state("[]");
  const projectState = $derived(
    JSON.stringify([
      objects.map((o) => [o.id, o.name, o.x, o.y, o.rot, o.scale, o.changes ?? {}, o.ranges ?? [], o.paint?.rev ?? 0, o.layer_profile ?? [], plateOf(o)]),
      plates,
      printer,
      filament,
      extra,
      process,
      changes,
    ]),
  );
  const dirty = $derived(objects.length > 0 && projectState !== savedState);
  const projectName = $derived(projectPath ? projectPath.split(/[\\/]/).pop()! : "");

  $effect(() => {
    const title = `${projectName || "Plyline Slicer"}${dirty ? " •" : ""}${projectName ? " – Plyline Slicer" : ""}`;
    getCurrentWindow().setTitle(title).catch(() => {});
  });

  // Własne przyciski okna (systemowa ramka jest wyłączona).
  const appWindow = getCurrentWindow();
  let maximized = $state(false);
  onMount(() => {
    const sync = () => appWindow.isMaximized().then((m) => (maximized = m)).catch(() => {});
    sync();
    const un = appWindow.onResized(sync);
    return () => {
      un.then((f) => f());
    };
  });

  onMount(() => {
    const un = getCurrentWindow().onCloseRequested(async (ev) => {
      if (updating) return ev.preventDefault();
      if (!dirty) return;
      const ok = await ask(t("The project has unsaved changes. Close the program without saving?"), {
        title: t("Unsaved changes"),
        kind: "warning",
        okLabel: t("Close without saving"),
        cancelLabel: t("Cancel"),
      });
      if (!ok) ev.preventDefault();
    });
    return () => {
      un.then((f) => f());
    };
  });

  function projectData() {
    const settings: ProjectSettings = {
      printer,
      filament,
      process,
      preset_names: {},
      changes: $state.snapshot(changes),
      extra_filaments: $state.snapshot(extra),
      // Domyślna płyta nie wymaga osobnego wpisu.
      plates:
        plates.length > 1 || plates[0]?.name || plates[0]?.locked
          ? plates.map((pl, i) => {
              const o = plateOrigin(i, plates.length, bedRect(bed));
              return { name: pl.name, locked: pl.locked, origin: [o.x, o.y] as [number, number] };
            })
          : undefined,
      layer_actions: plates.some((pl) => pl.actions?.length) ? plates.map((pl) => $state.snapshot(pl.actions ?? []) as LayerAction[]) : undefined,
    };
    const objs = objects.map((o) => ({
      id: o.id,
      plyline_one: o.plyline_one,
      name: o.name,
      x: o.x,
      y: o.y,
      rot: o.rot,
      scale: o.scale,
      changes: $state.snapshot(o.changes) ?? {},
      ranges: $state.snapshot(o.ranges) ?? [],
      matrix: Array.from(placement(o).matrix.elements),
      paint: paintToSets(o.paint),
      layer_profile: o.layer_profile?.length ? o.layer_profile : undefined,
      plate: plateOf(o) || undefined,
    }));
    return { settings, objs };
  }

  async function applyUpdate(info: UpdateInfo) {
    if (busy || updating || sendOpen || activeTest) throw new Error(t("Another operation is in progress."));
    if (info.kind === "languages") {
      await api.installUpdate(info.id, null);
      await loadLanguages();
      notice = t("Update applied.");
      return;
    }
    updating = true;
    try {
      const { settings, objs } = projectData();
      await api.installUpdate(info.id, {
        settings, objects: objs, meta: { path: projectPath, dirty, activePlate, count: objects.length },
      });
    } catch (e) {
      updating = false;
      throw e;
    }
  }

  async function saveProject(as = false) {
    if (!objects.length || busy) return;
    let path = projectPath;
    if (!path || as) {
      const picked = await saveDialog({
        defaultPath: `${lastDir ? lastDir + "\\" : ""}${projectName || plateName() + ".3mf"}`,
        filters: [{ name: t("3MF project"), extensions: ["3mf"] }],
      });
      if (!picked) return;
      path = picked.toLowerCase().endsWith(".3mf") ? picked : `${picked}.3mf`;
    }
    busy = t("Saving project…");
    try {
      const { settings, objs } = projectData();
      await api.saveProject(path, settings, objs);
      projectPath = path;
      savedState = projectState;
      notice = t("Project saved: {path}", { path });
    } catch (e) {
      notice = t("Project save error: {error}", { error: String(e) });
    } finally {
      busy = "";
    }
  }

  async function openProject() {
    const res = await open({
      multiple: false,
      defaultPath: lastDir || undefined,
      filters: [{ name: t("3MF project"), extensions: ["3mf", "3MF"] }],
    });
    if (typeof res === "string") await addFiles([res]);
  }

  /** Wczytuje ustawienia projektu; zwraca opis brakujących presetów. */
  async function applyProjectSettings(s: ProjectSettings): Promise<string[]> {
    const missing: string[] = [];
    const label = (id: string) => s.preset_names[id] ?? id;
    if (s.printer && byId.get(s.printer)?.kind === "printer") {
      printer = s.printer;
      try {
        compatible = await api.compatible(s.printer);
      } catch {
        /* zostaje bieżąca lista */
      }
    } else if (s.printer) missing.push(t("printer “{name}”", { name: label(s.printer) }));
    if (s.filament && compatible.filaments.includes(s.filament)) filament = s.filament;
    else if (s.filament) missing.push(t("filament “{name}”", { name: label(s.filament) }));
    if (s.process && compatible.processes.includes(s.process)) process = s.process;
    else if (s.process) missing.push(t("process “{name}”", { name: label(s.process) }));
    extra = (s.extra_filaments ?? []).map((e) => {
      if (compatible.filaments.includes(e.preset)) return e;
      missing.push(t("filament “{name}”", { name: label(e.preset) }));
      return { ...e, preset: filament };
    });
    // Zmiany tylko dla znanych ustawień.
    const known = new Set(schema.map((d) => d.key));
    changes = Object.fromEntries(Object.entries(s.changes ?? {}).filter(([k]) => known.has(k)));
    return missing;
  }

  // ---------- płyta: operacje ----------
  async function addFiles(paths: string[]) {
    const models = paths.filter((p) => MODEL_EXT.includes(p.split(".").pop()?.toLowerCase() ?? ""));
    if (models.length === 0) {
      notice = t("Supported files: STL, OBJ, 3MF, STEP");
      return;
    }
    busy = t("Loading…");
    notice = "";
    const warnings: string[] = [];
    const added: PlateObject[] = [];
    /** Obiekty z projektu Orca / Bambu Studio z płytami (z zapisanym położeniem). */
    const platedIds = new Set<number>();
    /** Płyty, na które trafiły obiekty z płyt ponad limit `MAX_PLATES` (do rozmieszczenia). */
    const overflowPlates = new Set<number>();
    let opened = false;
    for (const path of models) {
      try {
        const res = await api.loadModel(path);
        lastDir = path.replace(/[\\/][^\\/]*$/, "");
        if (res.project) {
          // Projekt zastępuje płytę i ustawienia.
          const replace =
            !objects.length && !added.length ||
            (await ask(t("Open project {name}? The current plate and unsaved setting changes will be replaced.", { name: path.split(/[\\/]/).pop() ?? path }), {
              title: t("Open project"),
              kind: "warning",
              okLabel: t("Open"),
              cancelLabel: t("Cancel"),
            }));
          if (!replace) {
            api.removeObjects(res.objects.map((l) => l.id)).catch(() => {});
            continue;
          }
          if (objects.length) api.removeObjects(objects.map((o) => o.id)).catch(() => {});
          objects = [];
          clearPaintHistory();
          clearSliceCache();
          const saved = res.project.layer_actions ?? [];
          plates = (res.project.plates?.length ? res.project.plates : [{}]).map((pl, i) => ({
            name: pl.name ?? "",
            locked: !!pl.locked,
            actions: saved[i]?.length ? saved[i] : undefined,
          }));
          activePlate = 0;
          // Nowa płyta: zakres warstw od zera do końca.
          layerCount = 0;
          layerLo = 0;
          added.length = 0;
          selected = [];
          sliced = null;
          const missing = await applyProjectSettings(res.project);
          activeTest = null;
          hiddenOne = null;
          calibHelp = true;
          if (missing.length) warnings.push(t("presets from the project are missing: {list} – using the current ones", { list: missing.join(", ") }));
          for (const l of res.objects) {
            warnings.push(...l.warnings);
            added.push({
              id: l.id,
              plyline_one: l.state?.plyline_one,
              name: l.name,
              positions: new Float32Array(l.positions),
              triangles: l.triangles,
              volume_cm3: l.volume_cm3,
              x: l.state?.x ?? 0,
              y: l.state?.y ?? 0,
              rot: l.state?.rot ?? [0, 0, 0],
              scale: l.state?.scale ?? [1, 1, 1],
              changes: l.state?.changes ?? {},
              ranges: l.state?.ranges ?? [],
              paint: paintFromSets(l.paint, l.triangles),
              layer_profile: l.state?.layer_profile?.length ? l.state.layer_profile : undefined,
              plate: Math.min(l.state?.plate ?? 0, plates.length - 1),
            });
          }
          projectPath = path;
          opened = true;
          continue;
        }
        // Projekt Orca / Bambu Studio z płytami: płyty dopisane do projektu (pusty projekt je przejmuje),
        // obiekty na swoich płytach w zapisanym miejscu.
        const filePlates = res.plates ?? [];
        let plateBase = activePlate;
        if (filePlates.length) {
          // Płyty z pliku zastępują tylko pusty projekt z jedną nienazwaną, odblokowaną płytą.
          const blank = isBlankProject(plates, objects.length + added.length);
          const fresh = filePlates.map((pl) => ({ name: pl.name ?? "", locked: !!pl.locked }));
          const merged = mergeImportedPlates(plates, blank, fresh);
          if (merged.dropped) {
            warnings.push(
              t("{name}: the project allows at most {max} plates – objects of {n} more plates were put on the last plate", {
                name: path.split(/[\\/]/).pop() ?? path,
                max: MAX_PLATES,
                n: merged.dropped,
              }),
            );
          }
          plates = merged.plates;
          plateBase = Math.min(merged.base, plates.length - 1);
          activePlate = plateBase;
        }
        for (const l of res.objects) {
          warnings.push(...l.warnings);
          if (filePlates.length && l.state) {
            platedIds.add(l.id);
            const where = plateOfImported(plateBase, l.state.plate ?? 0, plates.length);
            if (where.overflow) overflowPlates.add(where.plate);
            added.push({
              id: l.id,
              name: l.name,
              positions: new Float32Array(l.positions),
              triangles: l.triangles,
              volume_cm3: l.volume_cm3,
              x: l.state.x,
              y: l.state.y,
              rot: [0, 0, 0],
              scale: [1, 1, 1],
              paint: paintFromSets(l.paint, l.triangles),
              layer_profile: l.layer_profile?.length ? l.layer_profile : undefined,
              plate: where.plate,
            });
            continue;
          }
          const o: PlateObject = {
            id: l.id,
            name: l.name,
            positions: new Float32Array(l.positions),
            triangles: l.triangles,
            volume_cm3: l.volume_cm3,
            x: 0,
            y: 0,
            // Orca `preferred_orientation`: modele (nie projekty 3MF) obrócone wokół Z.
            rot: [0, 0, importRotation(path, value("preferred_orientation"))],
            scale: [1, 1, 1],
            paint: paintFromSets(l.paint, l.triangles),
            layer_profile: l.layer_profile?.length ? l.layer_profile : undefined,
            plate: activePlate,
          };
          Object.assign(o, freeSpot([...objects, ...added].filter((x) => plateOf(x) === activePlate), o, bed));
          added.push(o);
        }
        // Pauzy, zmiany koloru i własny G-code z suwaka warstw PrusaSlicera / Orca: na płyty pliku
        // (plik bez płyt – płyta, na którą trafiły obiekty); płyta z własnymi akcjami je zachowuje,
        // a akcje z pliku są dopisane.
        const fileActions = res.layer_actions ?? [];
        if (fileActions.some((a) => a.length)) {
          plates = plates.map((pl, i) => {
            const k = fileActions.findIndex((_, fp) => (filePlates.length ? plateOfImported(plateBase, fp, plates.length).plate : activePlate) === i);
            return k >= 0 && fileActions[k].length ? { ...pl, actions: mergeActions(pl.actions, fileActions[k]) } : pl;
          });
        }
      } catch (e) {
        warnings.push(`${path.split(/[\\/]/).pop()}: ${e}`);
      }
    }
    if (added.length) {
      let all = [...objects, ...added];
      // Kilka obiektów naraz albo wyjście poza stół → rozmieść płytę (projekt i płyty z Orca
      // zachowują układ; płyta z Orca z obiektem poza stołem – np. inny wymiar stołu – jest rozmieszczana).
      if (!opened) {
        for (const p of new Set(added.map(plateOf))) {
          const mine = added.filter((o) => plateOf(o) === p);
          const kept = mine.some((o) => platedIds.has(o.id));
          const outside = mine.some((o) => !fitsBed(placement(o), bed));
          if (overflowPlates.has(p) || (kept ? outside : mine.length > 1 || outside)) {
            all = arrangeIn(all, p);
          }
        }
      }
      objects = all;
      selected = added.filter((o) => !o.plyline_one).map((o) => o.id);
      tab = "prepare";
    }
    if (opened) {
      // Stan po otwarciu = zapisany (po przeliczeniu efektów ustawień).
      await new Promise((r) => setTimeout(r, 0));
      savedState = projectState;
      if (!warnings.length) warnings.push(t("Opened project {name}", { name: projectName }));
    }
    notice = warnings.join("; ");
    busy = "";
  }

  async function pickFiles() {
    const res = await open({
      multiple: true,
      defaultPath: lastDir || undefined,
      filters: [{ name: t("3D models (STL, OBJ, 3MF, STEP)"), extensions: [...MODEL_EXT, ...MODEL_EXT.map((e) => e.toUpperCase())] }],
    });
    const paths = Array.isArray(res) ? res : res ? [res] : [];
    if (paths.length) await addFiles(paths);
  }

  // ---------- wiele filamentów ----------
  const PALETTE = ["#E53935", "#1E88E5", "#43A047", "#FDD835", "#8E24AA", "#212121", "#FFFFFF", "#FB8C00"];
  /** Czytelny kolor tekstu na tle `c`. */
  function ink(c: string | undefined): string {
    const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})/i.exec(c ?? "");
    if (!m) return "#1b1206";
    const [r, g, b] = [m[1], m[2], m[3]].map((h) => parseInt(h, 16));
    return 0.299 * r + 0.587 * g + 0.114 * b > 140 ? "#1b1206" : "#ffffff";
  }
  function addExtra() {
    const used = new Set(filamentColors.map((c) => c.toUpperCase()));
    const colour = PALETTE.find((c) => !used.has(c)) ?? PALETTE[extra.length % PALETTE.length];
    // Macierz płukania o nowy wiersz i kolumnę (objętość jak bez macierzy).
    resizeFlushMatrix((m) => resizeMatrix(m.values, m.side, m.side + 1, Number(value("prime_volume") ?? 45)));
    extra = [...extra, { preset: filament, colour }];
  }
  /** Zmienia macierz płukania pasującą do bieżącej liczby filamentów (inną zostawia – backend
   *  ostrzega i używa `prime_volume`). */
  function resizeFlushMatrix(f: (m: { values: number[]; side: number }) => number[]) {
    const m = parseMatrix(String(value("flush_volumes_matrix") ?? ""));
    if (m && m.side === filaments.length) setValue("flush_volumes_matrix", formatMatrix(f(m)));
  }
  function setExtra(i: number, ch: Partial<ExtraFilament>) {
    extra = extra.map((e, k) => (k === i ? { ...e, ...ch } : e));
  }
  /** Usuwa filament i+2; obiekty z nim wracają do filamentu 1, dalsze numery się przesuwają. */
  function removeExtra(i: number) {
    const gone = i + 2;
    // Wiersz i kolumna usuwanego filamentu znikają z macierzy płukania.
    resizeFlushMatrix((m) => removeFromMatrix(m.values, m.side, i + 1));
    extra = extra.filter((_, k) => k !== i);
    objects = objects.map((o) => {
      const n = Math.round(Number(o.changes?.extruder ?? 1));
      if (n < gone) return o;
      return { ...o, changes: withExtruder(o.changes ?? {}, n === gone ? 1 : n - 1) };
    });
  }
  function withExtruder(ch: Changes, n: number): Changes {
    const { extruder: _, ...rest } = ch;
    return n > 1 ? { ...rest, extruder: n } : rest;
  }
  function setObjectFilament(id: number, n: number) {
    objects = objects.map((o) => (o.id === id ? { ...o, changes: withExtruder(o.changes ?? {}, n) } : o));
  }

  function changeObject(id: number, ch: ObjectChange) {
    const cur = objects.find((o) => o.id === id);
    const to = ch.plate;
    const crossPlate = cur !== undefined && to !== undefined && to !== plateOf(cur);
    // Upuszczenie na zablokowaną płytę – obiekt wraca na swoje miejsce.
    if (crossPlate && plateLocked(to)) {
      objects = [...objects];
      return;
    }
    objects = objects.map((o) => {
      if (o.id !== id) return o;
      const next = { ...o, ...ch };
      // Profil wysokości warstw: skala przelicza go do nowej wysokości, obrót wokół X / Y
      // go usuwa (inny dół i góra obiektu), obrót wokół Z zostawia.
      if (o.layer_profile?.length && !("layer_profile" in ch) && (ch.rot || ch.scale)) {
        next.layer_profile = profileAfterTransform(
          o.layer_profile,
          o.rot,
          next.rot,
          o.scale,
          next.scale,
          placement(o).max.z,
          placement(next).max.z,
        );
      }
      return next;
    });
    // Upuszczony na innej płycie: ta płyta staje się aktywna, obiekt zostaje zaznaczony.
    if (crossPlate) {
      activePlate = to;
      selected = [id];
    }
  }

  // ---------- zmienna wysokość warstw (ręczna) ----------
  /** Obiekt z otwartym edytorem wysokości warstw (null = zamknięty). */
  let lhOpen = $state<number | null>(null);
  /** Próbki profilu w trakcie przeciągania pędzlem (kolory modelu na żywo). */
  let lhPreview = $state.raw<Samples | null>(null);
  const lhObject = $derived(lhOpen !== null && selectedObject?.id === lhOpen ? selectedObject : undefined);
  $effect(() => {
    if (lhOpen !== null && selectedObject?.id !== lhOpen) untrack(() => (lhOpen = null));
  });
  const lhParams = $derived.by(() => {
    const o = lhObject;
    if (!o) return null;
    // Jak w silniku: warstwy (wysokość, pierwsza warstwa) wspólne dla płyty, granice
    // grubości z ustawień obiektu (jego zmiany nałożone na płytę).
    const asNum = (v: unknown) => Number(Array.isArray(v) ? v[0] : v) || 0;
    const plate = (key: string) => asNum(value(key));
    const own = (key: string) => asNum(o.changes?.[key] ?? value(key));
    const base = plate("layer_height") || 0.2;
    const { min, max } = layerLimits(own("min_layer_height"), own("max_layer_height"), base);
    return {
      top: placement(o).max.z,
      base,
      first: plate("initial_layer_height") || base,
      min,
      max,
      quality: (own("adaptive_layer_quality") || 50) / 100,
    };
  });
  const layerColors = $derived.by(() => {
    const o = lhObject;
    const p = lhParams;
    if (!o || !p || tool === "paint") return null;
    const s = lhPreview ?? resample(o.layer_profile, p.top, p.base);
    return { id: o.id, step: s.step, h: s.h, min: p.min, max: p.max };
  });
  function adaptiveProfile(q: number): Promise<number[]> {
    const o = lhObject;
    const p = lhParams;
    if (!o || !p) return Promise.resolve([]);
    return api.adaptiveLayerProfile(o.id, Array.from(placement(o).matrix.elements), {
      layerHeight: p.base,
      firstLayerHeight: p.first,
      minHeight: p.min,
      maxHeight: p.max,
      quality: q,
    });
  }

  function removeSelected() {
    if (!selected.length) return;
    const ids = selected;
    objects = objects.filter((o) => !ids.includes(o.id));
    selected = [];
    api.removeObjects(ids).catch(() => {});
    // Kroki malowania usuniętych obiektów nie mają już czego zmieniać.
    const prune = (h: PaintStep[]) => h.map((s) => s.filter((e) => !ids.includes(e.id))).filter((s) => s.length);
    paintUndo = prune(paintUndo);
    paintRedo = prune(paintRedo);
  }

  async function duplicateSelected() {
    const src = objects.filter((o) => selected.includes(o.id));
    const copies: PlateObject[] = [];
    for (const o of src) {
      const id = await api.duplicateObject(o.id);
      const c = { ...o, id, name: t("{name} (copy)", { name: o.name }) };
      Object.assign(c, freeSpot([...objects, ...copies].filter((x) => plateOf(x) === plateOf(o)), c, bed));
      copies.push(c);
    }
    if (!copies.length) return;
    let all = [...objects, ...copies];
    for (const p of new Set(copies.filter((c) => !fitsBed(placement(c), bed)).map(plateOf))) all = arrangeIn(all, p);
    objects = all;
    selected = copies.map((c) => c.id);
  }

  /**
   * Odstęp obiektów przy rozmieszczaniu [mm]: przy druku po obiekcie promień głowicy (jak Orca –
   * `extruder_clearance_radius`), z zapasem na skirt każdego obiektu.
   */
  function arrangeGap(): number {
    if (value("print_sequence") !== "by_object") return 6;
    const num = (k: string, d: number) => Number(value(k) ?? d) || 0;
    const skirt = value("skirt_type") === "perobject" ? 2 * (num("skirt_distance", 3) + num("skirt_loops", 1) * 0.5) : 0;
    return Math.max(6, num("extruder_clearance_radius", 40) + skirt + 1);
  }

  /** Obiekty z rozmieszczoną płytą `p` (pozostałe bez zmian). */
  function arrangeIn(list: PlateObject[], p: number): PlateObject[] {
    const idx = list.flatMap((o, i) => (plateOf(o) === p ? [i] : []));
    const spots = arrange(idx.map((i) => list[i]), bed, arrangeGap(), bestObjectPos(value("best_object_pos")));
    const out = [...list];
    idx.forEach((i, k) => (out[i] = { ...list[i], ...spots[k] }));
    return out;
  }

  /** Rozmieszcza obiekty płyty (domyślnie aktywnej). */
  function arrangePlate(p = activePlate) {
    if (!objects.some((o) => plateOf(o) === p)) return;
    objects = arrangeIn(objects, p);
  }

  /** Rozmieszcza obiekty wszystkich niezablokowanych płyt; co się nie mieści, trafia na kolejne płyty. */
  function arrangeAllPlates() {
    const free = plates.flatMap((pl, i) => (pl.locked ? [] : [i]));
    const movable = objects.filter((o) => !plates[plateOf(o)]?.locked);
    if (!movable.length || !free.length) return;
    const boxes = movable.map((o) => {
      const pl = placement(o);
      return { w: pl.max.x - pl.min.x, d: pl.max.y - pl.min.y };
    });
    // Okrągły stół: rozkład w kwadracie wpisanym w okrąg, żeby narożniki nie wyszły poza stół.
    const spots = packPlates(boxes, packArea(bedRect(bed), bed.shape === "circle"), 6, free, plates.length);
    const needed = Math.max(plates.length, ...spots.map((s) => s.plate + 1));
    if (needed > MAX_PLATES) {
      notice = t("The objects need more than {max} plates.", { max: MAX_PLATES });
      return;
    }
    const spotOf = new Map(movable.map((o, i) => [o.id, spots[i]]));
    objects = objects.map((o) => {
      const s = spotOf.get(o.id);
      return s ? { ...o, x: s.x, y: s.y, plate: s.plate } : o;
    });
    if (needed > plates.length) {
      plates = [...plates, ...Array.from({ length: needed - plates.length }, () => ({ name: "", locked: false }))];
      notice = tn(needed, "Objects spread over {n} plate|Objects spread over {n} plates");
    }
  }

  // ---------- płyty ----------
  /** Kamera na aktywną płytę (po zmianie płyty albo układu płyt). */
  async function fitPlate() {
    await tick();
    viewport?.fitPlate();
  }

  function addPlate() {
    if (plates.length >= MAX_PLATES) return;
    plates = [...plates, { name: "", locked: false }];
    activePlate = plates.length - 1;
    selected = [];
    fitPlate();
  }

  /** Płyta `p` staje się aktywna; `fit` – kamera na nią (wybór z nagłówka albo listy). */
  function selectPlate(p: number, fit = true) {
    if (p === activePlate || p < 0 || p >= plates.length) return;
    activePlate = p;
    selected = selected.filter((id) => objects.some((o) => o.id === id && plateOf(o) === p));
    if (fit) fitPlate();
  }

  /** Tnie wskazaną płytę (najpierw staje się aktywna). */
  async function slicePlate(p: number) {
    selectPlate(p);
    await tick();
    await slice();
  }

  function toggleLock(p: number) {
    plates = plates.map((pl, i) => (i === p ? { ...pl, locked: !pl.locked } : pl));
  }

  /** Usuwa płytę razem z jej obiektami; dalsze płyty przesuwają się o jedną. */
  async function deletePlate(p: number) {
    if (plates.length < 2) return;
    const count = objects.filter((o) => plateOf(o) === p).length;
    if (count) {
      const ok = await ask(tn(count, "Delete plate {plate} and its {n} object?|Delete plate {plate} and its {n} objects?", { plate: p + 1 }), {
        title: t("Delete plate"),
        kind: "warning",
        okLabel: t("Delete"),
        cancelLabel: t("Cancel"),
      });
      if (!ok) return;
    }
    // Obiekty płyty liczone dopiero po potwierdzeniu: w trakcie pytania mogły się zmienić.
    if (p >= plates.length || plates.length < 2) return;
    const gone = objects.filter((o) => plateOf(o) === p).map((o) => o.id);
    if (gone.length) api.removeObjects(gone).catch(() => {});
    objects = objects.flatMap((o) => {
      const n = plateAfterRemove(plateOf(o), p);
      return n === null ? [] : [n === plateOf(o) ? o : { ...o, plate: n }];
    });
    selected = selected.filter((id) => !gone.includes(id));
    const prune = (h: PaintStep[]) => h.map((s) => s.filter((e) => !gone.includes(e.id))).filter((s) => s.length);
    paintUndo = prune(paintUndo);
    paintRedo = prune(paintRedo);
    plates = plates.filter((_, i) => i !== p);
    activePlate = Math.min(plateAfterRemove(activePlate, p) ?? Math.max(0, p - 1), plates.length - 1);
    // Numery płyt się zmieniły: zapamiętane wyniki cięcia nie pasują.
    clearSliceCache();
    fitPlate();
  }

  /** Płyta zablokowana: nic na nią nie przenosimy (krótki komunikat). */
  function plateLocked(p: number): boolean {
    if (!plates[p]?.locked) return false;
    notice = t("Plate {n} is locked – unlock it to move objects onto it.", { n: p + 1 });
    return true;
  }

  /** Przenosi obiekty na płytę `p`: tylko przenoszone dostają wolne miejsca, reszta płyty zostaje. */
  function moveToPlate(ids: number[], p: number) {
    if (p < 0 || p >= plates.length) return;
    const moving = objects.filter((o) => ids.includes(o.id) && plateOf(o) !== p);
    if (!moving.length || plateLocked(p)) return;
    const there = objects.filter((o) => plateOf(o) === p);
    const placed = new Map<number, PlateObject>();
    for (const o of moving) {
      const moved: PlateObject = { ...o, plate: p };
      Object.assign(moved, freeSpot([...there, ...placed.values()], moved, bed));
      placed.set(o.id, moved);
    }
    objects = objects.map((o) => placed.get(o.id) ?? o);
    if ([...placed.values()].some((o) => !fitsBed(placement(o), bed))) {
      notice = t("Some moved objects do not fit next to the objects on plate {n} – arrange the plate.", { n: p + 1 });
    }
  }

  function centerSelected() {
    const [x0, y0, x1, y1] = bedRect(bed);
    for (const id of selected) changeObject(id, { x: (x0 + x1) / 2, y: (y0 + y1) / 2 });
  }

  function onselect(id: number | null, additive: boolean) {
    if (id === null) selected = additive ? selected : [];
    else if (additive) selected = selected.includes(id) ? selected.filter((s) => s !== id) : [...selected, id];
    else {
      selected = [id];
      // Wskazany obiekt innej płyty: jego płyta staje się aktywna.
      const o = objects.find((x) => x.id === id);
      if (o && plateOf(o) !== activePlate) activePlate = plateOf(o);
    }
  }

  // ---------- cięcie ----------
  const sliceReady = $derived(!!printer && !busy && errors.length === 0);
  const canSlice = $derived(sliceReady && plateObjects.length > 0 && outside.length === 0);

  /** Obiekty płyty `p` dla backendu (współrzędne względem stołu płyty). */
  function placedFor(p: number) {
    return objects
      .filter((o) => plateOf(o) === p)
      .map((o) => ({
        id: o.id,
        plyline_one: o.plyline_one,
        name: o.name,
        matrix: Array.from(placement(o).matrix.elements),
        changes: $state.snapshot(o.changes) ?? {},
        ranges: $state.snapshot(o.ranges) ?? [],
        paint: paintToSets(o.paint),
        layer_profile: o.layer_profile?.length ? o.layer_profile : undefined,
      }));
  }

  /** Pokazuje wynik cięcia aktywnej płyty (zakres warstw jak po ponownym cięciu). */
  function showSliced(s: SliceSummary, by: string, plate: number, restored = false) {
    // Zakres warstw wybrany suwakiem zostaje po ponownym cięciu (przycięty do nowej liczby warstw);
    // zakres „do końca” rośnie razem z modelem. Wynik innej płyty – od zera do końca.
    stopLayerAnimation(); // przywraca docelowy zakres, jeśli animacja trwała
    if (restored) {
      layerCount = 0;
      layerLo = 0;
    }
    const n = s.layers.length;
    // Wybór użytkownika (bez przycięcia do liczby warstw): po zmniejszeniu i ponownym
    // zwiększeniu modelu zakres wraca do wybranej warstwy, a nie skacze na szczyt.
    if (layerCount === 0) wantHi = Infinity;
    else if (layerHi !== lastHi) wantHi = layerHi >= layerCount - 1 ? Infinity : layerHi;
    layerHi = Math.min(wantHi, n - 1);
    lastHi = layerHi;
    layerLo = Math.min(layerLo, layerHi);
    layerCount = n;
    sliced = s;
    slicedPlate = plate;
    slicedPrinter = by;
    move = -1;
  }

  async function slice() {
    if (!canSlice) return;
    busy = t("Slicing…");
    slicing = true;
    notice = "";
    const started = performance.now();
    const p = activePlate, key = sliceKey, by = printer;
    trackProgress(p, key);
    try {
      const s = await api.slice(p, key, printer, filaments, process || null, $state.snapshot(changes), placedFor(p), slotChanges, actionsOf(p));
      // Backend zapisał wynik pod płytą `p` i kluczem `key` – zostaje przy tej płycie, nawet gdy
      // w trakcie cięcia zmieniła się płyta aktywna albo jej obiekty (wtedy nie jest pokazywany,
      // a podgląd potnie aktywną płytę jeszcze raz).
      sliceCache.set(p, { key, summary: s, printer: by });
      if (p !== activePlate || key !== sliceKey) return;
      showSliced(s, by, p);
      if (animPending && tab === "preview") {
        animPending = false;
        playLayerAnimation();
      }
      tab = "preview";
      notice = s.warnings.join("; ");
      toast = {
        secs: ((performance.now() - started) / 1000).toFixed(1),
        time: formatTime(s.stats.time_s),
        weight: s.stats.filament_g.toFixed(1),
        layers: s.layers.length,
      };
      clearTimeout(toastTimer);
      toastTimer = setTimeout(() => (toast = null), 4500);
    } catch (e) {
      notice = t("Slicing failed: {error}", { error: String(e) });
      autoFailed = true;
    } finally {
      busy = "";
      slicing = false;
      progress = null;
    }
  }

  /** Tnie płytę `p`, jeśli nie ma aktualnego wyniku; zwraca klucz stanu płyty jej wyniku. */
  async function ensurePlateSliced(p: number): Promise<string> {
    const key = plateKeyOf(p);
    const hit = sliceCache.get(p);
    if (hit && hit.key === key && (await api.plateSliced(p, key))) return key;
    const by = printer;
    trackProgress(p, key);
    const s = await api.slice(p, key, printer, filaments, process || null, $state.snapshot(changes), placedFor(p), slotChanges, actionsOf(p));
    sliceCache.set(p, { key, summary: s, printer: by });
    if (plateKeyOf(p) !== key) throw new Error(t("plate {n} changed while slicing", { n: p + 1 }));
    return key;
  }

  /** Płyty z obiektami gotowe do cięcia; o pozostałych komunikat. */
  function sliceablePlates(skipped: string[]): number[] {
    return plates.flatMap((_, p) => {
      const list = objects.filter((o) => plateOf(o) === p);
      if (!list.length) return [];
      if (list.some((o) => !fitsPrint(o))) {
        skipped.push(t("plate {n}: objects outside the print area", { n: p + 1 }));
        return [];
      }
      return [p];
    });
  }

  /** Tnie kolejne płyty (wyniki zostają zapamiętane); `each` – np. zapis G-code płyty. */
  async function slicePlates(each?: (p: number, key: string) => Promise<boolean>): Promise<number> {
    if (!sliceReady) return 0;
    const skipped: string[] = [];
    const list = sliceablePlates(skipped);
    let done = 0;
    slicing = true;
    notice = "";
    try {
      for (const [k, p] of list.entries()) {
        busy = t("Slicing plate {n} ({i} of {count})…", { n: p + 1, i: k + 1, count: list.length });
        const key = await ensurePlateSliced(p);
        if (each && !(await each(p, key))) break;
        done++;
      }
    } catch (e) {
      skipped.push(t("Slicing failed: {error}", { error: String(e) }));
    } finally {
      busy = "";
      slicing = false;
      progress = null;
      // Podgląd – znów aktywnej płyty (jej wynik mógł właśnie powstać).
      const hit = sliceCache.get(activePlate);
      if (hit && hit.key === sliceKey) {
        if (sliced !== hit.summary || slicedPlate !== activePlate) showSliced(hit.summary, hit.printer, activePlate, true);
      } else sliced = null;
    }
    notice = skipped.join("; ");
    return done;
  }

  async function sliceAllPlates() {
    const n = await slicePlates();
    if (n && !notice) notice = tn(n, "Sliced {n} plate|Sliced {n} plates");
  }

  /** Rozszerzenia zapisu z opisami do okna zapisu (zalecane pierwsze). */
  function formatFilters(formats: string[]) {
    const label: Record<string, string> = { "gcode.3mf": t("Bambu Lab sliced plate (.gcode.3mf)"), bgcode: t("Binary G-code (.bgcode)"), gcode: "G-code" };
    return formats.map((f) => ({ name: label[f] ?? f, extensions: [f === "gcode.3mf" ? "3mf" : f] }));
  }

  /** Eksport każdej płyty do osobnego pliku `nazwa_plate_N.<format>` (format jak przy eksporcie płyty). */
  async function exportAllPlates() {
    // Format z ustawień drukarki (płyty nie muszą być jeszcze pocięte): Bambu – .gcode.3mf, Prusa z binarnym – .bgcode.
    const bin = value("binary_gcode");
    const formats = await api
      .configExportFormats(String(value("gcode_flavor") ?? ""), bin === true || bin === 1 || bin === "1" || bin === "true")
      .catch(() => ["gcode"]);
    const path = await saveDialog({
      defaultPath: `${lastDir ? lastDir + "\\" : ""}${projectName.replace(/\.3mf$/i, "") || plateName(0)}.${formats[0]}`,
      filters: formatFilters(formats),
    });
    if (!path) return;
    // Własny szablon nazwy pliku (`filename_format`): nazwy płyt powstają po cięciu, w katalogu
    // wybranego pliku; pytanie o nadpisanie – przy każdym pliku osobno.
    const format = String(value("filename_format") ?? "");
    const custom = !["", "{input_filename_base}.gcode"].includes(format.trim());
    // Pliki płyt, które zostaną nadpisane – jedno pytanie z listą.
    const files = custom ? [] : sliceablePlates([]).map((p) => plateFileName(path, p, formats[0]));
    const existing = files.length ? await api.existingFiles(files).catch(() => [] as string[]) : [];
    if (existing.length) {
      const ok = await ask(
        `${tn(existing.length, "This file already exists and will be replaced:|These files already exist and will be replaced:")}\n\n${existing.map((f) => f.split(/[\\/]/).pop()).join("\n")}`,
        { title: t("Export all plates"), kind: "warning", okLabel: t("Replace"), cancelLabel: t("Cancel") },
      );
      if (!ok) return;
    }
    const saved: string[] = [];
    let error = "";
    const dir = path.replace(/[^\\/]*$/, "");
    await slicePlates(async (p, key) => {
      try {
        if (!(await confirmPostProcess(p, key))) return false;
        // Własny szablon `filename_format`: nazwa znana dopiero po pocięciu płyty (czas, zużycie).
        const named = custom ? templatePlateName(sliceCache.get(p)?.summary.file_name, format, p, plates.length) : "";
        const file = named ? `${dir}${named}.${formats[0]}` : plateFileName(path, p, formats[0]);
        if (named && (await api.existingFiles([file]).catch(() => [] as string[])).length) {
          const ok = await ask(`${tn(1, "This file already exists and will be replaced:|These files already exist and will be replaced:")}\n\n${named}.${formats[0]}`, {
            title: t("Export all plates"),
            kind: "warning",
            okLabel: t("Replace"),
            cancelLabel: t("Cancel"),
          });
          if (!ok) return false;
        }
        await api.saveGcode(p, key, file);
        saved.push(file.split(/[\\/]/).pop() ?? file);
        return true;
      } catch (e) {
        error = t("G-code save error: {error}", { error: String(e) });
        return false;
      }
    });
    const msg = [saved.length ? t("Saved {list}", { list: saved.join(", ") }) : "", error, notice].filter(Boolean);
    notice = msg.join("; ");
  }

  async function exportGcode() {
    if (!slicedActive) return;
    // Płyta aktywna i stan, z którego powstał pokazany wynik (backend sprawdza, że to ten sam G-code).
    const p = activePlate, key = sliceKey;
    const base = gcodeName();
    // Bambu Lab: .gcode.3mf, Prusa z binarnym G-code: .bgcode (zalecany pierwszy), zawsze też .gcode.
    const formats = await api.exportFormats(p, key).catch(() => ["gcode"]);
    const path = await saveDialog({
      defaultPath: `${lastDir ? lastDir + "\\" : ""}${base}.${formats[0]}`,
      filters: formatFilters(formats),
    });
    if (!path) return;
    try {
      if (!(await confirmPostProcess(p, key))) return;
      await api.saveGcode(p, key, path);
      notice = t("Saved {path}", { path });
    } catch (e) {
      notice = t("G-code save error: {error}", { error: String(e) });
    }
  }

  async function showPreview() {
    tab = "preview";
    if (!sliced && canSlice) await slice();
  }

  // ---------- klawiatura i przeciąganie plików ----------
  /** Pomoc otwarta na: klucz ustawienia, `#temat` albo "" (strona startowa); null = zamknięta. */
  let help = $state<string | null>(null);

  function openHelp(e?: KeyboardEvent) {
    // F1 w polu ustawienia albo nad wierszem ustawienia → jego opis.
    const el = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>("[data-key]")
      ?? document.querySelector<HTMLElement>("[data-key]:hover");
    help = el?.dataset.key ?? (tab === "device" ? "#device" : "");
    e?.preventDefault();
  }

  function onKey(e: KeyboardEvent) {
    if (updating) return;
    if (e.key === "F1") return openHelp(e);
    if (help !== null) return;
    if (dialog || printerDialog || sendOpen || calibOpen || measureOpen || aboutOpen) return;
    const k = e.key.toLowerCase();
    // Zapis działa także w trakcie edycji pola ustawienia.
    if (e.ctrlKey && k === "s") {
      e.preventDefault();
      saveProject(e.shiftKey);
      return;
    }
    // W polach tekstowych skróty należą do pola; suwak, pole wyboru itp. nie blokują cofania.
    const target = e.target as HTMLElement | null;
    const typing = target?.closest(
      'textarea, select, [contenteditable], input:not([type="range"]):not([type="checkbox"]):not([type="radio"]):not([type="button"])',
    );
    if (typing) return;
    if (e.ctrlKey && e.shiftKey && k === "o") openProject();
    else if (e.ctrlKey && k === "o") pickFiles();
    else if (e.ctrlKey && k === "r") slice();
    else if (tab !== "prepare") return;
    else if (tool === "paint" && e.ctrlKey && k === "z") (e.shiftKey ? redoPaint : undoPaint)();
    else if (tool === "paint" && e.ctrlKey && k === "y") redoPaint();
    else if (k === "delete" || k === "backspace") removeSelected();
    else if (e.ctrlKey && k === "a") selected = plateObjects.map((o) => o.id);
    else if (e.ctrlKey && k === "d") duplicateSelected();
    else if (k === "escape") selected = [];
    else if (k === "a" && e.shiftKey) arrangeAllPlates();
    else if (k === "a") arrangePlate();
    else if (k === "w") tool = "move";
    else if (k === "e") tool = "rotate";
    else if (k === "s" && !e.ctrlKey) tool = "scale";
    else if (k === "f") tool = "layflat";
    else if (k === "p") tool = "paint";
    else return;
    e.preventDefault();
  }

  onMount(() => {
    let unlisten: (() => void) | undefined;
    getCurrentWebview()
      .onDragDropEvent((e) => {
        if (updating) return;
        const p = e.payload;
        if (p.type === "enter" || p.type === "over") dragging = true;
        else if (p.type === "leave") dragging = false;
        else if (p.type === "drop") {
          dragging = false;
          addFiles(p.paths);
        }
      })
      .then((u) => (unlisten = u));
    return () => unlisten?.();
  });

  const TOOLS: { id: Tool; label: string; key: string; icon: IconName }[] = $derived([
    { id: "move", label: t("Move"), key: "W", icon: "move" },
    { id: "rotate", label: t("Rotate"), key: "E", icon: "rotate" },
    { id: "scale", label: t("Resize"), key: "S", icon: "scale" },
    { id: "layflat", label: t("Lay on face (click a model face)"), key: "F", icon: "face" },
    { id: "paint", label: t("Paint seam, supports and colours on the model"), key: "P", icon: "brush" },
  ]);

  /** Pomalowane trójkąty zaznaczonych obiektów. */
  const paintedSel = $derived.by(() => {
    let seam = 0, support = 0, color = 0;
    for (const o of objects) {
      if (!selected.includes(o.id) || !o.paint) continue;
      const n = paintCount(o.paint);
      seam += n.seam;
      support += n.support;
      color += n.color;
    }
    return { seam, support, color };
  });

  /** Najwyższy pomalowany numer filamentu na płycie. */
  const maxPaintedColor = $derived(objects.reduce((m, o) => Math.max(m, maxColorState(o.paint)), 0));

  // ---------- cofanie malowania ----------
  /** Krok historii malowania: malowanie obiektów przed i po zmianie (obiekty malowania są niezmienne). */
  type PaintStep = { id: number; before: ObjectPaint | undefined; after: ObjectPaint | undefined }[];
  const PAINT_HISTORY = 50;
  let paintUndo = $state.raw<PaintStep[]>([]);
  let paintRedo = $state.raw<PaintStep[]>([]);

  /** Zmienia malowanie obiektów jako jeden krok cofania. */
  function commitPaint(changes: { id: number; paint: ObjectPaint | undefined }[]) {
    const step: PaintStep = [];
    for (const ch of changes) {
      const o = objects.find((x) => x.id === ch.id);
      if (o && o.paint !== ch.paint) step.push({ id: ch.id, before: o.paint, after: ch.paint });
    }
    if (!step.length) return;
    applyPaint(step, "after");
    paintUndo = [...paintUndo, step].slice(-PAINT_HISTORY);
    paintRedo = [];
  }

  function applyPaint(step: PaintStep, side: "before" | "after") {
    objects = objects.map((o) => {
      const e = step.find((x) => x.id === o.id);
      return e ? { ...o, paint: e[side] } : o;
    });
  }

  function clearPaintHistory() {
    paintUndo = [];
    paintRedo = [];
  }

  function undoPaint() {
    const step = paintUndo.at(-1);
    if (!step) return;
    paintUndo = paintUndo.slice(0, -1);
    applyPaint(step, "before");
    paintRedo = [...paintRedo, step];
  }

  function redoPaint() {
    const step = paintRedo.at(-1);
    if (!step) return;
    paintRedo = paintRedo.slice(0, -1);
    applyPaint(step, "after");
    paintUndo = [...paintUndo, step].slice(-PAINT_HISTORY);
  }

  /** Usuwa malowanie szwu, podpór albo kolorów z zaznaczonych obiektów (jeden krok cofania). */
  function clearPaint(what: "seam" | "support" | "color") {
    commitPaint(
      objects
        .filter((o) => selected.includes(o.id) && o.paint)
        .map((o) => {
          const p = o.paint!;
          const n = o.positions.length / 9;
          const seam = what === "seam" ? emptyChannel(n) : p.seam;
          const support = what === "support" ? emptyChannel(n) : p.support;
          const color = what === "color" ? undefined : p.color;
          const next = newPaint(seam, support, color);
          const c = paintCount(next);
          return { id: o.id, paint: c.seam + c.support + c.color ? next : undefined };
        }),
    );
  }
  const TAB_IDS = ["prepare", "preview", "device"] as const;
</script>

<svelte:window onkeydown={onKey} />

{#snippet presetSave(owner: keyof typeof selectedFor)}
  {@const preset = byId.get(selectedFor[owner]())}
  {#if preset && changedIn(owner).length}
    {#key preset.id}
      <PresetSave {preset} onsave={(name) => save(owner, name)} ondiscard={() => discard(owner)} />
    {/key}
  {:else if preset && savedPreset === preset.id}
    <span class="sub" role="status">{t("Saved “{name}”", { name: preset.name })}</span>
  {:else}
    <span class="sub">{preset?.origin === "user"
      ? t("Change a setting to save this preset or create a copy.")
      : t("Changes take effect immediately; save them as a new preset to keep them.")}</span>
  {/if}
{/snippet}

{#snippet objectTools()}
  {#if selectedObject}
    {#if tool !== "paint" && lhObject && lhParams}
      {#key lhObject.id}
        <LayerHeightPanel
          name={lhObject.name}
          top={lhParams.top}
          profile={lhObject.layer_profile}
          base={lhParams.base}
          first={lhParams.first}
          min={lhParams.min}
          max={lhParams.max}
          quality={lhParams.quality}
          onchange={(p) => changeObject(lhObject.id, { layer_profile: p?.length ? p : undefined })}
          onpreview={(s) => (lhPreview = s)}
          onadaptive={adaptiveProfile}
          onclose={() => (lhOpen = null)}
        />
      {/key}
    {:else if tool !== "paint"}
      <ObjectPanel
        object={selectedObject}
        onchange={(ch) => changeObject(selectedObject.id, ch)}
        oncenter={centerSelected}
        onlayers={() => (lhOpen = selectedObject.id)}
      />
    {/if}
    <ObjectSettings
      object={selectedObject}
      {schema}
      plateValue={value}
      onchange={(ch) => changeObject(selectedObject.id, ch)}
      onhelp={(k) => (help = k)}
    />
  {/if}
{/snippet}

{#if updating}<div class="updating" role="status">{t("Applying update…")}</div>{/if}
<div class="app" inert={updating}>
  {#if started}<UpdateBanner bind:this={updateBanner} channel={updateChannel} blocked={!!busy || sendOpen || !!activeTest} apply={applyUpdate} />{/if}
  <PresetUpdateBanner selection={{ printer, filaments, process }} oninstalled={presetsChanged} />
  <MissingVendorsBanner inUse={[printer, ...filaments, process]} onchanged={presetsChanged} />
  <!-- Okno bez systemowej ramki: nagłówek jest paskiem tytułu (przeciąganie, dwuklik = maksymalizacja). -->
  <header data-tauri-drag-region>
    <div class="brand" data-tauri-drag-region>
      <Logo size={24} />
      <span>Plyline</span>
    </div>
    <nav class="tabs" style:--i={TAB_IDS.indexOf(tab)}>
      <span class="tab-indicator" aria-hidden="true"></span>
      <button class:active={tab === "prepare"} onclick={() => (tab = "prepare")}>{t("Prepare")}</button>
      <button class:active={tab === "preview"} onclick={showPreview}>{t("Preview")}</button>
      <button class:active={tab === "device"} onclick={() => (tab = "device")}>{t("Device")}</button>
    </nav>
    <div class="project" data-tauri-drag-region title={projectPath || undefined}>
      {#if projectName}
        <span class="pname">{projectName.replace(/\.3mf$/i, "")}</span><span class="pext">.3mf</span>
      {:else}
        <span class="pext">{t("Untitled project")}</span>
      {/if}
      {#if dirty}<span class="pdirty" title={t("Unsaved changes")}></span>{/if}
    </div>
    <div class="actions">
      <button class="hbtn" onclick={pickFiles} disabled={!!busy} title={`${t("Add model…")} (Ctrl+O)`} aria-label={t("Add model…")}><Icon name="plus" /></button>
      <button class="hbtn" onclick={openProject} disabled={!!busy} title={t("Open 3MF project (Ctrl+Shift+O)")} aria-label={t("Open…")}><Icon name="open" /></button>
      <button class="hbtn" onclick={() => saveProject(false)} disabled={!objects.length || !!busy} title={t("Save 3MF project (Ctrl+S, “save as”: Ctrl+Shift+S)")} aria-label={t("Save")}><Icon name="save" /></button>
      <button class="hbtn" onclick={() => (calibOpen = true)} disabled={!!busy} title={t("Test models: temperature, flow, pressure advance, retraction")} aria-label={t("Calibration…")}><Icon name="calib" /></button>
      <label class="hbtn lang" title={t("Language")}>
        <Icon name="globe" />
        <select value={i18n.choice} onchange={(e) => setLanguage(e.currentTarget.value)} aria-label={t("Language")}>
          <option value={AUTO}>{t("Automatic ({name})", { name: systemLanguageName() })}</option>
          {#each i18n.languages as l (l.code)}<option value={l.code}>{l.name}</option>{/each}
        </select>
      </label>
      <button class="hbtn" onclick={() => (wizardOpen = true)} disabled={!!busy} title={t("Setup wizard…")} aria-label={t("Setup wizard…")}><Icon name="wand" /></button>
      <button class="hbtn" onclick={() => openHelp()} title={t("Help (F1)")} aria-label={t("Help")}><Icon name="help" /></button>
      <button class="hbtn" onclick={() => (aboutOpen = true)} title={t("About Plyline")} aria-label={t("About Plyline")}><Icon name="info" /></button>
      <span class="vsep"></span>
      <button class="slice-btn" class:running={slicing} onclick={slice} disabled={!canSlice} title="Ctrl+R">
        <span class="slice-fill" aria-hidden="true" style:width={progress ? `${progress.percent}%` : null}></span>
        <Icon name="slice" size={16} stroke={2.2} />
        <span>{slicing ? (progress ? `${t("Slicing…")} ${progress.percent}%` : t("Slicing…")) : t("Slice plate")}</span>
      </button>
      {#if plates.length > 1}
        <button class="hbtn" onclick={sliceAllPlates} disabled={!objects.length || !sliceReady} title={t("Slice all plates")} aria-label={t("Slice all plates")}><Icon name="layers" /></button>
      {/if}
      <button class="hbtn" onclick={exportGcode} disabled={!slicedActive || !!busy} title={t("Export G-code…")} aria-label={t("Export G-code…")}><Icon name="export" /></button>
      {#if plates.length > 1}
        <button class="hbtn" onclick={exportAllPlates} disabled={!objects.length || !sliceReady} title={t("Export all plates (one G-code file per plate)…")} aria-label={t("Export all plates…")}><Icon name="folder" /></button>
      {/if}
      <button class="send-btn" onclick={() => (sendOpen = true)} disabled={!slicedActive || !!busy} title={t("Send to printer…")} aria-label={t("Send")}><Icon name="send" size={16} stroke={2} /><span>{t("Send")}</span></button>
    </div>
    <div class="winctl">
      <button onclick={() => appWindow.minimize()} title={t("Minimize")} aria-label={t("Minimize")}><Icon name="winMin" size={16} stroke={1.4} /></button>
      <button onclick={() => appWindow.toggleMaximize()} title={maximized ? t("Restore") : t("Maximize")} aria-label={maximized ? t("Restore") : t("Maximize")}>
        <Icon name={maximized ? "winRestore" : "winMax"} size={16} stroke={1.4} />
      </button>
      <button class="wclose" onclick={() => appWindow.close()} title={t("Close")} aria-label={t("Close")}><Icon name="winClose" size={16} stroke={1.4} /></button>
    </div>
  </header>

  {#if webglUnavailable}
    <div class="banner" role="alert">{t("3D view unavailable. Check WebGL 2 support and your graphics driver, then restart Plyline.")}</div>
  {/if}
  {#if error || library?.diagnostics.length || errors.length}
    <div class="banner">
      {#if error}<div>{error}</div>{/if}
      {#each library?.diagnostics ?? [] as d, i (i)}<div>{d.message}</div>{/each}
      {#each errors as d, i (i)}<div>{d.key ? `${d.key}: ` : ""}{d.message}</div>{/each}
    </div>
  {/if}

  {#if calib && tab !== "device"}
    <div class="calib-bar">
      <div class="calib-head">
        <b>{t("Calibration: {title}", { title: calib.title })}</b>
        <button class="link" onclick={() => (calibHelp = !calibHelp)}>{calibHelp ? t("hide description") : t("how to evaluate?")}</button>
        <span class="grow"></span>
        {#if WIZARD_KINDS.includes(calib.kind)}
          <button class="small" onclick={() => (measureOpen = true)}>{t("Enter measurements…")}</button>
        {:else}
        <label>
          {t("Best value")}
          <select bind:value={calibValue}>
            <option value="">–</option>
            {#each calib.steps as s (s.place)}<option value={String(s.value)}>{s.value} · {s.place}</option>{/each}
          </select>
        </label>
        <button class="small" onclick={applyCalibration} disabled={!calibValue}>{t("Apply")}</button>
        {/if}
        <button class="link" onclick={() => { if (one) hiddenOne = one.id; else activeTest = null; }} title={t("Close the calibration bar")} aria-label={t("Close")}><Icon name="close" size={14} /></button>
      </div>
      {#if calibHelp}
        <div class="calib-help">{calib.instructions}</div>
        {#if one}<PlylineOneSettings {schema} current={value} />{/if}
      {/if}
    </div>
  {/if}

  {#if tab === "device"}
    <div class="device-area">
      <DevicePanel
        printers={physical}
        bind:selected={devicePrinter}
        presetNames={names}
        onadd={() => (printerDialog = { edit: null })}
        onedit={(p) => (printerDialog = { edit: p })}
        onlimits={(p) => (limitsFor = p)}
        onremoved={loadPrinters}
        filamentPresets={compatible.filaments.map((id) => ({ id, name: names[id] ?? id }))}
        onusefilament={(id, s) => {
          filament = id;
          // Kolor prawdziwej szpuli (po zmianie presetu, który ma własny kolor).
          if (s.color) {
            const c = s.color;
            setTimeout(() => setValue("filament_colour", c), 0);
          }
          notice = t("Filament: {name} ({slot})", {
            name: names[id] ?? id,
            slot: `${s.unit === "external" ? t("External spool") : s.unit}${s.unit === "external" ? "" : ` · ${s.slot}`}${s.name ? ` – ${s.name}` : ""}`,
          });
        }}
        onuseall={(list) => {
          const [head, ...rest] = list;
          filament = head.preset;
          extra = rest.map((l) => ({ preset: l.preset, colour: (l.slot.color ?? "").toUpperCase() }));
          const c = head.slot.color;
          if (c) setTimeout(() => setValue("filament_colour", c.toUpperCase()), 0);
          notice = t("Filaments 1–{count} follow the printer slots. Choose each object's filament in the object list.", { count: list.length });
        }}
      />
    </div>
  {/if}
  <!-- Ukryte, nie usuwane: widok 3D zachowuje stan przy przełączaniu zakładek. -->
  <main class:no-printer={!printer} style:display={tab === "device" ? "none" : null}>
    <aside class="left">
      <section class="card rise">
        <div class="card-head">
          <h3>{t("Printer")}{#if changedIn("printer").length}<b class="dot">•</b>{/if}</h3>
          <span class="head-btns">
            <button class="icon" title={t("Import a printer with filaments and processes from OrcaSlicer or PrusaSlicer")} onclick={() => (orcaOpen = true)} aria-label={t("Import")}><Icon name="import" size={15} /></button>
            <button class="icon" title={t("Preset manager: rename, duplicate, delete, export and import your presets")} onclick={() => (managerOpen = true)} aria-label={t("Preset manager")}><Icon name="presets" size={15} /></button>
            <button class="icon" disabled={!printer} title={t("Edit printer settings")} onclick={() => (dialog = "printer")} aria-label={t("Edit printer settings")}><Icon name="edit" size={15} /></button>
          </span>
        </div>
        {#if !printer}
          <div class="sub" role="status">{t("Choose a printer in the setup wizard to slice a model.")}</div>
          <button class="primary" onclick={() => (wizardOpen = true)} disabled={!!busy}>{t("Setup wizard…")}</button>
        {:else}
          <select
            value={printer}
            onchange={(e) => {
              const v = e.currentTarget.value;
              if (v === ADD_PRINTER) {
                e.currentTarget.value = printer;
                myPrintersOpen = true;
              } else printer = v;
            }}
          >
            {#each grouped(mine) as [group, items] (group)}
              <optgroup label={group}>{#each items as p (p.id)}<option value={p.id}>{p.name}</option>{/each}</optgroup>
            {/each}
            <option disabled>──────────</option>
            <option value={ADD_PRINTER}>{t("Add or remove printers…")}</option>
          </select>
          {#if config}
            <div class="sub">
              {bed.shape === "circle" ? `Ø ${bed.x}` : `${bed.x} × ${bed.y}`} × {bed.h} mm · {String(value("gcode_flavor") ?? "")} · {t("nozzle {size} mm", { size: String(value("nozzle_diameter") ?? "") })}
            </div>
          {/if}
        {/if}
        {#if multiPlate}
          <label class="plate-type">
            <span class="sub">{t("Build plate")}</span>
            <select
              title={t("Build plate type: the bed temperature comes from the filament's setting for this plate")}
              value={String(value("curr_bed_type") ?? "textured_plate")}
              onchange={(e) => setValue("curr_bed_type", e.currentTarget.value)}
            >
              {#each BED_PLATES as p (p.id)}<option value={p.id}>{plateLabel(p.id)}</option>{/each}
            </select>
          </label>
        {/if}
        {#if imex && imex.names.length > 1}
          <label class="plate-type">
            <span class="sub">{t("IDEX mode")}</span>
            <select
              title={t("Print mode of the independent toolheads: in copy and mirror modes the second toolhead prints a copy of the primary zone")}
              value={imexMode}
              onchange={(e) => setValue("imex_parallel_mode", e.currentTarget.value)}
            >
              {#each imex.names.filter((n, i) => n && imex.names.indexOf(n) === i) as n (n)}<option value={n}>{n}</option>{/each}
            </select>
          </label>
        {/if}
      </section>

      {#if printer}
        <section class="card rise" style:animation-delay="60ms">
          <div class="card-head">
            <h3>{t("Filament")}{#if changedIn("filament").length}<b class="dot">•</b>{/if}</h3>
            <button class="icon" title={t("Edit filament settings")} onclick={() => (dialog = "filament")} aria-label={t("Edit filament settings")}><Icon name="edit" size={15} /></button>
          </div>
          <div class="filament-row">
            <label class="swatch" style:background={filamentColors[0]} style:color={ink(filamentColors[0])} title={t("Filament {n} colour", { n: 1 })}>
              1<input type="color" value={filamentColors[0] ?? "#f2efe9"} onchange={(e) => setValue("filament_colour", e.currentTarget.value.toUpperCase())} />
            </label>
            <select bind:value={filament}>
              {#each grouped(compatible.filaments) as [group, items] (group)}
                <optgroup label={group}>{#each items as p (p.id)}<option value={p.id}>{p.name}</option>{/each}</optgroup>
              {/each}
            </select>
          </div>
          {#each extra as e, i (i)}
            <div class="filament-row">
              <label class="swatch" style:background={filamentColors[i + 1]} style:color={ink(filamentColors[i + 1])} title={t("Filament {n} colour", { n: i + 2 })}>
                {i + 2}<input type="color" value={filamentColors[i + 1] ?? "#f2efe9"} onchange={(ev) => setExtra(i, { colour: ev.currentTarget.value.toUpperCase() })} />
              </label>
              <select value={e.preset} onchange={(ev) => setExtra(i, { preset: ev.currentTarget.value, colour: "" })}>
                {#each grouped(compatible.filaments) as [group, items] (group)}
                  <optgroup label={group}>{#each items as p (p.id)}<option value={p.id}>{p.name}</option>{/each}</optgroup>
                {/each}
              </select>
              <button class="icon" title={t("Remove filament {n}", { n: i + 2 })} onclick={() => removeExtra(i)} aria-label={t("Remove")}><Icon name="close" size={14} /></button>
            </div>
          {/each}
          <div class="sub fil-sub">
            {#if config}
              <span class:bad={!plateBed.supported} title={plateBed.supported ? undefined : t("The filament does not support this build plate (bed temperature 0)")}>{t("nozzle {temp} °C · bed {bed} °C", { temp: String(value("nozzle_temperature") ?? ""), bed: String(plateBed.temp) })} · {String(value("filament_type") ?? "")}</span>
            {/if}
            {#if filaments.length > 1}
              <button class="link" title={t("Purge volume after each filament change (from → to), in mm³ or mm of filament")} onclick={() => (flushOpen = true)}>{t("Purge volumes…")}</button>
            {/if}
            <button class="link" title={t("Multicolour printing: another filament (AMS, CFS, MMU). Choose an object's filament in the object list.")} onclick={addExtra}>{t("+ filament")}</button>
          </div>
        </section>
      {/if}

      <section class="card objects rise" style:animation-delay="120ms">
        <div class="card-head">
          <h3>{t("Objects")} <span class="count-muted">{objects.length}</span></h3>
          <button class="icon" title={t("Add plate")} onclick={addPlate} disabled={plates.length >= MAX_PLATES} aria-label={t("Add plate")}><Icon name="plus" size={15} /></button>
        </div>
        {#if objects.length === 0}
          <div class="sub">{t("No objects. Add a model or drag a file onto the window.")}</div>
        {:else}
          <ul>
            {#each listed as o, i (o.id)}
              {@const pl = placement(o)}
              {#if plates.length > 1 && (i === 0 || plateOf(listed[i - 1]) !== plateOf(o))}
                <li class="plate-row" class:active={plateOf(o) === activePlate}>
                  <button class="plate-name" onclick={() => selectPlate(plateOf(o))}>{plates[plateOf(o)]?.name || t("Plate {n}", { n: plateOf(o) + 1 })}</button>
                </li>
              {/if}
              {@const ok = fitsPrint(o)}
              <li class:sel={selected.includes(o.id)}>
                <button class="obj" onclick={(e) => onselect(o.id, e.shiftKey || e.ctrlKey)} title={o.name}>
                  <span class="obj-ico"><Icon name="cube" size={16} stroke={1.7} /></span><span class="name" class:bad={!ok}>{o.name}{#if Object.keys(o.changes ?? {}).length || o.ranges?.length || o.layer_profile?.length}<b class="mod" title={t("The object has its own settings, height ranges or layer height profile")}> •</b>{/if}</span>
                  <span class="dims">{(pl.max.x - pl.min.x).toFixed(1)} × {(pl.max.y - pl.min.y).toFixed(1)} × {(pl.max.z - pl.min.z).toFixed(1)}</span>
                </button>
                {#if filaments.length > 1}
                  {@const k = Math.round(Number(o.changes?.extruder ?? 1))}
                  <select
                    class="obj-fil"
                    title={t("Object filament")}
                    style:border-left-color={filamentColors[k - 1] ?? filamentColors[0]}
                    value={k}
                    onchange={(e) => setObjectFilament(o.id, Number(e.currentTarget.value))}
                  >
                    {#each filaments as _, n (n)}<option value={n + 1}>{n + 1}</option>{/each}
                  </select>
                {/if}
                {#if plates.length > 1}
                  <select class="obj-plate" title={t("Move to plate")} value={plateOf(o)} onchange={(e) => moveToPlate(selected.includes(o.id) ? selected : [o.id], Number(e.currentTarget.value))}>
                    {#each plates as _, n (n)}<option value={n}>{t("P{n}", { n: n + 1 })}</option>{/each}
                  </select>
                {/if}
                <button class="icon obj-del" title={t("Remove")} aria-label={t("Remove")} onclick={() => { selected = [o.id]; removeSelected(); }}><Icon name="trash" size={14} /></button>
              </li>
            {/each}
          </ul>
        {/if}
      </section>

      {#if dockObjectTools.current && tab === "prepare" && selectedObject}
        <div class="docked">{@render objectTools()}</div>
      {/if}
    </aside>

    {#if printer}
      <aside class="right">
        <section class="card process rise" style:animation-delay="80ms">
          <div class="card-head">
            <h3>{t("Process")}{#if changedIn("process").length}<b class="dot">•</b>{/if}</h3>
            {#if byId.get(process)?.origin === "system" && !byId.get(process)?.verified}
              <span class="unverified" title={t("Approximate values, not yet verified on a printer")}>{t("unverified")}</span>
            {/if}
          </div>
          <select bind:value={process}>
            {#each grouped(compatible.processes) as [group, items] (group)}
              <optgroup label={group}>{#each items as p (p.id)}<option value={p.id}>{p.name}</option>{/each}</optgroup>
            {/each}
          </select>
          <nav class="ptabs">
            {#each PROCESS_TABS as pt (pt.id)}
              <button class:active={processTab === pt.id} title={pt.label} onclick={() => (processTab = pt.id)}>{pt.label}</button>
            {/each}
          </nav>
        </section>
        {#if config}
          <div class="process-settings">
            <SettingsPanel
              owner="process"
              {schema}
              entries={config.entries}
              diagnostics={config.diagnostics}
              {changes}
              presetNames={names}
              onchange={editValue}
              onreset={resetValue}
              onhelp={(k) => (help = k)}
              categories={PROCESS_TABS.find((pt) => pt.id === processTab)?.categories}
              focus={settingFocus}
            />
          </div>
        {/if}
        <footer class="save">
          {@render presetSave("process")}
        </footer>
      </aside>
    {/if}

    <section class="viewport">
      <Viewport
        bind:this={viewport}
        onwebglerror={() => (webglUnavailable = true)}
        {bed}
        {objects}
        {selected}
        mode={tab === "preview" ? "preview" : "prepare"}
        {tool}
        preview={previewPlate === activePlate ? previewGeom : null}
        {layerLo}
        {layerHi}
        {move}
        {showTravel}
        {showSeams}
        {showRetracts}
        {onselect}
        plateCount={plates.length}
        {activePlate}
        onplate={(i) => selectPlate(i, false)}
        onchange={changeObject}
        onpaint={(id, paint) => commitPaint([{ id, paint }])}
        modelColors={filamentColors}
        {imexZones}
        {paintMode}
        {brush}
        {paintColor}
        {colorTool}
        {fillAngle}
        {layerColors}
      >
        {#snippet plateHeader(i: number)}
          <PlateBar
            index={i}
            name={plates[i]?.name ?? ""}
            active={i === activePlate}
            locked={!!plates[i]?.locked}
            objects={objects.filter((o) => plateOf(o) === i).length}
            canDelete={plates.length > 1}
            canSlice={sliceReady}
            disabled={!!busy}
            onselect={() => selectPlate(i)}
            onslice={() => slicePlate(i)}
            onarrange={() => arrangePlate(i)}
            onlock={() => toggleLock(i)}
            ondelete={() => deletePlate(i)}
          />
        {/snippet}
      </Viewport>

      {#if tab === "prepare"}
        <div class="toolbar rise">
          <button onclick={pickFiles} title={t("Add model (Ctrl+O)")} aria-label={t("Add model (Ctrl+O)")}><Icon name="plus" /></button>
          <button onclick={removeSelected} disabled={!selected.length} title={t("Remove (Delete)")} aria-label={t("Remove (Delete)")}><Icon name="trash" /></button>
          <button onclick={duplicateSelected} disabled={!selected.length} title={t("Copy (Ctrl+D)")} aria-label={t("Copy (Ctrl+D)")}><Icon name="copy" /></button>
          <button onclick={() => arrangePlate()} disabled={!plateObjects.length} title={t("Arrange (A)")} aria-label={t("Arrange (A)")}><Icon name="arrange" /></button>
          <button onclick={arrangeAllPlates} disabled={!objects.length} title={t("Arrange all plates – objects that do not fit go to new plates (Shift+A)")} aria-label={t("Arrange all plates")}><Icon name="layers" /></button>
          <button onclick={addPlate} disabled={plates.length >= MAX_PLATES} title={t("Add plate")} aria-label={t("Add plate")}><Icon name="top" /></button>
          <span class="sep"></span>
          {#each TOOLS as tl (tl.id)}
            <button class:active={tool === tl.id} onclick={() => (tool = tl.id)} title={`${tl.label} (${tl.key})`} aria-label={tl.label}><Icon name={tl.icon} /></button>
          {/each}
          <span class="sep"></span>
          <button onclick={() => viewport?.setView("iso")} title={t("Isometric view")} aria-label={t("Isometric view")}><Icon name="iso" /></button>
          <button onclick={() => viewport?.setView("top")} title={t("Top view")} aria-label={t("Top view")}><Icon name="top" /></button>
          <button onclick={() => viewport?.setView("front")} title={t("Front view")} aria-label={t("Front view")}><Icon name="front" /></button>
        </div>

        {#if tool === "paint"}
          <PaintPanel
            bind:mode={paintMode}
            bind:brush
            painted={paintedSel}
            hasSelection={selected.length > 0}
            onclear={clearPaint}
            {filamentColors}
            maxColor={maxPaintedColor}
            bind:paintColor
            bind:colorTool
            bind:fillAngle
            canUndo={paintUndo.length > 0}
            canRedo={paintRedo.length > 0}
            onundo={undoPaint}
            onredo={redoPaint}
          />
        {/if}
        {#if !dockObjectTools.current}
          {@render objectTools()}
        {/if}
        {#if objects.length === 0 && !busy}
          <div class="empty">
            <p>{t("Drag an STL, OBJ, 3MF or STEP file onto the window")}</p>
            <button class="primary" onclick={pickFiles}>{t("Add model…")}</button>
          </div>
        {/if}

        {#if outsideAll.length && imexZones}
          <div class="warn-strip">{t("Outside the print area or the primary toolhead zone of the IDEX mode: {list}. Move the models into the highlighted zone or choose another mode.", { list: outsideAll.join(", ") })}</div>
        {:else if outsideAll.length}
          <div class="warn-strip">{t("Outside the print area: {list}. Move, scale or click “Arrange”.", { list: outsideAll.join(", ") })}</div>
        {/if}
        {#if seqCheck && (seqCheck.errors.length || seqCheck.warnings.length)}
          <div class="warn-strip" title={seqCheck.order.length ? t("Print order: {list}", { list: seqCheck.order.join(" → ") }) : undefined}>
            {t("Printing object by object: {list}", { list: [...seqCheck.errors, ...seqCheck.warnings].join("; ") })}
            {#if seqCheck.errors.length}{t("Move the objects apart or click “Arrange”.")}{/if}
          </div>
        {/if}
      {:else if sliced && previewGeom}
        <PreviewPanel
          {sliced}
          range={previewGeom.range}
          bind:colorMode
          bind:roles
          bind:showTravel
          bind:showSeams
          bind:showRetracts
          bind:animateLayers
          bind:layerLo
          bind:layerHi
          bind:move
          filamentDensity={Number(value("filament_density") ?? 0)}
          {filamentColors}
          filamentNames={filaments.map((id) => names[id] ?? id)}
          nozzle={nozzleAt(previewGeom, layerHi, move)}
          setting={settingInfo}
          onapply={applySettings}
          onopensetting={openSetting}
          actions={plates[activePlate]?.actions ?? []}
          onactions={setPlateActions}
          templateReady={!!String(value("template_custom_gcode") ?? "").trim()}
        />
      {:else if !busy}
        <div class="empty">
          {#if plateObjects.length === 0}
            <p>{t("The plate is empty.")}</p>
          {:else if !printer}
            <button class="primary" onclick={() => (wizardOpen = true)} disabled={!!busy}>{t("Setup wizard…")}</button>
          {:else if outside.length}
            <p>{t("First place all objects on the bed.")}</p>
          {:else}
            <p>{t("Settings have changed.")}</p>
            <button class="primary" onclick={slice} disabled={!canSlice}>{t("Slice plate")}</button>
          {/if}
        </div>
      {/if}

      {#if dragging}<div class="drop">{t("Drop STL / OBJ / 3MF / STEP files")}</div>{/if}
      {#if busy}
        <div class="busy">
          {busy}
          {#if slicing && progress}
            <div class="busy-stage">
              <span>{stageLabel(progress.stage)}</span>
              <span class="busy-pct">{progress.percent}%</span>
            </div>
            <div
              class="busy-bar"
              role="progressbar"
              aria-label={t("Slicing progress")}
              aria-valuemin="0"
              aria-valuemax="100"
              aria-valuenow={progress.percent}
            >
              <div style:width="{progress.percent}%"></div>
            </div>
          {/if}
        </div>
      {/if}
      {#if notice}
        <div class="notice">
          <span>{notice}</span>
          <button onclick={() => (notice = "")} aria-label={t("Close")}><Icon name="close" size={14} /></button>
        </div>
      {/if}
      {#if toast}
        <div class="toast" role="status">
          <span class="toast-ok"><Icon name="check" size={16} stroke={2.4} /></span>
          <span class="toast-text">
            <b>{t("Plate sliced in {secs} s", { secs: toast.secs })}</b>
            <span>{toast.time} · {toast.weight} g · {tn(toast.layers, "{n} layer|{n} layers")}</span>
          </span>
        </div>
      {/if}
      {#if sliced && tab === "prepare"}
        <div class="slice-info">
          {t("Sliced: {time} · {weight} g", { time: formatTime(sliced.stats.time_s), weight: sliced.stats.filament_g.toFixed(1) })}
          <button onclick={() => (tab = "preview")}>{t("Preview →")}</button>
        </div>
      {/if}
    </section>
  </main>
</div>

{#if printerDialog}
  <PrinterDialog
    edit={printerDialog.edit}
    presets={minePresets.concat(
      printerDialog.edit?.preset && !mine.includes(printerDialog.edit.preset) ? (byId.get(printerDialog.edit.preset) ?? []) : [],
    )}
    defaultPreset={printer}
    onclose={() => (printerDialog = null)}
    onsaved={async (entry) => {
      printerDialog = null;
      await loadPrinters();
      devicePrinter = entry.id;
    }}
  />
{/if}

{#if measureOpen && calib}
  <MeasureDialog
    kind={calib.kind}
    ranges={one?.ranges}
    {schema}
    title={calib.title}
    current={value}
    onclose={() => (measureOpen = false)}
    onsave={calib.kind === "plyline_one" ? saveCalibration : undefined}
    onapply={(vals) => {
      changes = { ...changes, ...Object.fromEntries(vals) };
      measureOpen = false;
      notice = t("Applied: {list} – save the filament or process preset to keep the values.", {
        list: vals.map(([k, v]) => `${k} = ${v}`).join(", "),
      });
    }}
  />
{/if}

{#if limitsFor}
  <LimitsDialog
    printer={limitsFor}
    {schema}
    current={value}
    onclose={() => (limitsFor = null)}
    onapply={(vals) => {
      changes = { ...changes, ...Object.fromEntries(vals) };
      limitsFor = null;
    }}
  />
{/if}

{#if flushOpen}
  <FlushDialog
    colours={filamentColors}
    diameters={filaments.map((_, i) => Number(at(config?.entries["filament_diameter"], i)?.value ?? 1.75))}
    soluble={filaments.map((_, i) => at(config?.entries["filament_soluble"], i)?.value === true)}
    matrix={String(value("flush_volumes_matrix") ?? "")}
    multiplier={Number(value("flush_multiplier") ?? 1)}
    primeVolume={Number(value("prime_volume") ?? 45)}
    nozzleVolume={Number(value("nozzle_volume") ?? 0)}
    onclose={() => (flushOpen = false)}
    onapply={(vals) => {
      for (const [k, v] of vals) setValue(k, v);
      flushOpen = false;
    }}
  />
{/if}

{#if calibOpen}
  <CalibrationDialog onclose={() => (calibOpen = false)} oncreated={addCalibration} current={value} {schema} />
{/if}

{#if orcaOpen}
  <OrcaImportDialog
    onclose={() => (orcaOpen = false)}
    onimported={async (ids) => {
      orcaOpen = false;
      await loadLibrary();
      if (ids.length) printer = ids[0];
    }}
  />
{/if}

{#if managerOpen}
  <PresetManager
    {names}
    inUse={[printer, ...filaments, process]}
    printers={mine}
    onclose={() => (managerOpen = false)}
    onchanged={presetsChanged}
    selection={{ printer, filaments, process }}
    onrestore={applySnapshotSelection}
  />
{/if}

{#if myPrintersOpen}
  <MyPrintersDialog
    {presets}
    initial={myPrinters}
    current={printer}
    onlibrary={loadLibrary}
    onclose={() => (myPrintersOpen = false)}
    onsave={(list, added) => {
      myPrintersOpen = false;
      myPrinters = list;
      const next = added.find((id) => byId.get(id)?.kind === "printer");
      if (next) printer = next;
    }}
  />
{/if}

{#if wizardOpen}
  <SetupWizard
    {presets}
    initial={myPrinters}
    current={printer}
    onclose={() => (wizardOpen = false)}
    onlibrary={loadLibrary}
    onprinters={loadPrinters}
    onfinish={async (c) => {
      wizardOpen = false;
      myPrinters = c.printers;
      await loadLibrary();
      printer = c.printer;
      if (c.filament) filament = c.filament;
      if (c.process) process = c.process;
    }}
  />
{/if}

{#if help !== null}
  <HelpDialog {schema} target={help} onclose={() => (help = null)} />
{/if}
{#if aboutOpen}
  <AboutDialog onprivacy={() => { aboutOpen = false; void showPrivacy(); }} channel={updateChannel} oncheck={checkUpdates} blocked={!updateBanner || updateBanner.isBusy()} onclose={() => (aboutOpen = false)} />
{/if}

{#if consent !== undefined && !wizardOpen && !aboutOpen && help === null && !busy}
  <AnalyticsConsent enabled={consent} onsaved={(active) => (diagnostics = active)} onclose={() => (consent = undefined)} />
{/if}

{#if sendOpen && sliced && slicedActive}
  <SendDialog
    plate={activePlate}
    plateKey={sliceKey}
    printers={physical}
    filename={gcodeName()}
    slicedPreset={slicedPrinter}
    presetNames={names}
    initial={devicePrinter}
    estimatedS={sliced?.stats.time_s ?? null}
    filamentMm={sliced?.stats.filament_mm ?? null}
    onclose={() => (sendOpen = false)}
    onqueued={(n) => {
      sendOpen = false;
      notice = tn(n, "Added {n} job to the queue|Added {n} jobs to the queue");
    }}
    onadd={() => {
      sendOpen = false;
      printerDialog = { edit: null };
    }}
    onsent={(p, started) => {
      sendOpen = false;
      devicePrinter = p.id;
      notice = started ? t("Sent to “{name}” – print started", { name: p.name }) : t("Sent to “{name}”", { name: p.name });
      if (started) tab = "device";
    }}
  />
{/if}

{#if dialog && config}
  {@const owner = dialog}
  <PresetDialog title={owner === "printer" ? t("Printer: {name}", { name: names[printer] ?? "" }) : t("Filament: {name}", { name: names[filament] ?? "" })} onclose={() => (dialog = null)}>
    <SettingsPanel
      {owner}
      {schema}
      entries={config.entries}
      diagnostics={config.diagnostics}
      {changes}
      presetNames={names}
      onchange={editValue}
      onreset={resetValue}
      onhelp={(k) => (help = k)}
      focus={settingFocus}
    />
    {#snippet footer()}
      {@render presetSave(owner)}
    {/snippet}
  </PresetDialog>
{/if}

<style>
  .updating { position: fixed; inset: 0; z-index: 9998; display: grid; place-items: center; background: var(--panel); color: var(--text); }
  .app {
    /* Przypięte do krawędzi okna – działa też po maksymalizacji i zmianie DPI. */
    position: fixed;
    inset: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg);
  }
  .device-area {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    animation: rise 0.35s var(--ease-out) both;
  }

  /* ── Nagłówek ── */
  header {
    height: 54px;
    flex: none;
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 0 0 0 16px;
    user-select: none;
    background: var(--panel);
    border-bottom: 1px solid var(--line);
  }
  .winctl {
    align-self: stretch;
    display: flex;
    margin-left: -4px;
  }
  .winctl button {
    width: 46px;
    display: grid;
    place-items: center;
    padding: 0;
    background: none;
    border: none;
    border-radius: 0;
    color: var(--muted);
    cursor: pointer;
    transition: background-color 0.15s ease, color 0.15s ease;
  }
  .winctl button:hover {
    background: #1f232b;
    color: var(--text);
  }
  .winctl .wclose:hover {
    background: #c42b1c;
    color: #fff;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 9px;
    font-family: var(--display);
    font-weight: 700;
    font-size: 17px;
    letter-spacing: -0.01em;
  }
  .tabs {
    --w: 112px;
    position: relative;
    display: flex;
    background: #171a20;
    border: 1px solid #232831;
    border-radius: 10px;
    padding: 3px;
  }
  .tab-indicator {
    position: absolute;
    top: 3px;
    left: 3px;
    width: var(--w);
    height: calc(100% - 6px);
    border-radius: 7px;
    background: #262b35;
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.05),
      0 2px 8px rgba(0, 0, 0, 0.35);
    transform: translateX(calc(var(--i) * var(--w)));
    transition: transform 0.38s var(--ease-spring);
  }
  .tabs button {
    position: relative;
    width: var(--w);
    height: 30px;
    border: none;
    border-radius: 7px;
    background: none;
    color: var(--muted);
    cursor: pointer;
    font-size: 13px;
    font-weight: 600;
    transition: color 0.25s ease;
  }
  .tabs button:hover,
  .tabs button.active {
    color: #f2f4f7;
  }
  .project {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 2px;
    font-size: 13px;
    white-space: nowrap;
  }
  .pname {
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .pext {
    color: #6b7380;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .pdirty {
    width: 6px;
    height: 6px;
    margin-left: 8px;
    border-radius: 50%;
    background: var(--accent);
    animation: fade 0.3s ease both;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .hbtn {
    position: relative;
    width: 34px;
    height: 34px;
    display: grid;
    place-items: center;
    border: none;
    border-radius: 9px;
    background: transparent;
    color: #a3abb8;
    cursor: pointer;
    transition:
      background-color 0.16s ease,
      color 0.16s ease,
      transform 0.12s ease;
  }
  .hbtn:hover:not(:disabled),
  .hbtn:focus-within {
    background: #20242d;
    color: #f2f4f7;
  }
  .lang select {
    position: absolute;
    inset: 0;
    opacity: 0;
    cursor: pointer;
  }
  .vsep {
    width: 1px;
    height: 24px;
    background: #262b34;
    margin: 0 6px;
  }
  .slice-btn {
    position: relative;
    overflow: hidden;
    height: 36px;
    min-width: 150px;
    padding: 0 16px;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    border: none;
    border-radius: 10px;
    background: var(--accent);
    color: var(--accent-ink);
    font-weight: 700;
    cursor: pointer;
    transition:
      box-shadow 0.25s ease,
      transform 0.12s ease;
  }
  .slice-btn > :not(.slice-fill) {
    position: relative;
  }
  .slice-btn:hover:not(:disabled) {
    box-shadow:
      0 0 0 4px rgba(245, 165, 36, 0.16),
      0 8px 24px -6px rgba(245, 165, 36, 0.55);
  }
  .slice-fill {
    position: absolute;
    inset: 0;
    opacity: 0;
    background: linear-gradient(90deg, #ffcf70, #ffe6ad 40%, #ffcf70) 0 0 / 240px 100%;
    transition: opacity 0.2s ease;
  }
  .slice-btn.running .slice-fill {
    opacity: 1;
    animation: shimmer 1s linear infinite;
  }
  .send-btn {
    height: 36px;
    padding: 0 14px;
    display: flex;
    align-items: center;
    gap: 7px;
    border: 1px solid #2a2f39;
    border-radius: 10px;
    background: #171a20;
    color: #d6dae1;
    font-weight: 600;
    cursor: pointer;
    transition:
      background-color 0.16s ease,
      transform 0.12s ease;
  }
  .send-btn:hover:not(:disabled) {
    background: #222731;
  }

  /* ── Paski pod nagłówkiem ── */
  .calib-bar {
    padding: 8px 16px;
    font-size: 12.5px;
    background: #141c27;
    border-bottom: 1px solid var(--line);
    animation: rise 0.3s var(--ease-out) both;
  }
  .calib-head {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .calib-head .grow {
    flex: 1;
  }
  .calib-head select {
    max-width: 320px;
  }
  .calib-head .link {
    background: none;
    border: none;
    color: var(--accent);
    cursor: pointer;
  }
  .calib-help {
    margin-top: 4px;
    color: var(--muted);
    max-width: 1100px;
  }
  .banner {
    padding: 6px 16px;
    font-size: 12.5px;
    color: #fca5a5;
    background: #221517;
    border-bottom: 1px solid #4a2626;
    max-height: 96px;
    overflow-y: auto;
  }

  /* ── Układ: panel lewy, widok, panel prawy ── */
  main {
    flex: 1;
    display: grid;
    grid-template-columns: 300px minmax(0, 1fr) 340px;
    grid-template-areas: "left view right";
    grid-template-rows: minmax(0, 1fr);
    min-height: 0;
  }
  main.no-printer {
    grid-template-columns: 300px minmax(0, 1fr);
    grid-template-areas: "left view";
  }
  @media (max-width: 1320px) {
    header { gap: 8px; padding-left: 8px; }
    .tabs { --w: 86px; }
    .brand span { display: none; }
    .actions { gap: 1px; }
    .hbtn { width: 30px; }
    .winctl button { width: 36px; }
    .slice-btn { min-width: 115px; padding: 0 8px; }
    .send-btn { padding: 0 8px; }
  }
  @media (max-width: 1100px) {
    main { grid-template-columns: 280px minmax(0, 1fr) 300px; }
    .project .pext { display: none; }
    .send-btn span { display: none; }
    .slice-btn > span:last-child { max-width: 90px; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  }
  aside {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-height: 0;
    padding: 12px;
    background: var(--panel);
  }
  aside.left {
    grid-area: left;
    border-right: 1px solid var(--line);
    overflow-y: auto;
  }
  .docked {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 10px;
  }
  .docked > :global(.panel) {
    position: relative;
    inset: auto;
    width: 100%;
    max-height: none;
  }
  .left:has(.docked) > .card { flex: none; }
  aside.right {
    grid-area: right;
    border-left: 1px solid var(--line);
    gap: 0;
    padding: 0;
  }
  .card {
    padding: 12px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-radius: var(--radius);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    min-height: 24px;
  }
  .head-btns {
    display: flex;
    gap: 2px;
  }
  h3 {
    margin: 0;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .mod {
    color: var(--accent);
  }
  .dot {
    color: var(--accent);
    margin-left: 4px;
  }
  .count-muted {
    font-weight: 500;
    margin-left: 4px;
    letter-spacing: 0;
  }
  .sub {
    font-size: 11.5px;
    color: var(--muted);
  }
  button.icon {
    display: grid;
    place-items: center;
    width: 26px;
    height: 26px;
    padding: 0;
    background: none;
    border: none;
    border-radius: 7px;
    color: var(--muted);
    cursor: pointer;
    transition:
      background-color 0.15s ease,
      color 0.15s ease;
  }
  button.icon:hover {
    background: #22262f;
    color: var(--text);
  }
  .filament-row {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .filament-row select {
    flex: 1;
    min-width: 0;
  }
  .swatch input {
    position: absolute;
    inset: 0;
    opacity: 0;
    cursor: pointer;
  }
  .plate-type {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 6px;
  }
  .plate-type select {
    flex: 1;
    min-width: 0;
  }
  .fil-sub .bad {
    color: var(--warn, #e0a040);
  }
  .fil-sub {
    display: flex;
    justify-content: space-between;
    gap: 6px;
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    color: var(--accent);
    cursor: pointer;
    font-size: inherit;
    font-weight: 600;
    white-space: nowrap;
  }
  .link:hover {
    color: var(--accent-hi);
  }
  .objects li.plate-row,
  .objects li.plate-row:hover {
    padding: 6px 4px 2px;
    background: none;
  }
  .plate-name {
    border: 0;
    background: none;
    padding: 0;
    font: inherit;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--muted);
    cursor: pointer;
  }
  .plate-row.active .plate-name {
    color: var(--accent);
  }
  .obj-plate {
    width: 50px;
    padding: 2px 4px;
    flex: none;
  }
  .obj-fil {
    width: 46px;
    padding: 2px 4px;
    border-left: 5px solid;
    flex: none;
  }
  .swatch {
    position: relative;
    flex: none;
    cursor: pointer;
    width: 26px;
    height: 26px;
    border-radius: 50%;
    background: var(--model);
    box-shadow:
      inset 0 -3px 6px rgba(0, 0, 0, 0.25),
      0 0 0 2px var(--card),
      0 0 0 3px #2c313b;
    color: var(--accent-ink);
    font-size: 11px;
    font-weight: 700;
    display: flex;
    align-items: center;
    justify-content: center;
    transition: transform 0.2s var(--ease-spring);
  }
  .swatch:hover {
    transform: scale(1.08);
  }
  .objects {
    min-height: 0;
  }
  .objects ul {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: 260px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .objects li {
    display: flex;
    align-items: center;
    gap: 4px;
    padding-right: 4px;
    border: 1px solid transparent;
    border-radius: 10px;
    animation: rise 0.3s var(--ease-out) both;
    transition:
      background-color 0.2s ease,
      border-color 0.2s ease;
  }
  .objects li:hover {
    background: #1c2028;
  }
  .objects li.sel {
    background: var(--select-bg);
    border-color: #2f5b7c;
  }
  .obj {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    padding: 7px 8px;
    background: none;
    border: none;
    color: var(--text);
    cursor: pointer;
    text-align: left;
    font-size: 12.5px;
  }
  .obj-ico {
    display: grid;
    color: var(--muted);
    transition: color 0.2s ease;
  }
  li.sel .obj-ico {
    color: var(--select);
  }
  .obj .name {
    flex: 1;
    min-width: 0;
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .obj .name.bad {
    color: var(--danger);
  }
  .obj .dims {
    color: var(--muted);
    font-family: var(--mono);
    font-size: 10.5px;
    white-space: nowrap;
  }
  @media (max-width: 1100px) {
    .obj { flex-wrap: wrap; }
    .obj .dims { width: 100%; }
  }
  .obj-del {
    opacity: 0;
  }
  .objects li:hover .obj-del,
  .objects li.sel .obj-del {
    opacity: 1;
  }
  .process {
    margin: 12px 12px 0;
    border-bottom-left-radius: 0;
    border-bottom-right-radius: 0;
    border-bottom: none;
    padding-bottom: 0;
  }
  .unverified {
    font-size: 10.5px;
    color: var(--warn);
    border: 1px solid currentColor;
    border-radius: 999px;
    padding: 0 7px;
  }
  /* Zakładki procesu: siatka kafelków, zawija się w kilka wierszy zamiast ucinać. */
  .ptabs {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(88px, 1fr));
    gap: 4px;
    margin: 4px 0 12px;
    padding: 4px;
    background: #12151a;
    border: 1px solid var(--card-line);
    border-radius: 10px;
  }
  .ptabs button {
    min-width: 0;
    padding: 6px 6px;
    background: none;
    border: 1px solid transparent;
    border-radius: 7px;
    color: var(--muted);
    cursor: pointer;
    font-size: 12.5px;
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    transition:
      color 0.2s ease,
      background-color 0.2s ease,
      border-color 0.2s ease;
  }
  .ptabs button:hover {
    color: var(--text);
    background: #1c2028;
  }
  .ptabs button.active {
    color: var(--accent-hi);
    background: var(--accent-bg);
    border-color: #6b4b14;
    font-weight: 600;
  }
  .process-settings {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-rows: auto 1fr;
    margin: 0 12px;
    background: var(--card);
    border: 1px solid var(--card-line);
    border-top: none;
    border-radius: 0 0 var(--radius) var(--radius);
    overflow: hidden;
  }
  .process-settings :global(.groups) {
    min-height: 0;
  }
  .save {
    padding: 10px 12px;
    min-height: 54px;
    display: flex;
    align-items: center;
  }

  /* ── Widok 3D ── */
  .viewport {
    grid-area: view;
    position: relative;
    min-width: 0;
    overflow: hidden;
    background: radial-gradient(ellipse 70% 60% at 50% 58%, #1b1f27 0%, #0f1115 78%);
  }
  /* Wyśrodkowany w pionie bez transform (animacja wejścia go nadpisywała i pasek
     zjeżdżał w dół); w niskim oknie mniejsze przyciski i przewijanie zamiast ucinania. */
  .toolbar {
    position: absolute;
    left: 14px;
    top: 12px;
    bottom: 12px;
    height: fit-content;
    max-height: calc(100% - 24px);
    margin: auto 0;
    overflow-y: auto;
    scrollbar-width: none;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 3px;
    padding: 5px;
    background: rgba(22, 25, 32, 0.86);
    border: 1px solid #262b34;
    border-radius: 12px;
    backdrop-filter: blur(10px);
    box-shadow: 0 10px 30px -10px rgba(0, 0, 0, 0.6);
  }
  .toolbar button {
    width: 36px;
    height: 36px;
    flex: none;
    display: grid;
    place-items: center;
    border: none;
    border-radius: 9px;
    background: none;
    color: #a3abb8;
    cursor: pointer;
    transition:
      background-color 0.18s ease,
      color 0.18s ease,
      transform 0.12s ease;
  }
  @media (max-height: 820px) {
    .toolbar button {
      width: 32px;
      height: 32px;
    }
    .toolbar {
      gap: 1px;
      padding: 4px;
    }
  }
  .toolbar button:hover:not(:disabled) {
    background: #232833;
    color: var(--text);
  }
  .toolbar button.active {
    background: var(--accent-bg);
    color: var(--accent);
  }
  .sep {
    width: 22px;
    height: 1px;
    background: #2a2f38;
    margin: 3px 0;
  }
  .empty {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    color: var(--muted);
    pointer-events: none;
    animation: rise 0.4s var(--ease-out) both;
  }
  .empty button {
    pointer-events: auto;
  }
  .warn-strip {
    position: absolute;
    top: 14px;
    left: 50%;
    transform: translateX(-50%);
    padding: 8px 14px;
    border-radius: 10px;
    background: #2a1719;
    border: 1px solid #5a2a2e;
    color: #fca5a5;
    font-size: 12.5px;
    max-width: 70%;
    animation: rise 0.3s var(--ease-out) both;
  }
  .drop {
    position: absolute;
    inset: 14px;
    border: 2px dashed var(--accent);
    border-radius: 16px;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 18px;
    font-weight: 600;
    color: var(--accent);
    background: rgba(245, 165, 36, 0.06);
    pointer-events: none;
    animation: fade 0.2s ease both;
  }
  .busy {
    position: absolute;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    padding: 12px 20px;
    border-radius: 12px;
    background: rgba(22, 25, 32, 0.92);
    border: 1px solid #262b34;
    backdrop-filter: blur(10px);
    animation: fade 0.2s ease both;
  }
  .busy-stage {
    display: flex;
    justify-content: space-between;
    gap: 16px;
    margin-top: 8px;
    font-size: 12px;
    color: #9aa3b2;
  }
  .busy-pct {
    font-variant-numeric: tabular-nums;
  }
  .busy-bar {
    width: 260px;
    height: 4px;
    margin-top: 6px;
    border-radius: 2px;
    background: #262b34;
    overflow: hidden;
  }
  .busy-bar > div {
    height: 100%;
    background: #f5a524;
    transition: width 0.15s ease-out;
  }
  .notice {
    position: absolute;
    left: 50%;
    bottom: 96px;
    transform: translateX(-50%);
    display: flex;
    gap: 10px;
    align-items: flex-start;
    padding: 8px 12px;
    border-radius: 10px;
    background: rgba(22, 25, 32, 0.94);
    border: 1px solid #3a3420;
    font-size: 12.5px;
    color: var(--warn);
    max-width: 60%;
    animation: rise 0.3s var(--ease-out) both;
  }
  .notice button {
    display: grid;
    background: none;
    border: none;
    color: var(--muted);
    cursor: pointer;
  }
  .toast {
    position: absolute;
    left: 50%;
    bottom: 150px;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 16px;
    border-radius: 12px;
    background: #1c2029;
    border: 1px solid #2e3440;
    box-shadow: 0 18px 40px -12px rgba(0, 0, 0, 0.7);
    animation: toast 0.45s var(--ease-spring) both;
    pointer-events: none;
    z-index: 5;
  }
  .toast-ok {
    width: 28px;
    height: 28px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    color: var(--ok);
    background: rgba(74, 222, 128, 0.15);
  }
  .toast-text {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .toast-text span {
    color: #a3abb8;
    font-size: 12px;
  }
  /* Prawy górny róg: na dole po prawej jest panel modyfikatorów obiektu. */
  .slice-info {
    position: absolute;
    right: 14px;
    top: 14px;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 12px;
    border-radius: 12px;
    background: rgba(22, 25, 32, 0.9);
    border: 1px solid #262b34;
    backdrop-filter: blur(10px);
    font-size: 12.5px;
    animation: rise 0.35s var(--ease-out) both;
  }
  .slice-info button {
    background: var(--accent-bg);
    color: var(--accent);
    border: 1px solid #6b4b14;
    border-radius: 8px;
    padding: 4px 10px;
    font-weight: 600;
    cursor: pointer;
  }
</style>
