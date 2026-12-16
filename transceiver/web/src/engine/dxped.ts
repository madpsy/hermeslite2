// Announced DX operations (DXpeditions): the list the server fetches from NG3K's ADXO feed (GET /api/dxpeditions,
// server/src/dxped.rs), and what this station can say of each: where it is (a locator in the announcement, else the
// entity it names, else its call's), how far and on what beam from our locator, whether its bands are ones we can
// tune (the HL2's 0–38.4 MHz and any transverter's), and whether its entity, or a band of it, is still needed by the
// logbooks. The list is asked for when the panel shows and every 15 minutes while it does; nothing kept.

import { useSyncExternalStore } from 'react';
import * as cty from './cty';
import * as LF from './logfields';
import { between, toLatLon, type LatLon } from './maidenhead';

export interface Dxped {
  /** The call to listen for (the one the text gave, when the announcement could only name a prefix). */
  call: string;
  /** The announcement's own call field, when it isn't `call`. */
  announcedAs?: string;
  /** `call` is a bare prefix: nothing says what the call will be. Never matched against calls. */
  prefixOnly: boolean;
  entity: string;
  /** Unix seconds: 00:00:00 UTC of the first day, 23:59:59 of the last. */
  startUnix: number;
  endUnix: number;
  /** The run as announced ("Aug 25-Oct 10, 2026"). */
  dates: string;
  active: boolean;
  bands?: string[];
  modes?: string[];
  grid?: string;
  iota?: string;
  operatingCalls?: string[];
  alsoCalls?: string[];
  qsl?: string;
  source?: string;
  /** The announcement's text as written. */
  info: string;
  website?: string;
}

export interface Feed {
  entries: Dxped[];
  loading: boolean;
  /** Our own ask failed. */
  error: string | null;
  /** The server's: its list is old (it hasn't reached the feed in 2 days), its last fetch's failure, when it loaded. */
  stale: boolean;
  lastError: string | null;
  loadedMs: number;
  /** The server has a list (it fetches one 2 minutes after it starts). */
  loaded: boolean;
  at: number;
}

export const URL = '/api/dxpeditions';
/** The server refreshes every 6 hours; this is for a run starting or ending while the panel is open. */
export const POLL_MS = 15 * 60_000;
/** How often it looks whether it's time (and asks, while the server has no list yet). */
export const WAIT_MS = 30_000;

let state: Feed = { entries: [], loading: true, error: null, stale: false, lastError: null, loadedMs: 0, loaded: false, at: 0 };
let inFlight: Promise<Feed> | null = null;
const listeners = new Set<() => void>();

export const feed = (): Feed => state;

function publish(next: Feed): Feed {
  state = next;
  for (const f of [...listeners]) f();
  return state;
}

/** Only the fields read, and only rows with a call. */
export function clean(body: unknown): Pick<Feed, 'entries' | 'stale' | 'lastError' | 'loadedMs' | 'loaded'> {
  const b = (body && typeof body === 'object' ? body : {}) as Record<string, unknown>;
  const rows = Array.isArray(b.entries) ? b.entries : [];
  const entries = rows.filter((e): e is Dxped => !!e && typeof e === 'object' && typeof (e as Dxped).call === 'string' && !!(e as Dxped).call);
  return {
    entries,
    stale: !!b.stale,
    lastError: typeof b.lastError === 'string' && b.lastError ? b.lastError : null,
    loadedMs: typeof b.loadedMs === 'number' ? b.loadedMs : 0,
    loaded: b.loaded === true,
  };
}

/** The list asked for again (one ask at a time). A failure shows as one, with nothing listed. */
export function refresh(): Promise<Feed> {
  if (inFlight) return inFlight;
  inFlight = fetch(URL, { cache: 'no-store' })
    .then(async (r) => {
      if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
      return clean(await r.json());
    })
    .then((got) => publish({ ...got, loading: false, error: null, at: Date.now() }))
    .catch((e: Error) => publish({ entries: [], stale: false, lastError: null, loadedMs: 0, loaded: false, loading: false, error: e.message || String(e), at: Date.now() }))
    .finally(() => void (inFlight = null));
  return inFlight;
}

