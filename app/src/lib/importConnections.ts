// SPDX-License-Identifier: AGPL-3.0-or-later
// Propozycje połączeń z importu OrcaSlicera / PrusaSlicera: bez tych, które już są w „Moich drukarkach”.

interface Conn {
  kind: string;
  host: string;
}

/** Ten sam adres drukarki (bez schematu i końcowego „/”, wielkość liter bez znaczenia). */
export function sameHost(a: string, b: string): boolean {
  const norm = (h: string) => h.trim().toLowerCase().replace(/^https?:\/\//, "").replace(/\/+$/, "");
  return norm(a) === norm(b);
}

/** Propozycje bez połączeń już zapisanych (ten sam rodzaj i adres). */
export function connectionsToOffer<T extends Conn>(hints: T[], known: Conn[]): T[] {
  return hints.filter((c) => !known.some((k) => k.kind === c.kind && sameHost(k.host, c.host)));
}
