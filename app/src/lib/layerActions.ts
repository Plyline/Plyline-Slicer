// SPDX-License-Identifier: AGPL-3.0-or-later
// Akcje na warstwach z suwaka warstw podglądu (jak w PrusaSlicer / OrcaSlicer): pauza, zmiana
// koloru, przejście na inny filament, własny G-code i szablon. Akcja na wysokości `z` dotyczy
// pierwszej warstwy z górną krawędzią na tej wysokości albo wyżej (jak w backendzie,
// `slicer::layer_actions::layer_of`). Bez zależności (testy: node --test).

/** Akcja płyty (JSON jak `slicer::LayerAction`; filamenty od 0). */
export type LayerAction =
  | { z: number; kind: "pause"; message?: string }
  | { z: number; kind: "color_change"; extruder: number; color: string }
  | { z: number; kind: "tool_change"; extruder: number }
  | { z: number; kind: "custom"; gcode: string }
  | { z: number; kind: "template" };

export type ActionKind = LayerAction["kind"];

/** Tolerancja wysokości [mm] (`Z_EPS` w backendzie). */
export const Z_EPS = 1e-4;

/** Warstwa akcji na wysokości `z` (warstwy rosnąco wg `z`); -1 – powyżej ostatniej warstwy. */
export function layerOfZ(layers: { z: number }[], z: number): number {
  let lo = 0, hi = layers.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (layers[mid].z + Z_EPS < z) lo = mid + 1;
    else hi = mid;
  }
  return lo < layers.length ? lo : -1;
}

/** Akcje posortowane wg wysokości (stabilnie), bez wysokości ≤ 0 (jak backend i PrusaSlicer). */
export function sortActions(actions: LayerAction[]): LayerAction[] {
  return actions.filter((a) => Number.isFinite(a.z) && a.z > 0).toSorted((a, b) => a.z - b.z);
}

/**
 * Akcje obowiązujące, jedna na warstwę – jak backend (`slicer::layer_actions::per_layer`):
 * przy kilku akcjach na tej samej warstwie pierwsza wg wysokości (przy równej – pierwsza z listy).
 * `shadowed` – pozostałe (pomijane), `stale` – powyżej ostatniej warstwy.
 */
export function resolveActions(
  actions: LayerAction[],
  layers: { z: number }[],
): { kept: { li: number; a: LayerAction }[]; shadowed: LayerAction[]; stale: LayerAction[] } {
  const kept: { li: number; a: LayerAction }[] = [];
  const shadowed: LayerAction[] = [];
  const stale: LayerAction[] = [];
  for (const a of sortActions(actions)) {
    const li = layerOfZ(layers, a.z);
    if (li < 0) stale.push(a);
    else if (kept.length && kept[kept.length - 1].li === li) shadowed.push(a);
    else kept.push({ li, a });
  }
  return { kept, shadowed, stale };
}

/** Akcja obowiązująca na warstwie `li` (jedna akcja na warstwę, jak znacznik na suwaku Orca / PrusaSlicera). */
export function actionAt(actions: LayerAction[], layers: { z: number }[], li: number): LayerAction | undefined {
  return resolveActions(actions, layers).kept.find((k) => k.li === li)?.a;
}

/** Lista z akcją `a` na warstwie o górze `a.z` (zastępuje inną akcję tej warstwy). */
export function putAction(actions: LayerAction[], layers: { z: number }[], a: LayerAction): LayerAction[] {
  const li = layerOfZ(layers, a.z);
  return sortActions([...actions.filter((x) => li < 0 || layerOfZ(layers, x.z) !== li), a]);
}

/** Lista bez akcji warstwy `li`. */
export function removeActionAt(actions: LayerAction[], layers: { z: number }[], li: number): LayerAction[] {
  return actions.filter((a) => layerOfZ(layers, a.z) !== li);
}

/** Akcje powyżej ostatniej warstwy (np. po zmianie modelu) – pomijane przy cięciu. */
export function staleActions(actions: LayerAction[], layers: { z: number }[]): LayerAction[] {
  return resolveActions(actions, layers).stale;
}

/** Akcje płyty po imporcie pliku z akcjami: płyta bez akcji przejmuje je, inaczej są dopisane
 *  (akcja z pliku na zajętej warstwie jest pomijana jak każda druga akcja warstwy). */
export function mergeActions(current: LayerAction[] | undefined, incoming: LayerAction[]): LayerAction[] {
  return current?.length ? sortActions([...current, ...incoming]) : sortActions(incoming);
}

/**
 * Kolory filamentów każdej warstwy po zmianach koloru i przejściach na inny filament
 * (podgląd w trybie „Filament”): `null`, gdy akcje niczego nie zmieniają (wtedy kolory
 * filamentów). Zmiana koloru filamentu `e` zmienia jego kolor od swojej warstwy w górę.
 */
export function layerColors(layers: { z: number }[], actions: LayerAction[], base: string[]): string[][] | null {
  // Filament spoza listy – ostatni (jak backend przy zmianie koloru).
  const last = Math.max(0, base.length - 1);
  const changes = resolveActions(actions, layers)
    .kept.flatMap(({ li, a }) => (a.kind === "color_change" ? [{ li, e: Math.min(a.extruder, last), color: a.color }] : []))
    .filter((c) => /^#[0-9a-f]{6}$/i.test(c.color));
  if (!changes.length) return null;
  const out: string[][] = [];
  let cur = [...base];
  let k = 0;
  for (let li = 0; li < layers.length; li++) {
    while (k < changes.length && changes[k].li === li) {
      const c = changes[k++];
      cur = [...cur];
      cur[c.e] = c.color;
    }
    out.push(cur);
  }
  return out;
}

/** Krótki opis akcji (znacznik na suwaku, dymek). */
export function describeAction(
  a: LayerAction,
  t: (s: string, v?: Record<string, string | number>) => string,
): string {
  switch (a.kind) {
    case "pause":
      return a.message ? t("Pause: {message}", { message: a.message }) : t("Print pause");
    case "color_change":
      return t("Colour change of filament {n} to {color}", { n: a.extruder + 1, color: a.color });
    case "tool_change":
      return t("Switch to filament {n}", { n: a.extruder + 1 });
    case "custom":
      return t("Custom G-code: {gcode}", { gcode: a.gcode.split("\n")[0] });
    case "template":
      return t("Custom G-code template");
  }
}