/** The list, kept fresh while used: asked now, then every 15 minutes (every 30 s while the server has none yet, as
 * in its first 2 minutes). */
export function useFeed(): Feed {
  return useSyncExternalStore(subscribe, feed);
}

let users = 0;
let timer = 0;
function subscribe(f: () => void): () => void {
  listeners.add(f);
  if (users++ === 0) {
    void refresh();
    timer = window.setInterval(() => void ((!state.loaded || Date.now() - state.at >= POLL_MS) && refresh()), WAIT_MS);
  }
  return () => {
    listeners.delete(f);
    if (--users === 0) window.clearInterval(timer);
  };
}

/** "4 days", "6 hours", "40 minutes": an age in one unit. */
export function ageLabel(ms: number): string {
  const mins = Math.max(0, Math.round(ms / 60000));
  if (mins < 60) return `${mins} minute${mins === 1 ? '' : 's'}`;
  const hours = Math.round(mins / 60);
  if (hours < 48) return `${hours} hour${hours === 1 ? '' : 's'}`;
  const days = Math.round(hours / 24);
  return `${days} day${days === 1 ? '' : 's'}`;
}

/** The line above the list when it can't be trusted ('warn': nothing to show and something wrong; 'tight': the list
 * is worth reading but old), or null. */
export function notice(st: Feed, now = Date.now()): { tone: 'warn' | 'tight'; text: string } | null {
  if (st.loading) return null;
  if (st.error) return { tone: 'warn', text: `The list couldn't be had from the server (${st.error}).` };
  if (!st.loaded && !st.lastError) return { tone: 'tight', text: 'The server hasn’t fetched the list yet (it does 2 minutes after it starts).' };
  if (!st.entries.length && st.lastError)
    return { tone: 'warn', text: `No list yet: the server can't reach the announcements (${st.lastError}). That isn't the same as nothing being on.` };
  if (st.stale || st.lastError)
    return {
      tone: 'tight',
      text: st.loadedMs ? `This list is ${ageLabel(now - st.loadedMs)} old: the server hasn't managed to refresh it.` : 'This list may be out of date: the server hasn’t managed to refresh it.',
    };
  return null;
}

/** A row's identity: the call isn't one (two operations from one entity announced as its prefix). */
export const key = (e: Dxped) => `${e.call}|${e.startUnix}`;

/** On the air now (both days of the run in). */
export function isActive(e: Dxped, now = Date.now()): boolean {
  const t = Math.floor(now / 1000);
  return e.startUnix <= t && t <= e.endUnix;
}

/** What's listed: those on the air, or all; soonest first, then the one ending first, then by call. */
export function visible(entries: readonly Dxped[], all: boolean, now = Date.now()): Dxped[] {
  const rows = all ? entries.slice() : entries.filter((e) => isActive(e, now));
  return rows.sort((a, b) => a.startUnix - b.startUnix || a.endUnix - b.endUnix || a.call.localeCompare(b.call));
}

const DAY = 86400;

/** Where in its run an operation is, in days (the announcements give nothing finer). */
export function runLabel(e: Dxped, now = Date.now()): string {
  const t = Math.floor(now / 1000);
  if (t < e.startUnix) {
    const days = Math.ceil((e.startUnix - t) / DAY);
    return days <= 1 ? 'starts tomorrow' : `starts in ${days} days`;
  }
  if (t > e.endUnix) return 'finished';
  const left = Math.floor((e.endUnix - t) / DAY);
  if (left <= 0) return 'last day';
  return left === 1 ? 'ends tomorrow' : `${left} days left`;
}

/** Bands, shortened past `max` ("HF" is nine of them). */
export function bandLabel(bands: readonly string[] | undefined, max = 4): string {
  if (!bands?.length) return '';
  if (bands.length <= max) return bands.join(' ');
  return `${bands.slice(0, max).join(' ')} +${bands.length - max}`;
}

/** What to listen for: the call, how many other operators' calls there are, and whether there's a call at all. */
export function listenFor(e: Dxped): { call: string; more: number; known: boolean } {
  return { call: e.call, more: Math.max(0, (e.operatingCalls?.length ?? 0) - 1), known: !e.prefixOnly };
}

