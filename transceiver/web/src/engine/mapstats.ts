// Figures the maps' boards share: stations ranked by country (the most and the fewest), and how far.

import * as cty from './cty';

export interface CountryRank<T> {
  name: string;
  iso2: string;
  continent: string;
  /** Its stations (or QSOs), and the best figure among them (dB; null: none). */
  n: number;
  best: number | null;
  /** The one a click shows: the furthest, else the first. */
  pick: T;
}

/** Items grouped by country: the most first; between equals the best figure first, then by name. `n` counts each item
 *  (or what `weight` gives it); items of no known country are left out. */
export function rankCountries<T>(items: T[], o: { entity: (t: T) => Pick<cty.Entity, 'name' | 'iso2' | 'continent'> | null; best?: (t: T) => number | null; km?: (t: T) => number | null; weight?: (t: T) => number }): CountryRank<T>[] {
  const by = new Map<string, CountryRank<T> & { far: number }>();
  for (const t of items) {
    const e = o.entity(t);
    if (!e) continue;
    let c = by.get(e.name);
    if (!c) by.set(e.name, (c = { name: e.name, iso2: e.iso2, continent: e.continent, n: 0, best: null, pick: t, far: o.km?.(t) ?? -1 }));
    c.n += o.weight ? o.weight(t) : 1;
    const b = o.best?.(t) ?? null;
    if (b !== null && (c.best === null || b > c.best)) c.best = b;
    const k = o.km?.(t) ?? -1;
    if (k > c.far) {
      c.far = k;
      c.pick = t;
    }
  }
  return [...by.values()]
    .sort((a, b) => b.n - a.n || (b.best ?? -999) - (a.best ?? -999) || a.name.localeCompare(b.name))
    .map(({ far: _, ...c }) => c);
}

/** The most and the fewest, `k` of each: all of them as the most while there are no more than 2k (no one in both). */
export function mostAndFewest<C>(ranked: C[], k = 5): { most: C[]; fewest: C[] } {
  return ranked.length <= 2 * k ? { most: ranked, fewest: [] } : { most: ranked.slice(0, k), fewest: ranked.slice(-k) };
}

/** Countries per continent. */
export function perContinent(ranked: { continent: string }[]): Map<string, number> {
  const m = new Map<string, number>();
  for (const c of ranked) m.set(c.continent, (m.get(c.continent) ?? 0) + 1);
  return m;
}

/** The middle value (rounded; null: none). */
export function median(v: number[]): number | null {
  if (!v.length) return null;
  const s = [...v].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 ? s[m]! : Math.round((s[m - 1]! + s[m]!) / 2);
}

/** A distance as the boards' tiles show it: "9,876", "12k". */
export const kmTile = (km: number) => (km >= 10_000 ? `${Math.round(km / 1000)}k` : Math.round(km).toLocaleString('en-GB'));
