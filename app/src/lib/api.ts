// SPDX-License-Identifier: AGPL-3.0-or-later
// Typowane wywołania komend backendu (app/src-tauri/src/lib.rs).
import { t } from "./i18n.svelte";
import { invoke } from "@tauri-apps/api/core";
import type { LayerAction } from "./layerActions";

export type PresetType = "printer_model" | "printer" | "filament" | "process";
export type Origin = "system" | "user";

export interface PresetSummary {
  id: string;
  name: string;
  kind: PresetType;
  origin: Origin;
  inherits: string | null;
  tags: string[];
  verified: boolean;
}

/** Preset użytkownika w menedżerze presetów. */
export interface UserPresetInfo {
  id: string;
  name: string;
  kind: PresetType;
  inherits: string | null;
  /** Najbliższy preset systemowy w łańcuchu dziedziczenia. */
  base: string | null;
  base_name: string | null;
  /** Czas modyfikacji pliku (sekundy od 1970). */
  modified: number | null;
  path: string | null;
  /** Zgodne drukarki (dla drukarki – ona sama). */
  printers: string[];
  settings: number;
  tags: string[];
}

export interface PresetImportResult {
  imported: string[];
  skipped: string[];
}

/** Kopia presetów w Git: zapamiętany folder. */
export interface GitBackupInfo {
  dir: string | null;
  has_remote: boolean;
}

export interface GitBackupResult {
  committed: boolean;
  presets: number;
  has_remote: boolean;
  dir: string;
}

/** Skrypty przetwarzania końcowego ostatnio pociętej płyty. */
export interface PostProcessCheck {
  script: string;
  approved: boolean;
}

/** Stan kreatora pierwszego uruchomienia. */
export interface SetupInfo {
  done: boolean;
  /** Drukarki wybrane w kreatorze („Moje drukarki”). */
  printers: string[];
  user_presets: number;
}

/** Katalog drukarek systemowych: producent → model → dysze (preset drukarki na średnicę). */
export interface CatalogNozzle {
  nozzle: number;
  /** Preset drukarki. */
  printer: string;
  name: string;
}

export interface CatalogModel {
  /** Preset `printer_model` (albo drukarki bez modelu). */
  id: string;
  model: string;
  /** Model ma obrazek (`metadata.cover`) – bajty z `printerCover`. */
  cover: boolean;
  nozzles: CatalogNozzle[];
  /** Pakiet producenta do pobrania (model z katalogu wydania, pakiet niezainstalowany). */
  download?: string;
}

export interface CatalogVendor {
  /** Producent; `null` – drukarki bez producenta („Inne”, zawsze na końcu). */
  name: string | null;
  models: CatalogModel[];
}

/** Katalog z wersją biblioteki systemowej (klucz pamięci obrazków modeli). */
export interface PrinterCatalog {
  rev: number;
  vendors: CatalogVendor[];
}

export interface Diagnostic {
  severity: "warning" | "error";
  preset?: string;
  key?: string;
  message: string;
}

export interface LibraryInfo {
  presets: PresetSummary[];
  diagnostics: Diagnostic[];
  user_dir: string;
  /** Wersja biblioteki presetów (rośnie po każdej zmianie) – część klucza wyników cięcia. */
  rev: number;
}

export type Kind = "bool" | "int" | "float" | "string" | "gcode" | "enum";
export type Level = "simple" | "advanced" | "expert";

export interface SettingDef {
  key: string;
  owner: PresetType;
  type: Kind;
  unit?: string;
  min?: number;
  max?: number;
  default: unknown;
  values?: string[];
  category: string;
  level: Level;
  per_extruder: boolean;
  filament_overridable: boolean;
  label: { en: string; pl: string };
  description?: string;
}

export type Layer =
  | { kind: "default" }
  | { kind: "printer" }
  | { kind: "filament"; index: number }
  | { kind: "filament_override"; index: number }
  | { kind: "process" }
  | { kind: "user"; index: number };

export interface Resolved {
  value: unknown;
  source: { layer: Layer; preset?: string };
  formula?: string;
}

export type Entry =
  | { scope: "global"; values: Resolved }
  | { scope: "per_extruder"; values: Resolved[] };

export interface ResolvedConfig {
  extruders: number;
  entries: Record<string, Entry>;
  diagnostics: Diagnostic[];
}

export type Changes = Record<string, unknown>;

export interface LoadedObject {
  id: number;
  name: string;
  positions: number[];
  size: [number, number, number];
  triangles: number;
  volume_cm3: number;
  warnings: string[];
  /** Położenie i ustawienia zapisane w projekcie (tylko przy otwieraniu projektu). */
  state: ObjectState | null;
  /** Malowanie szwu i podpór z pliku 3MF. */
  paint?: PaintSets;
  /** Profil wysokości warstw z 3MF PrusaSlicera / Orca (projekt tej aplikacji ma go w `state`). */
  layer_profile?: number[];
}

/**
 * Malowanie obiektu: numery pomalowanych w całości trójkątów siatki oraz trójkąty podzielone
 * pędzlem – numer i drzewo podziału w tekście `TriangleSelector` (jak w 3MF PrusaSlicera).
 */
export interface PaintSets {
  seam?: number[];
  seam_block?: number[];
  enforce?: number[];
  block?: number[];
  seam_split?: [number, string][];
  support_split?: [number, string][];
  /** Kolory: (numer trójkąta, drzewo ze stanami = numer filamentu). */
  color?: [number, string][];
}

export interface RangeSettings {
  from_z: number;
  to_z: number;
  changes: Changes;
}

export interface ObjectState extends ObjectPlacement {
  plyline_one?: boolean;
  changes?: Changes;
  ranges?: RangeSettings[];
  /** Ręczny profil wysokości warstw `[z0, h0, z1, h1, …]` (z od dołu obiektu). */
  layer_profile?: number[];
  /** Płyta obiektu (od 0); `x`, `y` są względem stołu tej płyty. */
  plate?: number;
}