/** The operation's page, when it's http(s) (the server checks too). */
export function websiteOf(e: Dxped): string {
  const u = typeof e.website === 'string' ? e.website.trim() : '';
  return /^https?:\/\//i.test(u) ? u : '';
}

// ---------------------------------------------------------------------------------------------------------------
// Where it is

/** Words that name nothing and are spelled differently by different lists ("Lord Howe I" / "Lord Howe Island",
 * "Peter I" / "Peter 1 Island"); without them every cty.dat entity still has a name of its own. */
const NOISE = new Set(['island', 'islands', 'is', 'i', '1', 'of', 'the', 'and', 'rep', 'republic']);

/** An entity's name as a key to compare by. */
export function entityKey(name: string): string {
  return name
    .toLowerCase()
    .replace(/[.,\-'/]/g, ' ')
    .replace(/&/g, ' and ')
    .split(/\s+/)
    .filter((w) => w && !NOISE.has(w))
    .join('');
}

let byNameFor: readonly cty.Entity[] | null = null;
let byName = new Map<string, cty.Entity>();

/** The cty.dat entity a name means, or null (not in yet, or a shorthand of the list's own: "Antigua"). */
export function entityNamed(name: string, all: readonly cty.Entity[] = cty.entities()): cty.Entity | null {
  if (all !== byNameFor || byName.size === 0) {
    byName = new Map(all.map((e) => [entityKey(e.name), e]));
    byNameFor = all;
  }
  const k = entityKey(name);
  return (k && byName.get(k)) || null;
}

export type PlacedBy = 'grid' | 'entity' | 'callsign';

export interface Place {
  /** cty.dat's entity, or the announcement's name for it when none is known. */
  country: string;
  /** `country` is cty.dat's (the call's or the named entity's): what the logbooks are counted by. */
  known: boolean;
  iso2: string;
  continent: string;
  at: LatLon | null;
  /** What placed it; '' unplaced. */
  by: PlacedBy | '';
  /** From our locator, when we have one and it's placed. */
  km: number | null;
  deg: number | null;
}

/** Where `e` is: its call's entity, else the entity it names (an announcement's word on where it is beats what its
 * call says: VK2LHW is on Lord Howe, not mainland Australia), and a locator in its text beats both (a place, not a
 * country's middle). `lookup` and `named` are cty.lookup and entityNamed (tests give their own). */
export function place(
  e: Dxped,
  myLocator: string,
  lookup: (call: string) => cty.Entity | null = cty.lookup,
  named: (name: string) => cty.Entity | null = entityNamed,
): Place {
  const p: Place = { country: '', known: false, iso2: '', continent: '', at: null, by: '', km: null, deg: null };
  const c = lookup(e.call);
  if (c) {
    Object.assign(p, { country: c.name, known: true, iso2: c.iso2, continent: c.continent });
    if (c.lat || c.lon) Object.assign(p, { at: { lat: c.lat, lon: c.lon }, by: 'callsign' });
  }
  const n = named(e.entity);
  if (n && n.name !== p.country) {
    Object.assign(p, { country: n.name, known: true, iso2: n.iso2, continent: n.continent });
    if (n.lat || n.lon) Object.assign(p, { at: { lat: n.lat, lon: n.lon }, by: 'entity' });
  }
  const g = e.grid ? toLatLon(e.grid) : null;
  if (g) Object.assign(p, { at: g, by: 'grid' });
  const me = myLocator ? toLatLon(myLocator) : null;
  if (p.at && me) {
    const path = between(me, p.at);
    p.km = path.km;
    p.deg = path.deg;
  }
  if (!p.country) p.country = e.entity;
  return p;
}

/** What placed it, in words (a country's middle drawn on a map looks like an address). */
export function placedBy(e: Dxped, p: Place): string {
  switch (p.by) {
    case 'grid':
      return `from the locator ${e.grid} in the announcement`;
    case 'entity':
      return `the middle of ${p.country}, the entity the announcement names`;
    case 'callsign':
      return `the middle of ${p.country}, from the call's prefix`;
    default:
      return '';
  }
}

const POINTS = ['N', 'NNE', 'NE', 'ENE', 'E', 'ESE', 'SE', 'SSE', 'S', 'SSW', 'SW', 'WSW', 'W', 'WNW', 'NW', 'NNW'];

/** "8,343 km · SSE 164°", or '' (unplaced, or no locator of ours). */
export function beamLabel(p: Place): string {
  if (p.km == null || p.deg == null) return '';
  const deg = Math.round(p.deg) % 360;
  return `${Math.round(p.km).toLocaleString()} km · ${POINTS[Math.round(p.deg / 22.5) % 16]} ${String(deg).padStart(3, '0')}°`;
}

// ---------------------------------------------------------------------------------------------------------------
// Can we work it, do we need it

/** The bands' edges (Hz), as the server's ladder names them. */
export const BAND_HZ: Record<string, [number, number]> = {
  '2200m': [135_700, 137_800],
  '630m': [472_000, 479_000],
  '160m': [1_800_000, 2_000_000],
  '80m': [3_500_000, 4_000_000],
  '60m': [5_250_000, 5_450_000],
  '40m': [7_000_000, 7_300_000],
  '30m': [10_100_000, 10_150_000],
  '20m': [14_000_000, 14_350_000],
  '17m': [18_068_000, 18_168_000],
  '15m': [21_000_000, 21_450_000],
  '12m': [24_890_000, 24_990_000],
  '10m': [28_000_000, 29_700_000],
  '6m': [50_000_000, 54_000_000],
  '4m': [70_000_000, 70_500_000],
  '2m': [144_000_000, 148_000_000],
};

/** The HL2's own range. */
export const HL2_HZ: [number, number] = [0, 38.4e6];

/** Whether we can tune any band it announces (`spans`: the HL2's and each transverter's RF). None announced (or none
 * read): yes; not knowing isn't knowing we can't. */
export function inRange(bands: readonly string[] | undefined, spans: readonly [number, number][]): boolean {
  if (!bands?.length) return true;
  return bands.some((b) => {
    const e = BAND_HZ[b];
    return !!e && spans.some(([lo, hi]) => e[1] >= lo && e[0] <= hi);
  });
}

/** The bands each entity has been worked on, in every logbook (by cty.dat, from the calls logged). */
export type Worked = Map<string, Set<string>>;

let workedFor: { idx: LF.Index; n: number } | null = null;
let workedMemo: Worked = new Map();

/** `Worked` from the logbooks' index (`lookup`: cty.lookup; kept until the index or the table changes). */
export function workedEntities(idx: LF.Index, lookup: (call: string) => cty.Entity | null = cty.lookup): Worked {
  const n = cty.entities().length;
  if (workedFor && workedFor.idx === idx && workedFor.n === n && lookup === cty.lookup) return workedMemo;
  const out: Worked = new Map();
  const of = new Map<string, string>();
  idx.call.forEach((call, i) => {
    let name = of.get(call);
    if (name === undefined) of.set(call, (name = lookup(call)?.name ?? ''));
    if (!name) return;
    let s = out.get(name);
    if (!s) out.set(name, (s = new Set()));
    s.add(idx.band[i]!.toLowerCase());
  });
  if (lookup === cty.lookup) {
    workedFor = { idx, n };
    workedMemo = out;
  }
  return out;
}

/** What the logbooks still need of it: 'new' (the entity never worked), the announced bands not worked yet, or
 * nothing (worked on every band it announces). Unknown ('?'): its entity isn't known (the table not in yet). */
export function need(p: Place, bands: readonly string[] | undefined, worked: Worked): { kind: 'new' | 'bands' | 'none' | '?'; bands: string[] } {
  if (!p.known) return { kind: '?', bands: [] };
  const w = worked.get(p.country);
  if (!w?.size) return { kind: 'new', bands: [...(bands ?? [])] };
  const want = (bands ?? []).filter((b) => !w.has(b.toLowerCase()));
  return want.length ? { kind: 'bands', bands: want } : { kind: 'none', bands: [] };
}
