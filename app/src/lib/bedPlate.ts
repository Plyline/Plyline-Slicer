// SPDX-License-Identifier: AGPL-3.0-or-later
// Rodzaj płyty stołu (`curr_bed_type`, jak w OrcaSlicer): lista płyt i klucze temperatury stołu
// wybranej płyty – te same reguły co `crates/gcode/src/bed.rs`. Bez zależności (testy: node --test).

/** Płyta: wartość `curr_bed_type`, nazwa angielska (w interfejsie tłumaczona w `+page.svelte`) i klucze temperatury. */
export interface BedPlate {
  id: string;
  name: string;
  temp: string;
  tempFirst: string;
}

export const BED_PLATES: BedPlate[] = [
  { id: "cool_plate", name: "Cool Plate (smooth)", temp: "cool_plate_temp", tempFirst: "cool_plate_temp_initial_layer" },
  { id: "engineering_plate", name: "Engineering Plate", temp: "eng_plate_temp", tempFirst: "eng_plate_temp_initial_layer" },
  { id: "high_temp_plate", name: "Smooth High Temp Plate", temp: "bed_temperature", tempFirst: "bed_temperature_initial_layer" },
  { id: "textured_plate", name: "Textured PEI Plate", temp: "textured_plate_temp", tempFirst: "textured_plate_temp_initial_layer" },
  { id: "textured_cool_plate", name: "Textured Cool Plate", temp: "textured_cool_plate_temp", tempFirst: "textured_cool_plate_temp_initial_layer" },
  { id: "supertack_plate", name: "Cool Plate SuperTack", temp: "supertack_plate_temp", tempFirst: "supertack_plate_temp_initial_layer" },
];

/** Płyta o wartości `id` (nieznana – teksturowana PEI, domyślna). */
export function bedPlate(id: unknown): BedPlate {
  return BED_PLATES.find((p) => p.id === id) ?? BED_PLATES[3];
}

/**
 * Temperatura stołu (od drugiej warstwy) filamentu na wybranej płycie: bez wyboru płyty
 * (`support_multi_bed_types`) – `bed_temperature`; 0 na płycie = filament jej nie obsługuje
 * (`supported: false`, temperatura z `bed_temperature`, jak generator G-code); gdy 0 tylko
 * jedna z dwóch (pierwsza warstwa / pozostałe) – używana druga.
 */
export function plateBedTemp(value: (key: string) => unknown, multi: boolean, plate: unknown): { temp: number; supported: boolean } {
  const bed = Number(value("bed_temperature") ?? 0);
  if (!multi) return { temp: bed, supported: true };
  const p = bedPlate(plate);
  const t = Number(value(p.temp) ?? bed);
  const t0 = Number(value(p.tempFirst) ?? t);
  // Jedna z temperatur 0 – druga dla obu; obie 0 – płyta nieobsługiwana (jak `bed.rs`).
  if (t > 0) return { temp: t, supported: true };
  if (t0 > 0) return { temp: t0, supported: true };
  return { temp: bed, supported: false };
}