/** Płyta projektu w pliku (kolejność = numer płyty). */
export interface ProjectPlate {
  name?: string;
  locked?: boolean;
  /** Położenie płyty w widoku (przesunięcie w `<build>` 3MF); tylko przy zapisie. */
  origin?: [number, number];
}

export interface ObjectPlacement {
  x: number;
  y: number;
  rot: [number, number, number];
  scale: [number, number, number];
}

export interface ProjectSettings {
  printer: string;
  filament: string;
  process: string;
  preset_names: Record<string, string>;
  changes: Changes;
  /** Filamenty 2., 3.… */
  extra_filaments?: ExtraFilament[];
  /** Płyty projektu (brak = jedna płyta). */
  plates?: ProjectPlate[];
  /** Akcje z suwaka warstw każdej płyty (indeks = numer płyty). */
  layer_actions?: LayerAction[][];
}

export interface ExtraFilament {
  preset: string;
  colour: string;
}

export interface LoadedModel {
  objects: LoadedObject[];
  /** Ustawienia, gdy plik to projekt zapisany tym programem. */
  project: ProjectSettings | null;
  /** Płyty obcego projektu 3MF (Orca / Bambu Studio); płyta i położenie obiektu są w `state`. */
  plates?: ProjectPlate[];
  /** Akcje z suwaka warstw obcego 3MF (PrusaSlicer / Orca), indeks = płyta pliku. */
  layer_actions?: LayerAction[][];
}

export type CalibKind =
  | "plyline_one"
  | "temperature"
  | "flow"
  | "pressure_advance"
  | "retraction"
  | "dimensions"
  | "horizontal_holes"
  | "elephant_foot"
  | "wall_flow";

/** Kreatory z pomiarem suwmiarką (wartość liczona z pomiarów). */
export const WIZARD_KINDS: CalibKind[] = ["plyline_one", "dimensions", "horizontal_holes", "elephant_foot", "wall_flow"];

export interface CalibStep {
  value: number;
  /** Gdzie szukać tej wartości na wydruku. */
  place: string;
}

export interface CalibModel {
  kind: CalibKind;
  objects: LoadedObject[];
  /** Kalibrowane ustawienie. */
  key: string;
  steps: CalibStep[];
  instructions: string;
}

export interface ProjectObjectSave extends ObjectState {
  id: number;
  name: string;
  matrix: number[];
  paint?: PaintSets;
}

export type Role =
  | "skirt"
  | "brim"
  | "outer_wall"
  | "inner_wall"
  | "gap_fill"
  | "sparse_infill"
  | "solid_infill"
  | "top_solid_infill"
  | "bridge_infill"
  | "internal_bridge_infill"
  | "support"
  | "support_interface" | "ironing" | "wipe_tower"
  /** Płukanie przy zmianie filamentu w wypełnienie / podpory / obiekt ofiarny – tylko legenda
   *  i filtr podglądu: ścieżki zachowują swój typ linii, płukanie oznacza `PreviewPath.purge`. */
  | "purge";

export interface PreviewPath {
  role: Role;
  width: number;
  speed: number;
  points: number[];
  /** Punkty pośrednie przejazdu do tej ścieżki (x,y…), gdy omija ścianę. */
  via?: number[];
  /** Filament (od 0). */
  extruder: number;
  /** Zadana temperatura dyszy [°C] podczas drukowania ścieżki. */
  temp: number;
  /** Prędkość typu linii z ustawień [mm/s] (przed ograniczeniami). */
  nominal: number;
  /** Co ograniczyło prędkość: 0 nic, 1 pierwsza warstwa, 2 czas warstwy, 3 przepływ, 4 nawis, 5 mały obwód, 6 omijanie rezonansu (`slowdown.ts`). */
  reason: number;
  /** Płukanie przy zmianie filamentu poza wieżą (wypełnienie, podpory, obiekt ofiarny). */
  purge?: boolean;
  /** Prędkość każdego odcinka [mm/s] po wygładzaniu przepływu (brak = `speed` na całej ścieżce). */
  seg_speeds?: number[];
}

export interface PreviewLayer {
  z: number;
  height: number;
  time_s: number;
  /** Mnożnik prędkości przez minimalny czas warstwy (1 = bez spowolnienia). */
  slow_factor: number;
  /** Czas warstwy bez spowolnienia chłodzeniem [s]. */
  time_unslowed_s: number;
  /** Najmocniejszy wentylator warstwy [%] (z wentylatorem nawisów na mostach). */
  fan: number;
  /** Najmocniejszy dodatkowy (boczny) wentylator warstwy [%]; brak, gdy drukarka go nie ma. */
  aux_fan?: number;
  paths: PreviewPath[];
  /** Miejsca retrakcji x,y… [mm]. */
  retracts?: number[];
  /** Druk po obiekcie: nazwa obiektu, którego jest warstwa. */
  object?: string;
}

/** Kontrola druku po obiekcie (widok płyty): kolejność druku, kolizje, ostrzeżenia. */
export interface SequentialCheck {
  order: string[];
  errors: string[];
  warnings: string[];
}

export interface RoleStat {
  role: Role;
  time_s: number;
  filament_mm: number;
}

