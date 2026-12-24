// What the skimmer is set to: kept with the session, on or off too (a reload carries on). On or off is each radio's
// own (by its MAC: a receive-only radio's isn't the transmitting one's); the bands, modes and depths are shared.

import { BANDS, MODE, MODES, modesOn, type SkimMode } from './modes';

export interface SkimBandSet {
  band: string;
  modes: SkimMode[];
}

export interface SkimSettings {
  on: boolean;
  /** Every band, in order of priority (the last give up their DDCs first), with the modes ticked. */
  bands: SkimBandSet[];
  /** Each mode's decoding depth (0: a mode without one; kept, as it says the settings know of the mode). */
  depth: Record<SkimMode, number>;
  psk: boolean;
  wsprnet: boolean;
  /** Its bands count in the automatic receive filters' choice. */
  openFilters: boolean;
  /** Decoding threads; 0: by the computer's. */
  threads: number;
}

export const KEY = 'hl2trx.skimmer';
/** On or off, by radio (MAC → true while on). */
export const ON_KEY = 'hl2trx.skimmer.on';
/** More threads than this do nothing for it. */
export const MAX_THREADS = 12;

/** The modes it didn't have at first. */
const LATER: SkimMode[] = ['ft2', 'js8'];

/** The modes ticked on a band at first. */
const firstOn = (band: string) => modesOn(band).filter((m) => MODE[m].first.includes(band));

export function defaults(): SkimSettings {
  return {
    on: false,
    bands: BANDS.map((band) => ({ band, modes: firstOn(band) })),
    depth: Object.fromEntries(MODES.map((m) => [m.id, m.depth ?? 0])) as Record<SkimMode, number>,
    psk: true,
    wsprnet: true,
    openFilters: true,
    threads: 0,
  };
}

/** As kept, made sane: every band once, only the modes it has, in the table's order. */
export function clean(v: unknown): SkimSettings {
  const d = defaults();
  const o = (v && typeof v === 'object' ? v : {}) as Partial<Record<keyof SkimSettings, unknown>>;
  const given = (Array.isArray(o.bands) ? o.bands : []) as { band?: unknown; modes?: unknown }[];
  const od = (o.depth && typeof o.depth === 'object' ? o.depth : {}) as Record<string, unknown>;
  // (kept before the skimmer had them: as at first, on the bands in use)
  const added = LATER.filter((m) => od[m] === undefined);
  const bands: SkimBandSet[] = [];
  for (const g of given) {
    const band = String(g?.band);
    if (!BANDS.includes(band) || bands.some((b) => b.band === band)) continue;
    const m = Array.isArray(g.modes) ? g.modes : [];
    const its = modesOn(band).filter((x) => m.includes(x));
    bands.push({ band, modes: its.length ? modesOn(band).filter((x) => its.includes(x) || (added.includes(x) && MODE[x].first.includes(band))) : its });
  }
  // (a band it doesn't name, as from before there was one: there, with nothing ticked; nothing kept: the first ones)
  for (const b of d.bands) if (!bands.some((x) => x.band === b.band)) bands.push(given.length ? { ...b, modes: [] } : b);
  const depth = { ...d.depth };
  for (const m of MODES) if (m.depth !== null && Number.isInteger(od[m.id])) depth[m.id] = Math.max(1, Math.min(3, od[m.id] as number));
  const bool = (x: unknown, dflt: boolean) => (typeof x === 'boolean' ? x : dflt);
  return {
    on: bool(o.on, d.on),
    bands,
    depth,
    psk: bool(o.psk, d.psk),
    wsprnet: bool(o.wsprnet, d.wsprnet),
    openFilters: bool(o.openFilters, d.openFilters),
    threads: Number.isInteger(o.threads) ? Math.max(0, Math.min(MAX_THREADS, o.threads as number)) : d.threads,
  };
}

export function load(): SkimSettings {
  try {
    return clean(JSON.parse(localStorage.getItem(KEY) ?? 'null'));
  } catch {
    return defaults();
  }
}

export function save(s: SkimSettings): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(s));
  } catch {
    /* (storage blocked: kept for the page) */
  }
}

function ons(): Record<string, boolean> {
  try {
    const v = JSON.parse(localStorage.getItem(ON_KEY) ?? 'null') as unknown;
    return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, boolean>) : {};
  } catch {
    return {};
  }
}

/** Whether it's on for this radio (never set: off). */
export function onFor(mac: string): boolean {
  return ons()[mac] === true;
}

export function setOnFor(mac: string, on: boolean): void {
  const m = ons();
  if (on) m[mac] = true;
  else delete m[mac];
  try {
    localStorage.setItem(ON_KEY, JSON.stringify(m));
  } catch {
    /* (storage blocked: kept for the page) */
  }
}

/** The computer's share: all but three of its threads (the page, the operator's own decoders, the server if it's here
 * too), one at least, eight at most. */
export function autoThreads(cores: number): number {
  return Math.max(1, Math.min(8, Math.floor(cores || 4) - 3));
}

/** A mode ticked or not on a band. */
export function tick(s: SkimSettings, band: string, mode: SkimMode, on: boolean): SkimSettings {
  return { ...s, bands: s.bands.map((b) => (b.band === band ? { ...b, modes: modesOn(band).filter((m) => (m === mode ? on : b.modes.includes(m))) } : b)) };
}

/** A band moved to where another is. */
export function move(s: SkimSettings, band: string, to: string): SkimSettings {
  const i = s.bands.findIndex((b) => b.band === band);
  const j = s.bands.findIndex((b) => b.band === to);
  if (i < 0 || j < 0 || i === j) return s;
  const bands = [...s.bands];
  const [x] = bands.splice(i, 1);
  bands.splice(j, 0, x!);
  return { ...s, bands };
}
