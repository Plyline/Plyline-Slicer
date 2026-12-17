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

/** Warstwa podglądu: góra warstwy i (druk po obiekcie) nazwa obiektu. */
type Layer = { z: number; object?: string | null };

/**
 * Odcinki warstw [od, do) z rosnącym Z: przy druku po obiekcie każdy obiekt (warstwy w kolejności
 * druku, Z od nowa), przy druku warstwami – jeden odcinek.
 */
export function layerRuns(layers: Layer[]): [number, number][] {
  const runs: [number, number][] = [];
  let start = 0;
  for (let i = 1; i <= layers.length; i++) {
    const cut = i === layers.length || layers[i].object !== layers[i - 1].object || layers[i].z <= layers[i - 1].z;
    if (cut && i > start) {
      runs.push([start, i]);
      start = i;
    }
  }
  return runs;
}

/** Odcinek (obiekt) z warstwą `li`. */
function runOf(layers: Layer[], li: number): [number, number] {
  return layerRuns(layers).find(([a, b]) => li >= a && li < b) ?? [0, layers.length];
}

/** Warstwa akcji na wysokości `z` w odcinku [a, b); -1 – powyżej jego ostatniej warstwy. */
function layerIn(layers: Layer[], [a, b]: [number, number], z: number): number {
  const li = layerOfZ(layers.slice(a, b), z);
  return li < 0 ? -1 : a + li;
}

/**
 * Akcje obowiązujące, jedna na warstwę – jak backend (`slicer::layer_actions::per_object`):
 * przy kilku akcjach na tej samej warstwie pierwsza wg wysokości (przy równej – pierwsza z listy).
 * Druk po obiekcie: akcja trafia do warstwy na swojej wysokości w każdym obiekcie, który ją
 * osiąga (`kept` – wszystkie miejsca, rosnąco wg warstwy). `shadowed` – akcje pominięte we
 * wszystkich obiektach, `stale` – powyżej ostatniej warstwy każdego obiektu.
 */
export function resolveActions(
  actions: LayerAction[],
  layers: Layer[],
): { kept: { li: number; a: LayerAction }[]; shadowed: LayerAction[]; stale: LayerAction[] } {
  const list = sortActions(actions);
  const kept: { li: number; a: LayerAction }[] = [];
  const applied = new Set<LayerAction>();
  const reached = new Set<LayerAction>();
  for (const run of layerRuns(layers)) {
    let last = -1;
    for (const a of list) {
      const li = layerIn(layers, run, a.z);
      if (li < 0) continue;
      reached.add(a);
      if (li !== last) {
        last = li;
        applied.add(a);
        kept.push({ li, a });
      }
    }
  }
  kept.sort((p, q) => p.li - q.li);
  return {
    kept,
    shadowed: list.filter((a) => reached.has(a) && !applied.has(a)),
    stale: list.filter((a) => !reached.has(a)),
  };
}

/** Akcja obowiązująca na warstwie `li` (jedna akcja na warstwę, jak znacznik na suwaku Orca / PrusaSlicera). */
export function actionAt(actions: LayerAction[], layers: Layer[], li: number): LayerAction | undefined {
  return resolveActions(actions, layers).kept.find((k) => k.li === li)?.a;
}

/**
 * Lista z akcją `a` na warstwie `li` (domyślnie – warstwa o górze `a.z`; zastępuje inną akcję
 * tej warstwy). Przy druku po obiekcie `li` wskazuje obiekt (warstwy obiektów mają te same Z).
 */
export function putAction(actions: LayerAction[], layers: Layer[], a: LayerAction, li?: number): LayerAction[] {
  const run = li === undefined ? ([0, layers.length] as [number, number]) : runOf(layers, li);
  const at = layerIn(layers, run, a.z);
  return sortActions([...actions.filter((x) => at < 0 || layerIn(layers, run, x.z) !== at), a]);
}

/** Lista bez akcji warstwy `li`. */
export function removeActionAt(actions: LayerAction[], layers: Layer[], li: number): LayerAction[] {
  const run = runOf(layers, li);
  return actions.filter((a) => layerIn(layers, run, a.z) !== li);
}

/** Akcje powyżej ostatniej warstwy (np. po zmianie modelu) – pomijane przy cięciu. */
export function staleActions(actions: LayerAction[], layers: Layer[]): LayerAction[] {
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
 * filamentów). Zmiana koloru filamentu `e` zmienia jego kolor od swojej warstwy w górę (przy druku
 * po obiekcie – w kolejności druku: filament zostaje zmieniony także w następnych obiektach).
 */
export function layerColors(layers: Layer[], actions: LayerAction[], base: string[]): string[][] | null {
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