export interface PrintStats {
  time_s: number;
  filament_mm: number;
  filament_cm3: number;
  filament_g: number;
  cost: number;
  layers: number;
  layer_times: number[];
  roles: RoleStat[];
  travel_s: number;
  /** Zużycie każdego filamentu (puste przy jednym). */
  extruders: { filament_mm: number; filament_g: number; cost: number }[];
  tool_changes: number;
  /** Płukanie przy zmianach filamentu [mm filamentu / g]: na wieży, w obiektach (wypełnienie,
   *  podpory, obiekty ofiarne) i w drukarce (Bambu: `flush_length` w G-code zmiany). */
  purge?: { tower_mm: number; tower_g: number; objects_mm: number; objects_g: number; nozzle_mm: number; nozzle_g: number };
  /** Zużycie w podziale na kolory przy zmianach koloru z suwaka warstw (kolejno dla każdego filamentu). */
  colors?: { extruder: number; color: string; from_layer: number; filament_mm: number; filament_g: number }[];
}

export interface SliceSummary {
  stats: PrintStats;
  warnings: string[];
  layers: PreviewLayer[];
  /** Nazwa pliku z szablonu `filename_format` (null = szablon domyślny). */
  file_name?: string | null;
}

export interface PlacedObject {
  id: number;
  plyline_one?: boolean;
  name: string;
  matrix: number[];
  changes?: Changes;
  ranges?: RangeSettings[];
  paint?: PaintSets;
  layer_profile?: number[];
}

export const ROLE_INFO: Record<Role, { label: string; color: string }> = {
  outer_wall: { get label() { return t("Outer wall"); }, color: "#f0a04b" },
  inner_wall: { get label() { return t("Inner wall"); }, color: "#e6dc5a" },
  gap_fill: { get label() { return t("Gap fill"); }, color: "#ffffff" },
  sparse_infill: { get label() { return t("Sparse infill"); }, color: "#c85050" },
  solid_infill: { get label() { return t("Solid infill"); }, color: "#a05adc" },
  top_solid_infill: { get label() { return t("Top surface"); }, color: "#f050a0" },
  bridge_infill: { get label() { return t("Bridge"); }, color: "#50a0f0" },
  internal_bridge_infill: { get label() { return t("Internal bridge"); }, color: "#7a8ce6" },
  support: { get label() { return t("Support"); }, color: "#4fc3c8" },
  support_interface: { get label() { return t("Support interface"); }, color: "#2878aa" },
  ironing: { get label() { return t("Ironing"); }, color: "#ff9a9a" },
  skirt: { get label() { return t("Skirt"); }, color: "#5ac878" },
  brim: { get label() { return t("Brim"); }, color: "#3ca064" },
  wipe_tower: { get label() { return t("Wipe tower"); }, color: "#9aa4b0" },
  purge: { get label() { return t("Purge into objects"); }, color: "#e0e070" },
};

export function formatTime(s: number): string {
  const r = Math.round(s);
  const h = Math.floor(r / 3600);
  const m = Math.floor((r % 3600) / 60);
  const sec = r % 60;
  return h ? `${h} h ${m} min` : m ? `${m} min ${sec} s` : `${sec} s`;
}

/** Program, z którego pochodzi preset do importu. */
export type ImportApp = "orca" | "prusa" | "cura";

export interface OrcaPrinter {
  app: ImportApp;
  name: string;
  vendor: string;
  user: boolean;
  nozzle: string;
}

export interface OrcaUserPreset {
  app: ImportApp;
  /** "machine" – drukarka z definicji Cury (`.def.json`). */
  kind: "filament" | "process" | "machine";
  name: string;
  source: string;
  inherits: string | null;
}

export interface OrcaScan {
  system_dirs: string[];
  user_dir: string | null;
  prusa_data: string | null;
  vendors: [string, string][];
  printers: OrcaPrinter[];
  user_presets: OrcaUserPreset[];
  selected_filaments: number;
  errors: string[];
}

export interface OrcaImported {
  printers: string[];
  report: {
    printers: number;
    filaments: number;
    processes: number;
    errors: string[];
    warnings: string[];
    unmapped: Record<string, number>;
    /** Połączenia z własnych drukarek Orca / PrusaSlicera (bez kluczy i haseł). */
    connections?: ConnectionHint[];
  };
}

/** Propozycja połączenia z drukarką z importu (`host_type`, `print_host`). */
export interface ConnectionHint {
  name: string;
  /** Zaimportowany preset drukarki. */
  preset: string;
  kind: PrinterKind;
  host: string;
  user?: string;
  /** W Orca był zapisany klucz API / hasło – trzeba go wpisać ponownie. */
  had_secret: boolean;
}

/** Limity ruchu odczytane z drukarki: pary klucz ustawienia → wartość. */
export interface MachineLimits {
  values: [string, unknown][];
  notes: string[];
}

