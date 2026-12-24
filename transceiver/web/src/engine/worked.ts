// What the logbook has worked, on a band (the FT QSO window's Worked map): its countries (cty.dat's entities, from the
// calls), its 4-character grid squares (the locator logged, else the one heard from the call) and its continents;
// and which stations heard now would be new: a country not worked on the band, else a grid square not worked on it.

import type { Index } from './logfields';

/** Which QSOs count: FT8, FT4, FT2 and FST4 only, JS8 only, JTTY only, RTTY only, PSK only, or any mode. */
export const WORKED_MODES = ['ft', 'js8', 'jtty', 'rtty', 'psk', 'any'] as const;
export type WorkedModes = (typeof WORKED_MODES)[number];

/** The modes counted, as said ("FT8, FT4, FT2, FST4", "JTTY", "RTTY", "any mode"). */
export const modesText = (m: WorkedModes) => (m === 'ft' ? 'FT8, FT4, FT2, FST4' : m === 'js8' ? 'JS8' : m === 'jtty' ? 'JTTY' : m === 'rtty' ? 'RTTY' : m === 'psk' ? 'PSK' : 'any mode');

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

const isFt = (mode: string) => mode === 'FT8' || mode === 'FT4' || mode === 'FT2' || mode === 'FST4';
const isPsk = (mode: string) => /^Q?PSK\d*$/.test(mode);

/** What logbook `book` has worked on `band` ('' any band), in `modes`: `gridOf` a call's locator heard ('' none), for
 * a QSO logged without one. */
