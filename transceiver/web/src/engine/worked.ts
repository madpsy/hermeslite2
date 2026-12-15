// What the logbook has worked, on a band (the FT QSO window's Worked map): its countries (cty.dat's entities, from the
// calls), its 4-character grid squares (the locator logged, else the one heard from the call) and its continents;
// and which stations heard now would be new: a country not worked on the band, else a grid square not worked on it.

import type { Index } from './logfields';

/** Which QSOs count: FT8 and FT4 only, or any mode. */
export type WorkedModes = 'ft' | 'any';

/** A call's place, as cty.dat has it (null: unknown). */
export type PlaceOf = (call: string) => { name: string; continent: string; iso2: string } | null;

export interface WorkedCountry {
  n: number;
  continent: string;
  iso2: string;
  /** Its calls worked, newest first, each once. */
  calls: string[];
}

export interface WorkedGrid {
  n: number;
  calls: string[];
  lastMs: number;
}

export interface Worked {
  qsos: number;
  countries: Map<string, WorkedCountry>;
  grids: Map<string, WorkedGrid>;
  continents: Set<string>;
}

/** The 6 continents of Worked All Continents (Antarctica's stations count as their own continent's elsewhere). */
export const WAC = ['AF', 'AS', 'EU', 'NA', 'OC', 'SA'] as const;

/** A locator's 4-character square (capitals), or '' if it isn't one (RR73 never is: in FT8 it's the sign-off). */
export function grid4(g: string): string {
  const t = g.trim().toUpperCase();
  const m = /^([A-R]{2}[0-9]{2})/.exec(t);
  return m && t !== 'RR73' ? m[1]! : '';
}

/** A 4-character square's corners: south-west and north-east, [lat, lon] (2° of longitude by 1° of latitude). */
export function gridBounds(g: string): [[number, number], [number, number]] | null {
  const s = grid4(g);
  if (!s) return null;
  const lon = (s.charCodeAt(0) - 65) * 20 - 180 + Number(s[2]) * 2;
  const lat = (s.charCodeAt(1) - 65) * 10 - 90 + Number(s[3]);
  return [
    [lat, lon],
    [lat + 1, lon + 2],
  ];
}

const isFt = (mode: string) => mode === 'FT8' || mode === 'FT4';

/** What logbook `book` has worked on `band` ('' any band), in `modes`: `gridOf` a call's locator heard ('' none), for
 * a QSO logged without one. */
export function workedOn(idx: Index, book: number, band: string, modes: WorkedModes, placeOf: PlaceOf, gridOf: (call: string) => string): Worked {
  const w: Worked = { qsos: 0, countries: new Map(), grids: new Map(), continents: new Set() };
  // (newest first: each list's calls newest first)
  const order = idx.id.map((_, i) => i).sort((a, b) => idx.at[b]! - idx.at[a]!);
  for (const i of order) {
    if (idx.book[i] !== book) continue;
    if (band && idx.band[i] !== band) continue;
    if (modes === 'ft' && !isFt((idx.mode[i] ?? '').toUpperCase())) continue;
    const call = (idx.call[i] ?? '').toUpperCase();
    if (!call) continue;
    w.qsos += 1;
    const p = placeOf(call);
    if (p) {
      const c = w.countries.get(p.name) ?? { n: 0, continent: p.continent, iso2: p.iso2, calls: [] };
      c.n += 1;
      if (!c.calls.includes(call)) c.calls.push(call);
      w.countries.set(p.name, c);
      if (p.continent) w.continents.add(p.continent);
    }
    const g = grid4(idx.grid?.[i] ?? '') || grid4(gridOf(call));
    if (g) {
      const x = w.grids.get(g) ?? { n: 0, calls: [], lastMs: idx.at[i]! };
      x.n += 1;
      if (!x.calls.includes(call)) x.calls.push(call);
      w.grids.set(g, x);
    }
  }
  return w;
}

/** A station heard, as the Worked map needs it. */
export interface HeardStation {
  call: string;
  grid: string;
  snr: number;
  lastMs: number;
}

export interface Needed<H extends HeardStation = HeardStation> {
  heard: H;
  /** A country not worked on the band, else a grid square not worked on it. */
  need: 'dxcc' | 'grid';
  country: string;
  iso2: string;
  continent: string;
  /** Its square ('' unknown). */
  grid: string;
  /** Its continent not worked on the band either. */
  newContinent: boolean;
}

/** The stations heard that would be new on the band: countries first, then squares; each the strongest first. A
 * station of unknown country isn't counted new for its country; one of unknown square, not for its square. */
export function neededOf<H extends HeardStation>(heard: H[], w: Worked, placeOf: PlaceOf, gridOf: (call: string) => string): Needed<H>[] {
  const out: Needed<H>[] = [];
  for (const h of heard) {
    const p = placeOf(h.call);
    const g = grid4(h.grid) || grid4(gridOf(h.call));
    const newCountry = !!p && !w.countries.has(p.name);
    const newGrid = !!g && !w.grids.has(g);
    if (!newCountry && !newGrid) continue;
    out.push({ heard: h, need: newCountry ? 'dxcc' : 'grid', country: p?.name ?? '', iso2: p?.iso2 ?? '', continent: p?.continent ?? '', grid: g, newContinent: !!p?.continent && !w.continents.has(p.continent) });
  }
  return out.sort((a, b) => (a.need === b.need ? b.heard.snr - a.heard.snr : a.need === 'dxcc' ? -1 : 1));
}

/** How long a CQ stays answerable from the Worked map: 2 minutes (8 FT8 periods). */
export const CQ_ANSWER_MS = 120_000;

/** A station's newest decode (`decodes` in the order heard) if it's a CQ heard in the last `maxAgeMs`; null if it isn't
 * (none, too old, or the station has gone on to something else since). */
export function cqNow<D extends { periodMs: number; message: string }>(decodes: readonly D[], call: string, nowMs: number, maxAgeMs: number, senderOf: (message: string) => string): D | null {
  for (let i = decodes.length - 1; i >= 0; i--) {
    const d = decodes[i]!;
    if (senderOf(d.message) !== call) continue;
    return /^CQ\b/.test(d.message) && nowMs - d.periodMs <= maxAgeMs ? d : null;
  }
  return null;
}