export const api = {
  analyticsConsent: (enabled?: boolean, diagnostics?: boolean) =>
    invoke<[boolean | null, boolean | null]>("analytics_consent", { enabled: enabled ?? null, diagnostics: diagnostics ?? null }),
  uiDiagnostic: (kind: "script" | "rejection" | "webgl" | "stall") => invoke<void>("ui_diagnostic", { kind }),
  waitForStartup: () => invoke<void>("wait_for_startup"),
  /** Dodatkowe języki z folderu `lang` (dane aplikacji i obok programu). */
  listLanguages: () =>
    invoke<{ dir: string; files: { path: string; content: Record<string, string> }[]; errors: string[] }>("list_languages"),
  schema: () => invoke<SettingDef[]>("get_schema"),
  presets: () => invoke<LibraryInfo>("list_presets"),
  compatible: (printer: string) =>
    invoke<{ filaments: string[]; processes: string[] }>("compatible_presets", { printer }),
  resolve: (printer: string, filaments: string[], process: string | null, changes: Changes, slotChanges: Changes[] = []) =>
    invoke<ResolvedConfig>("resolve_config", { printer, filaments, process, changes, slotChanges }),
  saveUserPreset: (parent: string, name: string, changes: Changes) =>
    invoke<string>("save_user_preset", { parent, name, changes }),
  updateUserPreset: (id: string, changes: Changes) =>
    invoke<void>("update_user_preset", { id, changes }),
  saveCalibration: (filament: string, process: string, changes: Record<string, number>) =>
    invoke<{ filament?: string; process?: string }>("save_calibration", { filament, process, changes }),
  startupArgs: () => invoke<{ files: string[]; slice: boolean; device: boolean; help: string | null }>("startup_args"),
  loadModel: (path: string) => invoke<LoadedModel>("load_model", { path }),
  saveProject: (path: string, settings: ProjectSettings, objects: ProjectObjectSave[]) =>
    invoke<void>("save_project", { path, settings, objects }),
  duplicateObject: (id: number) => invoke<number>("duplicate_object", { id }),
  createCalibration: (request: { kind: CalibKind; start: number; end: number; step: number }) =>
    invoke<CalibModel>("create_calibration", { request }),
  removeObjects: (ids: number[]) => invoke<void>("remove_objects", { ids }),
  /** Tnie płytę `plate`; wynik zostaje w backendzie pod płytą i kluczem jej stanu `key`. */
  slice: (
    plate: number,
    key: string,
    printer: string,
    filaments: string[],
    process: string | null,
    changes: Changes,
    objects: PlacedObject[],
    slotChanges: Changes[] = [],
    actions: LayerAction[] = [],
  ) =>
    invoke<SliceSummary>("slice_model", { plate, key, printer, filaments, process, changes, objects, slotChanges, actions }),
  /** Kontrola kolizji przy druku po obiekcie (null – druk warstwami albo jeden obiekt). */
  sequentialCheck: (
    printer: string,
    filaments: string[],
    process: string | null,
    changes: Changes,
    objects: PlacedObject[],
    slotChanges: Changes[] = [],
  ) => invoke<SequentialCheck | null>("sequential_check", { printer, filaments, process, changes, objects, slotChanges }),
  /** Automatyczny profil wysokości warstw obiektu (edytor zmiennej wysokości warstw). */
  adaptiveLayerProfile: (
    id: number,
    matrix: number[],
    p: { layerHeight: number; firstLayerHeight: number; minHeight: number; maxHeight: number; quality: number },
  ) => invoke<number[]>("adaptive_layer_profile", { id, matrix, ...p }),
  /** Zapisuje G-code płyty `plate` w stanie `key` (błąd, gdy płyta zmieniła się od cięcia). */
  saveGcode: (plate: number, key: string, path: string) => invoke<void>("save_gcode", { plate, key, path }),
  /** Czy backend ma aktualny wynik płyty dla stanu `key`. */
  plateSliced: (plate: number, key: string) => invoke<boolean>("plate_sliced", { plate, key }),
  clearPlateGcode: () => invoke<void>("clear_plate_gcode"),
  /** Które z plików już istnieją. */
  existingFiles: (paths: string[]) => invoke<string[]>("existing_files", { paths }),
  /** Rozszerzenia zapisu dla pociętej płyty, zalecane pierwsze (`gcode.3mf`, `bgcode`, `gcode`). */
  exportFormats: (plate: number, key: string) => invoke<string[]>("export_formats", { plate, key }),
  /** Rozszerzenia zapisu z ustawień drukarki (eksport wszystkich płyt przed cięciem). */
  configExportFormats: (flavor: string, binaryGcode: boolean) => invoke<string[]>("config_export_formats", { flavor, binaryGcode }),
  postProcessCheck: (plate: number, key: string) => invoke<PostProcessCheck | null>("post_process_check", { plate, key }),
  approvePostProcess: (script: string) => invoke<void>("approve_post_process", { script }),
  /** Zatwierdza skrypt zmieniony w edytorze tylko, gdy poprzedni był pusty albo zatwierdzony. */
  approvePostProcessEdit: (previous: string, script: string) =>
    invoke<boolean>("approve_post_process_edit", { previous, script }),
  // ---------- menedżer presetów i kreator ----------
  /** Presety użytkownika; zgodność filamentów/procesów liczona z drukarkami `printers` („Moje drukarki”). */
  userPresets: (printers: string[]) => invoke<UserPresetInfo[]>("user_presets", { printers }),
  renamePreset: (id: string, name: string) => invoke<void>("rename_preset", { id, name }),
  duplicatePreset: (id: string, name: string | null = null) => invoke<string>("duplicate_preset", { id, name }),
  deletePresets: (ids: string[]) => invoke<void>("delete_presets", { ids }),
  exportPresets: (ids: string[], path: string) => invoke<void>("export_presets", { ids, path }),
  importPresets: (paths: string[]) => invoke<PresetImportResult>("import_presets_file", { paths }),
  revealPresetsFolder: () => invoke<void>("reveal_presets_folder"),
  gitBackupInfo: () => invoke<GitBackupInfo>("git_backup_info"),
  gitBackup: (dir: string) => invoke<GitBackupResult>("git_backup", { dir }),
  gitPush: (dir: string) => invoke<void>("git_push", { dir }),
  gitRestore: (dir: string) => invoke<PresetImportResult>("git_restore", { dir }),
  setupState: () => invoke<SetupInfo>("setup_state"),
  /** `vendors` – zakończenie kreatora: włącza dokładnie producentów wybranych drukarek i presetów
   *  `inUse` (wybór, który kreator ustawi). */
  finishSetup: (printers: string[], vendors = false, inUse: string[] = []) =>
    invoke<void>("finish_setup", { printers, vendors, inUse }),
  /** Zgodne filamenty i procesy drukarki z kreatora (także wyłączonego producenta, bez zapisywania). */
  setupPreview: (printer: string) => invoke<SetupPreview>("setup_preview", { printer }),
  vendorPackages: (inUse: string[]) => invoke<VendorPackages>("vendor_packages", { inUse }),
  /** `null` – wszyscy producenci. */
  setEnabledVendors: (vendors: string[] | null, inUse: string[]) =>
    invoke<VendorPackages>("set_enabled_vendors", { vendors, inUse }),
  /** Włącza producentów drukarek (gdy jest wybór producentów); `true` – biblioteka wczytana od nowa. */
  enablePrinterVendors: (printers: string[]) => invoke<boolean>("enable_printer_vendors", { printers }),
  printerCatalog: () => invoke<PrinterCatalog>("printer_catalog"),
  /** Pakiety producentów z indeksu wydania ze stanem; `catalog` – także katalog drukarek
   *  (zainstalowane + do pobrania). Błąd sieci w `error`. */
  onlineVendors: (refresh: boolean, catalog = false) => invoke<OnlineVendors>("online_vendors", { refresh, catalog }),
  /** Pobiera, sprawdza i instaluje niezainstalowane pakiety (dokładnie te wpisy); postęp w zdarzeniu
   *  `vendor-download`. `enable` – dopisuje je do wyboru producentów. */
  installVendorPackages: (packages: PresetUpdateRef[], enable: boolean) =>
    invoke<VendorInstallResult>("install_vendor_packages", { packages, enable }),
  /** Pakiety producentów, których brakuje (wybrane albo potrzebne presetom). */
  missingVendorPackages: (inUse: string[]) => invoke<MissingVendorPackage[]>("missing_vendor_packages", { inUse }),
  /** Obrazek modelu drukarki (bajty PNG/JPEG/WebP). */
  printerCover: (model: string) => invoke<ArrayBuffer>("printer_cover", { model }),
  // ---------- import z innych slicerów ----------
  orcaScan: (dir: string | null, files: string[]) => invoke<OrcaScan>("orca_scan", { dir, files }),
  orcaImport: (
    dir: string | null,
    files: string[],
    printers: string[],
    includeLibrary: boolean,
    userPresets: { kind: string; name: string; app: ImportApp }[],
  ) => invoke<OrcaImported>("orca_import", { dir, files, printers, includeLibrary, userPresets }),
  // ---------- drukarki fizyczne ----------
  listPrinters: () => invoke<PrinterView[]>("list_printers"),
  savePrinter: (entry: PrinterEntry, secret: string | null) =>
    invoke<PrinterEntry>("save_printer", { entry, secret }),
  removePrinter: (id: string) => invoke<void>("remove_printer", { id }),
  testPrinter: (entry: PrinterEntry, secret: string | null) => invoke<PrinterInfo>("test_printer", { entry, secret }),
  printerStatus: (id: string) => invoke<PrinterStatus>("printer_status", { id }),
  printerLimits: (id: string) => invoke<MachineLimits>("printer_limits", { id }),
  checkUpdate: (channel: UpdateChannel) => invoke<UpdateInfo | null>("check_update", { channel }),
  downloadUpdate: (id: string, channel: UpdateChannel) => invoke<void>("download_update", { id, channel }),
  installUpdate: (id: string, project: UpdateProject | null) => invoke<void>("install_update", { id, project }),
  updateSession: () => invoke<(UpdateProject["meta"] & {
    file?: string; settings: ProjectSettings; rollback: boolean; error?: string;
  }) | null>("update_session"),
  finishUpdate: () => invoke<void>("finish_update"),
  presetUpdatesInfo: () => invoke<PresetUpdatesInfo>("preset_updates_info"),
  presetUpdatesSettings: (auto: boolean, url: string | null, allowUnsigned: boolean) =>
    invoke<PresetUpdatesInfo>("preset_updates_settings", { auto, url, allowUnsigned }),
  checkPresetUpdates: (manual: boolean) => invoke<PresetUpdateCheck>("check_preset_updates", { manual }),
  /** Pobiera i sprawdza wskazane pakiety, zwraca różnice presetów (nic nie instaluje). */
  previewPresetUpdates: (updates: PresetUpdateRef[]) =>
    invoke<PresetUpdatePreview[]>("preview_preset_updates", { updates }),
  /** Instaluje dokładnie te pakiety (id, wersja, SHA-256), które użytkownik zatwierdził. */
  installPresetUpdates: (updates: PresetUpdateRef[], selection: PresetSelection) =>
    invoke<PresetUpdateInstall>("install_preset_updates", { updates, selection }),
  resetVendorPresets: (vendor: string, selection: PresetSelection) =>
    invoke<ConfigSnapshot>("reset_vendor_presets", { vendor, selection }),
  listSnapshots: () => invoke<ConfigSnapshot[]>("list_snapshots"),
  takeSnapshot: (selection: PresetSelection) => invoke<ConfigSnapshot>("take_snapshot", { selection }),
  restoreSnapshot: (id: string, selection: PresetSelection) =>
    invoke<{ restored: ConfigSnapshot; backup: ConfigSnapshot; kept: string[] }>("restore_snapshot", { id, selection }),
  /** Wysyła G-code płyty `plate` (stan `key`). */
  sendToPrinter: (
    plate: number,
    key: string,
    id: string,
    filename: string,
    start: boolean,
    estimatedS: number | null,
    filamentMm: number | null,
  ) => invoke<void>("send_to_printer", { plate, key, id, filename, start, estimatedS, filamentMm }),
  farmState: () => invoke<FarmView>("farm_state"),
  farmEnqueue: (job: {
    plate: number;
    key: string;
    name: string;
    preset: string | null;
    target: string | null;
    copies: number;
    estimatedS: number | null;
    filamentMm: number | null;
  }) => invoke<void>("farm_enqueue", job),
  farmJob: (id: number, action: "remove" | "up" | "down" | "retry") => invoke<void>("farm_job", { id, action }),
  farmSettings: (s: { auto?: boolean; notify?: boolean }) => invoke<void>("farm_settings", s),
  farmBedCleared: (printer: string) => invoke<void>("farm_bed_cleared", { printer }),
  farmHistory: () => invoke<HistoryEntry[]>("farm_history"),
  farmClearHistory: () => invoke<void>("farm_clear_history"),
  printerCommand: (id: string, command: PrinterCommand) => invoke<void>("printer_command", { id, command }),
  printerGcode: (id: string, script: string) => invoke<void>("printer_gcode", { id, script }),
  printerConsole: (id: string, since: number) => invoke<ConsoleLine[]>("printer_console", { id, since }),
  printerFiles: (id: string) => invoke<PrinterFile[]>("printer_files", { id }),
  printerStartFile: (id: string, path: string) => invoke<void>("printer_start_file", { id, path }),
  printerDeleteFile: (id: string, path: string) => invoke<void>("printer_delete_file", { id, path }),
  printerMacros: (id: string) => invoke<string[]>("printer_macros", { id }),
  printerHistory: (id: string) => invoke<HistoryJob[]>("printer_history", { id }),
  printerFilaments: (id: string) => invoke<FilamentSlot[]>("printer_filaments", { id }),
  printerWebcams: (id: string) => invoke<Webcam[]>("printer_webcams", { id }),
  discoverPrinters: () => invoke<FoundPrinter[]>("discover_printers"),
};