export function workedOn(idx: Index, book: number, band: string, modes: WorkedModes, placeOf: PlaceOf, gridOf: (call: string) => string): Worked {
  const w: Worked = { qsos: 0, countries: new Map(), grids: new Map(), continents: new Set() };
  // (newest first: each list's calls newest first)
  const order = idx.id.map((_, i) => i).sort((a, b) => idx.at[b]! - idx.at[a]!);
  for (const i of order) {
    if (idx.book[i] !== book) continue;
    if (band && idx.band[i] !== band) continue;
    const mode = (idx.mode[i] ?? '').toUpperCase();
    if ((modes === 'ft' && !isFt(mode)) || (modes === 'js8' && mode !== 'JS8') || (modes === 'jtty' && mode !== 'JTTY') || (modes === 'rtty' && mode !== 'RTTY') || (modes === 'psk' && !isPsk(mode))) continue;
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

// ---------------------------------------------------------------------------------------------------------------
// Spots coloured by what the logbook has worked: a country (cty.dat's entity) never worked, worked but not on the
// spot's band, worked on the band but not in its mode (CW, phone or data), or worked there in it. As other
// programs colour them (their ADIF import's mode groups, and a spot's mode, or the band plan's when it gives none).

export type ModeGroup = 'CW' | 'PHONE' | 'DATA';
export type SpotWorked = 'dxcc' | 'band' | 'mode' | 'worked';
export const SPOT_WORKED: SpotWorked[] = ['dxcc', 'band', 'mode', 'worked'];
export const SPOT_WORKED_NAME: Record<SpotWorked, string> = { dxcc: 'New DXCC', band: 'New band', mode: 'New mode', worked: 'Worked' };

const LOG_DATA = new Set(['FT8', 'FT4', 'FT2', 'RTTY', 'PSK31', 'PSK63', 'QPSK31', 'WSPR', 'JT65', 'JT9', 'JS8', 'MFSK', 'OLIVIA', 'CONTESTIA', 'SSTV', 'PACKET', 'HELL', 'ATV']);
const SUB_DATA = new Set(['FT8', 'FT4', 'FT2', 'FST4', 'FST4W', 'JS8', 'JT65', 'JT9', 'WSPR', 'PSK31', 'PSK63', 'QPSK31', 'RTTY']);

/** A logged QSO's mode group, from its mode and submode: any other mode named is data, none is phone. */
export function logModeGroup(mode: string, submode = ''): ModeGroup {
  if (SUB_DATA.has(submode.toUpperCase())) return 'DATA';
  const m = mode.toUpperCase();
  if (m === 'CW') return 'CW';
  if (m === 'SSB' || m === 'USB' || m === 'LSB' || m === 'AM' || m === 'FM') return 'PHONE';
  if (LOG_DATA.has(m)) return 'DATA';
  return m ? 'DATA' : 'PHONE';
}

/** The band plan's group at a frequency (Hz), for a spot that names no mode (IARU regions 1 and 2's segments). */
const SEGMENTS: [number, number, ModeGroup][] = [
  [1.8, 1.838, 'CW'], [1.838, 1.84, 'DATA'], [1.84, 2.0, 'PHONE'],
  [3.5, 3.57, 'CW'], [3.57, 3.6, 'DATA'], [3.6, 4.0, 'PHONE'],
  [5.0, 5.06, 'DATA'], [5.06, 5.6, 'PHONE'],
  [7.0, 7.04, 'CW'], [7.04, 7.1, 'DATA'], [7.1, 7.3, 'PHONE'],
  [10.1, 10.13, 'CW'], [10.13, 10.15, 'DATA'],
  [14.0, 14.07, 'CW'], [14.07, 14.112, 'DATA'], [14.112, 14.35, 'PHONE'],
  [18.068, 18.095, 'CW'], [18.095, 18.11, 'DATA'], [18.11, 18.168, 'PHONE'],
  [21.0, 21.07, 'CW'], [21.07, 21.15, 'DATA'], [21.15, 21.45, 'PHONE'],
  [24.89, 24.915, 'CW'], [24.915, 24.93, 'DATA'], [24.93, 24.99, 'PHONE'],
  [28.0, 28.07, 'CW'], [28.07, 28.3, 'DATA'], [28.3, 29.7, 'PHONE'],
  [50.0, 50.1, 'CW'], [50.1, 50.4, 'DATA'], [50.4, 54.0, 'PHONE'],
  [70.0, 70.1, 'CW'], [70.1, 70.2, 'DATA'], [70.2, 70.5, 'PHONE'],
  [144.0, 144.06, 'CW'], [144.06, 144.175, 'DATA'], [144.175, 148.0, 'PHONE'],
  [430.0, 430.15, 'CW'], [430.15, 430.6, 'DATA'], [430.6, 440.0, 'PHONE'],
];

/** A spot's mode group: its mode's (CW; SSB, USB, LSB, AM, FM or PHONE; any other is data), or the band plan's where
 * it names none (phone outside the plan's segments). */
export function spotModeGroup(mode: string, hz: number): ModeGroup {
  const m = mode.trim().toUpperCase();
  if (!m) {
    const mhz = hz / 1e6;
    return SEGMENTS.find(([lo, hi]) => mhz >= lo && mhz < hi)?.[2] ?? 'PHONE';
  }
  if (m === 'CW') return 'CW';
  if (m === 'SSB' || m === 'USB' || m === 'LSB' || m === 'AM' || m === 'FM' || m === 'PHONE') return 'PHONE';
  return 'DATA';
}

/** What a logbook has worked: each country's bands, and the mode groups on each; and the same of its confirmed QSOs. */
export interface WorkedTable {
  qsos: number;
  by: Map<string, Map<string, Set<ModeGroup>>>;
  confirmed?: Map<string, Map<string, Set<ModeGroup>>>;
}

/** Logbook `book`'s table: `countryOf` a call's country (null: unknown, the QSO not counted), and QSOs with no band
 * not counted. */
export function workedTable(idx: Index, book: number, countryOf: (call: string) => string | null): WorkedTable {
  const t: WorkedTable = { qsos: 0, by: new Map(), confirmed: new Map() };
  const put = (m: Map<string, Map<string, Set<ModeGroup>>>, country: string, band: string, g: ModeGroup) => {
    let bands = m.get(country);
    if (!bands) m.set(country, (bands = new Map()));
    let groups = bands.get(band);
    if (!groups) bands.set(band, (groups = new Set()));
    groups.add(g);
  };
  for (let i = 0; i < idx.id.length; i++) {
    if (idx.book[i] !== book) continue;
    const band = idx.band[i] ?? '';
    const country = countryOf((idx.call[i] ?? '').toUpperCase());
    if (!country || !band) continue;
    // (the index's mode is the submode where there is one)
    const g = logModeGroup(idx.mode[i] ?? '');
    put(t.by, country, band, g);
    if (idx.conf?.[i]) put(t.confirmed!, country, band, g);
    t.qsos += 1;
  }
  return t;
}

/** As spotWorked, of the confirmed QSOs alone: 'dxcc' the country has none confirmed, 'band' none on the band,
 * 'mode' none in the mode group there, 'worked' (confirmed) there. */
export function spotConfirmed(t: WorkedTable, country: string | null, band: string, group: ModeGroup): SpotWorked | null {
  return spotWorked({ qsos: t.qsos, by: t.confirmed ?? new Map() }, country, band, group);
}

/** A spot's colour class: null where its country or band isn't known (it keeps its source's colour). */
export function spotWorked(t: WorkedTable, country: string | null, band: string, group: ModeGroup): SpotWorked | null {
  if (!country || !band) return null;
  const bands = t.by.get(country);
  if (!bands) return 'dxcc';
  const groups = bands.get(band);
  if (!groups) return 'band';
  return groups.has(group) ? 'worked' : 'mode';
}
