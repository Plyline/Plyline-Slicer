<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Główne okno: zakładki „Przygotuj” i „Podgląd” (układ jak w OrcaSlicer). -->
<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { ask, open, save as saveDialog } from "@tauri-apps/plugin-dialog";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import Viewport from "$lib/Viewport.svelte";
  import type { ObjectChange, Tool } from "$lib/Viewport.svelte";
  import SettingsPanel from "$lib/SettingsPanel.svelte";
  import ObjectPanel from "$lib/ObjectPanel.svelte";
  import ObjectSettings from "$lib/ObjectSettings.svelte";
  import PreviewPanel from "$lib/PreviewPanel.svelte";
  import PresetDialog from "$lib/PresetDialog.svelte";
  import DevicePanel from "$lib/DevicePanel.svelte";
  import PrinterDialog from "$lib/PrinterDialog.svelte";
  import LimitsDialog from "$lib/LimitsDialog.svelte";
  import MeasureDialog from "$lib/MeasureDialog.svelte";
  import { AUTO, systemLanguageName, i18n, t, tn, setLanguage, addLanguages } from "$lib/i18n.svelte";
  import SendDialog from "$lib/SendDialog.svelte";
  import UpdateBanner from "$lib/UpdateBanner.svelte";
  import HelpDialog from "$lib/HelpDialog.svelte";
  import OrcaImportDialog from "$lib/OrcaImportDialog.svelte";
  import CalibrationDialog from "$lib/CalibrationDialog.svelte";
  import { api, at, first, formatTime, ROLE_INFO, WIZARD_KINDS } from "$lib/api";
  import type {
    Changes,
    LibraryInfo,
    PresetSummary,
    PresetType,
    PrinterView,
    ProjectSettings,
    ExtraFilament,
    ResolvedConfig,
    CalibModel,
    CalibKind,
    CalibStep,
    Role,
    SettingDef,
    SliceSummary,
  } from "$lib/api";
  import type { Bed, PlateObject } from "$lib/scene";
  import { arrange, bedRect, fitsBed, freeSpot, placement } from "$lib/scene";
  import type { ColorMode, PreviewGeometry } from "$lib/preview";
  import { buildPreview, nozzleAt } from "$lib/preview";

  const MODEL_EXT = ["stl", "obj", "3mf"];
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
  let error = $state("");
  let processTab = $state("quality");
  let dialog = $state<"printer" | "filament" | null>(null);
  let saveName = $state("");
  let saveMessage = $state("");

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
  const errors = $derived((config?.diagnostics ?? []).filter((d) => d.severity === "error"));

  // ---------- płyta ----------
  let objects = $state<PlateObject[]>([]);
  let selected = $state<number[]>([]);
  let tool = $state<Tool>("move");
  let tab = $state<"prepare" | "preview" | "device">("prepare");

  // ---------- drukarki fizyczne ----------
  let physical = $state<PrinterView[]>([]);
  let devicePrinter = $state("");
  let printerDialog = $state<{ edit: PrinterView | null } | null>(null);
  let limitsFor = $state<PrinterView | null>(null);
  let sendOpen = $state(false);
  let orcaOpen = $state(false);
  // ---------- kalibracje ----------
  let calibOpen = $state(false);
  let calib = $state<{ kind: CalibKind; title: string; key: string; steps: CalibStep[]; instructions: string } | null>(null);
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

  function plateName() {
    const base = objects.length === 1 ? objects[0].name : objects.length ? t("{name}_and_others", { name: objects[0].name }) : t("plate");
    return base.replace(/\.(stl|obj|3mf)$/i, "");
  }
  let lastDir = "";

  const selectedObject = $derived(selected.length === 1 ? objects.find((o) => o.id === selected[0]) : undefined);
  const outside = $derived(objects.filter((o) => !fitsBed(placement(o), bed)).map((o) => o.name));

  // ---------- cięcie i podgląd ----------
  let sliced = $state<SliceSummary | null>(null);
  let busy = $state("");
  let notice = $state("");
  let dragging = $state(false);
  let colorMode = $state<ColorMode>("role");
  let roles = $state<Record<Role, boolean>>(
    Object.fromEntries(Object.keys(ROLE_INFO).map((r) => [r, true])) as Record<Role, boolean>,
  );
  let showTravel = $state(false);
  let layerLo = $state(0);
  let layerHi = $state(0);
  let move = $state(-1);
  let previewGeom = $state<PreviewGeometry | null>(null);
  let viewport: Viewport | undefined = $state();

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

  onMount(async () => {
    try {
      [schema] = await Promise.all([api.schema(), loadLibrary(), loadPrinters(), loadLanguages()]);
      const saved = loadSelection();
      printer = saved.printer && byId.get(saved.printer)?.kind === "printer" ? saved.printer : (printers[0]?.id ?? "");
      if (saved.filament && byId.has(saved.filament)) filament = saved.filament;
      if (saved.process && byId.has(saved.process)) process = saved.process;
      const args = await api.startupArgs();
      if (args.device) tab = "device";
      if (args.help != null) help = args.help;
      if (args.files.length) {
        await waitForConfig();
        await addFiles(args.files);
        if (args.slice) await slice();
      }
    } catch (e) {
      error = String(e);
    }
  });

  $effect(() => {
    const p = printer;
    if (!p) return;
    api.compatible(p).then((c) => {
      if (p !== printer) return;
      compatible = c;
      if (!c.filaments.includes(filament)) filament = c.filaments[0] ?? "";
      extra = extra.map((e) => (c.filaments.includes(e.preset) ? e : { ...e, preset: c.filaments[0] ?? "" }));
      if (!c.processes.includes(process)) process = c.processes[0] ?? "";
    });
  });

  let request = 0;
  $effect(() => {
    const p = printer, fs = filaments, pr = process, sc = slotChanges;
    const ch = $state.snapshot(changes);
    if (!p) return;
    const id = ++request;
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

  // Każda zmiana ustawień albo płyty unieważnia wynik cięcia.
  const plateKey = $derived(objects.map((o) => `${o.id}:${o.x},${o.y},${o.rot},${o.scale}`).join("|"));
  $effect(() => {
    void [printer, JSON.stringify(filaments), JSON.stringify(slotChanges), process, JSON.stringify(changes), plateKey];
    sliced = null;
  });

  // Geometria podglądu.
  $effect(() => {
    const s = sliced, mode = colorMode, r = $state.snapshot(roles);
    const g = s ? buildPreview(s.layers, mode, r, filamentColors) : null;
    const old = untrack(() => previewGeom);
    previewGeom = g;
    old?.mesh.dispose();
    old?.travel.dispose();
  });

  async function addCalibration(model: CalibModel, title: string) {
    calibOpen = false;
    if (objects.length) {
      const clear = await ask(t("Remove the current objects from the plate? A calibration model is best printed alone."), {
        title: t("Calibration"),
        kind: "warning",
        okLabel: t("Remove and add"),
        cancelLabel: t("Keep them"),
      });
      if (clear) {
        api.removeObjects(objects.map((o) => o.id)).catch(() => {});
        objects = [];
      }
    }
    const added: PlateObject[] = model.objects.map((l) => ({
      id: l.id,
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
    }));
    const all = [...objects, ...added];
    const spots = arrange(all, bed);
    all.forEach((o, i) => Object.assign(o, spots[i]));
    objects = all;
    selected = added.map((o) => o.id);
    sliced = null;
    tab = "prepare";
    calib = { kind: model.kind, title, key: model.key, steps: model.steps, instructions: model.instructions };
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

  // ---------- presety: edycja ----------
  function setValue(key: string, v: unknown) {
    changes = { ...changes, [key]: v };
  }
  function resetValue(key: string) {
    const { [key]: _, ...rest } = changes;
    changes = rest;
  }
  function discard(owner: PresetType) {
    changes = Object.fromEntries(Object.entries(changes).filter(([k]) => ownerOf.get(k) !== owner));
  }
  async function save(owner: "printer" | "filament" | "process") {
    const parent = selectedFor[owner]();
    const keys = changedIn(owner);
    if (!parent || !saveName.trim() || keys.length === 0) return;
    try {
      const subset = Object.fromEntries(keys.map((k) => [k, changes[k]]));
      const id = await api.saveUserPreset(parent, saveName.trim(), subset);
      await loadLibrary();
      if (owner === "printer") printer = id;
      if (owner === "filament") filament = id;
      if (owner === "process") process = id;
      if (owner !== "printer") compatible = await api.compatible(printer);
      discard(owner);
      saveMessage = t("Saved “{name}”", { name: saveName.trim() });
      saveName = "";
    } catch (e) {
      saveMessage = t("Save error: {error}", { error: String(e) });
    }
  }
  function grouped(ids: string[]): [string, PresetSummary[]][] {
    const list = ids.map((id) => byId.get(id)).filter((p): p is PresetSummary => !!p);
    const orca = (p: PresetSummary) => p.tags.includes("source:orca") || p.tags.includes("source:prusaslicer");
    return [
      [t("Custom"), list.filter((p) => p.origin === "user" && !orca(p))],
      [t("Imported presets"), list.filter((p) => p.origin === "user" && orca(p))],
      [t("System"), list.filter((p) => p.origin === "system")],
    ].filter(([, l]) => (l as PresetSummary[]).length > 0) as [string, PresetSummary[]][];
  }

  // ---------- projekt ----------
  /** Ścieżka otwartego/zapisanego projektu 3MF. */
  let projectPath = $state("");
  /** Stan płyty i ustawień w chwili ostatniego zapisu/otwarcia (do wykrywania zmian). */
  let savedState = $state("[]");
  const projectState = $derived(
    JSON.stringify([
      objects.map((o) => [o.id, o.name, o.x, o.y, o.rot, o.scale, o.changes ?? {}, o.ranges ?? []]),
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

  onMount(() => {
    const un = getCurrentWindow().onCloseRequested(async (ev) => {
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
      const settings: ProjectSettings = {
        printer,
        filament,
        process,
        preset_names: {},
        changes: $state.snapshot(changes),
        extra_filaments: $state.snapshot(extra),
      };
      const objs = objects.map((o) => ({
        id: o.id,
        name: o.name,
        x: o.x,
        y: o.y,
        rot: o.rot,
        scale: o.scale,
        changes: $state.snapshot(o.changes) ?? {},
        ranges: $state.snapshot(o.ranges) ?? [],
        matrix: Array.from(placement(o).matrix.elements),
      }));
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
      notice = t("Supported files: STL, OBJ, 3MF");
      return;
    }
    busy = t("Loading…");
    notice = "";
    const warnings: string[] = [];
    const added: PlateObject[] = [];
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
          added.length = 0;
          selected = [];
          sliced = null;
          const missing = await applyProjectSettings(res.project);
          if (missing.length) warnings.push(t("presets from the project are missing: {list} – using the current ones", { list: missing.join(", ") }));
          for (const l of res.objects) {
            warnings.push(...l.warnings);
            added.push({
              id: l.id,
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
            });
          }
          projectPath = path;
          opened = true;
          continue;
        }
        for (const l of res.objects) {
          warnings.push(...l.warnings);
          const o: PlateObject = {
            id: l.id,
            name: l.name,
            positions: new Float32Array(l.positions),
            triangles: l.triangles,
            volume_cm3: l.volume_cm3,
            x: 0,
            y: 0,
            rot: [0, 0, 0],
            scale: [1, 1, 1],
          };
          Object.assign(o, freeSpot([...objects, ...added], o, bed));
          added.push(o);
        }
      } catch (e) {
        warnings.push(`${path.split(/[\\/]/).pop()}: ${e}`);
      }
    }
    if (added.length) {
      const all = [...objects, ...added];
      // Kilka obiektów naraz albo wyjście poza stół → rozmieść wszystkie (projekt zachowuje układ).
      if (!opened && (added.length > 1 || added.some((o) => !fitsBed(placement(o), bed)))) {
        const spots = arrange(all, bed);
        all.forEach((o, i) => Object.assign(o, spots[i]));
      }
      objects = all;
      selected = added.map((o) => o.id);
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
      filters: [{ name: t("3D models (STL, OBJ, 3MF)"), extensions: [...MODEL_EXT, ...MODEL_EXT.map((e) => e.toUpperCase())] }],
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
    extra = [...extra, { preset: filament, colour }];
  }
  function setExtra(i: number, ch: Partial<ExtraFilament>) {
    extra = extra.map((e, k) => (k === i ? { ...e, ...ch } : e));
  }
  /** Usuwa filament i+2; obiekty z nim wracają do filamentu 1, dalsze numery się przesuwają. */
  function removeExtra(i: number) {
    const gone = i + 2;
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
    objects = objects.map((o) => (o.id === id ? { ...o, ...ch } : o));
  }

  function removeSelected() {
    if (!selected.length) return;
    const ids = selected;
    objects = objects.filter((o) => !ids.includes(o.id));
    selected = [];
    api.removeObjects(ids).catch(() => {});
  }

  async function duplicateSelected() {
    const src = objects.filter((o) => selected.includes(o.id));
    const copies: PlateObject[] = [];
    for (const o of src) {
      const id = await api.duplicateObject(o.id);
      const c = { ...o, id, name: t("{name} (copy)", { name: o.name }) };
      Object.assign(c, freeSpot([...objects, ...copies], c, bed));
      copies.push(c);
    }
    if (!copies.length) return;
    let all = [...objects, ...copies];
    if (copies.some((c) => !fitsBed(placement(c), bed))) {
      const spots = arrange(all, bed);
      all = all.map((o, i) => ({ ...o, ...spots[i] }));
    }
    objects = all;
    selected = copies.map((c) => c.id);
  }

  function arrangeAll() {
    if (!objects.length) return;
    const spots = arrange(objects, bed);
    objects = objects.map((o, i) => ({ ...o, ...spots[i] }));
  }

  function centerSelected() {
    const [x0, y0, x1, y1] = bedRect(bed);
    for (const id of selected) changeObject(id, { x: (x0 + x1) / 2, y: (y0 + y1) / 2 });
  }

  function onselect(id: number | null, additive: boolean) {
    if (id === null) selected = additive ? selected : [];
    else if (additive) selected = selected.includes(id) ? selected.filter((s) => s !== id) : [...selected, id];
    else selected = [id];
  }

  // ---------- cięcie ----------
  const canSlice = $derived(objects.length > 0 && !busy && errors.length === 0 && outside.length === 0);

  async function slice() {
    if (!canSlice || !printer) return;
    busy = t("Slicing…");
    notice = "";
    try {
      const placed = objects.map((o) => ({
        id: o.id,
        name: o.name,
        matrix: Array.from(placement(o).matrix.elements),
        changes: $state.snapshot(o.changes) ?? {},
        ranges: $state.snapshot(o.ranges) ?? [],
      }));
      const s = await api.slice(printer, filaments, process || null, $state.snapshot(changes), placed, slotChanges);
      sliced = s;
      slicedPrinter = printer;
      layerLo = 0;
      layerHi = s.layers.length - 1;
      move = -1;
      tab = "preview";
      notice = s.warnings.join("; ");
    } catch (e) {
      notice = t("Slicing failed: {error}", { error: String(e) });
    } finally {
      busy = "";
    }
  }

  async function exportGcode() {
    if (!sliced) return;
    const base = plateName();
    const path = await saveDialog({
      defaultPath: `${lastDir ? lastDir + "\\" : ""}${base}.gcode`,
      filters: [{ name: "G-code", extensions: ["gcode"] }],
    });
    if (!path) return;
    try {
      await api.saveGcode(path);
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
    if (e.key === "F1") return openHelp(e);
    if (help !== null) return;
    if (dialog || printerDialog || sendOpen) return;
    const k = e.key.toLowerCase();
    // Zapis działa także w trakcie edycji pola ustawienia.
    if (e.ctrlKey && k === "s") {
      e.preventDefault();
      saveProject(e.shiftKey);
      return;
    }
    if ((e.target as HTMLElement)?.closest("input, textarea, select")) return;
    if (e.ctrlKey && e.shiftKey && k === "o") openProject();
    else if (e.ctrlKey && k === "o") pickFiles();
    else if (e.ctrlKey && k === "r") slice();
    else if (tab !== "prepare") return;
    else if (k === "delete" || k === "backspace") removeSelected();
    else if (e.ctrlKey && k === "a") selected = objects.map((o) => o.id);
    else if (e.ctrlKey && k === "d") duplicateSelected();
    else if (k === "escape") selected = [];
    else if (k === "a") arrangeAll();
    else if (k === "w") tool = "move";
    else if (k === "e") tool = "rotate";
    else if (k === "s" && !e.ctrlKey) tool = "scale";
    else if (k === "f") tool = "layflat";
    else return;
    e.preventDefault();
  }

  onMount(() => {
    let unlisten: (() => void) | undefined;
    getCurrentWebview()
      .onDragDropEvent((e) => {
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

  const TOOLS: { id: Tool; label: string; key: string; icon: string }[] = $derived([
    { id: "move", label: t("Move"), key: "W", icon: "✥" },
    { id: "rotate", label: t("Rotate"), key: "E", icon: "⟳" },
    { id: "scale", label: t("Resize"), key: "S", icon: "⤢" },
    { id: "layflat", label: t("Lay on face (click a model face)"), key: "F", icon: "▁" },
  ]);
</script>

<svelte:window onkeydown={onKey} />

<div class="app">
  <UpdateBanner />
  <header>
    <div class="brand">Plyline</div>
    <nav class="tabs">
      <button class:active={tab === "prepare"} onclick={() => (tab = "prepare")}>{t("Prepare")}</button>
      <button class:active={tab === "preview"} onclick={showPreview}>{t("Preview")}</button>
      <button class:active={tab === "device"} onclick={() => (tab = "device")}>{t("Device")}</button>
    </nav>
    <div class="spacer"></div>
    <select class="lang" value={i18n.choice} onchange={(e) => setLanguage(e.currentTarget.value)} title={t("Language")} aria-label={t("Language")}>
      <option value={AUTO}>{t("Automatic ({name})", { name: systemLanguageName() })}</option>
      {#each i18n.languages as l (l.code)}<option value={l.code}>{l.name}</option>{/each}
    </select>
    <button class="ghost" onclick={openProject} disabled={!!busy} title={t("Open 3MF project (Ctrl+Shift+O)")}>{t("Open…")}</button>
    <button class="ghost" onclick={() => saveProject(false)} disabled={!objects.length || !!busy} title={t("Save 3MF project (Ctrl+S, “save as”: Ctrl+Shift+S)")}>
      {t("Save")}{dirty ? " •" : ""}
    </button>
    <button class="ghost" onclick={pickFiles} disabled={!!busy} title="Ctrl+O">{t("Add model…")}</button>
    <button class="ghost" onclick={() => (calibOpen = true)} disabled={!!busy} title={t("Test models: temperature, flow, pressure advance, retraction")}>{t("Calibration…")}</button>
    <button class="primary" onclick={slice} disabled={!canSlice} title="Ctrl+R">{t("Slice plate")}</button>
    <button class="ghost" onclick={exportGcode} disabled={!sliced || !!busy}>{t("Export G-code…")}</button>
    <button class="ghost" onclick={() => (sendOpen = true)} disabled={!sliced || !!busy}>{t("Send to printer…")}</button>
    <button class="ghost help-btn" onclick={() => openHelp()} title={t("Help (F1)")} aria-label={t("Help")}>?</button>
  </header>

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
        <button class="link" onclick={() => (calib = null)} title={t("Close the calibration bar")} aria-label={t("Close")}>✕</button>
      </div>
      {#if calibHelp}<div class="calib-help">{calib.instructions}</div>{/if}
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
  <main style:display={tab === "device" ? "none" : null}>
    <aside>
      <section class="card">
        <div class="card-head">
          <h3>{t("Printer")}{#if changedIn("printer").length}<b class="dot">•</b>{/if}</h3>
          <span class="head-btns">
            <button class="icon" title={t("Import a printer with filaments and processes from OrcaSlicer or PrusaSlicer")} onclick={() => (orcaOpen = true)}>⇩</button>
            <button class="icon" title={t("Edit printer settings")} onclick={() => (dialog = "printer")}>✎</button>
          </span>
        </div>
        <select bind:value={printer}>
          {#each grouped(printers.map((p) => p.id)) as [group, items] (group)}
            <optgroup label={group}>{#each items as p (p.id)}<option value={p.id}>{p.name}</option>{/each}</optgroup>
          {/each}
        </select>
        <div class="sub">
          {bed.shape === "circle" ? `Ø ${bed.x}` : `${bed.x} × ${bed.y}`} × {bed.h} mm · {String(value("gcode_flavor") ?? "")} · {t("nozzle {size} mm", { size: String(value("nozzle_diameter") ?? "") })}
        </div>
      </section>

      <section class="card">
        <div class="card-head">
          <h3>{t("Filament")}{#if changedIn("filament").length}<b class="dot">•</b>{/if}</h3>
          <button class="icon" title={t("Edit filament settings")} onclick={() => (dialog = "filament")}>✎</button>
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
            <button class="icon" title={t("Remove filament {n}", { n: i + 2 })} onclick={() => removeExtra(i)}>×</button>
          </div>
        {/each}
        <div class="sub fil-sub">
          <span>{t("nozzle {temp} °C · bed {bed} °C", { temp: String(value("nozzle_temperature") ?? ""), bed: String(value("bed_temperature") ?? "") })} · {String(value("filament_type") ?? "")}</span>
          <button class="link" title={t("Multicolour printing: another filament (AMS, CFS, MMU). Choose an object's filament in the object list.")} onclick={addExtra}>{t("+ filament")}</button>
        </div>
      </section>

      <section class="card objects">
        <div class="card-head">
          <h3>{t("Objects")} <span class="count-muted">{objects.length}</span></h3>
        </div>
        {#if objects.length === 0}
          <div class="sub">{t("No objects. Add a model or drag a file onto the window.")}</div>
        {:else}
          <ul>
            {#each objects as o (o.id)}
              {@const pl = placement(o)}
              {@const ok = fitsBed(pl, bed)}
              <li class:sel={selected.includes(o.id)}>
                <button class="obj" onclick={(e) => onselect(o.id, e.shiftKey || e.ctrlKey)} title={o.name}>
                  <span class="name" class:bad={!ok}>{o.name}{#if Object.keys(o.changes ?? {}).length || o.ranges?.length}<b class="mod" title={t("The object has its own settings or height ranges")}> ⚙</b>{/if}</span>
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
                <button class="icon" title={t("Remove")} onclick={() => { selected = [o.id]; removeSelected(); }}>🗑</button>
              </li>
            {/each}
          </ul>
        {/if}
      </section>

      <section class="card process">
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
            <button class:active={processTab === pt.id} onclick={() => (processTab = pt.id)}>{pt.label}</button>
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
            onchange={setValue}
            onreset={resetValue}
            onhelp={(k) => (help = k)}
            categories={PROCESS_TABS.find((pt) => pt.id === processTab)?.categories}
          />
        </div>
      {/if}
      <footer class="save">
        {#if changedIn("process").length}
          <form onsubmit={(e) => { e.preventDefault(); save("process"); }}>
            <input type="text" placeholder={t("New process name")} bind:value={saveName} />
            <button type="submit" class="primary small" disabled={!saveName.trim()}>{t("Save")}</button>
            <button type="button" class="small" onclick={() => discard("process")}>{t("Discard")}</button>
          </form>
        {:else}
          <span class="sub">{saveMessage || t("Change a value to save your own process.")}</span>
        {/if}
      </footer>
    </aside>

    <section class="viewport">
      <Viewport
        bind:this={viewport}
        {bed}
        {objects}
        {selected}
        mode={tab === "preview" ? "preview" : "prepare"}
        {tool}
        preview={previewGeom}
        {layerLo}
        {layerHi}
        {move}
        {showTravel}
        {onselect}
        onchange={changeObject}
        modelColors={filamentColors}
      />

      {#if tab === "prepare"}
        <div class="toolbar">
          <button onclick={pickFiles} title={t("Add model (Ctrl+O)")}>＋</button>
          <button onclick={removeSelected} disabled={!selected.length} title={t("Remove (Delete)")}>🗑</button>
          <button onclick={duplicateSelected} disabled={!selected.length} title={t("Copy (Ctrl+D)")}>⧉</button>
          <button onclick={arrangeAll} disabled={!objects.length} title={t("Arrange (A)")}>▦</button>
          <span class="sep"></span>
          {#each TOOLS as tl (tl.id)}
            <button class:active={tool === tl.id} onclick={() => (tool = tl.id)} title={`${tl.label} (${tl.key})`}>{tl.icon}</button>
          {/each}
          <span class="sep"></span>
          <button onclick={() => viewport?.setView("iso")} title={t("Isometric view")}>◰</button>
          <button onclick={() => viewport?.setView("top")} title={t("Top view")}>⊤</button>
          <button onclick={() => viewport?.setView("front")} title={t("Front view")}>⊡</button>
        </div>

        {#if selectedObject}
          <ObjectPanel object={selectedObject} onchange={(ch) => changeObject(selectedObject.id, ch)} oncenter={centerSelected} />
          <ObjectSettings
            object={selectedObject}
            {schema}
            plateValue={value}
            onchange={(ch) => changeObject(selectedObject.id, ch)}
            onhelp={(k) => (help = k)}
          />
        {/if}

        {#if objects.length === 0 && !busy}
          <div class="empty">
            <p>{t("Drag an STL, OBJ or 3MF file onto the window")}</p>
            <button class="primary" onclick={pickFiles}>{t("Add model…")}</button>
          </div>
        {/if}

        {#if outside.length}
          <div class="warn-strip">{t("Outside the print area: {list}. Move, scale or click “Arrange”.", { list: outside.join(", ") })}</div>
        {/if}
      {:else if sliced && previewGeom}
        <PreviewPanel
          {sliced}
          range={previewGeom.range}
          bind:colorMode
          bind:roles
          bind:showTravel
          bind:layerLo
          bind:layerHi
          bind:move
          filamentDensity={Number(value("filament_density") ?? 0)}
          {filamentColors}
          filamentNames={filaments.map((id) => names[id] ?? id)}
          nozzle={nozzleAt(previewGeom, layerHi, move)}
        />
      {:else if !busy}
        <div class="empty">
          {#if objects.length === 0}
            <p>{t("The plate is empty.")}</p>
          {:else if outside.length}
            <p>{t("First place all objects on the bed.")}</p>
          {:else}
            <p>{t("Settings have changed.")}</p>
            <button class="primary" onclick={slice} disabled={!canSlice}>{t("Slice plate")}</button>
          {/if}
        </div>
      {/if}

      {#if dragging}<div class="drop">{t("Drop STL / OBJ / 3MF files")}</div>{/if}
      {#if busy}<div class="busy">{busy}</div>{/if}
      {#if notice}
        <div class="notice">
          <span>{notice}</span>
          <button onclick={() => (notice = "")} aria-label={t("Close")}>✕</button>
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
    presets={printers}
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
    title={calib.title}
    current={value}
    onclose={() => (measureOpen = false)}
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

{#if calibOpen}
  <CalibrationDialog onclose={() => (calibOpen = false)} oncreated={addCalibration} current={value} />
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

{#if help !== null}
  <HelpDialog {schema} target={help} onclose={() => (help = null)} />
{/if}

{#if sendOpen && sliced}
  <SendDialog
    printers={physical}
    filename={plateName()}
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
      onchange={setValue}
      onreset={resetValue}
      onhelp={(k) => (help = k)}
    />
    {#snippet footer()}
      {#if changedIn(owner).length}
        <form class="dialog-save" onsubmit={(e) => { e.preventDefault(); save(owner); }}>
          <input type="text" placeholder={t("New preset name")} bind:value={saveName} />
          <button type="submit" class="primary small" disabled={!saveName.trim()}>{t("Save as new")}</button>
          <button type="button" class="small" onclick={() => discard(owner)}>{t("Discard changes")}</button>
        </form>
      {:else}
        <span class="sub">{saveMessage || t("Changes take effect immediately; save them as a new preset to keep them.")}</span>
      {/if}
    {/snippet}
  </PresetDialog>
{/if}

<style>
  .app {
    /* Przypięte do krawędzi okna – działa też po maksymalizacji i zmianie DPI. */
    position: fixed;
    inset: 0;
    display: flex;
    flex-direction: column;
  }
  .device-area {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  header {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 12px;
    background: var(--panel);
    border-bottom: 1px solid var(--line);
  }
  .brand {
    font-weight: 700;
    color: var(--accent);
    margin-right: 10px;
  }
  .tabs {
    display: flex;
    gap: 2px;
    background: var(--bg);
    padding: 3px;
    border-radius: 8px;
  }
  .tabs button {
    padding: 5px 16px;
    border: none;
    border-radius: 6px;
    background: none;
    color: var(--muted);
    cursor: pointer;
    font-size: 13px;
  }
  .tabs button.active {
    background: var(--chip);
    color: var(--text);
  }
  .spacer {
    flex: 1;
  }
  button.primary,
  button.ghost,
  button.small {
    padding: 6px 14px;
    border-radius: 6px;
    border: 1px solid var(--line);
    background: var(--chip);
    cursor: pointer;
    font-size: 13px;
    white-space: nowrap;
  }
  button.small {
    padding: 4px 10px;
    font-size: 12.5px;
  }
  button.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: #1b1206;
    font-weight: 600;
  }
  button:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .calib-bar {
    padding: 6px 14px;
    font-size: 12.5px;
    background: #1b2433;
    border-bottom: 1px solid var(--line);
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
    color: var(--accent, #6aa9ff);
    cursor: pointer;
  }
  .calib-help {
    margin-top: 4px;
    color: var(--muted);
    max-width: 1100px;
  }
  .banner {
    padding: 6px 14px;
    font-size: 12.5px;
    color: var(--danger);
    background: #2a1a1c;
    border-bottom: 1px solid var(--line);
    max-height: 96px;
    overflow-y: auto;
  }
  main {
    flex: 1;
    display: grid;
    grid-template-columns: 400px minmax(0, 1fr);
    grid-template-rows: minmax(0, 1fr);
    min-height: 0;
  }
  aside {
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--panel);
    border-right: 1px solid var(--line);
  }
  .card {
    padding: 10px 12px;
    border-bottom: 1px solid var(--line);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .head-btns {
    display: flex;
    gap: 2px;
  }
  h3 {
    margin: 0;
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .mod {
    color: var(--accent);
    font-weight: 400;
  }
  .dot {
    color: var(--accent);
    margin-left: 4px;
  }
  .count-muted {
    font-weight: 400;
    margin-left: 4px;
  }
  .sub {
    font-size: 11.5px;
    color: var(--muted);
  }
  button.icon {
    background: none;
    border: 1px solid transparent;
    border-radius: 5px;
    color: var(--muted);
    cursor: pointer;
    padding: 1px 6px;
    font-size: 13px;
  }
  button.icon:hover {
    border-color: var(--line);
    color: var(--text);
  }
  .filament-row {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .filament-row select {
    flex: 1;
    min-width: 0;
  }
  .filament-row + .filament-row {
    margin-top: 4px;
  }
  .swatch input {
    position: absolute;
    inset: 0;
    opacity: 0;
    cursor: pointer;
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
    white-space: nowrap;
  }
  .obj-fil {
    width: 44px;
    padding: 1px 2px;
    border-left: 5px solid;
    flex: none;
  }
  .swatch {
    position: relative;
    flex: none;
    cursor: pointer;
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.18);
    width: 24px;
    height: 24px;
    border-radius: 5px;
    background: var(--model);
    color: #1b1206;
    font-size: 11px;
    font-weight: 700;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .objects ul {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: 150px;
    overflow-y: auto;
  }
  .objects li {
    display: flex;
    align-items: center;
    border-radius: 5px;
  }
  .objects li.sel {
    background: var(--accent-bg);
  }
  .obj {
    flex: 1;
    display: flex;
    justify-content: space-between;
    gap: 8px;
    min-width: 0;
    padding: 4px 6px;
    background: none;
    border: none;
    color: var(--text);
    cursor: pointer;
    text-align: left;
    font-size: 12.5px;
  }
  .obj .name {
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
    font-size: 11px;
    white-space: nowrap;
  }
  .process {
    border-bottom: none;
    padding-bottom: 0;
  }
  .unverified {
    font-size: 10.5px;
    color: var(--warn);
    border: 1px solid currentColor;
    border-radius: 999px;
    padding: 0 6px;
  }
  .ptabs {
    display: flex;
    border-bottom: 1px solid var(--line);
    margin: 4px -12px 0;
    padding: 0 6px;
  }
  .ptabs button {
    flex: 1;
    padding: 7px 0;
    background: none;
    border: none;
    border-bottom: 2px solid transparent;
    color: var(--muted);
    cursor: pointer;
    font-size: 12.5px;
  }
  .ptabs button.active {
    color: var(--text);
    border-bottom-color: var(--accent);
  }
  .process-settings {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-rows: auto 1fr;
  }
  .process-settings :global(.groups) {
    min-height: 0;
  }
  .save {
    padding: 8px 12px;
    border-top: 1px solid var(--line);
    min-height: 46px;
    display: flex;
    align-items: center;
  }
  .save form,
  .dialog-save {
    display: flex;
    gap: 6px;
    width: 100%;
  }
  .save input,
  .dialog-save input {
    flex: 1;
    min-width: 0;
  }
  .viewport {
    position: relative;
    min-width: 0;
    overflow: hidden;
  }
  .toolbar {
    position: absolute;
    top: 10px;
    left: 50%;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 4px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    box-shadow: 0 6px 24px rgba(0, 0, 0, 0.3);
  }
  .toolbar button {
    width: 34px;
    height: 32px;
    border: none;
    border-radius: 6px;
    background: none;
    color: var(--text);
    cursor: pointer;
    font-size: 16px;
  }
  .toolbar button:hover:not(:disabled) {
    background: var(--hover);
  }
  .toolbar button.active {
    background: var(--accent-bg);
    color: var(--accent);
  }
  .sep {
    width: 1px;
    height: 22px;
    background: var(--line);
    margin: 0 4px;
  }
  .empty {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    color: var(--muted);
    pointer-events: none;
  }
  .empty button {
    pointer-events: auto;
  }
  .warn-strip {
    position: absolute;
    top: 56px;
    left: 50%;
    transform: translateX(-50%);
    padding: 6px 12px;
    border-radius: 6px;
    background: #3a1f1f;
    border: 1px solid var(--danger);
    color: #ffb4b4;
    font-size: 12.5px;
    max-width: 80%;
  }
  .drop {
    position: absolute;
    inset: 12px;
    border: 2px dashed var(--accent);
    border-radius: 12px;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 18px;
    color: var(--accent);
    background: rgba(0, 0, 0, 0.35);
    pointer-events: none;
  }
  .busy {
    position: absolute;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    padding: 10px 18px;
    border-radius: 8px;
    background: var(--panel);
    border: 1px solid var(--line);
  }
  .notice {
    position: absolute;
    left: 50%;
    bottom: 100px;
    transform: translateX(-50%);
    display: flex;
    gap: 10px;
    align-items: flex-start;
    padding: 6px 10px;
    border-radius: 6px;
    background: var(--panel);
    border: 1px solid var(--line);
    font-size: 12.5px;
    color: var(--warn);
    max-width: 60%;
  }
  .notice button {
    background: none;
    border: none;
    color: var(--muted);
    cursor: pointer;
  }
  .slice-info {
    position: absolute;
    right: 12px;
    bottom: 12px;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px 10px;
    border-radius: 8px;
    background: var(--panel);
    border: 1px solid var(--line);
    font-size: 12.5px;
  }
  .slice-info button {
    background: var(--chip);
    border: 1px solid var(--line);
    border-radius: 5px;
    padding: 3px 8px;
    cursor: pointer;
  }
  .lang {
    width: auto;
    max-width: 120px;
  }
  .help-btn {
    width: 30px;
    padding: 0;
    font-weight: 700;
  }
</style>