export type PrinterKind = "moonraker" | "octoprint" | "prusalink" | "bambu" | "creality" | "marlin" | "duet" | "repetier";

export const PRINTER_KINDS: Record<PrinterKind, { label: string; hint: string }> = {
  moonraker: {
    label: "Klipper (Moonraker)",
    get hint() { return t("Mainsail/Fluidd, Voron, Sovol, Creality K1/K2 with Moonraker. The address usually includes port 7125, e.g. 192.168.1.50:7125. API key only if Moonraker requires one."); },
  },
  octoprint: {
    label: "OctoPrint",
    get hint() { return t("API key: OctoPrint → Settings → Application Keys or API."); },
  },
  prusalink: {
    label: "PrusaLink",
    get hint() { return t("MK4/MK4S, MK3.9, MINI+, XL, CORE One. User and password from the printer screen (Settings → Network → PrusaLink), usually user “maker”."); },
  },
  bambu: {
    label: "Bambu Lab (LAN)",
    get hint() { return t("X1, P1, A1, H2D on the local network. Serial number and access code from the printer screen (Settings → WLAN / Device). Newer firmware requires LAN mode with developer mode enabled."); },
  },
  creality: {
    get label() { return t("Creality (stock firmware)"); },
    get hint() { return t("K1, K1C, K1 Max, K2 Plus, Ender-3 V3, Hi without root – like Creality Print on the local network (WebSocket 9999). Rooted printer with Moonraker: choose “Klipper (Moonraker)”."); },
  },
  marlin: {
    get label() { return t("Marlin over USB"); },
    get hint() { return t("Printer connected with a USB cable (Ender, Prusa MK3, Anycubic…). The address is the port, e.g. COM3, followed by a colon and baud rate if other than 115200 (COM3:250000). G-code is streamed live – the program must stay open until the print finishes."); },
  },
  duet: {
    label: "Duet (RepRapFirmware)",
    get hint() { return t("Duet 2/3 with RepRapFirmware 3, standalone or with a Raspberry Pi (SBC) – detected automatically. The address is the one of Duet Web Control. Password only if set with M551."); },
  },
  repetier: {
    label: "Repetier-Server",
    get hint() { return t("Address with port 3344, e.g. 192.168.1.50:3344. API key: Repetier-Server → Global Settings → Connectivity. One server can run several printers – enter the printer slug (from the printer URL) or leave it empty for the first one."); },
  },
};

