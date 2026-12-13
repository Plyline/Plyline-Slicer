// SPDX-License-Identifier: AGPL-3.0-or-later
// Typowane wywołania komend backendu (app/src-tauri/src/lib.rs).
import { invoke } from "@tauri-apps/api/core";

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

export const api = {
  schema: () => invoke<SettingDef[]>("get_schema"),
  presets: () => invoke<LibraryInfo>("list_presets"),
  compatible: (printer: string) =>
    invoke<{ filaments: string[]; processes: string[] }>("compatible_presets", { printer }),
  resolve: (printer: string, filaments: string[], process: string | null, changes: Changes) =>
    invoke<ResolvedConfig>("resolve_config", { printer, filaments, process, changes }),
  saveUserPreset: (parent: string, name: string, changes: Changes) =>
    invoke<string>("save_user_preset", { parent, name, changes }),
};

/** Wartość dla pierwszego ekstrudera (lub wartość globalna). */
export function first(entry: Entry | undefined): Resolved | undefined {
  if (!entry) return undefined;
  return entry.scope === "global" ? entry.values : entry.values[0];
}