export interface PrinterEntry {
  id: string;
  name: string;
  kind: PrinterKind;
  host: string;
  user: string | null;
  preset: string | null;
  camera_url: string | null;
}

export interface Capabilities {
  console: boolean;
  console_log: boolean;
  motion: boolean;
  files: boolean;
  macros: boolean;
  history: boolean;
  camera: boolean;
  emergency_stop: boolean;
  filaments: boolean;
}

export interface FilamentSlot {
  /** „AMS 1”, „CFS 1”, „zewnętrzna”, „Spoolman”. */
  unit: string;
  slot: number;
  material: string | null;
  color: string | null;
  name: string | null;
  remaining: number | null;
  remaining_g: number | null;
  active: boolean;
}

const MATERIALS = ["PLA", "PETG", "PET", "ABS", "ASA", "TPU", "PC", "PA", "PVA", "HIPS", "PP", "PE", "BVOH", "PPS"];

/**
 * Preset filamentu pasujący do szpuli: wymagany ten sam materiał (bez odmian z włóknem,
 * gdy szpula ich nie ma), punkty za słowa z nazwy (producent, „Basic”, „Matte”, „Hyper”…).
 */
export function matchFilament(slot: FilamentSlot, presets: { id: string; name: string }[]): string | null {
  const material = slot.material?.trim().toUpperCase();
  if (!material) return null;
  const words = (s: string) => s.toUpperCase().split(/[^A-Z0-9+]+/).filter(Boolean);
  const base = words(material)[0] ?? material;
  const fibre = /CF|GF/.test(material);
  const nameWords = new Set(words(slot.name ?? "").filter((w) => !MATERIALS.includes(w)));
  let best: { id: string; score: number } | null = null;
  for (const p of presets) {
    const w = words(p.name);
    if (!w.includes(base)) continue;
    // PLA nie powinien trafić w PLA-CF, a PET w PETG.
    if (!fibre && w.some((x) => x === "CF" || x === "GF")) continue;
    let score = 10;
    if (fibre && w.some((x) => x === "CF" || x === "GF")) score += 3;
    for (const n of nameWords) if (w.includes(n)) score += 2;
    if (w.includes("GENERIC") || w.includes("GENERYCZNY")) score += 1;
    if (!best || score > best.score) best = { id: p.id, score };
  }
  return best?.id ?? null;
}

export interface PrinterView extends PrinterEntry {
  has_secret: boolean;
  capabilities: Capabilities;
}

export interface Sensor {
  name: string;
  actual: number;
  target: number | null;
}

export interface ConsoleLine {
  time: number;
  command: boolean;
  text: string;
}

/** Linia konsoli wysłana z aplikacji (czas jak w dzienniku Klippera: sekundy). */
export interface LocalLine {
  time: number;
  command: boolean;
  text: string;
  error?: boolean;
}

export interface PrinterFile {
  path: string;
  size: number;
  modified: number;
  estimated_s: number | null;
  filament_mm: number | null;
  thumbnail: string | null;
  thumbnail_large: string | null;
}

export interface HistoryJob {
  file: string;
  status: string;
  start: number;
  duration_s: number;
  filament_mm: number;
}

export interface Webcam {
  name: string;
  stream_url: string | null;
  snapshot_url: string | null;
  flip_h: boolean;
  flip_v: boolean;
  rotation: number;
}

export type JobStatus = "waiting" | "sending" | "failed";

export interface FarmJob {
  id: number;
  name: string;
  preset: string | null;
  /** Konkretna drukarka; null = dowolna z tym samym presetem. */
  target: string | null;
  status: JobStatus;
  printer: string | null;
  error: string | null;
  added: number;
  estimated_s: number | null;
  filament_mm: number | null;
}

export type FarmPolled = { status: PrinterStatus } | { error: string };

export interface FarmView {
  statuses: Record<string, FarmPolled>;
  /** Drukarki czekające na potwierdzenie pustej płyty. */
  needs_clear: string[];
  queue: FarmJob[];
  auto: boolean;
  notify: boolean;
}

export interface HistoryEntry {
  printer: string;
  printer_name: string;
  file: string;
  started: number;
  ended: number | null;
  result: "printing" | "completed" | "cancelled" | "error" | "ended";
  message: string | null;
  estimated_s: number | null;
  filament_mm: number | null;
}

export interface FoundPrinter {
  kind: PrinterKind;
  host: string;
  name: string;
  /** Bambu Lab: numer seryjny, Repetier-Server: slug drukarki. */
  user: string | null;
}

export interface PrinterInfo {
  description: string;
  console: boolean;
}

export type PrinterState = "idle" | "printing" | "paused" | "finished" | "cancelled" | "busy" | "error";

export const PRINTER_STATES: Record<PrinterState, { label: string; color: string }> = {
  idle: { get label() { return t("Ready"); }, color: "#7fcf8a" },
  printing: { get label() { return t("Printing"); }, color: "#f0a04b" },
  paused: { get label() { return t("Paused"); }, color: "#e3c35a" },
  finished: { get label() { return t("Finished"); }, color: "#6fb7ff" },
  cancelled: { get label() { return t("Cancelled"); }, color: "#9097a3" },
  busy: { get label() { return t("Busy"); }, color: "#c9a7f2" },
  error: { get label() { return t("Error"); }, color: "#ef6b6b" },
};

export interface Temp {
  actual: number;
  target: number;
}

export interface PrinterStatus {
  state: PrinterState;
  message: string | null;
  file: string | null;
  progress: number | null;
  elapsed_s: number | null;
  remaining_s: number | null;
  nozzle: Temp | null;
  bed: Temp | null;
  layer: number | null;
  total_layers: number | null;
  fan: number | null;
  speed_factor: number | null;
  flow_factor: number | null;
  position: [number, number, number] | null;
  homed: string | null;
  sensors: Sensor[];
}

export type PrinterCommand = "pause" | "resume" | "cancel" | "emergency_stop" | "firmware_restart";

/** Wartość dla pierwszego ekstrudera (lub wartość globalna). */
export function first(entry: Entry | undefined): Resolved | undefined {
  if (!entry) return undefined;
  return entry.scope === "global" ? entry.values : entry.values[0];
}

/** Wartość dla ekstrudera `i` (lub wartość globalna). */
export function at(entry: Entry | undefined, i: number): Resolved | undefined {
  if (!entry) return undefined;
  return entry.scope === "global" ? entry.values : (entry.values[i] ?? entry.values[entry.values.length - 1]);
}

/** Nowsze wydanie z GitHub (autoaktualizacja). */
export type UpdateChannel = "stable" | "alpha";

export interface UpdateInfo {
  id: string;
  release_tag: string | null;
  kind: "windows_x64" | "frontend" | "languages";
  version: string;
  notes: string;
  size: number;
  supported: boolean;
}

export interface UpdateProject {
  settings: ProjectSettings;
  objects: ProjectObjectSave[];
  meta: { path: string; dirty: boolean; activePlate: number; count: number };
}

/** Pakiet presetów producenta wczytany przez aplikację. */
export interface VendorSource {
  vendor: string;
  name: string | null;
  dir: string;
  version: string | null;
  bundled_version: string | null;
  cached_version: string | null;
  from_cache: boolean;
  /** Zainstalowana aktualizacja nie zgadza się ze swoim manifestem (używany jest pakiet wbudowany). */
  cache_error?: string | null;
  /** Producent włączony w wyborze producentów. */
  enabled: boolean;
  /** Pakiet wczytany (włączony albo potrzebny presetom użytkownika). */
  loaded: boolean;
  /** Wyłączony, ale wczytany dla tych presetów (identyfikatory). */
  needed_by?: string[];
}

export interface PresetBrief {
  id: string;
  name: string;
  origin: Origin;
}

export interface SetupPreview {
  filaments: PresetBrief[];
  processes: PresetBrief[];
}

/** Zainstalowany pakiet producenta w sekcji „Producenci” menedżera presetów. */
export interface VendorPackage {
  id: string;
  name: string;
  version: string | null;
  enabled: boolean;
  loaded: boolean;
  /** Zawsze włączony (generic). */
  always: boolean;
  from_cache: boolean;
  /** Wbudowany w aplikację (inaczej pobrany z wydania presetów). */
  bundled: boolean;
  /** Wyłączony, ale wczytany dla tych presetów (nazwy). */
  needed_by: string[];
  /** Presety w użyciu z tego pakietu (nazwy). */
  used_by: string[];
  printers: number;
  models: number;
  /** Bajty. */
  size: number;
}

export interface VendorPackages {
  /** Brak wyboru – wszyscy producenci. */
  all: boolean;
  vendors: VendorPackage[];
}

/** Pakiet producenta z indeksu wydania presetów. */
export interface OnlinePackage {
  id: string;
  name: string;
  version: string;
  /** Rozmiar archiwum (bajty). */
  size: number;
  sha256: string;
  /** Zainstalowana wersja; `null` – niezainstalowany. */
  installed: string | null;
  /** Zainstalowany, a wydanie ma nowszą wersję. */
  update: boolean;
  /** Pasuje do tej wersji aplikacji. */
  compatible: boolean;
  /** Z katalogu wydania (starsze wydania go nie mają – `null`). */
  printers: number | null;
  models: number | null;
  signed: boolean;
}

export interface OnlineVendors {
  packages: OnlinePackage[];
  /** Indeks niedostępny (brak sieci…). */
  error: string | null;
  has_catalog: boolean;
  catalog_error: string | null;
  /** Katalog drukarek zainstalowanych i do pobrania (tylko z `catalog`). */
  vendors: CatalogVendor[] | null;
  rev: number;
}

export interface VendorInstallResult {
  installed: string[];
  errors: string[];
}

/** Postęp pobierania pakietów (zdarzenie `vendor-download`). */
export interface VendorDownloadProgress {
  id: string;
  name: string;
  done: number;
  total: number;
  phase: "download" | "finished";
}

/** Brakujący pakiet producenta (np. po przejściu z pełnego instalatora na mały). */
export interface MissingVendorPackage {
  id: string;
  /** W wyborze producentów. */
  chosen: boolean;
  /** Presety, które go potrzebują (nazwy). */
  needed_by: string[];
}

export interface PresetUpdatesInfo {
  url: string;
  custom_url: string | null;
  default_url: string;
  auto: boolean;
  last_check: number | null;
  vendors: VendorSource[];
  /** Jest klucz do sprawdzania podpisu albo zgoda na niepodpisane własne źródło. */
  configured: boolean;
  /** Identyfikatory wbudowanych kluczy publicznych. */
  keys: string[];
  allow_unsigned: boolean;
}

/** Nowsza wersja pakietu presetów producenta z indeksu aktualizacji. */
export interface PresetUpdate {
  id: string;
  name: string;
  version: string;
  current: string | null;
  changelog: string;
  size: number;
  sha256: string;
  /** Indeks był podpisany zaufanym kluczem. */
  signed: boolean;
}

/** Zgoda na konkretny pakiet: instalacja odmawia, gdy indeks się zmieni. */
export interface PresetUpdateRef {
  id: string;
  version: string;
  sha256: string;
}

export type PresetKeyCategory = "gcode" | "script" | "temperature" | "machine_limits";

export interface PresetKeyChange {
  key: string;
  old: string | null;
  new: string | null;
  category: PresetKeyCategory | null;
}

export interface PresetDiffEntry {
  id: string;
  name: string;
  kind: PresetType;
  user: boolean;
  keys: PresetKeyChange[];
  error: string | null;
}

export interface FirmwareCommand {
  preset: string;
  key: string;
  code: string;
  line: string;
}

/** Różnice presetów przed instalacją pakietu. */
export interface PresetPackageDiff {
  added: PresetDiffEntry[];
  removed: PresetDiffEntry[];
  changed: PresetDiffEntry[];
  /** Presety innych producentów i użytkownika zmienione przez dziedziczenie. */
  affected: PresetDiffEntry[];
  firmware: FirmwareCommand[];
  truncated: boolean;
}

export interface PresetUpdatePreview {
  update: PresetUpdate;
  diff: PresetPackageDiff | null;
  error: string | null;
}

export interface PresetUpdateCheck {
  checked: boolean;
  updates: PresetUpdate[];
  error: string | null;
}

/** Wybrane presety zapisywane w migawce konfiguracji. */
export interface PresetSelection {
  printer: string;
  filaments: string[];
  process: string;
}

export interface ConfigSnapshot {
  id: string;
  created: number;
  reason: "manual" | "before_update" | "before_restore" | string;
  detail: string;
  app_version: string;
  selection: Partial<PresetSelection> | null;
  vendors: Record<string, string>;
  presets: number;
  /** Pliki folderu presetów, które nie są presetami – nie zostaną przywrócone. */
  not_included?: string[];
}

export interface PresetUpdateInstall {
  installed: PresetUpdate[];
  errors: string[];
  snapshot: ConfigSnapshot;
}

/** Czy wartość wpisana w edytorze jest taka sama jak wartość z presetu (`base`). Formuła
 *  porównywana jest jako tekst, liczby z tolerancją zaokrągleń, listy element po elemencie. */
export function sameAsPreset(v: unknown, base: Resolved): boolean {
  if (typeof v === "string" && v.trim().startsWith("=")) return base.formula !== undefined && v.trim().slice(1).trim() === base.formula.trim();
  if (base.formula !== undefined) return false;
  return sameValue(v, base.value);
}

function sameValue(a: unknown, b: unknown): boolean {
  if (typeof a === "number" && typeof b === "number") return Math.abs(a - b) <= 1e-9 * Math.max(1, Math.abs(b));
  if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((x, i) => sameValue(x, b[i]));
  return a === b;
}
